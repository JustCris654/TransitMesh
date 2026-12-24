//! `PlannerService.RefreshItinerary`: what the graphs say now about the rides
//! of a journey under way. It does not search.
//!
//! The rides and the destination tell where somebody is or goes, so nothing of them
//! goes to the log, not even when a graph fails.

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, FixedOffset, NaiveDate, TimeDelta, Utc};
use chrono_tz::Tz;
use tm_contract::graph::{Stop, MAX_WINDOW_SECONDS};
use tm_contract::mobility::{TripDetail, TripStopTime};
use tm_contract::plan::{walk_speed, OwnVehicle, VehicleUse, MAX_ACCESS_M};
use tm_contract::realtime::{Alert, AlertTarget, RealtimeState, Vehicle};
use tm_contract::{ErrorCode, LatLon, Mode, ServiceTime};
use tm_proto::v1::change::Verdict;
use tm_proto::v1::ride_update::State;
use tm_proto::v1::{self, ItineraryRide};

use super::convert;
use super::mobility::{check_id, parse_date};
use super::realtime::Realtime;
use crate::alternatives::{enough_to_spare_s, place, Departures, Gap, Other};
use crate::graph_client::{CallStats, GraphError};
use crate::graphs::RegionalGraph;
use crate::own::{ride_from_stop_s, way_from_parking};
use crate::plan::{check_own_vehicle, check_point, resolve_departure, ServiceClock};
use crate::planner::{PlanGraphs, Segments};
use crate::raptor::{PatternStore, Ride};
use crate::stops::{Changes, StopIdx};
use crate::street::Snap;
use crate::walk::{shortest_path, walk_duration_s};
use crate::{ApiError, Planner};

const MAX_RIDES: usize = 20;
const MAX_WALK_S: u32 = 86_400;
/// Other departures are looked for until this long after the end of the last ride.
const LATER_S: ServiceTime = 7200;
/// For a ride farther than this from the traveller nothing else is looked for.
const MAX_SPARE_S: i64 = 86_400;

type Time = DateTime<FixedOffset>;

/// A ride of the request as its graph has it now.
struct Seen<'a> {
    planner: &'a Planner,
    graph: &'a RegionalGraph,
    clock: ServiceClock,
    detail: TripDetail,
    from: usize,
    to: usize,
}

impl Seen<'_> {
    fn call(&self, pos: usize) -> (Time, Time) {
        let TripStopTime { arrival, departure, realtime_arrival, realtime_departure, .. } =
            self.detail.stop_times[pos];
        let [arrival, departure] =
            [realtime_arrival.unwrap_or(arrival), realtime_departure.unwrap_or(departure)];
        (self.time(arrival, pos), self.time(departure, pos))
    }

    /// With the offset at the stop `pos`.
    fn time(&self, t: ServiceTime, pos: usize) -> Time {
        self.clock.at(t, self.zone(pos))
    }

    fn zone(&self, pos: usize) -> Tz {
        self.planner.zone_of(self.graph, &self.stop(pos).stop_id)
    }

    fn departure(&self) -> Time {
        self.call(self.from).1
    }

    fn arrival(&self) -> Time {
        self.call(self.to).0
    }

    fn is_skipped(&self, pos: usize) -> bool {
        self.detail.stop_times[pos].realtime_state == RealtimeState::Canceled
    }

    fn stop(&self, pos: usize) -> &Stop {
        &self.detail.stop_times[pos].stop
    }

    /// Sources can leave out the first and the last stop: one in between is enough.
    fn state(&self) -> State {
        let is_live = |stop: &TripStopTime| {
            matches!(stop.realtime_state, RealtimeState::Updated | RealtimeState::Added)
        };
        if self.detail.realtime_state == RealtimeState::Canceled {
            State::Canceled
        } else if self.detail.stop_times[self.from..=self.to].iter().any(is_live) {
            State::Live
        } else {
            State::Scheduled
        }
    }

    /// Whether `alert` is in force during the ride and about its trip, its route,
    /// the agency, one of the two stops or their stations, or the whole feed.
    fn concerns(&self, alert: &Alert) -> bool {
        let route = &self.detail.route;
        let ends = [self.stop(self.from), self.stop(self.to)];
        let is_end = |id: &String| {
            ends.iter().any(|s| s.stop_id == *id || s.parent_station.as_ref() == Some(id))
        };
        let is_met = |t: &AlertTarget| {
            t.trip_id.as_ref().is_none_or(|id| *id == self.detail.trip.trip_id)
                && t.route_id.as_ref().is_none_or(|id| *id == route.route_id)
                && t.agency_name.as_ref().is_none_or(|n| route.agency_name.as_ref() == Some(n))
                && t.stop_id.as_ref().is_none_or(is_end)
        };
        alert.starts_at.is_none_or(|t| t <= self.arrival().timestamp())
            && alert.ends_at.is_none_or(|t| t >= self.departure().timestamp())
            && (alert.targets.is_empty() || alert.targets.iter().any(is_met))
    }
}

