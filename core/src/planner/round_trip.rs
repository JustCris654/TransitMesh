//! Plan both directions in one planner generation. Outbound arrival times determine
//! when the traveller can set out again, and where to collect a private vehicle.

use std::borrow::Cow;
use std::sync::Arc;

use chrono::{DateTime, Duration, FixedOffset, Utc};
use chrono_tz::Tz;
use tm_contract::graph::MAX_WINDOW_SECONDS;
use tm_contract::plan::{Itinerary, OwnVehicle, PlanRequest, PlanWarning, VehicleUse, WarningCode};
use tm_contract::{ErrorCode, LatLon, Mode};

use super::{merge_warnings, PlanGraphs, PlanKind, Planner, LAST_BOARDING_S};
use crate::fleets::{Fleets, When};
use crate::graph_client::CallStats;
use crate::plan::{check_feed_date, resolve_departure, MIN_GAIN_PER_CHANGE_S};
use crate::same_train::{are_copies, drop_copies};
use crate::ApiError;

pub(crate) struct RoundTrip {
    pub groups: Vec<Group>,
    pub warnings: Vec<PlanWarning>,
    pub outbound_found: bool,
}

pub(crate) struct Group {
    pub outbound: Itinerary,
    pub returns: Vec<Itinerary>,
}

/// The same preferences apply when comparing returns for a given outbound
/// and when comparing the best combinations across outbounds.
#[derive(Clone, Copy)]
struct Criteria {
    requested: DateTime<Tz>,
    arrive_by: bool,
    stay: Duration,
    window: Duration,
    cap: usize,
}

/// The outbound journeys that can share a return timetable and street routes.
struct Batch {
    first: DateTime<Tz>,
    soon: bool,
    vehicle: Option<OwnVehicle>,
    visits: Vec<Itinerary>,
}

impl Batch {
    fn group(
        mut journeys: Vec<Itinerary>,
        request: &PlanRequest,
        stay: Duration,
        now: DateTime<Utc>,
        tz: Tz,
    ) -> Result<Vec<Batch>, ApiError> {
        // Leave room for the full search horizon after the last start.
        let span = Duration::seconds((MAX_WINDOW_SECONDS - LAST_BOARDING_S).into());
        let mut batches: Vec<Batch> = Vec::new();
        journeys.sort_by_key(|i| i.arrival);
        for outbound in journeys {
            let first = (outbound.arrival + stay).with_timezone(&tz);
            let vehicle = return_vehicle(request, &outbound)?;
            let when = When { now, requested: first.fixed_offset(), arrive_by: false };
            let soon = !request.sharing_modes.is_empty()
                && vehicle.is_none()
                && when.is_soon(when.requested);
            let batch = batches.iter_mut().find(|b| {
                b.vehicle == vehicle
                    && b.soon == soon
                    && b.first.date_naive() == first.date_naive()
                    && first - b.first <= span
            });
            if let Some(batch) = batch {
                batch.visits.push(outbound);
            } else {
                batches.push(Batch { first, soon, vehicle, visits: vec![outbound] });
            }
        }
        Ok(batches)
    }
}

