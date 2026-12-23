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
    gtfs_rt, Snapshot, MAX_AGE,
};
use crate::AppState;

const TIMEOUT: Duration = Duration::from_secs(10);

/// What a document is and how it is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    GtfsRt,
}

impl Kind {
    fn read(self, body: &[u8], now: DateTime<Utc>) -> Result<Snapshot, String> {
        match self {
            Kind::GtfsRt => gtfs_rt::read(body, now),
        }
    }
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
    document: Document,
    snapshot: Arc<Snapshot>,
    answered: Instant,
    is_failing: bool,
}

impl Polled {
    /// Whether the state changed.
    fn update(&mut self, answer: Result<Document, String>, now: DateTime<Utc>) -> bool {
        let source = &self.source;
        let read = answer.and_then(|document| {
            let snapshot = source.kind.read(&document.body, now)?;
            Ok((document, snapshot))
        });
        let snapshot = match read {
            Ok((document, snapshot)) => {
                if self.is_failing {
                    tracing::info!(%source, "real-time source is back");
                }
                self.document = document;
                self.answered = Instant::now();
                self.is_failing = false;
                snapshot
            }
            Err(error) => {
                if !self.is_failing {
                    tracing::warn!(%source, %error, "real-time source failed");
                }
                self.is_failing = true;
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
    let mut polled: Vec<Polled> = sources
        .into_iter()
        .map(|source| Polled {
            source,
            document: Document::default(),
            snapshot: Arc::default(),
            answered: Instant::now(),
            is_failing: false,
        })
        .collect();
    let mut ticks = interval(period);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let mut requests = JoinSet::new();
        for (index, p) in polled.iter().enumerate() {
            let (http, uri, known) = (http.clone(), p.source.uri.clone(), p.document.clone());
            requests.spawn(async move {
                let answer = timeout(TIMEOUT, http.get(&uri, known)).await;
                (index, answer.unwrap_or_else(|_| Err("timed out".into())))
            });
        }
        let answers = requests.join_all().await;
        let target = state.clone();
        let applied = spawn_blocking(move || {
            let now = Utc::now();
            let mut is_changed = false;
            for (index, answer) in answers {
                is_changed |= polled[index].update(answer, now);
            }
            if is_changed {
                let snapshots: Vec<_> = polled.iter().map(|p| p.snapshot.clone()).collect();
                target.set_realtime(&snapshots, now);
            }
            polled
        });
        polled = match applied.await {
            Ok(polled) => polled,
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
            measured_at: 0,
        };
        let mut polled = Polled {
            source: "gtfs-rt=http://localhost/".parse().unwrap(),
            document: Document::default(),
            snapshot: Arc::new(Snapshot {
                vehicles: vec![vehicle],
                ..Snapshot::default()
            }),
            answered: Instant::now(),
            is_failing: false,
        };
        assert!(!polled.update(Err("down".into()), Utc::now()));
        polled.answered -= MAX_AGE + Duration::from_secs(1);
        assert!(polled.update(Err("down".into()), Utc::now()));
        assert_eq!(*polled.snapshot, Snapshot::default());
        assert!(!polled.update(Err("down".into()), Utc::now()));
    }
}