pub async fn refresh(
    planner: &Arc<Planner>,
    live: &Realtime,
    request: v1::RefreshItineraryRequest,
    now: DateTime<Utc>,
) -> Result<v1::RefreshItineraryResponse, ApiError> {
    let rides = &request.rides;
    let dates = check_rides(rides)?;
    let ready_at = Some(&*request.ready_at).filter(|raw| !raw.is_empty());
    let ready_at = ready_at.map(|raw| match resolve_departure(Some(raw), planner.tz, now) {
        Ok(at) => Ok(at.fixed_offset()),
        Err(_) => Err(ApiError::invalid_request("ready_at must be RFC 3339 or a local time")),
    });
    let avoid_modes = convert::avoid_modes(&request.avoid_modes)?;
    let walk_mps = request.walk_speed_mps;
    walk_speed(walk_mps).map_err(ApiError::invalid_request)?;
    let to = request.to.map(|p| LatLon { lat: p.lat, lon: p.lon });
    let to = to.map(|p| check_point(p, "to")).transpose()?;
    let destination = to.map(|p| planner.snap_request_point(p, "destination")).transpose()?;
    let own_vehicle = request.own_vehicle.map(convert::own_vehicle).transpose()?;
    own_vehicle.as_ref().map(check_use).transpose()?;
    let to_place = request.to_place.map(convert::stop_ref);
    let to_place = to_place.map_or(Vec::new(), |stop| planner.stops_of_place(&stop));
    let on_board = own_vehicle.as_ref().filter(|own| own.uses == [VehicleUse::OnBoard]);
    let max_bicycle_s =
        on_board.map(|own| own.max_ride()).transpose().map_err(ApiError::invalid_request)?;
    // The way to a vehicle that waits leads there, also from a stop of the place.
    let waiting = own_vehicle.filter(|own| own.parked_at.is_some());
    let to_place = if waiting.is_some() { Vec::new() } else { to_place };
    let mut feeds: Vec<_> = rides.iter().filter_map(|r| graph_of(planner, r)).collect();
    feeds.sort_by_key(|g| g.idx);
    feeds.dedup_by_key(|g| g.idx);
    let feeds: Vec<_> = feeds.into_iter().map(|g| (g, None)).collect();
    let (seen, vehicles, alerts) = tokio::join!(
        look_at(planner, rides, &dates),
        live.vehicles.of(&feeds, ""),
        live.alerts.of(&feeds, ""),
    );
    let (vehicles, alerts) = (vehicles?, alerts?);
    let mut journey = Journey {
        avoid_modes,
        changes: planner.changes(walk_mps, max_bicycle_s),
        end: destination.map(|to| (to, 0)),
        to_place,
        ..Journey::new(planner, rides, &seen, ready_at.transpose()?, now.fixed_offset())
    };
    let others = journey.others(request.alternatives).await;
    // The way on that vehicle takes long to find, and only the last ride needs it.
    let has_last = others.as_ref().is_some_and(|o| o.of.contains(&(rides.len() - 1)));
    if let (Some(own), Some(to), true) = (waiting, destination, has_last) {
        let planner = planner.clone();
        let way = tokio::task::spawn_blocking(move || way_from_parking(&planner, &own, &to));
        journey.end = way.await.map_err(|e| ApiError::internal(e.to_string()))?;
    }
    let found = (0..rides.len()).map(|i| journey.other_rides(others.as_ref()?, i));
    let mut found: Vec<_> = found.map(Option::unwrap_or_default).collect();
    if !request.alternatives {
        found.iter_mut().for_each(|(listed, _)| listed.clear());
    }
    let mut segments = Segments::new();
    if let Some(o) = &others {
        let listed: Vec<Ride> = found.iter().flat_map(|(l, _)| l).map(|other| other.ride).collect();
        let mut graphs = PlanGraphs::new(planner.graphs.len());
        let answer =
            planner.trip_segments(&o.store, listed, &mut graphs, &mut CallStats::default()).await;
        // Without an answer the times count as those of the timetable.
        segments = answer.unwrap_or_default();
    }

    let refreshed = |i: usize| {
        let seen = match &seen[i] {
            Ok(seen) => seen,
            Err(state) => return v1::RideUpdate { state: *state as i32, ..Default::default() },
        };
        let (listed, is_costly) = &found[i];
        let alternatives = others.iter().flat_map(|o| {
            listed.iter().map(|other| {
                let other = planner.leg_alternative(&o.store, &o.clock, other, &segments);
                convert::leg_alternative(other, planner)
            })
        });
        let vehicles = of_feed(&vehicles, seen.graph).map_or(&[][..], |a| &a.vehicles);
        let vehicle = vehicle_of(vehicles, &rides[i].trip_id, dates[i]);
        let in_force = of_feed(&alerts, seen.graph).map_or(&[][..], |a| &a.alerts);
        v1::RideUpdate {
            vehicle: vehicle.map(|v| convert::vehicle(seen.graph, v)),
            change: journey.change(i, *is_costly),
            alternatives: alternatives.collect(),
            ..update(seen, in_force)
        }
    };
    let ages = vehicles.iter().filter_map(|(graph, _, answer)| {
        let is_live = |s: &Seen| s.graph.idx == graph.idx && s.state() == State::Live;
        seen.iter().flatten().find(|s| is_live(s))?;
        let newest = answer.vehicles.iter().map(|v| v.measured_at).max()?;
        u32::try_from((now.timestamp() - newest).max(0)).ok()
    });
    Ok(v1::RefreshItineraryResponse {
        rides: (0..rides.len()).map(refreshed).collect(),
        arrival: journey.arrival().map(convert::time),
        realtime_age_s: ages.max(),
    })
}

