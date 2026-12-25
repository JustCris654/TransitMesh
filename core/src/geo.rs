//! Small WGS84 helpers. Points are `[lon, lat]` in degrees, matching GeoJSON.

use tm_contract::Bbox;

pub const EARTH_RADIUS_M: f64 = 6_371_008.8;

/// Great-circle distance in metres.
pub fn haversine_m(a: [f64; 2], b: [f64; 2]) -> f64 {
    let (lat1, lat2) = (a[1].to_radians(), b[1].to_radians());
    let dlat = lat2 - lat1;
    let dlon = (b[0] - a[0]).to_radians();
    let h = (dlat / 2.0).sin().powi(2) + lat1.cos() * lat2.cos() * (dlon / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_M * h.sqrt().asin()
}

/// Rounds a coordinate to 1e-7 degrees (about 1 cm, the OSM precision).
pub fn round_e7(deg: f64) -> f64 {
    (deg * 1e7).round() / 1e7
}

/// Length of a polyline in metres.
pub fn line_length_m(points: &[[f64; 2]]) -> f64 {
    points.windows(2).map(|w| haversine_m(w[0], w[1])).sum()
}

/// The box around two boxes.
pub fn union(a: Bbox, b: Bbox) -> Bbox {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// The box around some points; `None` without any.
pub fn extent(points: impl Iterator<Item = [f64; 2]>) -> Option<Bbox> {
    points.map(|[lon, lat]| [lon, lat, lon, lat]).reduce(union)
}

/// Whether `[lon, lat]` is in the box, bounds included.
pub fn contains([min_lon, min_lat, max_lon, max_lat]: Bbox, [lon, lat]: [f64; 2]) -> bool {
    (min_lon..=max_lon).contains(&lon) && (min_lat..=max_lat).contains(&lat)
}

/// Whether two boxes have a point in common.
pub fn overlap(a: Bbox, b: Bbox) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

/// Whether two lines between points cross or touch.
pub fn lines_meet(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> bool {
    // Both ends of one line on the same side of the other: they do not meet.
    let parts = |[from, to]: [[f64; 2]; 2], line: [[f64; 2]; 2]| {
        let side = |p: [f64; 2]| {
            (to[0] - from[0]) * (p[1] - from[1]) - (to[1] - from[1]) * (p[0] - from[0])
        };
        side(line[0]) * side(line[1]) > 0.0
    };
    let bbox = |line: [[f64; 2]; 2]| extent(line.into_iter()).expect("it has two points");
    overlap(bbox(a), bbox(b)) && !parts(a, b) && !parts(b, a)
}

/// Whether a point is inside a closed ring, whose last point is the first one.
pub fn ring_contains(ring: &[[f64; 2]], [lon, lat]: [f64; 2]) -> bool {
    let crossings = ring.windows(2).filter(|w| {
        let ([ax, ay], [bx, by]) = (w[0], w[1]);
        (ay > lat) != (by > lat) && lon < ax + (lat - ay) / (by - ay) * (bx - ax)
    });
    crossings.count() % 2 == 1
}

/// The box with this much more on every side.
pub fn grown([min_lon, min_lat, max_lon, max_lat]: Bbox, metres: f64) -> Bbox {
    let scale = LocalProjection::new((min_lat + max_lat) / 2.0);
    let dlon = metres / scale.metres_per_deg_lon();
    let dlat = metres / scale.metres_per_deg_lat();
    [min_lon - dlon, min_lat - dlat, max_lon + dlon, max_lat + dlat]
}

/// Equirectangular projection around a reference latitude: cheap and accurate
/// to well under 1 % over the few kilometres the core ever measures this way.
#[derive(Debug, Clone, Copy)]
pub struct LocalProjection {
    metres_per_deg_lon: f64,
    metres_per_deg_lat: f64,
}

impl LocalProjection {
    pub fn new(ref_lat: f64) -> Self {
        let metres_per_deg_lat = EARTH_RADIUS_M.to_radians();
        LocalProjection {
            metres_per_deg_lon: metres_per_deg_lat * ref_lat.to_radians().cos(),
            metres_per_deg_lat,
        }
    }

    /// Planar `(x, y)` metres of `p` relative to `origin`.
    pub fn xy(&self, origin: [f64; 2], p: [f64; 2]) -> (f64, f64) {
        (
            (p[0] - origin[0]) * self.metres_per_deg_lon,
            (p[1] - origin[1]) * self.metres_per_deg_lat,
        )
    }

    pub fn metres_per_deg_lon(&self) -> f64 {
        self.metres_per_deg_lon
    }

    pub fn metres_per_deg_lat(&self) -> f64 {
        self.metres_per_deg_lat
    }
}

/// Closest point to `p` on segment `a`-`b`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentProjection {
    /// Position along the segment, `0.0` at `a`, `1.0` at `b`.
    pub t: f64,
    pub point: [f64; 2],
    pub distance_m: f64,
}

/// Projects `p` onto segment `a`-`b` in `proj`, the local planar frame of `p`.
pub fn project_on_segment(
    proj: &LocalProjection,
    p: [f64; 2],
    a: [f64; 2],
    b: [f64; 2],
) -> SegmentProjection {
    let (ax, ay) = proj.xy(p, a);
    let (bx, by) = proj.xy(p, b);
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (-(ax * dx + ay * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let point = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    let (px, py) = (ax + dx * t, ay + dy * t);
    SegmentProjection {
        t,
        point,
        distance_m: (px * px + py * py).sqrt(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn haversine_matches_known_distance() {
        let one_deg_lat = haversine_m([12.0, 45.0], [12.0, 46.0]);
        assert!((one_deg_lat - 111_195.0).abs() < 1.0, "{one_deg_lat}");
        let lon_at_45 = haversine_m([12.0, 45.0], [13.0, 45.0]);
        assert!((lon_at_45 - 78_626.0).abs() < 5.0, "{lon_at_45}");
    }

    #[test]
    fn projects_inside_and_clamps_outside() {
        let a = [12.0, 45.0];
        let b = [12.001, 45.0];
        let proj = LocalProjection::new(45.0);
        let mid = project_on_segment(&proj, [12.0005, 45.0005], a, b);
        assert!((mid.t - 0.5).abs() < 1e-6);
        assert!((mid.distance_m - 55.6).abs() < 0.5, "{}", mid.distance_m);
        let before = project_on_segment(&proj, [11.999, 45.0], a, b);
        assert_eq!(before.t, 0.0);
        assert_eq!(before.point, a);
    }
}
