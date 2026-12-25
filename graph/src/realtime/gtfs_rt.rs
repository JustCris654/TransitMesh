//! Reads GTFS Realtime messages (`proto/gtfs-realtime.proto`).

use chrono::{DateTime, Utc};
use prost::Message;

use super::{
    is_position, link, Alert, AlertTarget, CallUpdate, Effect, Prediction, Snapshot, TripChange,
    TripRef, TripUpdate, Vehicle, MAX_AGE,
};
use crate::gtfs::{non_empty, parse_date, parse_time};

/// The messages as the specification has them.
#[allow(clippy::all)]
#[rustfmt::skip]
pub mod proto {
    include!(concat!(env!("OUT_DIR"), "/transit_realtime.rs"));
}

use proto::trip_descriptor::ScheduleRelationship as TripRelationship;
use proto::trip_update::stop_time_update::ScheduleRelationship as StopRelationship;
use proto::trip_update::{StopTimeEvent, StopTimeUpdate};

/// One message with any mix of entities. Refuses predictions and positions
/// that a server has stopped renewing.
pub fn read(body: &[u8], now: DateTime<Utc>) -> Result<Snapshot, String> {
    let message = proto::FeedMessage::decode(body).map_err(|e| e.to_string())?;
    let published = message.header.timestamp.unwrap_or(0) as i64;
    let mut snapshot = Snapshot {
        at: now.timestamp(),
        renewed_at: now.timestamp(),
        ..Snapshot::default()
    };
    for entity in &message.entity {
        if entity.is_deleted() {
            continue;
        }
        if let Some(update) = &entity.trip_update {
            snapshot.trips.extend(trip_update(update));
        }
        if let Some(position) = &entity.vehicle {
            snapshot.vehicles.extend(vehicle(&entity.id, position, published));
        }
        if let Some(a) = &entity.alert {
            snapshot.alerts.extend(alert(&entity.id, a));
        }
    }
    let age = now.timestamp() - published;
    let is_live = !snapshot.trips.is_empty() || !snapshot.vehicles.is_empty();
    if is_live && published > 0 && age > MAX_AGE.as_secs() as i64 {
        return Err(format!("the message is {age} s old"));
    }
    // Alerts can hold for days. A message without anything can come from a
    // publisher that has stopped.
    if !is_live && snapshot.alerts.is_empty() && published > 0 {
        snapshot.renewed_at = published.min(snapshot.at);
    }
    Ok(snapshot)
}

fn trip_ref(trip: &proto::TripDescriptor) -> TripRef {
    let text = |t: &Option<String>| t.as_deref().and_then(non_empty);
    TripRef {
        trip_id: text(&trip.trip_id),
        route_id: text(&trip.route_id),
        direction_id: trip.direction_id.and_then(|d| u8::try_from(d).ok()),
        start_date: trip.start_date.as_deref().and_then(|d| parse_date(d).ok()),
        is_date_exact: false,
        start_time: trip
            .start_time
            .as_deref()
            .and_then(|t| parse_time(t).ok().flatten()),
    }
}

fn trip_update(update: &proto::TripUpdate) -> Option<TripUpdate> {
    let change = match update.trip.schedule_relationship() {
        TripRelationship::Canceled | TripRelationship::Deleted => TripChange::Canceled,
        // A replacement has all the stops of the trip, as a new one does.
        #[allow(deprecated)]
        TripRelationship::Added | TripRelationship::New | TripRelationship::Replacement => {
            TripChange::Added
        }
        // Names a trip to copy, which only few servers publish.
        TripRelationship::Duplicated => return None,
        TripRelationship::Scheduled | TripRelationship::Unscheduled => TripChange::Updated,
    };
    let mut calls: Vec<CallUpdate> = update.stop_time_update.iter().map(call_update).collect();
    // The delay of the whole trip is for servers that have nothing per stop:
    // next to predictions it is about the stop the vehicle is at.
    if let (true, Some(delay)) = (calls.is_empty(), update.delay) {
        calls.push(CallUpdate {
            arrival: Some(Prediction::Delay(delay)),
            departure: Some(Prediction::Delay(delay)),
            ..CallUpdate::default()
        });
    }
    Some(TripUpdate {
        trip: trip_ref(&update.trip),
        change,
        calls,
    })
}

