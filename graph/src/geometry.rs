//! Cutting GTFS shapes between two stops of a trip.

use crate::feed::{Feed, TripRec};

/// A stop projected farther than this from its shape makes the shape unusable.
const MAX_STOP_OFFSET_M: f64 = 500.0;
/// When projecting a stop, prefer the earliest shape pass within this much
/// of the closest one, so loops and returns do not skip ahead.
const PASS_TOLERANCE_M: f64 = 50.0;
const METRES_PER_DEGREE_LAT: f64 = 110_540.0;
const METRES_PER_DEGREE_LON_AT_EQUATOR: f64 = 111_320.0;

/// Coordinates (`[lon, lat]`) between the positions `from` and `to` of `stops`,
/// and whether they follow the shape of `trip`, the one that calls there
/// (`false`: straight lines between stops).
pub fn segment_geometry(
    feed: &Feed,
    trip: Option<&TripRec>,
    stops: &[u32],
    from: usize,
    to: usize,
) -> (Vec<[f64; 2]>, bool) {
    let stops: Vec<[f64; 2]> = stops
        .iter()
        .map(|&s| {
            let stop = &feed.stops[s as usize].stop;
            [stop.lon, stop.lat]
        })
        .collect();
    let straight = || (stops[from..=to].to_vec(), false);
    let shape_of = |trip: &TripRec| trip.shape.map(|s| &feed.shapes[s as usize]);
    let Some((trip, shape)) = trip.and_then(|t| Some((t, shape_of(t)?))) else {
        return straight();
    };
    let points = shape.points();
    if points.len() < 2 {
        return straight();
    }
    // The cuts by distance that lead near their stop.
    let cuts: Vec<Option<f64>> = match trip.stop_dists.as_ref().zip(shape.dists.as_ref()) {
        Some((dists, shape_dists)) => stops
            .iter()
            .zip(dists)
            .map(|(&stop, &dist)| {
                let position = position_at_distance(shape_dists, dist);
                let is_near = metres(point_at(&points, position), stop) <= MAX_STOP_OFFSET_M;
                is_near.then_some(position)
            })
            .collect(),
        None => vec![None; stops.len()],
    };
    // In other units the cuts stay near the start of the shape: the piece between two
    // of them is much shorter than the way between their stops.
    let direct: f64 = stops[from..=to].windows(2).map(|w| metres(w[0], w[1])).sum();
    let ends = cuts[from]
        .zip(cuts[to])
        .filter(|_| cuts[from..=to].iter().all(Option::is_some))
        .filter(|&(start, end)| start <= end && 2.0 * length(&points, start, end) >= direct)
        .or_else(|| project_stops(&points, &stops[..=to]).map(|p| (p[from], p[to])));
    let Some((start, end)) = ends.filter(|(start, end)| start <= end) else {
        return straight();
    };
    let mut coordinates = vec![stops[from]];
    for (position, point) in points.iter().enumerate() {
        if start < position as f64 && (position as f64) < end {
            push_distinct(&mut coordinates, *point);
        }
    }
    push_distinct(&mut coordinates, stops[to]);
    if coordinates.len() < 2 {
        coordinates.push(stops[to]);
    }
    (coordinates, true)
}

fn push_distinct(coordinates: &mut Vec<[f64; 2]>, point: [f64; 2]) {
    if coordinates.last() != Some(&point) {
        coordinates.push(point);
    }
}

