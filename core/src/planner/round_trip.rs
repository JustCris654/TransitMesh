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

/// The earliest return start already searched for one vehicle location.
/// Only a scheduled return can rule out looking for an earlier connection.
struct Probe {
    request: PlanRequest,
    before: DateTime<Tz>,
    needed: bool,
}

impl Probe {
    /// Parking and carriage run separate outbound searches. Each needs its
    /// own deadline, independent of journeys without a private vehicle.
    fn usage(&self) -> Option<VehicleUse> {
        let own = self.request.own_vehicle.as_ref()?;
        Some(if own.parked_at.is_some() { VehicleUse::Park } else { VehicleUse::OnBoard })
    }

    /// Check the later date first if this interval crosses midnight.
    async fn last_departure(
        &self,
        planner: &Arc<Planner>,
        first: DateTime<Tz>,
        now: DateTime<Utc>,
        fleets: &Arc<Fleets>,
        trip: &mut RoundTrip,
        failure: &mut Option<ApiError>,
    ) -> Result<Option<DateTime<FixedOffset>>, ApiError> {
        if first >= self.before {
            return Ok(None);
        }
        let mut bounds = vec![first, self.before];
        if first.date_naive() != self.before.date_naive() {
            let midnight = format!("{}T00:00", self.before.date_naive());
            bounds.insert(1, resolve_departure(Some(&midnight), planner.tz, now)?);
        }
        for interval in bounds.windows(2).rev() {
            let (from, to) = (interval[0], interval[1]);
            if from >= to {
                continue;
            }
            let mut back = self.request.clone();
            back.walk_steps = false;
            let kind = PlanKind::EarlierReturn((to - from).num_seconds() as i32);
            let result =
                planner.returns(back, now, fleets.clone(), &[from.fixed_offset()], kind).await;
            let earlier = trip.record_probe(result, failure)?;
            let times = earlier.iter().filter(|i| has_ride(i)).map(|i| i.departure);
            if let Some(last) = times.filter(|&t| t < to).max() {
                return Ok(Some(last));
            }
        }
        Ok(None)
    }
}

fn has_ride(it: &Itinerary) -> bool {
    it.legs.iter().any(|leg| leg.feed_id.is_some())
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
        let plan =
            self.plan_journey(request.clone(), now, fleets.clone(), PlanKind::Outbound).await?;
        let mut out = plan.itineraries;
        let mut trip = RoundTrip {
            groups: Vec::new(),
            warnings: plan.warnings,
            outbound_found: !out.is_empty(),
        };
        let criteria = Criteria { requested, arrive_by: request.arrive_by, stay, window, cap };
        let mut failure = None;
        let mut probes: Vec<Probe> = Vec::new();
        for retry in [false, true] {
            for mut batch in Batch::group(out, &request, stay, now, self.tz)? {
                let state = probes.iter().position(|p| p.request.own_vehicle == batch.vehicle);
                if let (true, Some(index)) = (retry, state) {
                    let probe = &probes[index];
                    batch.visits.retain(|i| probe.needed && i.arrival + stay < probe.before);
                    if batch.visits.is_empty() {
                        continue;
                    }
                }
                let mut back = request.clone();
                back.from = Some(request.to);
                back.to = request.from.expect("a validated origin without on_board");
                std::mem::swap(&mut back.from_place, &mut back.to_place);
                back.arrive_by = false;
                back.own_vehicle = batch.vehicle;
                if back.own_vehicle.is_some() {
                    back.sharing_modes.clear();
                }
                let mut starts: Vec<_> = batch.visits.iter().map(|i| i.arrival + stay).collect();
                starts.dedup();
                let check = !retry && request.arrive_by && batch.visits.iter().any(has_ride);
                let probe = check.then(|| {
                    state.unwrap_or_else(|| {
                        probes.push(Probe {
                            request: back.clone(),
                            before: batch.first,
                            needed: true,
                        });
                        probes.len() - 1
                    })
                });
                let result =
                    self.returns(back, now, fleets.clone(), &starts, PlanKind::Return).await;
                let failed = matches!(&result, Err(e) if e.code == ErrorCode::GraphUnavailable);
                let options = trip.record(result, &mut failure)?;
                if let Some(index) = probe {
                    // A direct walk ends at the deadline. Its later return
                    // window says nothing about the last bus outbound.
                    let catches = |i: &Itinerary| {
                        has_ride(i)
                            && batch.visits.iter().filter(|v| has_ride(v)).any(|visit| {
                                let ready = visit.arrival + stay;
                                (ready..=ready + window).contains(&i.departure)
                            })
                    };
                    probes[index].needed &= !failed && !options.iter().any(catches);
                }
                for outbound in batch.visits {
                    trip.offer(outbound, &options, criteria);
                }
            }
            if retry || !probes.iter().any(|p| p.needed) {
                break;
            }

            // The one-way search can skip a departure very close to another
            // or fill all its slots after the last connection home. Retry at
            // most once per outbound search, using the return as a deadline.
            out = Vec::new();
            for usage in [None, Some(VehicleUse::Park), Some(VehicleUse::OnBoard)] {
                let mut last = None;
                for probe in probes.iter().filter(|p| p.needed && p.usage() == usage) {
                    let first = requested - window + stay;
                    let departure = probe
                        .last_departure(self, first, now, &fleets, &mut trip, &mut failure)
                        .await?;
                    last = last.max(departure);
                }
                let Some(last) = last else { continue };
                let mut query = request.clone();
                query.departure = Some((last - stay).to_rfc3339());
                query.own_vehicle = usage.and_then(|u| {
                    let mut own = request.own_vehicle.clone()?;
                    own.uses = vec![u];
                    Some(own)
                });
                let plan = self.plan_journey(query, now, fleets.clone(), PlanKind::Outbound).await;
                let earlier =
                    trip.record_probe(plan.map(|p| (p.itineraries, p.warnings)), &mut failure)?;
                // Keep the original arrival window and avoid offering the
                // same direct walk or ride twice at different times.
                out.extend(earlier.into_iter().filter(|i| {
                    i.vehicle_use == usage
                        && has_ride(i)
                        && i.arrival >= requested - window
                        && i.arrival <= requested
                }));
            }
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
    /// An earlier return or the deadline it imposes can fall outside the
    /// timetable even when the requested date is covered. Only a failed
    /// graph call makes this additional search incomplete.
    fn record_probe(
        &mut self,
        mut result: Result<(Vec<Itinerary>, Vec<PlanWarning>), ApiError>,
        failure: &mut Option<ApiError>,
    ) -> Result<Vec<Itinerary>, ApiError> {
        if matches!(&result, Err(e) if e.code == ErrorCode::DateOutOfRange) {
            return Ok(Vec::new());
        }
        if let Ok((_, warnings)) = &mut result {
            warnings.retain(|w| w.code != WarningCode::GraphOutOfRange);
        }
        self.record(result, failure)
    }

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
        if has_ride(option) {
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
