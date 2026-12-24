use serde::{Deserialize, Serialize};

/// GTFS `stop_id`, passed through unchanged. Opaque and case-sensitive.
pub type StopId = String;
/// GTFS `route_id`, passed through unchanged.
pub type RouteId = String;
/// GTFS `trip_id`, passed through unchanged.
pub type TripId = String;
/// GTFS `service_id`, passed through unchanged.
pub type ServiceId = String;
/// Graph-generated id of a trip pattern. Stable only while the graph's
/// `feed_version` is unchanged.
pub type PatternId = String;

/// Seconds since "noon minus 12h" of a reference service date (the GTFS
/// definition of a service-day time). May exceed 86 400 and may be negative
/// after the graph shifts a neighbouring service day onto the reference date.
pub type ServiceTime = i32;

/// `[min_lon, min_lat, max_lon, max_lat]` in WGS84 degrees (GeoJSON bbox order).
pub type Bbox = [f64; 4];

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LatLon {
    pub lat: f64,
    pub lon: f64,
}

/// GeoJSON geometry. Coordinates are `[lon, lat]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[derive(rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[serde(tag = "type")]
pub enum Geometry {
    LineString { coordinates: Vec<[f64; 2]> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[derive(rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Walk,
    Bus,
    Tram,
    Rail,
    Ferry,
    // Shared vehicles, only in the core API: a graph never sends them, so they
    // do not change `RKYV_SCHEMA`.
    Bicycle,
    Scooter,
    Moped,
    Car,
}

impl Mode {
    /// The modes of public transport.
    pub const TRANSIT: [Mode; 4] = [Mode::Bus, Mode::Tram, Mode::Rail, Mode::Ferry];

    /// Maps a GTFS `route_type` (basic or extended) to a transit mode.
    /// Never returns [`Mode::Walk`] or a shared vehicle; unknown types fall back to [`Mode::Bus`].
    pub fn from_gtfs_route_type(route_type: i32) -> Mode {
        match route_type {
            0 | 5 | 900..=999 => Mode::Tram,
            // 7 and 14xx are funiculars: they run on rails.
            1 | 2 | 7 | 12 | 100..=199 | 400..=499 | 1400..=1499 => Mode::Rail,
            4 | 1000..=1299 => Mode::Ferry,
            _ => Mode::Bus,
        }
    }
}

/// Whether a vehicle of public transport takes a bicycle that is not folded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[derive(rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BicycleState {
    /// Neither the feed nor the operator decides it for this ride.
    #[default]
    Unknown,
    Allowed,
    NotAllowed,
}

impl BicycleState {
    /// What holds for several rides together: `allowed` when one of them takes
    /// bicycles, else `unknown` when one may.
    pub fn best(states: impl IntoIterator<Item = BicycleState>) -> BicycleState {
        let rank = |state: &BicycleState| match state {
            BicycleState::Allowed => 0,
            BicycleState::Unknown => 1,
            BicycleState::NotAllowed => 2,
        };
        states.into_iter().min_by_key(rank).unwrap_or_default()
    }
}

/// What is known of bicycles on board of a ride.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[derive(rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub struct BicycleRule {
    pub state: BicycleState,
    /// The rule in words, for the traveller: the ticket, which trains have room,
    /// the hours. In the language of the settings of the graph.
    pub note: Option<String>,
    /// Page of the operator with the rule.
    pub source_url: Option<String>,
}

/// Parses the `bbox` query parameter: `min_lon,min_lat,max_lon,max_lat`.
pub fn parse_bbox(raw: &str) -> Result<Bbox, String> {
    let parts: Vec<f64> = raw
        .split(',')
        .map(|p| p.trim().parse::<f64>())
        .collect::<Result<_, _>>()
        .map_err(|_| format!("bbox must be four comma-separated numbers, got {raw:?}"))?;
    let bbox = Bbox::try_from(parts)
        .map_err(|parts| format!("bbox must have exactly 4 values, got {}", parts.len()))?;
    check_bbox(bbox)
}

/// `bbox` itself when it is a box in WGS84 degrees.
pub fn check_bbox(bbox: Bbox) -> Result<Bbox, String> {
    let [min_lon, min_lat, max_lon, max_lat] = bbox;
    if min_lon > max_lon || min_lat > max_lat {
        return Err("bbox min values must not exceed max values".into());
    }
    if !(-180.0..=180.0).contains(&min_lon)
        || !(-180.0..=180.0).contains(&max_lon)
        || !(-90.0..=90.0).contains(&min_lat)
        || !(-90.0..=90.0).contains(&max_lat)
    {
        return Err("bbox values out of WGS84 range".into());
    }
    Ok(bbox)
}

/// `GET /health` on every service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Health {
    /// `"ok"` once the service has loaded its data and can answer queries,
    /// `"loading"` before that.
    pub status: HealthStatus,
    /// `"core"` or `"graph"`.
    pub service: String,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    Ok,
    Loading,
}