/// Position on the shape as `segment index + fraction` for a
/// `shape_dist_traveled` value; `dists` has one per shape point.
fn position_at_distance(dists: &[f32], dist: f32) -> f64 {
    let last_segment = dists.len() - 2;
    let segment = dists
        .partition_point(|&d| d <= dist)
        .saturating_sub(1)
        .min(last_segment);
    let (d0, d1) = (dists[segment], dists[segment + 1]);
    let fraction = if d1 > d0 {
        (f64::from(dist - d0) / f64::from(d1 - d0)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    segment as f64 + fraction
}

/// Metres along the shape between two positions.
fn length(points: &[[f64; 2]], start: f64, end: f64) -> f64 {
    let between = (start.floor() as usize + 1..end.ceil() as usize).map(|i| points[i]);
    let line: Vec<_> = std::iter::once(point_at(points, start))
        .chain(between)
        .chain([point_at(points, end)])
        .collect();
    line.windows(2).map(|w| metres(w[0], w[1])).sum()
}

/// `[lon, lat]` of a position on the shape.
fn point_at(points: &[[f64; 2]], position: f64) -> [f64; 2] {
    let segment = (position as usize).min(points.len() - 2);
    let (a, b) = (points[segment], points[segment + 1]);
    let fraction = position - segment as f64;
    [
        a[0] + fraction * (b[0] - a[0]),
        a[1] + fraction * (b[1] - a[1]),
    ]
}

pub(crate) fn metres(a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = (a[0] - b[0]) * METRES_PER_DEGREE_LON_AT_EQUATOR * a[1].to_radians().cos();
    let dy = (a[1] - b[1]) * METRES_PER_DEGREE_LAT;
    dx.hypot(dy)
}

/// Projects every stop, in order, onto the shape without going backwards.
/// `None` when a stop is too far from the shape.
fn project_stops(points: &[[f64; 2]], stops: &[[f64; 2]]) -> Option<Vec<f64>> {
    let scale_lon = METRES_PER_DEGREE_LON_AT_EQUATOR * points[0][1].to_radians().cos();
    let to_metres = |p: [f64; 2]| [p[0] * scale_lon, p[1] * METRES_PER_DEGREE_LAT];
    let points: Vec<[f64; 2]> = points.iter().map(|&p| to_metres(p)).collect();
    let mut previous = 0.0f64;
    let mut positions = Vec::with_capacity(stops.len());
    let mut candidates: Vec<(f64, f64)> = Vec::with_capacity(points.len());
    for &stop in stops {
        let stop = to_metres(stop);
        let first_segment = (previous.floor() as usize).min(points.len() - 2);
        candidates.clear();
        candidates.extend((first_segment..points.len() - 1).map(|segment| {
            let minimum = (previous - segment as f64).max(0.0);
            let (fraction, distance) =
                project(stop, points[segment], points[segment + 1], minimum);
            (segment as f64 + fraction, distance)
        }));
        let best = candidates.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
        if best > MAX_STOP_OFFSET_M {
            return None;
        }
        let &(position, _) = candidates
            .iter()
            .find(|c| c.1 <= best + PASS_TOLERANCE_M)?;
        positions.push(position);
        previous = position;
    }
    Some(positions)
}

/// Fraction along `a`→`b` of the point closest to `p`, and its distance (metres).
fn project(p: [f64; 2], a: [f64; 2], b: [f64; 2], minimum: f64) -> (f64, f64) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let length_sq = dx * dx + dy * dy;
    let fraction = if length_sq > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length_sq).clamp(minimum, 1.0)
    } else {
        minimum
    };
    let (x, y) = (a[0] + fraction * dx, a[1] + fraction * dy);
    (fraction, ((p[0] - x).powi(2) + (p[1] - y).powi(2)).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_stops_monotonically_on_a_loop() {
        // Out along the x axis and back; the third stop sits on the way back.
        let shape = [[12.0, 45.0], [12.01, 45.0], [12.0, 45.0001]];
        let stops = [[12.0, 45.0], [12.01, 45.0], [12.0, 45.0001]];
        let positions = project_stops(&shape, &stops).unwrap();
        assert_eq!(positions[0], 0.0);
        assert!((positions[1] - 1.0).abs() < 1e-9);
        assert!(positions[2] > 1.9);
    }

    #[test]
    fn repeated_terminal_stop_can_project_to_the_last_point_twice() {
        let shape = [[12.0, 45.0], [12.02, 45.0]];
        assert_eq!(
            project_stops(&shape, &[shape[1], shape[1]]).unwrap(),
            [1.0, 1.0]
        );
    }

    #[test]
    fn offset_is_measured_on_the_remaining_part_of_the_segment() {
        let shape = [[12.0, 45.0], [12.02, 45.0]];
        assert!(project_stops(&shape, &[[12.015, 45.0], shape[0]]).is_none());
    }

    #[test]
    fn rejects_far_away_stops() {
        let shape = [[12.0, 45.0], [12.01, 45.0]];
        assert!(project_stops(&shape, &[[12.0, 45.1]]).is_none());
    }
}
