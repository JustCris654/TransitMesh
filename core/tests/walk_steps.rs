//! The steps of walks over `fixtures/quarter.osm.pbf`. Points are metres east and
//! north of the start of Via Roma:
//!
//! ```text
//!   Piazza Grande (370..430, 330..380) - Via Larga - underpass 508..540 -
//!         |                                         lift at 524
//!   Calle Stretta (382)
//!         |
//!   Calle Lunga (250) - Ponte Vecchio 360..382 -
//!         |
//!   Corso Italia (300), with a sidewalk on each side; Via Dante (150) joins it
//!   from the west; crossing with lights at 60
//!         |
//!   Via Roma (0), 0..420 - roundabout - Via Torino; Via Milano to the north
//! ```
//!
//! Via Verdi leaves Via Roma at 200 and bends to the east at 80. Corso Italia goes
//! south to -150, and from there to the west:
//!
//! ```text
//!   Ciclabile Bassa -  -  - Via Alta - Calle Nuova - Ponte Nuovo - Fondamenta Nuova
//!   underpass       paths   60..-25    178..60       200..178      300..140
//!   -180..-150      -40, -32
//! ```

mod common;

use std::path::PathBuf;

use tm_contract::plan::{NameSource, WalkStep};
use tm_core::geo::LocalProjection;
use tm_core::planner::load_street_graph;
use tm_core::steps::walk_steps;
use tm_core::street::{degrees, Snap, StreetGraph};
use tm_core::walk::{shortest_path, WalkPath};

type Point = (f64, f64);

fn quarter() -> StreetGraph {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/quarter.osm.pbf");
    load_street_graph(&path).expect("fixture loads")
}

fn snap(graph: &StreetGraph, (east, north): Point) -> Option<Snap> {
    let scale = LocalProjection::new(45.49);
    let lon = 12.24 + east / scale.metres_per_deg_lon();
    graph.snap([lon, 45.49 + north / scale.metres_per_deg_lat()], 50.0)
}

fn walk(graph: &StreetGraph, from: Point, to: Point) -> WalkPath {
    let [from, to] = [from, to].map(|p| snap(graph, p).expect("near a street"));
    shortest_path(graph, &from, &to, 5_000.0).expect("connected")
}

/// `Turn Left Via Verdi 134`, with `~` before the name of the street alongside.
fn told(step: &WalkStep) -> String {
    let mut words = vec![format!("{:?}", step.maneuver)];
    words.extend(step.direction.map(|d| format!("{d:?}")));
    let is_alongside = step.name_source == Some(NameSource::StreetAlongside);
    words.extend(step.name.as_ref().map(|n| format!("{}{n}", if is_alongside { "~" } else { "" })));
    words.push(step.distance_m.to_string());
    words.extend(step.crossed_street.as_ref().map(|s| format!("over {s}")));
    words.extend(step.traffic_lights.then(|| "at the lights".into()));
    words.join(" ")
}

