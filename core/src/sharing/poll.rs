//! One task per system that reads its GBFS documents again and again.

use std::collections::BTreeMap;
use std::time::Duration;

use chrono::Utc;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::body::Bytes;
use hyper::{header, Request};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::{connect::HttpConnector, Client};
use hyper_util::rt::TokioExecutor;
use tokio::time::{sleep_until, timeout, Instant};

use super::gbfs::{parse_discovery, Documents, Kind};
use super::{Sharing, SystemSpec};

/// Some operators refuse a client without a name.
const USER_AGENT: &str = "journey-planner";
/// Largest document read.
const MAX_BODY_BYTES: usize = 32 * 1024 * 1024;
/// Time between the first polls of two systems.
const STAGGER: Duration = Duration::from_millis(250);
/// A longer `ttl` is a mistake.
const MAX_INTERVAL: Duration = Duration::from_secs(24 * 3600);

/// How often documents are read. A document is read again after its `ttl`, but
/// not before these intervals.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Polling {
    /// For what can be rented now, and after a failure.
    pub live_interval: Duration,
    /// For what changes rarely: stations, types, prices, zones.
    pub static_interval: Duration,
    /// Limit for one document.
    pub timeout: Duration,
    /// Vehicles and stations are dropped when they could not be read again for
    /// this long (or for three times their `ttl`, if that is longer).
    pub max_age: Duration,
}

impl Default for Polling {
    fn default() -> Polling {
        Polling {
            live_interval: Duration::from_secs(30),
            static_interval: Duration::from_secs(300),
            timeout: Duration::from_secs(10),
            max_age: Duration::from_secs(600),
        }
    }
}

type Https = Client<HttpsConnector<HttpConnector>, Empty<Bytes>>;

/// Starts the poll tasks, which end with the runtime. Every system is in the
/// snapshot from now on, empty until its first documents are read.
pub fn start(systems: Vec<SystemSpec>, polling: Polling) -> Sharing {
    let sharing = Sharing::default();
    let https = HttpsConnectorBuilder::new()
        .with_webpki_roots()
        .https_or_http()
        .enable_http1()
        .build();
    let client: Https = Client::builder(TokioExecutor::new()).build(https);
    let mut first_poll = Instant::now();
    for spec in systems {
        sharing.publish(Documents::default().system(&spec, true, Utc::now()));
        tokio::spawn(poll(sharing.clone(), spec, client.clone(), polling, first_poll));
        first_poll += STAGGER;
    }
    sharing
}

