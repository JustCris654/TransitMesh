//! Conversion between the contract types of the JSON API and the proto messages.

use chrono::{DateTime, Datelike, FixedOffset, SecondsFormat, TimeZone};
use chrono_tz::Tz;
use tm_contract::plan::{self, GraphPlanStatus, GraphRole, ParkingKind, VehicleUse, WarningCode};
use tm_contract::realtime::{Alert, Effect, RealtimeState, Vehicle};
use tm_contract::{Bbox, BicycleRule, BicycleState, Geometry, LatLon, Mode};
use tm_proto::v1;

use super::mobility::{check_id, parse_date};
use super::sharing::rental_mode;
use crate::graphs::RegionalGraph;
use crate::{ApiError, Planner};

/// Only what the proto types cannot express is checked here: the rest is
/// validated by [`Planner::plan`], as for `POST /plan`.
pub fn plan_request(r: v1::PlanRequest) -> Result<plan::PlanRequest, ApiError> {
    let point = |p: Option<v1::LatLon>, field| {
        p.map(|p| LatLon {
            lat: p.lat,
            lon: p.lon,
        })
        .ok_or_else(|| ApiError::invalid_request(format!("{field} is required")))
    };
    let max_itineraries = r
        .max_itineraries
        .map(|n| {
            u8::try_from(n).map_err(|_| {
                ApiError::invalid_request(format!(
                    "max_itineraries must be between {} and {}, got {n}",
                    plan::MIN_ITINERARIES,
                    plan::MAX_ITINERARIES
                ))
            })
        })
        .transpose()?;
    let shared = |&m: &i32| Ok(rental_mode(m, "sharing_modes")?.into());
    let sharing_modes = r.sharing_modes.iter().map(shared).collect::<Result<_, ApiError>>()?;
    let on_board = r.on_board.map(|b| {
        check_id("trip_id", &b.trip_id)?;
        let date = parse_date(&b.service_date)?;
        Ok::<_, ApiError>(plan::OnBoard {
            feed_id: b.feed_id,
            trip_id: b.trip_id,
            service_date: date.ok_or_else(|| ApiError::invalid_request("service_date is required"))?,
            next_index: b.next_index,
        })
    });
    let on_board = on_board.transpose()?;
    Ok(plan::PlanRequest {
        from: match on_board {
            None => Some(point(r.from, "from")?),
            Some(_) => None,
        },
        to: point(r.to, "to")?,
        from_place: r.from_place.map(stop_ref),
        to_place: r.to_place.map(stop_ref),
        on_board,
        departure: Some(r.departure).filter(|d| !d.is_empty()),
        arrive_by: r.arrive_by,
        max_itineraries,
        search_window_s: r.search_window_s,
        max_access_m: r.max_access_m,
        sharing_modes,
        own_vehicle: r.own_vehicle.map(own_vehicle).transpose()?,
        max_transfers: r.max_transfers,
        avoid_modes: avoid_modes(&r.avoid_modes)?,
        walk_speed_mps: r.walk_speed_mps,
        leg_alternatives: r.leg_alternatives,
        walk_steps: r.walk_steps,
    })
}

/// Whether the vehicle can be used so is checked by [`crate::plan::check_own_vehicle`].
pub fn own_vehicle(own: v1::OwnVehicle) -> Result<plan::OwnVehicle, ApiError> {
    use v1::own_vehicle::Use;
    let known = [Mode::Bicycle, Mode::Scooter, Mode::Car];
    let known = known.into_iter().find(|&m| mode(m) as i32 == own.mode);
    let used = |&u: &i32| match Use::try_from(u) {
        Ok(Use::WholeWay) => Ok(VehicleUse::WholeWay),
        Ok(Use::Park) => Ok(VehicleUse::Park),
        Ok(Use::OnBoard) => Ok(VehicleUse::OnBoard),
        _ => Err(ApiError::invalid_request(format!("own_vehicle.uses has the unknown value {u}"))),
    };
    Ok(plan::OwnVehicle {
        mode: known.ok_or_else(|| {
            let message = "own_vehicle.mode must be MODE_BICYCLE, MODE_SCOOTER or MODE_CAR";
            ApiError::invalid_request(message)
        })?,
        uses: own.uses.iter().map(used).collect::<Result<_, _>>()?,
        parked_at: own.parked_at.map(|p| LatLon { lat: p.lat, lon: p.lon }),
        parking_id: own.parking_id,
        max_ride_s: own.max_ride_s,
        include_unknown: own.include_unknown,
    })
}