#[test]
fn steps_are_told_where_a_traveller_could_go_wrong() {
    let graph = quarter();
    let walks: &[(&str, Point, Point, &[&str])] = &[
        (
            "a bend without a choice is no step, the stop is to the right",
            (50.0, 0.0),
            (250.0, 81.0),
            &["Depart Via Roma 150", "Turn Left Via Verdi 134", "Arrive Right 7"],
        ),
        (
            "nor is a side street along the way",
            (292.0, 70.0),
            (292.0, 240.0),
            &["Depart ~Corso Italia 170", "Arrive Straight 0"],
        ),
        (
            "the other side of the same street is",
            (292.0, 140.0),
            (308.0, 140.0),
            &[
                "Depart ~Corso Italia 80",
                "Cross Left 16 over Corso Italia at the lights",
                "Turn Left ~Corso Italia 80",
                "Arrive Straight 0",
            ],
        ),
        (
            "a bridge with its stairs, then a turn into a square and out of it",
            (320.0, 250.0),
            (490.0, 330.0),
            &[
                "Depart Calle Lunga 40",
                "Bridge Straight Ponte Vecchio 22",
                "Turn Left Calle Stretta 80",
                "Turn Right Piazza Grande 48",
                "Continue Straight Via Larga 60",
                "Arrive Straight 0",
            ],
        ),
        (
            "an underpass with its stairs",
            (450.0, 330.0),
            (610.0, 330.0),
            &["Depart Via Larga 50", "Underpass Straight 110", "Arrive Straight 0"],
        ),
        (
            "or up again with the lift",
            (450.0, 330.0),
            (524.0, 355.0),
            &[
                "Depart Via Larga 50",
                "Underpass Straight 24",
                "Elevator Left 25",
                "Arrive Straight 0",
            ],
        ),
        (
            "over a roundabout",
            (350.0, 0.0),
            (440.0, 120.0),
            &["Depart Via Roma 70", "Roundabout Left Via Milano 131", "Arrive Straight 0"],
        ),
        (
            "a turn just before a bridge the other way, and the street after it",
            (280.0, -150.0),
            (80.0, -158.0),
            &[
                "Depart Fondamenta Nuova 80",
                "Turn Left 8",
                "Bridge Right Ponte Nuovo 22",
                "Continue Straight Calle Nuova 98",
                "Arrive Straight 0",
            ],
        ),
        (
            "a street that moves aside while another way goes straight on",
            (50.0, -158.0),
            (-15.0, -166.0),
            &["Depart Via Alta 30", "Turn SlightLeft Via Alta 38", "Arrive Straight 0"],
        ),
        (
            "both turns where a path meets a street and goes on a bit further",
            (-40.0, -220.0),
            (-32.0, -110.0),
            &["Depart 54", "Turn Right 8", "Turn Left 56", "Arrive Straight 0"],
        ),
        (
            "an underpass along the same street, and its end",
            (-110.0, -166.0),
            (-250.0, -166.0),
            &[
                "Depart Ciclabile Bassa 40",
                "Underpass Straight Ciclabile Bassa 30",
                "Continue Straight Ciclabile Bassa 70",
                "Arrive Straight 0",
            ],
        ),
    ];
    for (what, from, to, expected) in walks {
        let steps = walk_steps(&graph, &walk(&graph, *from, *to));
        assert_eq!(steps.iter().map(told).collect::<Vec<_>>(), *expected, "{what}");
    }
}

/// Between all pairs of places: the edges of a path are where it says, and the
/// steps lie on it from its start to its end.
#[test]
fn edges_and_steps_lie_on_the_path() {
    let graph = quarter();
    let place = |i| (f64::from(i * 73 % 860 - 260), f64::from(i * 41 % 610 - 240));
    let places: Vec<Point> = (0..100).map(place).collect();
    let places: Vec<&Point> = places.iter().filter(|&&p| snap(&graph, p).is_some()).collect();
    assert!(places.len() > 20);
    for from in &places {
        for to in &places {
            let path = walk(&graph, **from, **to);
            for (i, edge) in path.edges.iter().enumerate() {
                let mut points: Vec<[f64; 2]> = graph.edge_points(edge.edge).map(degrees).collect();
                if edge.backward {
                    points.reverse();
                }
                let walked = &path.geometry[edge.first as usize..=edge.last as usize];
                let is_inner = i > 0 && i + 1 < path.edges.len();
                if is_inner {
                    assert_eq!(walked, points);
                }
                assert!(walked[1..walked.len() - 1].iter().all(|p| points.contains(p)));
                assert!(i == 0 || path.edges[i - 1].last == edge.first);
            }
            let steps = walk_steps(&graph, &path);
            let metres: u32 = steps.iter().map(|s| s.distance_m).sum();
            assert_eq!(metres, path.distance_m.round() as u32);
            assert_eq!(steps[0].start_index, 0);
            assert!(steps.windows(2).all(|w| w[0].start_index <= w[1].start_index));
            assert!(steps.iter().all(|s| (s.start_index as usize) < path.geometry.len()));
        }
    }
}

#[test]
fn lights_in_the_middle_of_a_crossing_without_a_junction() {
    use tm_core::osm::{way_access, RawOsm};
    use tm_core::way::{Kind, Way};
    let mut raw = RawOsm {
        points: [-3000, 0, 1000, 2000, 5000]
            .map(|x| [122_400_000 + x, 454_900_000])
            .into(),
        marks: vec![(2, Kind::SignalCrossing)],
        ..RawOsm::default()
    };
    let foot = way_access([("highway", "footway")]);
    raw.push_way(foot, Way::new(Kind::Footway, false, false), [0, 1]);
    raw.push_way(foot, Way::new(Kind::Crossing, false, false), [1, 2, 3]);
    raw.push_way(foot, Way::new(Kind::Footway, false, false), [3, 4]);
    let graph = StreetGraph::build(raw);
    let path = walk(&graph, (-20.0, 0.0), (38.0, 0.0));
    let steps = walk_steps(&graph, &path);
    assert!(steps.iter().any(|s| s.traffic_lights));
}