/// A document to read.
struct Source {
    url: String,
    due: Instant,
    /// Why the last read failed.
    error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Health {
    Unknown,
    Ok,
    /// Only prices or zones are missing.
    Partial,
    Failing,
}

async fn poll(
    sharing: Sharing,
    spec: SystemSpec,
    client: Https,
    polling: Polling,
    first_poll: Instant,
) {
    let source = |url| Source { url, due: first_poll, error: None };
    let mut sources = BTreeMap::from([(Kind::Discovery, source(spec.url.clone()))]);
    let mut documents = Documents::default();
    let mut health = Health::Unknown;
    loop {
        let due = sources.values().map(|s| s.due).min().expect("the discovery document is there");
        sleep_until(due).await;
        // Together, so that a document due when a zone starts is not read just before.
        let (now, round) = (Utc::now(), Instant::now());
        let mut bodies = Vec::new();
        for kind in Kind::ALL {
            let Some(source) = sources.get_mut(&kind).filter(|s| s.due <= round) else {
                continue;
            };
            let result = fetch(&client, &source.url, polling.timeout).await;
            if kind != Kind::Discovery {
                bodies.push((kind, result));
                continue;
            }
            let listed = result.and_then(|body| parse_discovery(&body));
            source.set_result(kind, listed.as_ref().map(|(_, ttl)| *ttl), round, &polling);
            if let Ok((mut urls, _)) = listed {
                sources.retain(|kind, source| {
                    let url = urls.remove(kind);
                    let is_listed = *kind == Kind::Discovery || url.is_some();
                    if let Some(url) = url {
                        source.url = url;
                    }
                    if !is_listed {
                        documents.remove(*kind);
                    }
                    is_listed
                });
                let new = urls.into_iter().map(|(kind, url)| {
                    (kind, Source { url, due: round, error: None })
                });
                sources.extend(new);
            }
        }

        // Parsing takes milliseconds: not on a thread that answers requests.
        let has_types = sources.contains_key(&Kind::VehicleTypes);
        let (state, spec_, system) = (documents, spec.clone(), sharing.clone());
        let work = tokio::task::spawn_blocking(move || {
            let mut documents = state;
            let lifetime = |kind| move |ttl| polling.max_age.max(3 * polling.interval(kind, ttl));
            let results: Vec<(Kind, Result<Duration, String>)> = bodies
                .into_iter()
                .map(|(kind, body)| {
                    let update = |body: Bytes| documents.update(kind, &body, now, lifetime(kind));
                    (kind, body.and_then(update))
                })
                .collect();
            system.publish(documents.system(&spec_, has_types, now));
            (documents, results)
        });
        let results;
        (documents, results) = work.await.expect("reading a document does not panic");
        for (kind, result) in results {
            let source = sources.get_mut(&kind).expect("it was read from there");
            source.set_result(kind, result.as_ref().map(|ttl| *ttl), round, &polling);
        }

        let current = health_of(&sources);
        if current != health {
            health = current;
            let errors: Vec<String> = sources.values().filter_map(|s| s.error.clone()).collect();
            let errors = errors.join("; ");
            match health {
                Health::Failing => tracing::warn!(system = %spec.id, %errors, "sharing system fails"),
                Health::Partial => {
                    tracing::warn!(system = %spec.id, %errors, "sharing system without prices or zones")
                }
                Health::Ok | Health::Unknown => {
                    let snapshot = sharing.snapshot();
                    let system = snapshot.system(&spec.id).expect("it was just published");
                    let (vehicles, stations) = (system.vehicles.len(), system.stations.len());
                    tracing::info!(system = %spec.id, vehicles, stations, "sharing system is read");
                }
            }
        }
    }
}

fn health_of(sources: &BTreeMap<Kind, Source>) -> Health {
    let failing = || sources.iter().filter(|(_, s)| s.error.is_some()).map(|(kind, _)| kind);
    if failing().next().is_none() {
        Health::Ok
    } else if failing().all(|kind| kind.is_optional()) {
        Health::Partial
    } else {
        Health::Failing
    }
}

impl Source {
    /// Notes the `ttl` of a document that was read in the poll of `round`, or
    /// why it was not, and when to read it next. Documents of the same `ttl`
    /// stay in the same poll.
    fn set_result(
        &mut self,
        kind: Kind,
        result: Result<Duration, &String>,
        round: Instant,
        polling: &Polling,
    ) {
        let interval = match result {
            Ok(ttl) => polling.interval(kind, ttl),
            Err(_) => polling.live_interval,
        };
        self.due = round + interval;
        self.error = result.err().map(|e| format!("{}: {e}", self.url));
    }
}

impl Polling {
    fn interval(&self, kind: Kind, ttl: Duration) -> Duration {
        // Live data is never read less often than it may be old, whatever the
        // operator says.
        let (shortest, longest) = if kind.is_live() {
            (self.live_interval, self.max_age)
        } else {
            (self.static_interval, MAX_INTERVAL)
        };
        ttl.min(longest).max(shortest)
    }
}

async fn fetch(client: &Https, url: &str, limit: Duration) -> Result<Bytes, String> {
    let request = Request::get(url)
        .header(header::USER_AGENT, USER_AGENT)
        .header(header::ACCEPT, "application/json")
        .body(Empty::new())
        .map_err(|e| e.to_string())?;
    let read = async {
        let response = client.request(request).await.map_err(|e| with_cause(&e))?;
        if !response.status().is_success() {
            return Err(format!("HTTP {}", response.status()));
        }
        let body = Limited::new(response.into_body(), MAX_BODY_BYTES).collect().await;
        Ok(body.map_err(|e| e.to_string())?.to_bytes())
    };
    let timed_out = |_| Err(format!("no answer in {limit:?}"));
    timeout(limit, read).await.unwrap_or_else(timed_out)
}

/// The client says only "client error (Connect)"; the reason is its source.
fn with_cause(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut cause = error.source();
    while let Some(e) = cause {
        text = format!("{text}: {e}");
        cause = e.source();
    }
    text
}