fn vehicle_use(u: VehicleUse) -> i32 {
    use v1::own_vehicle::Use;
    let u = match u {
        VehicleUse::WholeWay => Use::WholeWay,
        VehicleUse::Park => Use::Park,
        VehicleUse::OnBoard => Use::OnBoard,
    };
    u as i32
}

fn bicycle_state(state: BicycleState) -> i32 {
    use v1::bicycle_rule::State;
    let state = match state {
        BicycleState::Unknown => State::Unknown,
        BicycleState::Allowed => State::Allowed,
        BicycleState::NotAllowed => State::NotAllowed,
    };
    state as i32
}

pub fn bicycle_rule(BicycleRule { state, note, source_url }: BicycleRule) -> v1::BicycleRule {
    v1::BicycleRule { state: bicycle_state(state), note, source_url }
}

pub fn stop_ref(v1::StopRef { feed_id, stop_id }: v1::StopRef) -> plan::StopRef {
    plan::StopRef { feed_id, stop_id }
}

pub fn avoid_modes(modes: &[i32]) -> Result<Vec<Mode>, ApiError> {
    let avoided = |&m: &i32| {
        let known = Mode::TRANSIT.into_iter().find(|&t| mode(t) as i32 == m);
        known.ok_or_else(|| {
            let name = v1::Mode::try_from(m).map_or("an unknown mode", |m| m.as_str_name());
            let message = format!("avoid_modes must be of public transport, got {name}");
            ApiError::invalid_request(message)
        })
    };
    modes.iter().map(avoided).collect()
}

/// `planner` is the one that made the plan: it knows the `route_type` of the
/// routes, which the JSON API does not return.
pub fn plan_response(r: plan::PlanResponse, planner: &Planner) -> v1::PlanResponse {
    v1::PlanResponse {
        itineraries: r
            .itineraries
            .into_iter()
            .map(|i| v1::Itinerary {
                departure: time(i.departure),
                arrival: time(i.arrival),
                duration_s: i.duration_s,
                transfers: i.transfers,
                walk_distance_m: i.walk_distance_m,
                vehicle_use: i.vehicle_use.map_or(0, vehicle_use),
                legs: i.legs.into_iter().map(|l| leg(l, planner)).collect(),
            })
            .collect(),
        timing: Some(timing(r.timing)),
        warnings: r
            .warnings
            .into_iter()
            .map(|w| v1::PlanWarning {
                code: match w.code {
                    WarningCode::GraphUnavailable => v1::plan_warning::Code::GraphUnavailable,
                    WarningCode::GraphOutOfRange => v1::plan_warning::Code::GraphOutOfRange,
                } as i32,
                feed_id: w.graph_id,
                message: w.message,
            })
            .collect(),
    }
}

pub fn info_response(r: plan::InfoResponse) -> v1::GetInfoResponse {
    v1::GetInfoResponse {
        bbox: Some(bounding_box(r.bbox)),
        timezone: r.timezone,
        feeds: r
            .feeds
            .into_iter()
            .map(|f| v1::Feed {
                feed_id: f.feed_id,
                name: f.name,
                valid_from: f.valid_from.to_string(),
                valid_to: f.valid_to.to_string(),
                licence: Some(v1::Licence {
                    name: f.licence.name,
                    url: f.licence.url,
                    attribution: f.licence.attribution,
                }),
                bbox: f.bbox.map(bounding_box),
                stop_count: f.stop_count,
                modes: f.modes.into_iter().map(|m| mode(m) as i32).collect(),
                connected_feeds: f.connected_feeds,
                bicycles: bicycle_state(f.bicycles),
            })
            .collect(),
        attributions: r.attributions,
        unavailable_feeds: r.unavailable_graphs,
        own_vehicles: r
            .own_vehicles
            .into_iter()
            .map(|o| v1::OwnVehicleUses {
                mode: mode(o.mode) as i32,
                uses: o.uses.into_iter().map(vehicle_use).collect(),
            })
            .collect(),
    }
}

