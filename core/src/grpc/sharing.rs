//! `SharingService`: the shared vehicles of [`crate::sharing`]
//! (`docs/contracts.md` 3.6). It answers from memory and does not need the
//! planner.

use chrono::SecondsFormat;
use tm_contract::check_bbox;
use tm_proto::v1;
use tm_proto::v1::sharing_service_server::SharingService;
use tonic::{Request, Response, Status};

use super::convert;
use super::mobility::{page, page_size, PageToken};
use crate::sharing::{Area, Links, Modes, RentalMode, Snapshot, Station, System, Vehicle};
use crate::{ApiError, AppState};

const MAX_PER_PAGE: usize = 5000;

pub struct SharedVehicles(pub AppState);

#[tonic::async_trait]
impl SharingService for SharedVehicles {
    async fn list_sharing_systems(
        &self,
        _: Request<v1::ListSharingSystemsRequest>,
    ) -> Result<Response<v1::ListSharingSystemsResponse>, Status> {
        let snapshot = self.0.sharing().snapshot();
        Ok(Response::new(v1::ListSharingSystemsResponse {
            systems: snapshot.systems.iter().map(|s| system(s)).collect(),
        }))
    }

    async fn list_sharing_vehicles(
        &self,
        request: Request<v1::ListSharingVehiclesRequest>,
    ) -> Result<Response<v1::ListSharingVehiclesResponse>, Status> {
        let r = request.into_inner();
        let size = page_size(r.page_size, MAX_PER_PAGE)?;
        let token = PageToken::decode(&r.page_token)?;
        let (area, modes) = (area(r.bbox)?, modes(&r.modes)?);
        let snapshot = self.0.sharing().snapshot();
        let systems = systems_from(&snapshot, &r.system_id, token.as_ref())?;
        let listed = systems.into_iter().flat_map(|(system, after)| {
            let first = after.map_or(0, |id| system.vehicles.partition_point(|v| v.id.as_str() <= id));
            let listed = in_order(system.vehicles_in(area, modes), first);
            listed.into_iter().map(move |v| (system, &system.vehicles[v]))
        });
        let token = |(s, v): &(&System, &Vehicle)| PageToken::encode(&s.id, &v.id);
        let (vehicles, next_page_token) = page(listed, size, token);
        Ok(Response::new(v1::ListSharingVehiclesResponse {
            vehicles: vehicles.into_iter().map(|(s, v)| vehicle(s, v)).collect(),
            next_page_token,
        }))
    }

    async fn list_sharing_stations(
        &self,
        request: Request<v1::ListSharingStationsRequest>,
    ) -> Result<Response<v1::ListSharingStationsResponse>, Status> {
        let r = request.into_inner();
        let size = page_size(r.page_size, MAX_PER_PAGE)?;
        let token = PageToken::decode(&r.page_token)?;
        let (area, modes) = (area(r.bbox)?, modes(&r.modes)?);
        let snapshot = self.0.sharing().snapshot();
        let systems = systems_from(&snapshot, &r.system_id, token.as_ref())?;
        let listed = systems.into_iter().flat_map(|(system, after)| {
            let first = after.map_or(0, |id| system.stations.partition_point(|s| s.id.as_str() <= id));
            let listed = in_order(system.stations_in(area, modes), first);
            listed.into_iter().map(move |s| (system, &system.stations[s]))
        });
        let token = |(s, st): &(&System, &Station)| PageToken::encode(&s.id, &st.id);
        let (stations, next_page_token) = page(listed, size, token);
        Ok(Response::new(v1::ListSharingStationsResponse {
            stations: stations.into_iter().map(|(s, st)| station(s, st)).collect(),
            next_page_token,
        }))
    }
}

/// `items` from `first` on. Vehicles and stations are kept by id, so the order
/// of their indices is that of the pages.
fn in_order(items: impl Iterator<Item = usize>, first: usize) -> Vec<usize> {
    let mut items: Vec<usize> = items.filter(|&i| i >= first).collect();
    items.sort_unstable();
    items
}

/// Without a box: everywhere.
fn area(bbox: Option<v1::BoundingBox>) -> Result<Area, ApiError> {
    let Some(b) = bbox else {
        return Ok(Area::EVERYWHERE);
    };
    check_bbox([b.min_lon, b.min_lat, b.max_lon, b.max_lat])
        .map(Area::Box)
        .map_err(ApiError::invalid_request)
}

