//! What the elements of a SIRI document mean for the feed.

use std::collections::HashMap;

use chrono::{Days, NaiveDate};
use serde_json::Value;

use super::{
    document::{all, flag, get, text, text_of},
    matching::{Call, Matcher, Run, SAME_DAY_S, SAME_TIME_S},
    Entry,
};
use crate::{
    feed::{Feed, DAY},
    realtime::{
        is_position, link, Alert, AlertTarget, CallUpdate, Effect, Prediction, TripChange, TripRef,
        TripUpdate, Vehicle,
    },
};

/// How long a journey is kept after its last call.
const JOURNEY_MARGIN_S: i64 = 1800;
/// How long a position is kept when it does not say until when it is valid.
const VEHICLE_VALIDITY_S: i64 = 600;

/// The ids of a feed and those that SIRI has for the same things. All sources
/// of a feed share it.
pub struct Index {
    matcher: Matcher,
    /// The runs behind journey ids (and service days) that the feed does not
    /// know, learned from documents that also give a known id or the planned
    /// times. The three services use the same ids.
    runs: HashMap<String, Vec<(Option<NaiveDate>, Run)>>,
}

type JourneyId = (String, Option<NaiveDate>);

impl Index {
    pub fn new(feed: &Feed) -> Index {
        Index {
            matcher: Matcher::new(feed),
            runs: HashMap::new(),
        }
    }

    /// Forgets the runs of the days before yesterday.
    pub(super) fn forget_old_runs(&mut self, now: i64) {
        let today = self.matcher.date_of(now);
        let oldest = today.and_then(|d| d.checked_sub_days(Days::new(1)));
        self.runs.retain(|_, runs| {
            runs.retain(|(_, run)| Some(run.date) >= oldest);
            !runs.is_empty()
        });
    }

    fn time(&self, value: &Value, path: &str) -> Option<i64> {
        self.matcher.time(&text(value, path)?)
    }

    fn routes(&self, feed: &Feed, value: &Value) -> Vec<u32> {
        let name = text(value, "PublishedLineName");
        let line = text(value, "LineRef");
        line.map_or(Vec::new(), |line| {
            self.matcher.routes(feed, &line, name.as_deref())
        })
    }

    /// Without a day the run that was learned last.
    fn known_run(&self, (id, day): &JourneyId) -> Option<Run> {
        let is_day = |(known, run): &&(Option<NaiveDate>, Run)| {
            day.is_none() || known == day || Some(run.date) == *day
        };
        let found = self.runs.get(id)?.iter().rev().find(is_day);
        found.map(|(_, run)| *run)
    }

    /// The trip of a journey that comes without its times. An id without a day
    /// means the run nearest to now, which the overlay finds.
    fn named_run(&self, feed: &Feed, id: &JourneyId) -> Option<TripRef> {
        let run = self.known_run(id);
        let trip = self.matcher.trip(feed, &id.0).or(run.map(|run| run.trip))?;
        Some(TripRef {
            trip_id: Some(feed.trips[trip as usize].trip_id.clone()),
            start_date: id.1.map(|date| run.map_or(date, |run| run.date)),
            is_date_exact: run.is_some(),
            ..TripRef::default()
        })
    }

    /// Keeps the ids of `run` that the feed does not know.
    fn remember(&mut self, feed: &Feed, ids: &[JourneyId], run: Run) {
        let unknown = ids
            .iter()
            .filter(|id| self.matcher.trip(feed, &id.0).is_none());
        for (id, day) in unknown {
            let runs = self.runs.entry(id.clone()).or_default();
            runs.retain(|(known, _)| known != day);
            runs.push((*day, run));
        }
    }