pub fn mode(m: Mode) -> v1::Mode {
    match m {
        Mode::Walk => v1::Mode::Walk,
        Mode::Bus => v1::Mode::Bus,
        Mode::Tram => v1::Mode::Tram,
        Mode::Rail => v1::Mode::Rail,
        Mode::Ferry => v1::Mode::Ferry,
        Mode::Bicycle => v1::Mode::Bicycle,
        Mode::Scooter => v1::Mode::Scooter,
        Mode::Moped => v1::Mode::Moped,
        Mode::Car => v1::Mode::Car,
    }
}

/// Encoded polyline, precision 5.
pub fn polyline(Geometry::LineString { coordinates }: &Geometry) -> v1::Polyline {
    let mut points = String::new();
    let mut previous = [0i64; 2];
    for &[lon, lat] in coordinates {
        let point = [lat, lon].map(|degrees| (degrees * 1e5).round() as i64);
        for (value, before) in point.into_iter().zip(previous) {
            let delta = value - before;
            // Zigzag, then groups of 5 bits, lowest first.
            let mut bits = ((delta << 1) ^ (delta >> 63)) as u64;
            while bits >= 0x20 {
                points.push((((bits & 0x1f) | 0x20) as u8 + 63) as char);
                bits >>= 5;
            }
            points.push((bits as u8 + 63) as char);
        }
        previous = point;
    }
    v1::Polyline { points }
}