fn graph_of<'a>(planner: &'a Planner, ride: &ItineraryRide) -> Option<&'a RegionalGraph> {
    planner.graph_idx(&ride.feed_id).map(|g| &planner.graphs[g as usize])
}

/// The answer of one feed.
fn of_feed<'a, T>(
    answers: &'a [(&RegionalGraph, Option<&str>, Arc<T>)],
    graph: &RegionalGraph,
) -> Option<&'a T> {
    let (.., answer) = answers.iter().find(|(g, ..)| g.idx == graph.idx)?;
    Some(answer)
}

/// Asks the graphs for the trips of the rides, one call each, all at once. Two
/// rides of a feed can be from two states of its real time: either is the best
/// known one at that moment.
async fn look_at<'a>(
    planner: &'a Planner,
    rides: &[ItineraryRide],
    dates: &[NaiveDate],
) -> Vec<Result<Seen<'a>, State>> {
    let calls = rides.iter().zip(dates).map(|(ride, &date)| {
        let (graph, trip_id) = (graph_of(planner, ride)?, ride.trip_id.clone());
        let client = graph.client.clone();
        let call = async move {
            client.trip_detail(&trip_id, Some(date), &mut CallStats::default()).await
        };
        Some((graph, tokio::spawn(call)))
    });
    let calls: Vec<_> = calls.collect();
    let mut seen = Vec::with_capacity(rides.len());
    for ((ride, &date), call) in rides.iter().zip(dates).zip(calls) {
        let Some((graph, call)) = call else {
            seen.push(Err(State::Unavailable));
            continue;
        };
        seen.push(match call.await {
            Ok(Ok(detail)) => see(planner, graph, ride, date, detail).ok_or(State::Unknown),
            Ok(Err(GraphError { answer: Some(a), .. })) if a.code == ErrorCode::NotFound => {
                Err(State::Unknown)
            }
            _ => {
                tracing::debug!(graph = %graph.id, "a ride could not be refreshed");
                Err(State::Unavailable)
            }
        });
    }
    seen
}