/// Body of every non-2xx response from either service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDetail {
    pub code: ErrorCode,
    /// Human-readable, English, safe to show to a developer.
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// 400: malformed JSON, missing field, value out of range.
    InvalidRequest,
    /// 404: unknown path or unknown id in a path/body where an id is required.
    NotFound,
    /// 401 (core admin API): missing or wrong bearer token.
    Unauthorized,
    /// 409 (core admin API): the change conflicts with a live or static graph.
    Conflict,
    /// 413: request exceeds a documented size limit.
    PayloadTooLarge,
    /// 422 (core): origin or destination is not near the street network.
    OutsideCoverage,
    /// 422 (core): departure date is outside the feed's validity.
    DateOutOfRange,
    /// 503: service is still loading its data.
    NotReady,
    /// 502 (core): the graph failed or timed out.
    GraphUnavailable,
    /// 500: anything else.
    Internal,
}

impl ErrorCode {
    pub fn http_status(self) -> u16 {
        match self {
            ErrorCode::InvalidRequest => 400,
            ErrorCode::Unauthorized => 401,
            ErrorCode::NotFound => 404,
            ErrorCode::Conflict => 409,
            ErrorCode::PayloadTooLarge => 413,
            ErrorCode::OutsideCoverage | ErrorCode::DateOutOfRange => 422,
            ErrorCode::GraphUnavailable => 502,
            ErrorCode::NotReady => 503,
            ErrorCode::Internal => 500,
        }
    }
}

impl ErrorBody {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        ErrorBody {
            error: ErrorDetail {
                code,
                message: message.into(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_route_types() {
        assert_eq!(Mode::from_gtfs_route_type(0), Mode::Tram);
        assert_eq!(Mode::from_gtfs_route_type(2), Mode::Rail);
        assert_eq!(Mode::from_gtfs_route_type(1), Mode::Rail);
        for extended in 100..=117 {
            assert_eq!(Mode::from_gtfs_route_type(extended), Mode::Rail);
        }
        assert_eq!(Mode::from_gtfs_route_type(3), Mode::Bus);
        assert_eq!(Mode::from_gtfs_route_type(4), Mode::Ferry);
        assert_eq!(Mode::from_gtfs_route_type(1200), Mode::Ferry);
        assert_eq!(Mode::from_gtfs_route_type(700), Mode::Bus);
        assert_eq!(Mode::from_gtfs_route_type(99), Mode::Bus);
    }

    #[test]
    fn parses_bbox() {
        assert_eq!(
            parse_bbox("12.2,45.4,12.4,45.5"),
            Ok([12.2, 45.4, 12.4, 45.5])
        );
        assert!(parse_bbox("12.2,45.4,12.4").is_err());
        assert!(parse_bbox("12.4,45.4,12.2,45.5").is_err());
        assert!(parse_bbox("a,b,c,d").is_err());
    }
}