impl Planner {
    pub(crate) async fn round_trip(
        self: &Arc<Self>,
        request: PlanRequest,
        minimum_stay_s: u32,
        now: DateTime<Utc>,
        fleets: Arc<Fleets>,
    ) -> Result<RoundTrip, ApiError> {
        if minimum_stay_s == 0 {
            return Err(ApiError::invalid_request("minimum_stay_s must be positive"));
        }
        if request.on_board.is_some() {
            return Err(ApiError::invalid_request("a round trip cannot start with on_board"));
        }
        if request.own_vehicle.as_ref().is_some_and(|v| v.parked_at.is_some()) {
            return Err(ApiError::invalid_request(
                "a round trip cannot start with a parked vehicle",
            ));
        }
        let stay = Duration::seconds(minimum_stay_s.into());
        let cap = usize::from(request.itinerary_cap().map_err(ApiError::invalid_request)?);
        let window =
            Duration::seconds(request.search_window().map_err(ApiError::invalid_request)?.into());
        let requested = resolve_departure(request.departure.as_deref(), self.tz, now)?;
        let mut trip =
            RoundTrip { groups: Vec::new(), warnings: Vec::new(), outbound_found: false };
        let criteria = Criteria { requested, arrive_by: request.arrive_by, stay, window, cap };
        let mut query = request.clone();
        let mut failure = None;
        for pass in 0..2 {
            let plan = self.plan_journey(query, now, fleets.clone(), PlanKind::Outbound).await;
            let mut out = trip.record(plan.map(|p| (p.itineraries, p.warnings)), &mut failure)?;
            if pass == 1 {
                // A tighter deadline must not extend the original window backwards.
                out.retain(|i| i.arrival >= requested - window && i.arrival <= requested);
            }
            let Some(earliest) = out.iter().map(|i| i.arrival).min() else { break };
            trip.outbound_found = true;
            let may_miss = pass == 0
                && request.arrive_by
                && earliest > requested - window
                && out.len() >= PlanKind::Outbound.candidate_cap(cap);
            let mut probes: Vec<PlanRequest> = Vec::new();
            for batch in Batch::group(out, &request, stay, now, self.tz)? {
                let mut back = request.clone();
                back.from = Some(request.to);
                back.to = request.from.expect("a validated origin without on_board");
                std::mem::swap(&mut back.from_place, &mut back.to_place);
                back.arrive_by = false;
                back.own_vehicle = batch.vehicle;
                if back.own_vehicle.is_some() {
                    back.sharing_modes.clear();
                }
                if may_miss && !probes.iter().any(|p| p.own_vehicle == back.own_vehicle) {
                    probes.push(back.clone());
                }
                let mut starts: Vec<_> = batch.visits.iter().map(|i| i.arrival + stay).collect();
                starts.dedup();
                let result =
                    self.returns(back, now, fleets.clone(), &starts, PlanKind::Return).await;
                let options = trip.record(result, &mut failure)?;
                for outbound in batch.visits {
                    trip.offer(outbound, &options, criteria);
                }
            }
            let in_window =
                |g: &Group| g.returns[0].departure <= g.outbound.arrival + stay + window;
            if probes.is_empty()
                || trip.groups.iter().any(in_window)
                || failure.as_ref().is_some_and(|e| e.code == ErrorCode::GraphUnavailable)
            {
                break;
            }

            // Frequent service can fill the outbound budget entirely after
            // the last connection home. Search back once more from the
            // deadline imposed by the latest return we can find.
            let first = requested - window + stay;
            let until = (earliest + stay).with_timezone(&self.tz);
            let mut bounds = vec![first, until];
            if first.date_naive() != until.date_naive() {
                let midnight = format!("{}T00:00", until.date_naive());
                bounds.insert(1, resolve_departure(Some(&midnight), self.tz, now)?);
            }
            let mut deadline = None;
            for interval in bounds.windows(2).rev() {
                let (from, to) = (interval[0], interval[1]);
                if from >= to || !self.graphs.iter().any(|g| g.valid_on(from.date_naive())) {
                    continue;
                }
                let span = (to - from).num_seconds() as i32;
                for probe in &probes {
                    let mut probe = probe.clone();
                    probe.walk_steps = false;
                    let kind = PlanKind::EarlierReturn(span);
                    let result = self
                        .returns(probe, now, fleets.clone(), &[from.fixed_offset()], kind)
                        .await;
                    let earlier = trip.record(result, &mut failure)?;
                    let times = earlier.iter().map(|back| back.departure).filter(|&t| t < to);
                    deadline = deadline.max(times.max().map(|t| t - stay));
                }
                if deadline.is_some() {
                    break;
                }
            }
            let Some(by) = deadline else { break };
            query = PlanRequest { departure: Some(by.to_rfc3339()), ..request.clone() };
        }
        if trip.groups.is_empty() {
            if let Some(error) = failure {
                return Err(error);
            }
        }
        Ok(trip)
    }