    pub(super) fn journey(
        &mut self,
        feed: &Feed,
        journey: &Value,
        now: i64,
    ) -> Option<((String, NaiveDate), Entry<TripUpdate>)> {
        // `VehicleJourneyRef` is not among the names: on an extra journey it is
        // the one that is replaced.
        let ids = journey_ids(
            journey,
            &["DatedVehicleJourneyRef", "EstimatedVehicleJourneyCode"],
        );
        let calls = self.calls(feed, journey);
        let times = calls
            .iter()
            .flat_map(|c| [c.aimed_arrival, c.aimed_departure, c.arrival, c.departure]);
        let last_time = times.clone().flatten().max();
        let first_day = times.flatten().next().and_then(|t| self.matcher.date_of(t));
        let date = ids.iter().find_map(|(_, date)| *date).or(first_day);
        // A cancellation can come without any time.
        let date = date.or_else(|| self.matcher.date_of(now))?;
        let routes = self.routes(feed, journey);
        let is_extra = flag(journey, "ExtraJourney");

        let by_id = ids.iter().find_map(|id| {
            if let Some(trip) = self.matcher.trip(feed, &id.0) {
                return self.matcher.run_of(feed, trip, date, &calls, SAME_DAY_S);
            }
            // By now the source can use the id for another run.
            let Run { trip, date } = self.known_run(id)?;
            self.matcher.run_of(feed, trip, date, &calls, SAME_TIME_S)
        });
        // Without times and without a learned run the day is only what the
        // source calls it, or today.
        let is_date_exact =
            last_time.is_some() || ids.iter().any(|id| self.known_run(id).is_some());
        let run = by_id.or_else(|| {
            let run = self.matcher.run_like(feed, &routes, date, &calls);
            run.filter(|_| !is_extra)
        });
        if let Some(run) = run {
            self.remember(feed, &ids, run);
        }
        let is_cancelled = flag(journey, "Cancellation");
        let update = match run {
            Some(run) if is_cancelled => Some(TripUpdate {
                trip: TripRef {
                    is_date_exact,
                    ..trip_ref(feed, run)
                },
                change: TripChange::Canceled,
                calls: Vec::new(),
            }),
            Some(run) => self.updated(feed, run, &calls),
            None if is_extra && !is_cancelled => {
                let route = self.matcher.route_of(feed, &routes, &calls)?;
                let route = &feed.routes[route as usize];
                let calls = added_calls(feed, &calls)?;
                Some(TripUpdate {
                    trip: TripRef {
                        trip_id: Some(ids.first()?.0.clone()),
                        route_id: Some(route.route_id.clone()),
                        direction_id: direction(journey),
                        start_date: Some(date),
                        ..TripRef::default()
                    },
                    change: TripChange::Added,
                    calls,
                })
            }
            None if is_extra => None,
            None => return None,
        };
        let key = match run {
            Some(run) => (feed.trips[run.trip as usize].trip_id.clone(), run.date),
            None => (ids.first()?.0.clone(), date),
        };
        let planned_end = run.map(|run| self.matcher.end_of(feed, run));
        let end = last_time.max(planned_end);
        let end = end.unwrap_or_else(|| self.matcher.day_start(date) + 2 * i64::from(DAY));
        let entry = Entry {
            value: update,
            recorded_at: self.time(journey, "RecordedAtTime").map(|at| at.min(now)),
            expires_at: end + JOURNEY_MARGIN_S,
        };
        Some((key, entry))
    }

    fn calls(&self, feed: &Feed, journey: &Value) -> Vec<Call> {
        let mut calls = all(journey, "RecordedCalls/RecordedCall");
        calls.extend(all(journey, "EstimatedCalls/EstimatedCall"));
        if !flag(journey, "ExtraJourney") {
            calls.retain(|call| !flag(call, "ExtraCall"));
        }
        calls.sort_by_key(|c| text(c, "Order").and_then(|n| n.parse::<u32>().ok()));
        let time = |call: &Value, path: &str| self.time(call, path);
        let is_off = |call: &Value, path: &str| {
            text(call, path).map(|status| status.eq_ignore_ascii_case("cancelled"))
        };
        let read = |call: &&Value| Call {
            stop: text(call, "StopPointRef").and_then(|id| self.matcher.stop(feed, &id)),
            aimed_arrival: time(call, "AimedArrivalTime"),
            aimed_departure: time(call, "AimedDepartureTime"),
            arrival: time(call, "ActualArrivalTime").or(time(call, "ExpectedArrivalTime")),
            departure: time(call, "ActualDepartureTime").or(time(call, "ExpectedDepartureTime")),
            is_cancelled: flag(call, "Cancellation")
                || match (
                    is_off(call, "ArrivalStatus"),
                    is_off(call, "DepartureStatus"),
                ) {
                    (None, None) => false,
                    (arrival, departure) => arrival.unwrap_or(true) && departure.unwrap_or(true),
                },
        };
        calls.iter().map(read).collect()
    }

