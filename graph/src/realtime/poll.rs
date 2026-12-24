//! Asks every real-time source for its state and lays the answers over the
//! timetable, away from the requests.

use std::{fmt, sync::Arc, time::Duration};

use chrono::{DateTime, Utc};
use hyper::Uri;
use tokio::{
    task::{spawn_blocking, JoinSet},
    time::{interval, timeout, Instant, MissedTickBehavior},
};

use super::{
    fetch::{Document, Http},
    gtfs_rt,
    siri::{Index, Siri},
    Snapshot, MAX_AGE,
};
use crate::{AppState, Feed};

/// For a whole answer: 14 MB at 6 Mbit/s. The other sources of the graph wait for it.
const TIMEOUT: Duration = Duration::from_secs(20);
/// Before the next part of an answer that a server sends in parts.
const PART_PAUSE: Duration = Duration::from_secs(1);

/// What a document is and how it is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    GtfsRt,
    /// Any of the three services: the document says which.
    Siri,
}

/// `--realtime KIND=URL`
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub kind: Kind,
    pub uri: Uri,
}

impl std::str::FromStr for Source {
    type Err = String;

    fn from_str(raw: &str) -> Result<Source, String> {
        let (kind, url) = raw
            .split_once('=')
            .ok_or("a real-time source must be KIND=URL")?;
        let kind = match kind.trim() {
            "gtfs-rt" => Kind::GtfsRt,
            "siri-et" | "siri-vm" | "siri-sx" => Kind::Siri,
            other => return Err(format!("unknown real-time source kind {other:?}")),
        };
        let uri: Uri = url.trim().parse().map_err(|_| "invalid real-time URL")?;
        match (uri.scheme_str(), uri.host()) {
            (Some("http" | "https"), Some(_)) => Ok(Source { kind, uri }),
            _ => Err("a real-time URL must start with http:// or https://".into()),
        }
    }
}

/// Without the query, which can hold a key.
impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let host = self.uri.host().unwrap_or_default();
        write!(f, "{host}{}", self.uri.path())
    }
}

/// A source with its last good answer.
struct Polled {
    source: Source,
    /// The state of a SIRI source.
    siri: Option<Siri>,
    /// The last answer was not the last part.
    has_more: bool,
    document: Document,
    snapshot: Arc<Snapshot>,
    answered: Instant,
    is_failing: bool,
    status: SourceStatus,
}

/// How a source is doing, for the page of metrics.
#[derive(Debug, Clone)]
pub struct SourceStatus {
    pub name: String,
    /// `renewed_at` of the last good answer; 0 before the first.
    pub answered_at: i64,
    pub errors: u64,
}

impl Polled {
    fn new(source: Source) -> Polled {
        Polled {
            siri: (source.kind == Kind::Siri).then(|| Siri::new(source.uri.clone())),
            status: SourceStatus { name: source.to_string(), answered_at: 0, errors: 0 },
            source,
            has_more: false,
            document: Document::default(),
            snapshot: Arc::default(),
            answered: Instant::now(),
            is_failing: false,
        }
    }

    fn uri(&self) -> &Uri {
        self.siri.as_ref().map_or(&self.source.uri, Siri::uri)
    }

    /// `None`: the answer has more parts. `index` is built for the first SIRI
    /// answer.
    fn read(
        &mut self,
        feed: &Feed,
        index: &mut Option<Index>,
        body: &[u8],
        now: DateTime<Utc>,
    ) -> Result<Option<Snapshot>, String> {
        let Some(siri) = &mut self.siri else {
            return gtfs_rt::read(body, now).map(Some);
        };
        let index = index.get_or_insert_with(|| Index::new(feed));
        let has_more = siri.read(feed, index, body, now.timestamp())?;
        Ok((!has_more).then(|| siri.snapshot(feed, index, now.timestamp())))
    }