    /// The return has one compulsory vehicle state. Do not run a standard
    /// search alongside a search to collect a vehicle, or let a faster journey
    /// without it disqualify one that brings it home.
    async fn returns(
        self: &Arc<Self>,
        mut request: PlanRequest,
        now: DateTime<Utc>,
        fleets: Arc<Fleets>,
        starts: &[DateTime<FixedOffset>],
        kind: PlanKind,
    ) -> Result<(Vec<Itinerary>, Vec<PlanWarning>), ApiError> {
        request.departure = Some(starts[0].to_rfc3339());
        let mut stats = CallStats::default();
        let mut pg = PlanGraphs::new(self.graphs.len());
        let (mut asked, prepared, mut own) =
            self.prepare_plan(request, now, fleets, kind, &mut stats).await?;
        if asked.request.own_vehicle.is_some() && own.is_none() {
            return Ok(Default::default());
        }
        let vehicle = own.as_mut().and_then(|own| {
            if let Some(stops) = own.park.take() {
                Some((VehicleUse::Park, prepared.between(stops, None)))
            } else {
                let stops = own.on_board.take()?;
                Some((VehicleUse::OnBoard, prepared.between(stops, Some(own.max_ride_s))))
            }
        });
        if own.is_some() {
            asked.walk = None;
        }
        let later: Vec<_> = starts[1..]
            .iter()
            .map(|at| asked.clock.service_time(&at.with_timezone(&self.tz)))
            .collect();
        let mut transit = None;
        if own.is_none() || vehicle.is_some() {
            let p = vehicle.as_ref().map_or(&prepared, |(_, p)| p);
            transit = self.by_transit(&asked, p, asked.walk, &later, &mut pg, &mut stats).await?;
            // Provisional departures only set a deadline. Fetch segments
            // and alternative rides for the actual return choices.
            if kind == PlanKind::Return {
                self.describe(&asked, p, &mut transit, &mut pg, &mut stats).await?;
            }
        }
        let planner = self.clone();
        let options = tokio::task::spawn_blocking(move || match own {
            None => planner.assemble(&asked, &prepared, transit.as_ref()),
            Some(own) => {
                let searches = vehicle.zip(transit).map(|((u, p), found)| (u, p, found));
                planner.with_own_vehicle(&asked, &prepared, &own, searches.as_slice())
            }
        })
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
        if options.is_empty() && !pg.without_date.is_empty() {
            let graphs = pg.without_date.iter().map(|&g| &self.graphs[g as usize].feed);
            check_feed_date(&starts[0].with_timezone(&self.tz), graphs)?;
        }
        Ok((options, pg.warnings))
    }
}

impl RoundTrip {
    /// Keep a failed batch as a warning when another one can answer.
    fn record(
        &mut self,
        result: Result<(Vec<Itinerary>, Vec<PlanWarning>), ApiError>,
        failure: &mut Option<ApiError>,
    ) -> Result<Vec<Itinerary>, ApiError> {
        let (options, warnings) = match result {
            Ok(found) => found,
            Err(error) => {
                let code = match error.code {
                    ErrorCode::GraphUnavailable => WarningCode::GraphUnavailable,
                    ErrorCode::DateOutOfRange => WarningCode::GraphOutOfRange,
                    _ => return Err(error),
                };
                let warning = PlanWarning { code, graph_id: None, message: error.message.clone() };
                failure.get_or_insert(error);
                (Vec::new(), vec![warning])
            }
        };
        merge_warnings(&mut self.warnings, warnings);
        Ok(options)
    }