/// The service dates of the rides.
fn check_rides(rides: &[ItineraryRide]) -> Result<Vec<NaiveDate>, ApiError> {
    if !(1..=MAX_RIDES).contains(&rides.len()) {
        let message = format!("rides must have 1 to {MAX_RIDES} entries, got {}", rides.len());
        return Err(ApiError::invalid_request(message));
    }
    let date_of = |ride: &ItineraryRide| {
        check_id("trip_id", &ride.trip_id)?;
        if ride.from_index >= ride.to_index {
            return Err(ApiError::invalid_request("from_index must be less than to_index"));
        }
        if ride.walk_after_s > MAX_WALK_S {
            let message = format!("walk_after_s must be at most {MAX_WALK_S}");
            return Err(ApiError::invalid_request(message));
        }
        let date = parse_date(&ride.service_date)?;
        date.ok_or_else(|| ApiError::invalid_request("service_date is required"))
    };
    rides.iter().map(date_of).collect()
}

/// The vehicle is in one use, that of the journey.
fn check_use(own: &OwnVehicle) -> Result<(), ApiError> {
    check_own_vehicle(own)?;
    match own.uses[..] {
        [VehicleUse::Park | VehicleUse::OnBoard] => Ok(()),
        _ => Err(ApiError::invalid_request("own_vehicle.uses must be park or on_board")),
    }
}

/// `None` when the trip is not the one of the ride any more.
fn see<'a>(
    planner: &'a Planner,
    graph: &'a RegionalGraph,
    ride: &ItineraryRide,
    date: NaiveDate,
    detail: TripDetail,
) -> Option<Seen<'a>> {
    let [from, to] = [ride.from_index, ride.to_index].map(|pos| pos as usize);
    let is_same = |pos: usize, id: &Option<String>| {
        let stop = &detail.stop_times.get(pos)?.stop;
        let station = |id: &String| {
            let known = planner.stops.idx(graph.idx, id)?;
            planner.stops.stop(known).parent_station.as_ref()
        };
        let is_same = id.as_ref().is_none_or(|id| {
            stop.stop_id == *id || station(id).is_some_and(|s| stop.parent_station.as_ref() == Some(s))
        });
        is_same.then_some(())
    };
    is_same(from, &ride.from_stop_id)?;
    is_same(to, &ride.to_stop_id)?;
    let clock = ServiceClock::new(date, graph.tz);
    Some(Seen { planner, graph, clock, detail, from, to })
}

/// What the graph says of a ride, with the alerts now `in_force` in its feed: the
/// graph lists those about a stop only there.
fn update(seen: &Seen, in_force: &[Alert]) -> v1::RideUpdate {
    let time = convert::time;
    let state = seen.state();
    let first = &seen.detail.stop_times[seen.from];
    let last = &seen.detail.stop_times[seen.to];
    let has_timetable = state == State::Live && seen.detail.realtime_state != RealtimeState::Added;
    let scheduled = |t, pos| has_timetable.then(|| time(seen.time(t, pos)));
    let stops = (seen.from..=seen.to).map(|pos| {
        let (arrival, departure) = seen.call(pos);
        let stop = seen.stop(pos);
        let moved = seen.detail.stop_times[pos].scheduled_stop_id.as_ref().map(|_| stop);
        v1::StopUpdate {
            stop_id: stop.stop_id.clone(),
            name: moved.map(|s| s.name.clone()),
            code: moved.and_then(|s| s.code.clone()),
            arrival: time(arrival),
            departure: (departure != arrival).then(|| time(departure)),
            realtime_state: convert::realtime_state(seen.detail.stop_times[pos].realtime_state),
        }
    });
    let mut alerts: Vec<&Alert> = Vec::new();
    for alert in seen.detail.alerts.iter().chain(in_force) {
        if seen.concerns(alert) && !alerts.iter().any(|a| a.alert_id == alert.alert_id) {
            alerts.push(alert);
        }
    }
    let alert = |a: &Alert| convert::alert(seen.graph, a.clone());
    v1::RideUpdate {
        state: state as i32,
        departure: Some(time(seen.departure())),
        arrival: Some(time(seen.arrival())),
        scheduled_departure: scheduled(first.departure, seen.from),
        scheduled_arrival: scheduled(last.arrival, seen.to),
        stops: stops.collect(),
        alerts: alerts.into_iter().map(alert).collect(),
        ..Default::default()
    }
}