    /// `None`: the calls say nothing that the timetable does not.
    fn updated(&self, feed: &Feed, run: Run, calls: &[Call]) -> Option<TripUpdate> {
        let trip = &feed.trips[run.trip as usize];
        let stops = &feed.patterns[trip.pattern as usize].stops;
        let positions = self.matcher.positions(feed, run, calls);
        let calls: Vec<CallUpdate> = calls
            .iter()
            .zip(positions)
            .filter(|(c, _)| c.is_cancelled || c.arrival.is_some() || c.departure.is_some())
            .filter_map(|(call, position)| {
                let position = position?;
                // Another platform of the station, unless the run has it anyway.
                let is_platform = |stop: u32| feed.stops[stop as usize].is_boarding;
                let moved_to = call.stop.filter(|s| is_platform(*s) && !stops.contains(s));
                let stop = moved_to.unwrap_or(stops[position]);
                Some(CallUpdate {
                    stop_sequence: Some(trip.sequence_at(position)),
                    stop_id: Some(feed.stop_id(stop).to_string()),
                    arrival: call.arrival.map(Prediction::At),
                    departure: call.departure.map(Prediction::At),
                    skipped: call.is_cancelled,
                    is_assigned: false,
                })
            })
            .collect();
        (!calls.is_empty()).then(|| TripUpdate {
            trip: trip_ref(feed, run),
            change: TripChange::Updated,
            calls,
        })
    }

    /// `None`: not on a line of this feed.
    pub(super) fn vehicle(
        &mut self,
        feed: &Feed,
        activity: &Value,
        now: i64,
    ) -> Option<(String, Entry<Vehicle>)> {
        let journey = get(activity, "MonitoredVehicleJourney")?;
        let number = |path: &str| {
            let number = text(journey, path)?.parse::<f64>().ok();
            number.filter(|n| n.is_finite())
        };
        let (lat, lon) = (
            number("VehicleLocation/Latitude")?,
            number("VehicleLocation/Longitude")?,
        );
        if !is_position(lat, lon) {
            return None;
        }
        let recorded_at = self.time(activity, "RecordedAtTime").map(|at| at.min(now));
        let measured_at = recorded_at.unwrap_or(now);
        let ids = journey_ids(journey, &["VehicleJourneyRef"]);
        let known = ids.iter().find_map(|id| self.named_run(feed, id));
        let trip = known.or_else(|| {
            let routes = self.routes(feed, journey);
            let route = |&route: &u32| feed.routes[route as usize].route_id.clone();
            // The overlay knows the ids of added runs.
            let (trip_id, start_date) = ids.first().cloned().unzip();
            (!routes.is_empty()).then(|| TripRef {
                trip_id,
                start_date: start_date.flatten(),
                route_id: routes.first().filter(|_| routes.len() == 1).map(route),
                ..TripRef::default()
            })
        })?;
        let vehicle_id = text(journey, "VehicleRef").or_else(|| Some(ids.first()?.0.clone()))?;
        let stop = text(journey, "MonitoredCall/StopPointRef");
        let stop = stop.and_then(|id| self.matcher.stop(feed, &id));
        let vehicle = Vehicle {
            vehicle_id: vehicle_id.clone(),
            label: None,
            lat,
            lon,
            bearing: number("Bearing").map(|b| b as f32),
            trip: Some(trip),
            stop_id: stop.map(|s| feed.stop_id(s).to_string()),
            stop_sequence: None,
            measured_at,
        };
        let valid_until = self.time(activity, "ValidUntilTime");
        let entry = Entry {
            value: Some(vehicle),
            recorded_at,
            expires_at: valid_until.unwrap_or(measured_at + VEHICLE_VALIDITY_S),
        };
        Some((vehicle_id, entry))
    }

    pub(super) fn situation(&self, situation: &Value, now: i64) -> Option<(String, Entry<Value>)> {
        // A period without an end lasts until the server closes the situation.
        let ends = self.validity(situation).into_iter().map(|(_, end)| end);
        let ends: Option<Vec<i64>> = ends.collect();
        let recorded_at = self
            .time(situation, "VersionedAtTime")
            .or_else(|| self.time(situation, "CreationTime"));
        let is_closed =
            text(situation, "Progress").is_some_and(|p| p.eq_ignore_ascii_case("closed"));
        let entry = Entry {
            value: (!is_closed).then(|| situation.clone()),
            recorded_at: recorded_at.map(|at| at.min(now)),
            expires_at: ends.and_then(|e| e.into_iter().max()).unwrap_or(i64::MAX),
        };
        Some((text(situation, "SituationNumber")?, entry))
    }

    fn validity(&self, situation: &Value) -> Vec<(Option<i64>, Option<i64>)> {
        let periods = all(situation, "ValidityPeriod").into_iter();
        let period = |p| (self.time(p, "StartTime"), self.time(p, "EndTime"));
        periods.map(period).collect()
    }