    fn offer(&mut self, outbound: Itinerary, options: &[Itinerary], criteria: Criteria) {
        let Criteria { requested, arrive_by, stay, window, cap } = criteria;
        let groups = &mut self.groups;
        let score = |out: &Itinerary, back: &Itinerary| rank(out, back, requested, arrive_by, stay);
        let ready = outbound.arrival + stay;
        let mut choices = compatible(options, ready, window, requested.timezone());
        drop_copies(&mut choices);
        choices.sort_by_cached_key(|back| score(&outbound, back));
        let Some(best) = choices.first() else { return };
        let key = score(&outbound, best);
        let position = groups.partition_point(|g| score(&g.outbound, &g.returns[0]) <= key);
        if position >= cap {
            return;
        }
        // Keep the better complete outing when two feeds list the same
        // outbound train. A copy with no usable return never competes.
        if let Some(copy) = groups.iter().position(|g| {
            g.outbound.vehicle_use == outbound.vehicle_use && are_copies(&g.outbound, &outbound)
        }) {
            if copy < position {
                return;
            }
            groups.remove(copy);
        }
        // Clone geometry and intermediate stops only for selected returns.
        let returns = choices
            .into_iter()
            .take(cap)
            .map(|back| {
                let mut back = back.into_owned();
                if let Some(first) = back.legs.iter_mut().find(|l| l.feed_id.is_some()) {
                    first.alternatives.retain(|a| {
                        a.departure - Duration::seconds(a.walk_before_s.into()) >= ready
                    });
                }
                back
            })
            .collect();
        groups.insert(position, Group { outbound, returns });
        groups.truncate(cap);
    }
}

/// A vehicle left at home stays there. A vehicle taken to the destination
/// can travel the whole way back or go on board if the traveller permits it.
fn return_vehicle(
    request: &PlanRequest,
    outbound: &Itinerary,
) -> Result<Option<OwnVehicle>, ApiError> {
    let Some(used) = outbound.vehicle_use else {
        return Ok(None);
    };
    let mut vehicle = request.own_vehicle.clone().expect("requested private vehicle");
    if used == VehicleUse::Park {
        let leg = outbound.legs.iter().find(|l| l.own_vehicle.is_some());
        let place =
            leg.map(|l| &l.to).ok_or_else(|| ApiError::internal("missing parking location"))?;
        vehicle.uses = vec![VehicleUse::Park];
        vehicle.parked_at = Some(LatLon { lat: place.lat, lon: place.lon });
        vehicle.parking_id = place.parking.as_ref().and_then(|p| p.parking_id.clone());
    } else {
        vehicle.uses.retain(|&u| u != VehicleUse::Park);
    }
    Ok(Some(vehicle))
}

/// A scheduled return must leave time for the walk to the first stop. A
/// street route can start as soon as the stay ends. Recompute the UTC offset
/// at each endpoint in case the clocks change during the journey.
fn compatible(
    options: &[Itinerary],
    ready: DateTime<FixedOffset>,
    window: Duration,
    tz: Tz,
) -> Vec<Cow<'_, Itinerary>> {
    let last = ready + Duration::seconds(LAST_BOARDING_S.into());
    let mut returns = Vec::new();
    for option in options {
        if option.legs.iter().any(|l| l.feed_id.is_some()) {
            if (ready..=last).contains(&option.departure) {
                returns.push(Cow::Borrowed(option));
            }
            continue;
        }
        let mut back = option.clone();
        let shift = ready - back.departure;
        let at = |t: DateTime<FixedOffset>| (t + shift).with_timezone(&tz).fixed_offset();
        back.departure = at(back.departure);
        back.arrival = at(back.arrival);
        for leg in &mut back.legs {
            leg.departure = at(leg.departure);
            leg.arrival = at(leg.arrival);
        }
        returns.push(Cow::Owned(back));
    }
    let end = ready + window;
    if returns.iter().any(|i| i.departure <= end) {
        returns.retain(|i| i.departure <= end);
    }
    returns
}

