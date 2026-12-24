//! SIRI: Estimated Timetable, Vehicle Monitoring and Situation Exchange.
//!
//! SIRI sends journeys, vehicles and situations, and a server that knows its
//! client sends only those that changed. [`Siri`] keeps the last word on each of
//! them until it is over and gives out the whole as a [`Snapshot`]. It reads
//! answers to requests (SIRI Lite); it does not subscribe. See `docs/internals/siri.md`.

mod document;
mod mapping;
mod matching;

use std::collections::BTreeMap;

use chrono::{NaiveDate, Utc};
use hyper::Uri;
use serde_json::Value;

pub use self::mapping::Index;
use super::{Snapshot, TripUpdate, Vehicle};
use crate::feed::Feed;

/// The query parameter by which a server knows its client.
const REQUESTOR: &str = "requestorId=";
/// More would only run into the limit of the server.
const MAX_PARTS: u32 = 5;

/// The state of one source, which delivers any of the three services.
#[derive(Default)]
pub struct Siri {
    uri: Uri,
    /// Whether the next answer holds only what changed since the last one.
    is_continued: bool,
    /// Parts of the current answer so far.
    parts: u32,
    state: State,
}

#[derive(Default)]
struct State {
    trips: Part<(String, NaiveDate), TripUpdate>,
    vehicles: Part<String, Vehicle>,
    /// As they came: they can name a journey that the timetable service explains
    /// later.
    situations: Part<String, Value>,
}

/// The last word on each thing.
type Part<K, T> = BTreeMap<K, Entry<T>>;

struct Entry<T> {
    /// `None`: nothing to tell any more.
    value: Option<T>,
    recorded_at: i64,
    expires_at: i64,
}

impl Siri {
    /// With a `requestorId` in the URL the server sends only what changed. Its
    /// value is replaced by one that no other client has.
    pub fn new(uri: Uri) -> Siri {
        let mut siri = Siri {
            uri,
            ..Siri::default()
        };
        siri.restart();
        siri
    }

    pub fn uri(&self) -> &Uri {
        &self.uri
    }

    /// An answer was lost, and with it changes that the server will not send
    /// again: the next one must be whole. The state stays until then.
    pub fn restart(&mut self) {
        self.is_continued = false;
        self.parts = 0;
        if let Some((before, after)) = self.uri.to_string().split_once(REQUESTOR) {
            let rest = after.find('&').map_or("", |end| &after[end..]);
            let (process, time) = (std::process::id(), Utc::now().timestamp_micros());
            let uri = format!("{before}{REQUESTOR}tm-{process:x}-{time:x}{rest}");
            self.uri = uri.parse().expect("a URI with another value in its query");
        }
    }

    /// Reads one answer, XML or JSON. Returns whether the server has more to say
    /// at once (`MoreData`). An error leaves the state as it was.
    pub fn read(
        &mut self,
        feed: &Feed,
        index: &mut Index,
        body: &[u8],
        now: i64,
    ) -> Result<bool, String> {
        let mut read = State::default();
        let (mut items, mut unknown) = (0, 0);
        let more_data = document::read(body, |name, item| {
            let is_known = match name {
                "EstimatedVehicleJourney" => put(&mut read.trips, index.journey(feed, item, now)),
                "VehicleActivity" => put(&mut read.vehicles, index.vehicle(feed, item, now)),
                _ => put(&mut read.situations, index.situation(item, now)),
            };
            items += 1;
            unknown += u32::from(!is_known);
        })?;
        let has_changes = self.uri.query().is_some_and(|q| q.contains(REQUESTOR));
        if more_data && !has_changes {
            return Err("the answer is only a part (MoreData): add requestorId= to the URL".into());
        }
        self.parts = if more_data { self.parts + 1 } else { 0 };
        if self.parts >= MAX_PARTS {
            return Err(format!("the answer has more than {MAX_PARTS} parts"));
        }
        tracing::debug!(items, unknown, more_data, "SIRI answer");
        if self.is_continued {
            merge(&mut self.state.trips, read.trips);
            merge(&mut self.state.vehicles, read.vehicles);
            merge(&mut self.state.situations, read.situations);
        } else {
            self.state = read;
        }
        self.is_continued = has_changes;
        index.forget_old_runs(now);
        Ok(more_data)
    }

    /// All that holds at `now`; what is over is forgotten.
    pub fn snapshot(&mut self, feed: &Feed, index: &Index, now: i64) -> Snapshot {
        Snapshot {
            at: now,
            renewed_at: now,
            trips: current(&mut self.state.trips, now).cloned().collect(),
            vehicles: current(&mut self.state.vehicles, now).cloned().collect(),
            alerts: current(&mut self.state.situations, now)
                .filter_map(|situation| index.alert(feed, situation))
                .collect(),
        }
    }
}

/// Whether there is something to put.
fn put<K: Ord, T>(part: &mut Part<K, T>, read: Option<(K, Entry<T>)>) -> bool {
    let is_known = read.is_some();
    if let Some((key, entry)) = read {
        if part
            .get(&key)
            .is_none_or(|old| old.recorded_at <= entry.recorded_at)
        {
            part.insert(key, entry);
        }
    }
    is_known
}

fn merge<K: Ord, T>(state: &mut Part<K, T>, read: Part<K, T>) {
    read.into_iter().for_each(|e| _ = put(state, Some(e)));
}

fn current<K: Ord, T>(part: &mut Part<K, T>, now: i64) -> impl Iterator<Item = &T> {
    part.retain(|_, entry| entry.expires_at > now);
    part.values().filter_map(|e| e.value.as_ref())
}