/// The vehicle of a run, the one heard last if there are several.
fn vehicle_of<'a>(vehicles: &'a [Vehicle], trip_id: &str, date: NaiveDate) -> Option<&'a Vehicle> {
    let of_run = vehicles.iter().filter(|v| {
        v.trip_id.as_deref() == Some(trip_id) && v.service_date.is_none_or(|d| d == date)
    });
    of_run.max_by_key(|v| v.measured_at)
}

/// The rides one after the other.
struct Journey<'a> {
    planner: &'a Planner,
    rides: &'a [ItineraryRide],
    seen: &'a [Result<Seen<'a>, State>],
    ready_at: Option<Time>,
    now: Time,
    /// Time to change vehicles, on top of the walk.
    change_s: i64,
    /// A change with this to spare is never tight.
    enough_s: i64,
    /// Those of the request, for other departures.
    avoid_modes: Vec<Mode>,
    changes: Changes<'a>,
    /// Where the last walk leads: to the destination, or to the own vehicle that waits
    /// so many seconds from it.
    end: Option<(Snap, u32)>,
    to_place: Vec<StopIdx>,
}

/// Trips from the stops of some rides, on the clock of a plan.
struct Others {
    clock: ServiceClock,
    store: PatternStore,
    /// The rides they are for.
    of: Vec<usize>,
}