    /// `None`: about nothing of this feed, as far as its journeys are known.
    pub(super) fn alert(&self, feed: &Feed, situation: &Value) -> Option<Alert> {
        let texts = "PublishingActions/PublishingAction/PassengerInformationAction/TextualContent";
        let text_at = |path: &str| {
            in_best_language(&all(situation, path), |text| Some(text)).and_then(|t| text_of(t))
        };
        let written = |plain: &str, action: &str| {
            text_at(plain).or_else(|| text_at(&format!("{texts}/{action}")))
        };
        let description = written("Description", "DescriptionContent/DescriptionText");
        let header = written("Summary", "SummaryContent/SummaryText");
        // There can be one for each language, and some without a link in their `Uri`.
        let mut links = all(situation, "InfoLinks/InfoLink");
        links.extend(all(situation, &format!("{texts}/InfoLink")));
        let with_link = |info| Some((get(info, "Label"), link(&text(info, "Uri")?)?));
        let links: Vec<_> = links.into_iter().filter_map(with_link).collect();
        Some(Alert {
            alert_id: text(situation, "SituationNumber")?,
            header: header.or_else(|| description.clone())?,
            description: description.unwrap_or_default(),
            url: in_best_language(&links, |(label, _)| *label).map(|(_, url)| url.clone()),
            effect: effect(situation),
            active: self.validity(situation),
            targets: self.targets(feed, situation)?,
        })
    }

    /// What the situation affects. `None`: nothing of this feed.
    fn targets(&self, feed: &Feed, situation: &Value) -> Option<Vec<AlertTarget>> {
        // A consequence can be narrower: a line at a stop instead of the stop.
        let affects = ["Consequences/Consequence/Affects", "Affects"].map(|path| {
            let mut affects = all(situation, path);
            affects.retain(|a| a.is_object());
            affects
        });
        if affects.iter().all(Vec::is_empty) {
            return Some(Vec::new());
        }
        let targets = affects.into_iter().map(|affects| {
            let mut distinct: Vec<AlertTarget> = Vec::new();
            for target in affects.into_iter().flat_map(|a| self.affected(feed, a)) {
                if !distinct.contains(&target) {
                    distinct.push(target);
                }
            }
            distinct
        });
        targets.into_iter().find(|t| !t.is_empty())
    }

    /// A target without any id is the whole feed.
    fn affected(&self, feed: &Feed, affects: &Value) -> Vec<AlertTarget> {
        let mut targets = Vec::new();
        for network in all(affects, "Networks/AffectedNetwork") {
            let lines = all(network, "AffectedLine");
            let names = ["AffectedOperator/OperatorRef", "NetworkRef"];
            let mut names = names.iter().flat_map(|path| all(network, path)).peekable();
            if lines.is_empty() && names.peek().is_none() && get(network, "AllLines").is_some() {
                targets.push(AlertTarget::default());
            }
            for line in &lines {
                let stops = self.affected_stops(feed, line);
                for route in self.routes(feed, line) {
                    let route_id = Some(feed.routes[route as usize].route_id.clone());
                    let target = AlertTarget {
                        route_id,
                        ..AlertTarget::default()
                    };
                    targets.extend(at_stops(target, stops.as_deref()));
                }
            }
            if lines.is_empty() {
                targets.extend(names.filter_map(|name| self.agency(name)));
            }
        }
        let operators = all(affects, "Operators/AffectedOperator/OperatorRef");
        targets.extend(operators.into_iter().filter_map(|name| self.agency(name)));
        if let Some(stops) = self.affected_stops(feed, affects) {
            targets.extend(at_stops(AlertTarget::default(), Some(&stops)));
        }
        for journey in all(affects, "VehicleJourneys/AffectedVehicleJourney") {
            let ids = journey_ids(journey, &["DatedVehicleJourneyRef", "VehicleJourneyRef"]);
            let stops = self.affected_stops(feed, journey);
            for run in ids.iter().filter_map(|id| self.named_run(feed, id)) {
                let target = AlertTarget {
                    trip_id: run.trip_id,
                    start_date: run.start_date,
                    ..AlertTarget::default()
                };
                targets.extend(at_stops(target, stops.as_deref()));
            }
        }
        targets
    }

    fn agency(&self, name: &Value) -> Option<AlertTarget> {
        Some(AlertTarget {
            agency_id: Some(self.matcher.agency(&text_of(name)?)?.to_string()),
            ..AlertTarget::default()
        })
    }