fn call_update(call: &StopTimeUpdate) -> CallUpdate {
    let has_data = matches!(
        call.schedule_relationship(),
        StopRelationship::Scheduled | StopRelationship::Unscheduled
    );
    let prediction = |event: &Option<StopTimeEvent>| {
        let event = event.as_ref().filter(|_| has_data)?;
        // Both can be set; the time does not depend on the timetable that the
        // delay was computed with.
        let time = event.time.filter(|&t| t > 0).map(Prediction::At);
        time.or(event.delay.map(Prediction::Delay))
    };
    let assigned = call.stop_time_properties.as_ref();
    // An assigned stop alone does not tell where in the trip it is.
    let assigned = assigned.filter(|_| call.stop_sequence.is_some());
    let assigned = assigned.and_then(|p| p.assigned_stop_id.clone());
    CallUpdate {
        stop_sequence: call.stop_sequence,
        is_assigned: assigned.is_some(),
        stop_id: assigned.or_else(|| call.stop_id.clone()),
        arrival: prediction(&call.arrival),
        departure: prediction(&call.departure),
        skipped: call.schedule_relationship() == StopRelationship::Skipped,
    }
}

fn vehicle(entity_id: &str, v: &proto::VehiclePosition, published: i64) -> Option<Vehicle> {
    let position = v.position.as_ref()?;
    let (lat, lon) = (f64::from(position.latitude), f64::from(position.longitude));
    let descriptor = v.vehicle.clone().unwrap_or_default();
    let text = |t: Option<String>| t.filter(|t| !t.is_empty());
    is_position(lat, lon).then(|| Vehicle {
        vehicle_id: text(descriptor.id).unwrap_or_else(|| entity_id.to_string()),
        label: text(descriptor.label).or(text(descriptor.license_plate)),
        lat,
        lon,
        bearing: position.bearing.filter(|b| b.is_finite()),
        trip: v.trip.as_ref().map(trip_ref),
        stop_id: v.stop_id.clone(),
        stop_sequence: v.current_stop_sequence,
        measured_at: v.timestamp.map_or(published, |t| t as i64),
    })
}

// `active_period` is what servers publish; its two successors are optional.
#[allow(deprecated)]
fn alert(entity_id: &str, a: &proto::Alert) -> Option<Alert> {
    use proto::alert::Effect as E;
    let limit = |t: Option<u64>| t.filter(|&t| t > 0).and_then(|t| i64::try_from(t).ok());
    let mut targets: Vec<AlertTarget> = a.informed_entity.iter().filter_map(target).collect();
    targets.dedup();
    // Without a target it would be about the whole feed.
    if targets.is_empty() && !a.informed_entity.is_empty() {
        return None;
    }
    Some(Alert {
        alert_id: entity_id.to_string(),
        header: text(&a.header_text).unwrap_or_default(),
        description: text(&a.description_text).unwrap_or_default(),
        url: text(&a.url).and_then(|url| link(&url)),
        effect: match a.effect() {
            E::NoService => Effect::NoService,
            E::ReducedService => Effect::ReducedService,
            E::SignificantDelays => Effect::SignificantDelays,
            E::Detour => Effect::Detour,
            E::AdditionalService => Effect::AdditionalService,
            E::ModifiedService => Effect::ModifiedService,
            E::StopMoved => Effect::StopMoved,
            E::OtherEffect | E::UnknownEffect | E::NoEffect | E::AccessibilityIssue => {
                Effect::Other
            }
        },
        active: a
            .active_period
            .iter()
            .map(|p| (limit(p.start), limit(p.end)))
            .collect(),
        targets,
    })
}

/// `None` for a run that is not named: the rest of the selector says more than
/// it means.
fn target(selector: &proto::EntitySelector) -> Option<AlertTarget> {
    let id = |id: &Option<String>| id.as_deref().and_then(non_empty);
    let trip = selector.trip.as_ref().map(trip_ref);
    let is_run = trip.is_some();
    let trip = trip.unwrap_or_default();
    let route_id = id(&selector.route_id).or(trip.route_id);
    if is_run && route_id.is_none() && trip.trip_id.is_none() {
        return None;
    }
    Some(AlertTarget {
        agency_id: id(&selector.agency_id),
        route_type: selector.route_type,
        route_id,
        trip_id: trip.trip_id,
        start_date: trip.start_date,
        stop_id: id(&selector.stop_id),
    })
}

/// The Italian text, else the English one, else the first.
fn text(text: &Option<proto::TranslatedString>) -> Option<String> {
    let translations = &text.as_ref()?.translation;
    let in_language = |language: &str| {
        translations.iter().find(|t| {
            let tag = t.language.as_deref().unwrap_or_default();
            tag.get(..2).is_some_and(|l| l.eq_ignore_ascii_case(language))
        })
    };
    in_language("it")
        .or_else(|| in_language("en"))
        .or(translations.first())
        .map(|t| t.text.trim().to_string())
        .filter(|t| !t.is_empty())
}