impl<'a> Journey<'a> {
    fn new(
        planner: &'a Planner,
        rides: &'a [ItineraryRide],
        seen: &'a [Result<Seen<'a>, State>],
        ready_at: Option<Time>,
        now: Time,
    ) -> Journey<'a> {
        let on_board = seen.iter().flatten().map(|s| (s.arrival() - s.departure()).num_seconds());
        Journey {
            planner,
            rides,
            seen,
            ready_at,
            now,
            change_s: planner.params.min_transfer_s.into(),
            enough_s: enough_to_spare_s(on_board.sum::<i64>() as ServiceTime).into(),
            avoid_modes: Vec::new(),
            changes: Changes::default(),
            end: None,
            to_place: Vec::new(),
        }
    }

    fn walk_s(&self, i: usize) -> i64 {
        self.rides[i].walk_after_s.into()
    }

    /// Whether the vehicle takes the traveller from one stop to the other. Who is
    /// on board does not mind that it skipped the first one.
    fn can_ride(&self, i: usize) -> bool {
        let is_on_board = i == 0 && self.ready_at.is_none();
        self.seen[i].as_ref().is_ok_and(|s| {
            !s.is_skipped(s.to) && (is_on_board || !s.is_skipped(s.from))
        })
    }

    /// When the traveller is at the stop where the `i`-th ride starts.
    fn at_stop(&self, i: usize) -> Option<Time> {
        let Some(before) = i.checked_sub(1) else {
            return self.ready_at;
        };
        let seen = self.seen[before].as_ref().ok().filter(|_| self.can_ride(before))?;
        Some(seen.arrival() + TimeDelta::seconds(self.walk_s(before)))
    }

    /// Time between being at the stop of the `i`-th ride and its departure.
    fn spare_s(&self, i: usize) -> Option<i64> {
        let seen = self.seen[i].as_ref().ok().filter(|_| self.can_ride(i))?;
        Some((seen.departure() - self.at_stop(i)?).num_seconds())
    }

    /// How the traveller gets on the `i`-th ride.
    fn change(&self, i: usize, is_costly_to_miss: bool) -> Option<v1::Change> {
        let spare_s = self.spare_s(i)?;
        let is_tight = spare_s < self.change_s || spare_s < self.enough_s && is_costly_to_miss;
        let verdict = match spare_s < 0 {
            true => Verdict::Lost,
            false if is_tight => Verdict::Tight,
            false => Verdict::Safe,
        };
        // A `ready_at` can be centuries away.
        let spare_s = spare_s.clamp(i32::MIN.into(), i32::MAX.into()) as i32;
        Some(v1::Change { spare_s, verdict: verdict as i32 })
    }

    /// At the destination, if every ride can be taken.
    fn arrival(&self) -> Option<Time> {
        let last = self.rides.len() - 1;
        let is_caught = |i: usize| self.can_ride(i) && self.spare_s(i).is_none_or(|s| s >= 0);
        let seen = self.seen[last].as_ref().ok().filter(|_| (0..=last).all(is_caught))?;
        let arrival = seen.arrival() + TimeDelta::seconds(self.walk_s(last));
        // The clocks can change during the walk.
        Some(arrival.with_timezone(&seen.zone(seen.to)).fixed_offset())
    }

    /// Asks the graphs what else leaves from the stops of the rides, or their
    /// stations: for all of them, or where missing a ride is likely.
    async fn others(&self, for_all: bool) -> Option<Others> {
        let is_wanted = |i: usize| {
            let is_risky = |s| (self.change_s..self.enough_s).contains(&s);
            for_all || self.spare_s(i).is_some_and(is_risky)
        };
        let planner = self.planner;
        let (mut of, mut stops): (Vec<usize>, Vec<StopIdx>) = (Vec::new(), Vec::new());
        let mut times: Vec<Time> = Vec::new();
        for (i, seen) in self.seen.iter().enumerate().filter(|(i, _)| is_wanted(*i)) {
            let (Ok(seen), Some(at_stop)) = (seen, self.at_stop(i)) else {
                continue;
            };
            let is_near = (seen.departure() - at_stop).num_seconds().abs() <= MAX_SPARE_S;
            if let (true, Some(from)) = (is_near, self.stop(seen, seen.from)) {
                of.push(i);
                stops.extend(place(&planner.stops, &planner.search, from));
                // The one after a long ride can leave before this one ends.
                times.extend([at_stop, seen.departure(), seen.arrival()]);
            }
        }
        let (first, last) = (times.iter().min()?, times.iter().max()?);
        let (clock, from) = ServiceClock::of(&first.with_timezone(&planner.tz));
        let until = clock.service_time(&last.with_timezone(&planner.tz)) + LATER_S;
        let mut store =
            planner.pattern_store(&clock, false, from, until.min(from + MAX_WINDOW_SECONDS));
        store.avoid_modes.clone_from(&self.avoid_modes);
        store.with_bicycle = self.changes.bicycle.is_some();
        // As in a plan: another graph of the station may not know the question.
        stops.retain(|&stop| {
            !store.with_bicycle || planner.graphs[planner.stops.graph(stop) as usize].takes_bicycles()
        });
        stops.sort_unstable();
        stops.dedup();
        let mut graphs = PlanGraphs::new(planner.graphs.len());
        // A graph that fails has no other departures.
        let _ = planner.fetch(&stops, None, &mut store, &mut graphs, &mut CallStats::default()).await;
        Some(Others { clock, store, of })
    }

    fn stop(&self, seen: &Seen, pos: usize) -> Option<StopIdx> {
        self.planner.stops.idx(seen.graph.idx, &seen.stop(pos).stop_id)
    }

    /// The way from a stop to the destination, if the request has it.
    fn to_destination_s(&self, stop: StopIdx) -> Option<ServiceTime> {
        if self.to_place.contains(&stop) {
            return Some(0);
        }
        let Planner { street, stops, params, .. } = self.planner;
        let (end, from_there_s) = self.end?;
        let start = stops.snaps[stop as usize].as_ref();
        let walk = start.and_then(|start| shortest_path(street, start, &end, MAX_ACCESS_M.into()));
        let speed = self.changes.walk_mps.unwrap_or(params.walk_speed_mps);
        let walk_s = walk.map(|walk| walk_duration_s(walk.distance_m, speed) + from_there_s);
        let ride_s = self
            .changes
            .bicycle
            .and_then(|(_, max_s)| ride_from_stop_s(self.planner, stop, &end, max_s));
        walk_s.into_iter().chain(ride_s).min().map(|s| s as ServiceTime)
    }

    /// The rides that can take the place of the `i`-th one, and whether missing it
    /// costs much time.
    fn other_rides(&self, others: &Others, i: usize) -> Option<(Vec<Other>, bool)> {
        let Others { clock, store, of } = others;
        let seen = self.seen[i].as_ref().ok().filter(|_| of.contains(&i))?;
        let (from, to) = (self.stop(seen, seen.from)?, self.stop(seen, seen.to)?);
        let time = |at: Time| clock.service_time(&at.with_timezone(&self.planner.tz));
        let trips = &Departures {
            linked: &self.planner.stops,
            places: &self.planner.search,
            store,
            changes: self.changes,
            latest: ServiceTime::MAX / 2,
        };
        let change_s = self.change_s as ServiceTime;
        let walk_s = self.walk_s(i) as ServiceTime;
        let is_last = i + 1 == self.rides.len();
        let next = self.seen.get(i + 1).and_then(|s| s.as_ref().ok());
        let next_from = next.and_then(|n| self.stop(n, n.from));
        let ends = if is_last { place(trips.linked, trips.places, to) } else { Vec::new() };
        let straight = ends.into_iter().filter_map(|stop| Some((stop, self.to_destination_s(stop)?)));
        let straight: HashMap<StopIdx, ServiceTime> = straight.collect();
        let onward = |stop: StopIdx| match (stop == to, is_last) {
            (false, true) => {
                // The way by the stop of the ride can be shorter with a shared vehicle there.
                let by_way = trips.transfer_s(stop, to).map(|s| s + walk_s);
                straight.get(&stop).copied().into_iter().chain(by_way).min()
            }
            (true, _) => Some(walk_s),
            (false, false) => trips.transfer_s(stop, next_from?),
        };
        // Nothing keeps the connection to a ride that cannot be taken.
        let is_open = is_last || self.can_ride(i + 1);
        let next = next.filter(|_| is_open).map(|n| time(n.departure()));
        let [at_stop, now] = [self.at_stop(i)?, self.now].map(time);
        let last = i.checked_sub(1).and_then(|b| self.seen[b].as_ref().ok());
        let got_off = last.map_or(at_stop, |b| time(b.arrival()));
        let came_to = last.map_or(Some(from), |b| self.stop(b, b.to));
        let is_aboard = i == 1 && self.ready_at.is_none();
        // What has left while the traveller waits is no choice any more. Who should have
        // got off the ride before is on the way to the stop of this one, or there: to
        // another stop they go on from it, or back, whichever is shorter. Until then only
        // the way from where that ride ends counts, as in a plan, also for who says that
        // they are still on board: they get off now at the earliest.
        let gap = |now: ServiceTime| {
            let start = got_off.max(now);
            let gone_s = if is_aboard { 0 } else { start - got_off };
            let left_s = at_stop - got_off - gone_s;
            let to_stop_s = left_s.max(0);
            let before = move |stop: StopIdx| {
                if stop == from {
                    return Some(to_stop_s);
                }
                let on = trips.transfer_s(from, stop).filter(|_| gone_s > 0);
                let back = came_to.and_then(|at| trips.transfer_s(at, stop));
                on.map(|s| to_stop_s + s).into_iter().chain(back.map(|s| gone_s + s)).min()
            };
            let wait_s = last.map_or(0, |_| (left_s + change_s).clamp(0, change_s));
            let change_s = if is_last { 0 } else { change_s };
            Gap { from, to, start, before, wait_s, onward, change_s, next }
        };
        let [departure, arrival] = [seen.departure(), seen.arrival()].map(time);
        let run = (&*seen.detail.trip.trip_id, Some(seen.clock.date));
        // A canceled one is not among the trips.
        let shown = store.rides(from, &[to], ServiceTime::MIN / 2).find(|r| trips.run(r) == run);
        let is_shown = |ride: &Ride| {
            trips.run(ride) == run || shown.is_some_and(|shown| trips.is_same(ride, &shown))
        };
        let mut rides = trips.others(&gap(now), departure, is_shown);
        rides.iter_mut().for_each(|other| other.keeps_connections &= is_open);
        // How tight a change is does not depend on how long ago it was.
        let gap = gap(if last.is_some() { got_off } else { now });
        Some((rides, trips.is_costly_to_miss(&gap, departure, arrival, is_shown)))
    }
}