/// Compare complete outings in seconds. Count walking and time on a private
/// vehicle twice, including parking and pickup. A prompt departure matters
/// less than an early return. For an arrival deadline, prefer a later
/// departure and a shorter outing.
fn rank(
    out: &Itinerary,
    back: &Itinerary,
    requested: DateTime<Tz>,
    arrive_by: bool,
    stay: Duration,
) -> (i64, i64, i64, u32, u32) {
    let effort = |it: &Itinerary| {
        let mut cost = i64::from(it.transfers) * i64::from(MIN_GAIN_PER_CHANGE_S);
        let mut wait = i64::from(it.duration_s);
        for leg in &it.legs {
            wait -= i64::from(leg.duration_s);
            if leg.mode == Mode::Walk || leg.own_vehicle.is_some() {
                cost += i64::from(leg.duration_s);
            }
        }
        cost + wait.max(0) / 2
    };
    let departure = out.departure.timestamp();
    let home = back.arrival.timestamp();
    let early = if arrive_by { -departure } else { departure };
    let elapsed = home - if arrive_by { departure } else { requested.timestamp() };
    let delay = (departure - requested.timestamp()).abs();
    let excess = (back.departure - out.arrival - stay).num_seconds();
    let cost = elapsed + delay / 2 + excess / 4 + effort(out) + effort(back);
    (cost, home, early, out.transfers + back.transfers, out.walk_distance_m + back.walk_distance_m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{itinerary, place_at, street_leg};
    use crate::walk::WalkPath;

    fn journey(start: DateTime<FixedOffset>, duration: i64, mode: Mode) -> Itinerary {
        let path = WalkPath { distance_m: 0.0, geometry: Vec::new(), edges: Vec::new() };
        let place = place_at("", [0.0, 0.0]);
        let end = start + Duration::seconds(duration);
        let mut leg = street_leg(mode, place.clone(), place, path, start, end);
        if mode == Mode::Bus {
            leg.feed_id = Some("bus".into());
        }
        itinerary(vec![leg]).unwrap()
    }

    #[test]
    fn ranking_weighs_departure_home_arrival_waits_walks_and_transfers() {
        let at = |s| DateTime::from_timestamp(s, 0).unwrap().fixed_offset();
        let out = journey(at(0), 1200, Mode::Bus);
        let later = journey(at(600), 1200, Mode::Bus);
        let back = journey(at(10800), 1200, Mode::Bus);
        let score =
            |a, b| rank(a, b, at(0).with_timezone(&chrono_tz::UTC), false, Duration::seconds(9000));
        assert!(score(&out, &back) < score(&later, &back));
        let long_walk = journey(at(0), 1200, Mode::Walk);
        assert!(score(&later, &back) < score(&long_walk, &back));
        let slow = journey(at(10800), 1800, Mode::Bus);
        assert!(score(&later, &back) < score(&out, &slow));
        let change = Itinerary { transfers: 1, ..back.clone() };
        assert!(score(&out, &back) < score(&out, &change));
        let mut wait = back.clone();
        wait.legs[0].duration_s -= 60;
        assert!(score(&out, &back) < score(&out, &wait));
        let excess = journey(at(10920), 1080, Mode::Bus);
        assert!(score(&out, &back) < score(&out, &excess));
    }

    #[test]
    fn flexible_returns_follow_the_clock_change_and_their_own_ready_time() {
        let rome = chrono_tz::Europe::Rome;
        let first = "2027-03-28T01:00:00+01:00".parse().unwrap();
        let options = [journey(first, 1200, Mode::Walk)];
        let ready = first + Duration::minutes(50);
        let returns = compatible(&options, ready, Duration::hours(3), rome);
        let back = &returns[0];
        assert_eq!(back.departure, ready);
        assert_eq!(back.arrival.to_rfc3339(), "2027-03-28T03:10:00+02:00");
        assert_eq!(back.legs[0].arrival, back.arrival);
        assert_eq!(options[0].departure, first);
    }
}