/// As serde writes the times of the JSON API.
pub fn time(t: DateTime<FixedOffset>) -> String {
    t.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// Unix seconds as [`time`] in `tz`; `None` for a year that RFC 3339 has not.
pub fn unix_time(seconds: i64, tz: Tz) -> Option<String> {
    let t = tz.timestamp_opt(seconds, 0).single()?;
    (1..=9999).contains(&t.year()).then(|| time(t.fixed_offset()))
}

pub fn realtime_state(state: RealtimeState) -> i32 {
    let state = match state {
        RealtimeState::Scheduled => v1::RealtimeState::Unspecified,
        RealtimeState::Updated => v1::RealtimeState::Updated,
        RealtimeState::Canceled => v1::RealtimeState::Canceled,
        RealtimeState::Added => v1::RealtimeState::Added,
    };
    state as i32
}

pub fn alert(graph: &RegionalGraph, a: Alert) -> v1::Alert {
    use v1::alert::Effect as E;
    v1::Alert {
        feed_id: graph.id.clone(),
        alert_id: a.alert_id,
        header: a.header,
        description: a.description,
        url: a.url,
        effect: match a.effect {
            Effect::NoService => E::NoService,
            Effect::ReducedService => E::ReducedService,
            Effect::SignificantDelays => E::SignificantDelays,
            Effect::Detour => E::Detour,
            Effect::AdditionalService => E::AdditionalService,
            Effect::ModifiedService => E::ModifiedService,
            Effect::StopMoved => E::StopMoved,
            Effect::Other => E::Other,
        } as i32,
        starts_at: a.starts_at.and_then(|t| unix_time(t, graph.zone)),
        ends_at: a.ends_at.and_then(|t| unix_time(t, graph.zone)),
        targets: a
            .targets
            .into_iter()
            .map(|t| v1::AlertTarget {
                agency_name: t.agency_name,
                route_id: t.route_id,
                trip_id: t.trip_id,
                stop_id: t.stop_id,
            })
            .collect(),
    }
}

pub fn vehicle(graph: &RegionalGraph, v: &Vehicle) -> v1::VehiclePosition {
    v1::VehiclePosition {
        feed_id: graph.id.clone(),
        vehicle_id: v.vehicle_id.clone(),
        label: v.label.clone(),
        lat: v.lat,
        lon: v.lon,
        bearing: v.bearing,
        route_id: v.route_id.clone(),
        trip_id: v.trip_id.clone(),
        service_date: v.service_date.map(|d| d.to_string()),
        stop_id: v.stop_id.clone(),
        measured_at: unix_time(v.measured_at, graph.zone).unwrap_or_default(),
    }
}

pub fn bounding_box([min_lon, min_lat, max_lon, max_lat]: Bbox) -> v1::BoundingBox {
    v1::BoundingBox {
        min_lon,
        min_lat,
        max_lon,
        max_lat,
    }
}

fn leg_route(feed_id: String, m: Mode, r: plan::LegRoute, planner: &Planner) -> v1::Route {
    let graph = planner.graph_idx(&feed_id).map(|g| &planner.graphs[g as usize]);
    let known = graph.and_then(|g| g.routes.get(&r.route_id));
    v1::Route {
        feed_id,
        route_id: r.route_id,
        short_name: r.short_name,
        long_name: r.long_name,
        mode: mode(m) as i32,
        // Bus, as the mode of a leg whose route the graph did not list.
        route_type: known.map_or(3, |r| r.route_type),
        agency_name: r.agency_name,
        color: r.color,
        text_color: r.text_color,
    }
}

pub fn leg_alternative(a: plan::LegAlternative, planner: &Planner) -> v1::LegAlternative {
    v1::LegAlternative {
        from: Some(place(a.from)),
        to: Some(place(a.to)),
        departure: time(a.departure),
        arrival: time(a.arrival),
        route: Some(leg_route(a.feed_id, a.mode, a.route, planner)),
        trip_id: a.trip_id,
        service_date: a.service_date.map(|d| d.to_string()),
        headsign: a.headsign,
        trip_short_name: a.trip_short_name,
        realtime_state: realtime_state(a.realtime_state),
        scheduled_departure: a.scheduled_departure.map(time),
        scheduled_arrival: a.scheduled_arrival.map(time),
        keeps_connections: a.keeps_connections,
        from_index: a.from_index,
        to_index: a.to_index,
        walk_before_s: Some(a.walk_before_s),
        walk_after_s: Some(a.walk_after_s),
        bicycles: a.bicycles.map(bicycle_rule),
    }
}

fn leg(l: plan::Leg, planner: &Planner) -> v1::Leg {
    let graph = l.feed_id.as_deref().and_then(|id| planner.graph_idx(id));
    let graph = graph.map(|g| &planner.graphs[g as usize]);
    let route = l.route.zip(l.feed_id.clone());
    let route = route.map(|(r, feed_id)| leg_route(feed_id, l.mode, r, planner));
    v1::Leg {
        mode: mode(l.mode) as i32,
        from: Some(place(l.from)),
        to: Some(place(l.to)),
        departure: time(l.departure),
        arrival: time(l.arrival),
        duration_s: l.duration_s,
        distance_m: l.distance_m,
        geometry: Some(polyline(&l.geometry)),
        feed_id: l.feed_id,
        trip_id: l.trip_id,
        service_date: l.service_date.map(|d| d.to_string()),
        headsign: l.headsign,
        trip_short_name: l.trip_short_name,
        route,
        intermediate_stops: l
            .intermediate_stops
            .into_iter()
            .map(|s| v1::StopCall {
                stop_id: s.stop_id,
                name: s.name,
                lat: s.lat,
                lon: s.lon,
                arrival: time(s.arrival),
                departure: time(s.departure),
                realtime_state: realtime_state(s.realtime_state),
            })
            .collect(),
        realtime_state: realtime_state(l.realtime_state),
        scheduled_departure: l.scheduled_departure.map(time),
        scheduled_arrival: l.scheduled_arrival.map(time),
        alerts: graph.map_or(Vec::new(), |g| {
            l.alerts.into_iter().map(|a| alert(g, a)).collect()
        }),
        rental: l.rental.map(rental),
        alternatives: l.alternatives.into_iter().map(|a| leg_alternative(a, planner)).collect(),
        tight_change: l.tight_change,
        steps: l.steps.into_iter().map(walk_step).collect(),
        from_index: l.from_index,
        to_index: l.to_index,
        geometry_follows_line: l.geometry_follows_line,
        own_vehicle: l.own_vehicle.map(own_ride),
        bicycles: l.bicycles.map(bicycle_rule),
    }
}

fn own_ride(r: plan::OwnRide) -> v1::OwnRide {
    let stretch = |[start_index, end_index]: [u32; 2]| {
        v1::own_ride::Stretch { start_index, end_index }
    };
    v1::OwnRide {
        take_s: r.take_s,
        leave_s: r.leave_s,
        pushed: r.pushed.into_iter().map(stretch).collect(),
    }
}

fn walk_step(s: plan::WalkStep) -> v1::WalkStep {
    use plan::{Direction as D, Maneuver as M, NameSource, WayKind as W};
    use v1::walk_step::{Direction, Maneuver, NameSource as Source, WayKind};
    v1::WalkStep {
        maneuver: match s.maneuver {
            M::Depart => Maneuver::Depart,
            M::Turn => Maneuver::Turn,
            M::Continue => Maneuver::Continue,
            M::Cross => Maneuver::Cross,
            M::Roundabout => Maneuver::Roundabout,
            M::Stairs => Maneuver::Stairs,
            M::Elevator => Maneuver::Elevator,
            M::Bridge => Maneuver::Bridge,
            M::Underpass => Maneuver::Underpass,
            M::Arrive => Maneuver::Arrive,
        } as i32,
        direction: s.direction.map_or(Direction::Unspecified, |d| match d {
            D::Straight => Direction::Straight,
            D::SlightLeft => Direction::SlightLeft,
            D::Left => Direction::Left,
            D::SharpLeft => Direction::SharpLeft,
            D::SlightRight => Direction::SlightRight,
            D::Right => Direction::Right,
            D::SharpRight => Direction::SharpRight,
        }) as i32,
        start_index: s.start_index,
        distance_m: s.distance_m,
        way: s.way.map_or(WayKind::Unspecified, |w| match w {
            W::Street => WayKind::Street,
            W::PedestrianStreet => WayKind::PedestrianStreet,
            W::Square => WayKind::Square,
            W::Footway => WayKind::Footway,
            W::Cycleway => WayKind::Cycleway,
            W::Path => WayKind::Path,
            W::Steps => WayKind::Steps,
        }) as i32,
        name: s.name,
        name_source: s.name_source.map_or(Source::Unspecified, |n| match n {
            NameSource::Way => Source::Way,
            NameSource::StreetAlongside => Source::StreetAlongside,
        }) as i32,
        crossed_street: s.crossed_street,
        traffic_lights: s.traffic_lights,
    }
}

pub fn rental(r: plan::RentalVehicle) -> v1::RentalVehicle {
    v1::RentalVehicle {
        system_id: r.system_id,
        system_name: r.system_name,
        mode: mode(r.mode) as i32,
        vehicle_id: r.vehicle_id,
        type_name: r.type_name,
        motorized: r.motorized,
        range_m: r.range_m,
        android_url: r.android_url,
        ios_url: r.ios_url,
        web_url: r.web_url,
        price: r.price,
    }
}

fn place(p: plan::Place) -> v1::Place {
    v1::Place {
        name: p.name,
        lat: p.lat,
        lon: p.lon,
        feed_id: p.feed_id,
        stop_id: p.stop_id,
        station_id: p.station_id,
        parking: p.parking.map(parking),
    }
}

fn parking(p: plan::Parking) -> v1::Parking {
    use v1::parking::Kind;
    v1::Parking {
        parking_id: p.parking_id,
        kind: match p.kind {
            ParkingKind::BicycleParking => Kind::BicycleParking,
            ParkingKind::ParkAndRide => Kind::ParkAndRide,
            ParkingKind::CarPark => Kind::CarPark,
            ParkingKind::NoneKnown => Kind::NoneKnown,
        } as i32,
        covered: p.covered,
        supervised: p.supervised,
        fee: p.fee,
        capacity: p.capacity,
        opening_hours: p.opening_hours,
    }
}

fn timing(t: plan::Timing) -> v1::PlanTiming {
    use v1::graph_timing::{Role, Status};
    let ms = |ms: u64| u32::try_from(ms).unwrap_or(u32::MAX);
    v1::PlanTiming {
        total_ms: ms(t.total_ms),
        graph_ms: ms(t.graph_ms),
        graph_wall_ms: ms(t.graph_wall_ms),
        graph_calls: t.graph_calls,
        rounds: t.rounds,
        graphs: t
            .graphs
            .into_iter()
            .map(|g| v1::GraphTiming {
                feed_id: g.graph_id,
                role: match g.role {
                    GraphRole::Endpoint => Role::Endpoint,
                    GraphRole::Bridge => Role::Bridge,
                } as i32,
                status: match g.status {
                    GraphPlanStatus::Used => Status::Used,
                    GraphPlanStatus::NoService => Status::NoService,
                    GraphPlanStatus::OutOfRange => Status::OutOfRange,
                    GraphPlanStatus::Failed => Status::Failed,
                } as i32,
                calls: g.calls,
                ms: ms(g.ms),
            })
            .collect(),
    }
}