    /// Whether the state changed.
    fn update(&mut self, read: Result<(Document, Option<Snapshot>), String>) -> bool {
        let source = &self.source;
        self.has_more = matches!(read, Ok((_, None)));
        let snapshot = match read {
            Ok((_, None)) => return false,
            Ok((document, Some(snapshot))) => {
                if self.is_failing {
                    tracing::info!(%source, "real-time source is back");
                }
                self.document = document;
                self.answered = Instant::now();
                self.status.answered_at = snapshot.renewed_at;
                self.is_failing = false;
                snapshot
            }
            Err(error) => {
                if !self.is_failing {
                    tracing::warn!(%source, %error, "real-time source failed");
                }
                self.is_failing = true;
                self.status.errors += 1;
                if let Some(siri) = &mut self.siri {
                    siri.restart();
                }
                if self.answered.elapsed() <= MAX_AGE {
                    return false;
                }
                Snapshot::default()
            }
        };
        let is_changed = snapshot != *self.snapshot;
        if is_changed {
            self.snapshot = Arc::new(snapshot);
        }
        is_changed
    }
}

/// Polls `sources` every `period`, for ever. A source that fails keeps its last
/// state for [`MAX_AGE`].
pub async fn run(state: AppState, sources: Vec<Source>, period: Duration) {
    let http = Http::new();
    let mut polled: Vec<Polled> = sources.into_iter().map(Polled::new).collect();
    let mut index = None;
    let mut ticks = interval(period);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        state.set_sources(polled.iter().map(|p| p.status.clone()).collect());
        let is_tick = if polled.iter().any(|p| p.has_more) {
            timeout(PART_PAUSE, ticks.tick()).await.is_ok()
        } else {
            ticks.tick().await;
            true
        };
        let mut requests = JoinSet::new();
        for (i, p) in polled.iter().enumerate() {
            if !is_tick && !p.has_more {
                continue;
            }
            let (http, uri, known) = (http.clone(), p.uri().clone(), p.document.clone());
            requests.spawn(async move {
                let answer = timeout(TIMEOUT, http.get(&uri, known)).await;
                (i, answer.unwrap_or_else(|_| Err("timed out".into())))
            });
        }
        let mut answers = requests.join_all().await;
        // A SIRI timetable names the journeys of the sources after it.
        answers.sort_by_key(|(i, _)| *i);
        let target = state.clone();
        let applied = spawn_blocking(move || {
            let now = Utc::now();
            let mut is_changed = false;
            let feed = target.feed().expect("the feed is loaded before the first request");
            for (i, answer) in answers {
                let p = &mut polled[i];
                let read = answer.and_then(|document| {
                    let snapshot = p.read(feed, &mut index, &document.body, now)?;
                    Ok((document, snapshot))
                });
                is_changed |= p.update(read);
            }
            if is_changed {
                let snapshots: Vec<_> = polled.iter().map(|p| p.snapshot.clone()).collect();
                target.set_realtime(&snapshots, now);
            }
            (polled, index)
        });
        (polled, index) = match applied.await {
            Ok(kept) => kept,
            Err(error) => {
                tracing::error!(%error, "real time stopped");
                // The last state must not stay for ever.
                return state.set_realtime(&[], Utc::now());
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::realtime::Vehicle;

    #[test]
    fn a_silent_source_keeps_its_state_for_a_while() {
        let vehicle = Vehicle {
            vehicle_id: "7".into(),
            label: None,
            lat: 45.0,
            lon: 12.0,
            bearing: None,
            trip: None,
            stop_id: None,
            stop_sequence: None,
            measured_at: 0,
        };
        let mut polled = Polled::new("gtfs-rt=http://localhost/".parse().unwrap());
        polled.snapshot = Arc::new(Snapshot {
            vehicles: vec![vehicle],
            ..Snapshot::default()
        });
        assert!(!polled.update(Err("down".into())));
        polled.answered -= MAX_AGE + Duration::from_secs(1);
        assert!(polled.update(Err("down".into())));
        assert_eq!(*polled.snapshot, Snapshot::default());
        assert!(!polled.update(Err("down".into())));
    }
}