    /// The stops listed in a line, a journey or the whole `Affects`, a station
    /// with its platforms. `None`: it lists none; empty: none that the feed has.
    fn affected_stops(&self, feed: &Feed, affected: &Value) -> Option<Vec<String>> {
        let (mut found, mut is_listed) = (Vec::new(), false);
        for within in ["", "Routes/AffectedRoute/", "Route/"] {
            for place in [
                "StopPoints/AffectedStopPoint/StopPointRef",
                "StopPlaces/AffectedStopPlace/StopPlaceRef",
            ] {
                let ids = all(affected, &format!("{within}{place}"));
                is_listed |= !ids.is_empty();
                let ids = ids.into_iter().filter_map(text_of);
                for stop in ids.filter_map(|id| self.matcher.stop(feed, &id)) {
                    let id = feed.stop_id(stop);
                    found.push(id.to_string());
                    if !feed.stops[stop as usize].is_boarding {
                        let all = feed.stops.iter().map(|s| &s.stop);
                        let platforms = all.filter(|s| s.parent_station.as_deref() == Some(id));
                        found.extend(platforms.map(|s| s.stop_id.clone()));
                    }
                }
            }
        }
        is_listed.then_some(found)
    }
}

/// `target` at each of `stops`, or everywhere.
fn at_stops(target: AlertTarget, stops: Option<&[String]>) -> Vec<AlertTarget> {
    let Some(stops) = stops else {
        return vec![target];
    };
    let at = |stop: &String| AlertTarget {
        stop_id: Some(stop.clone()),
        ..target.clone()
    };
    stops.iter().map(at).collect()
}

fn trip_ref(feed: &Feed, run: Run) -> TripRef {
    TripRef {
        trip_id: Some(feed.trips[run.trip as usize].trip_id.clone()),
        start_date: Some(run.date),
        is_date_exact: true,
        ..TripRef::default()
    }
}

/// The names of a journey: the one with a service day first, then `others`.
fn journey_ids(journey: &Value, others: &[&str]) -> Vec<JourneyId> {
    let framed = get(journey, "FramedVehicleJourneyRef").and_then(|framed| {
        let day = text(framed, "DataFrameRef");
        let day = day.and_then(|d| d.get(..10)?.parse().ok());
        Some((text(framed, "DatedVehicleJourneyRef")?, day))
    });
    let others = others.iter().flat_map(|name| all(journey, name));
    framed
        .into_iter()
        .chain(others.filter_map(text_of).map(|id| (id, None)))
        .collect()
}

fn direction(journey: &Value) -> Option<u8> {
    let direction = text(journey, "DirectionRef")?.parse().ok()?;
    (direction <= 1).then_some(direction)
}

/// The calls of a journey that is not in the timetable, at the stops the feed
/// has. `None`: fewer than two of them.
fn added_calls(feed: &Feed, calls: &[Call]) -> Option<Vec<CallUpdate>> {
    let calls: Vec<CallUpdate> = calls
        .iter()
        .filter_map(|call| {
            Some(CallUpdate {
                stop_sequence: None,
                stop_id: Some(feed.stop_id(call.stop?).to_string()),
                arrival: call.arrival.or(call.aimed_arrival).map(Prediction::At),
                departure: call.departure.or(call.aimed_departure).map(Prediction::At),
                skipped: call.is_cancelled,
                is_assigned: false,
            })
        })
        .filter(|call| call.arrival.is_some() || call.departure.is_some())
        .collect();
    (calls.len() >= 2).then_some(calls)
}

/// Italian, else English, else what comes first. `text` is the one that tells the
/// language of an item.
fn in_best_language<'a, T>(items: &[T], text: impl Fn(&T) -> Option<&'a Value>) -> Option<&T> {
    let is_in = |item: &T, code: &str| {
        let lang = text(item).and_then(|t| t.get("@xml:lang")).and_then(Value::as_str);
        lang.is_some_and(|l| l.to_lowercase().starts_with(code))
    };
    let of = |code| items.iter().find(|item| is_in(item, code));
    of("it").or_else(|| of("en")).or(items.first())
}

/// From the condition of the first consequence, else from the severity.
fn effect(situation: &Value) -> Effect {
    let condition = text(situation, "Consequences/Consequence/Condition");
    let condition = condition.unwrap_or_default().to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| condition.contains(w));
    if has(&["cancel", "noservice", "suspended"]) {
        Effect::NoService
    } else if has(&["delay"]) {
        Effect::SignificantDelays
    } else if has(&["divert", "diversion"]) {
        Effect::Detour
    } else if has(&["additional", "extra"]) {
        Effect::AdditionalService
    } else if has(&["stopmoved"]) {
        Effect::StopMoved
    } else if has(&["short", "reduced", "intermittent"]) {
        Effect::ReducedService
    } else if has(&["altered", "change", "replacement", "substitut"]) {
        Effect::ModifiedService
    } else {
        let severity = text(situation, "Severity")
            .or_else(|| text(situation, "Consequences/Consequence/Severity"));
        match severity.as_deref() {
            Some("severe" | "verySevere") => Effect::SignificantDelays,
            _ => Effect::Other,
        }
    }
}