/// Without modes: all.
fn modes(requested: &[i32]) -> Result<Modes, ApiError> {
    if requested.is_empty() {
        return Ok(Modes::ALL);
    }
    let known = |&m: &i32| {
        let known = RentalMode::ALL.into_iter().find(|&r| mode(r) as i32 == m);
        known.ok_or_else(|| {
            let name = v1::Mode::try_from(m).map_or("an unknown mode", |m| m.as_str_name());
            ApiError::invalid_request(format!("modes must be of shared vehicles, got {name}"))
        })
    };
    requested.iter().map(known).collect()
}

/// The systems a page can take items from: all of them, or the one of
/// `system_id`, without those the earlier pages have finished. The first one
/// comes with the id after which the page starts.
fn systems_from<'a>(
    snapshot: &'a Snapshot,
    system_id: &str,
    token: Option<&'a PageToken>,
) -> Result<Vec<(&'a System, Option<&'a str>)>, ApiError> {
    if !system_id.is_empty() {
        if snapshot.system(system_id).is_none() {
            let message = format!("unknown system_id {system_id:?}");
            return Err(ApiError::invalid_request(message));
        }
        if token.is_some_and(|t| t.feed_id != system_id) {
            let message = "page_token belongs to a request with another system_id";
            return Err(ApiError::invalid_request(message));
        }
    }
    let after = |s: &System| token.filter(|t| t.feed_id == s.id).map(|t| &*t.last_id);
    Ok(snapshot
        .systems
        .iter()
        .filter(|s| system_id.is_empty() || s.id == system_id)
        .filter(|s| token.is_none_or(|t| s.id >= t.feed_id))
        .map(|s| (&**s, after(s)))
        .collect())
}

fn mode(mode: RentalMode) -> v1::Mode {
    match mode {
        RentalMode::Bicycle => v1::Mode::Bicycle,
        RentalMode::Scooter => v1::Mode::Scooter,
        RentalMode::Moped => v1::Mode::Moped,
        RentalMode::Car => v1::Mode::Car,
    }
}

fn system(s: &System) -> v1::SharingSystem {
    v1::SharingSystem {
        system_id: s.id.clone(),
        name: s.name.clone(),
        modes: s.modes.iter().map(|m| mode(m) as i32).collect(),
        url: s.website.clone(),
        licence: Some(v1::Licence {
            name: s.licence.name.clone(),
            url: s.licence.url.clone(),
            attribution: s.licence.attribution.clone(),
        }),
        bbox: s.bbox.map(convert::bounding_box),
        vehicle_count: s.vehicles.len() as u32,
        station_count: s.stations.len() as u32,
        updated_at: s.updated_at.map(|t| t.to_rfc3339_opts(SecondsFormat::Secs, true)),
    }
}

fn vehicle(s: &System, v: &Vehicle) -> v1::SharedVehicle {
    let mut rental = rental(s, v.type_idx, &v.links);
    rental.vehicle_id = Some(v.id.clone());
    rental.range_m = v.range_m;
    if let Some(price) = &v.price {
        rental.price = Some(price.to_string());
    }
    v1::SharedVehicle { lat: v.lat, lon: v.lon, rental: Some(rental) }
}

/// What a vehicle has in common with the others of its type.
fn rental(s: &System, type_idx: usize, links: &Links) -> v1::RentalVehicle {
    let kind = &s.types[type_idx];
    v1::RentalVehicle {
        system_id: s.id.clone(),
        system_name: s.name.clone(),
        mode: mode(kind.mode) as i32,
        type_name: kind.name.clone(),
        motorized: kind.motorized,
        android_url: links.android.clone(),
        ios_url: links.ios.clone(),
        web_url: links.web.clone(),
        price: kind.price.as_deref().map(str::to_string),
        ..Default::default()
    }
}

fn station(s: &System, station: &Station) -> v1::SharingStation {
    let count = |m: RentalMode| {
        let of_mode = station.vehicles.iter().filter(|v| s.types[v.type_idx].mode == m);
        of_mode.map(|v| v.count).fold(0, u32::saturating_add)
    };
    v1::SharingStation {
        system_id: s.id.clone(),
        station_id: station.id.clone(),
        name: station.name.clone(),
        lat: station.lat,
        lon: station.lon,
        vehicles: RentalMode::ALL
            .into_iter()
            .map(|m| v1::VehicleCount { mode: mode(m) as i32, count: count(m) })
            .filter(|c| station.is_renting && c.count > 0)
            .collect(),
        free_docks: station.free_docks,
        is_renting: station.is_renting,
        is_returning: station.is_returning,
    }
}
