//! Instructions for a walk: a few steps out of the edges of a path. They are
//! data, the client writes the sentences.
//!
//! The path is cut into runs of the same [`Class`]. A run that is a thing of
//! its own (a crossing, stairs, a bridge) is a step where it starts. Elsewhere
//! there is a step where the traveller could go wrong: a turn with another way
//! to take, or a street with another name. A bend without a choice is none, nor
//! is a side street crossed on the way along the same street. What a step says is
//! always the angle of the path right there: two of them are one step only when
//! both turn to the same side.
//!
//! The limits below were tried on maps, not on the street.

use tm_contract::plan::{Direction, Maneuver, NameSource, WalkStep, WayKind};

use crate::geo::{haversine_m, LocalProjection};
use crate::street::{degrees, StreetGraph};
use crate::walk::{PathEdge, WalkPath};
use crate::way::{Kind, Way};

/// A turn is measured between points this far before and after it.
const WINDOW_M: f64 = 12.0;
/// Less than this is too short to have a direction.
const MIN_HEADING_M: f64 = 5.0;
/// Above this angle there is a turn, with another way to take or not.
const TURN_DEG: f64 = 40.0;
/// Below this angle a fork is not one.
const FORK_DEG: f64 = 15.0;
/// Another way that turns less than this more than the right one can be taken
/// for it.
const FORK_MARGIN_DEG: f64 = 20.0;
/// Above this angle a way does not go ahead any more, and a turn is no slight one.
const SHARP_DEG: f64 = 60.0;
/// A stretch shorter than this is not worth a word.
const SHORT_M: f64 = 15.0;
/// A turn to one side and back within [`SHORT_M`] is none when it moves the
/// path less than this.
const JOG_M: f64 = 10.0;
/// A crossing shorter than this is one over a bicycle lane or a kerb.
const MIN_CROSSING_M: f64 = 3.0;
/// Fewer stairs than this are not worth a word either.
const MIN_STAIRS_M: f64 = 5.0;
/// A new name is told when the path follows it for so long.
const MIN_STREET_M: f64 = 40.0;
/// Turns this close to the start are none: nobody knows yet which way the
/// traveller looks.
const START_M: f64 = 10.0;
/// A name is that of a step when it starts within these metres of it.
const NAME_WITHIN_M: f64 = 25.0;
/// Closer than this to the street a place is on neither side of it.
const MIN_SIDE_M: f64 = 3.0;

type Vector = (f64, f64);

/// Degrees from one direction to the other, positive to the right.
fn turn(from: Vector, to: Vector) -> f64 {
    let (cross, dot) = (from.0 * to.1 - from.1 * to.0, from.0 * to.0 + from.1 * to.1);
    -cross.atan2(dot).to_degrees()
}

fn direction(angle: f64) -> Direction {
    let is_right = angle > 0.0;
    match angle.abs() {
        a if a < FORK_DEG => Direction::Straight,
        a if a < SHARP_DEG && is_right => Direction::SlightRight,
        a if a < SHARP_DEG => Direction::SlightLeft,
        a if a < 135.0 && is_right => Direction::Right,
        a if a < 135.0 => Direction::Left,
        _ if is_right => Direction::SharpRight,
        _ => Direction::SharpLeft,
    }
}

/// The path in metres on a plane.
struct Line {
    points: Vec<Vector>,
    /// Metres from the start to each point.
    along: Vec<f64>,
}

impl Line {
    fn new(geometry: &[[f64; 2]]) -> Line {
        let proj = LocalProjection::new(geometry[0][1]);
        let points: Vec<Vector> = geometry.iter().map(|&p| proj.xy(geometry[0], p)).collect();
        let mut along = vec![0.0];
        for w in geometry.windows(2) {
            along.push(along[along.len() - 1] + haversine_m(w[0], w[1]));
        }
        Line { points, along }
    }

    fn at(&self, along: f64) -> Vector {
        let last = self.points.len() - 1;
        let i = self.along.partition_point(|&a| a <= along).clamp(1, last);
        let (a, b) = (self.points[i - 1], self.points[i]);
        let length = self.along[i] - self.along[i - 1];
        let t = if length > 0.0 {
            ((along - self.along[i - 1]) / length).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
    }

    /// From one place along the line to another.
    fn between(&self, from: f64, to: f64) -> Vector {
        let (a, b) = (self.at(from), self.at(to));
        (b.0 - a.0, b.1 - a.1)
    }
}

/// What a stretch of the path is to the traveller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Plain,
    Roundabout,
    Cross,
    Stairs,
    Elevator,
    Bridge,
    Underpass,
}

fn class(way: Way) -> Class {
    match way.kind() {
        Kind::Crossing | Kind::SignalCrossing => Class::Cross,
        Kind::Elevator => Class::Elevator,
        Kind::Roundabout => Class::Roundabout,
        _ if way.is_for_walkers() && way.is_underpass() => Class::Underpass,
        _ if way.is_for_walkers() && way.is_bridge() => Class::Bridge,
        Kind::Steps => Class::Stairs,
        _ => Class::Plain,
    }
}

/// An edge of the path.
#[derive(Debug, Clone, Copy)]
struct Stretch {
    edge: u32,
    way: Way,
    /// Name of the street that the path follows here, see [`Walk::smooth`].
    street: u32,
    class: Class,
    /// It is one thing with the stretch before.
    is_joined: bool,
    /// The run it is in.
    run: usize,
    /// The vertex where it starts.
    enter: u32,
    from: f64,
    to: f64,
    first: u32,
}

/// Edges with the same [`Class`].
#[derive(Debug, Clone, Copy)]
struct Run {
    class: Class,
    first: usize,
    /// One past the last.
    end: usize,
    from: f64,
    to: f64,
}

/// Where a step starts, before it has a name and a length.
#[derive(Debug, Clone, Copy)]
struct Event {
    /// The stretch that starts there, or that has a corner there.
    stretch: usize,
    /// Point of the path, and metres along it.
    point: u32,
    at: f64,
    maneuver: Maneuver,
    angle: f64,
}

struct Walk<'a> {
    graph: &'a StreetGraph,
    line: Line,
    stretches: Vec<Stretch>,
    runs: Vec<Run>,
}

/// The steps of a walk, from `depart` to `arrive`.
pub fn walk_steps(graph: &StreetGraph, path: &WalkPath) -> Vec<WalkStep> {
    let line = Line::new(&path.geometry);
    let stretches: Vec<Stretch> = path
        .edges
        .iter()
        .map(|e| stretch(graph, &line, e))
        .collect();
    let mut walk = Walk {
        graph,
        line,
        stretches,
        runs: Vec::new(),
    };
    walk.classify();
    let events = walk.events();
    walk.steps(path, &events)
}

fn stretch(graph: &StreetGraph, line: &Line, e: &PathEdge) -> Stretch {
    let edge = graph.edge(e.edge);
    let way = graph.way(e.edge);
    let enter = if e.backward { edge.b } else { edge.a };
    Stretch {
        edge: e.edge,
        way,
        street: way.name(),
        class: class(way),
        is_joined: false,
        run: 0,
        enter,
        from: line.along[e.first as usize],
        to: line.along[e.last as usize],
        first: e.first,
    }
}

impl Walk<'_> {
    /// Decides what every stretch is.
    fn classify(&mut self) {
        self.find_runs();
        self.join(Class::Cross, Class::Cross);
        self.join(Class::Stairs, Class::Stairs);
        for class in [Class::Bridge, Class::Underpass] {
            self.join(class, Class::Stairs);
            self.join(Class::Stairs, class);
        }
        for i in 0..self.runs.len() {
            if !self.is_worth_a_class(i) {
                self.set_class(i, Class::Plain);
            }
        }
        self.find_runs();
        self.smooth();
    }

    fn find_runs(&mut self) {
        self.runs.clear();
        for i in 0..self.stretches.len() {
            let is_same_run = i > 0 && self.is_same_run(i);
            let s = &mut self.stretches[i];
            if !is_same_run {
                self.runs.push(Run {
                    class: s.class,
                    first: i,
                    end: i,
                    from: s.from,
                    to: s.to,
                });
            }
            s.run = self.runs.len() - 1;
            let run = &mut self.runs[s.run];
            (run.end, run.to) = (i + 1, s.to);
        }
    }

    /// Whether stretch `i` belongs to the run of the one before.
    fn is_same_run(&self, i: usize) -> bool {
        let (a, b) = (&self.stretches[i - 1], &self.stretches[i]);
        b.is_joined
            || a.class == b.class
                && match a.class {
                    // One crossing after the other at a corner.
                    Class::Cross => {
                        let [a, b] = [a, b].map(|s| self.line.between(s.from, s.to));
                        turn(a, b).abs() <= SHARP_DEG
                    }
                    _ => true,
                }
    }

    fn set_class(&mut self, run: usize, class: Class) {
        let Run { first, end, .. } = self.runs[run];
        for s in &mut self.stretches[first..end] {
            s.class = class;
        }
        self.runs[run].class = class;
    }

    /// Makes a run of `a` and one of `b` after it, with at most a short stretch
    /// in between, one thing: two halves of a crossing with an island, stairs
    /// with a landing, a bridge with its stairs. The class is `a`'s, or `b`'s
    /// when `a` is stairs. Not when they lead in different directions, unless
    /// there is no other way to take.
    fn join(&mut self, a: Class, b: Class) {
        for i in 0..self.runs.len() {
            if self.runs[i].class != a {
                continue;
            }
            let between = match self.runs.get(i + 1) {
                Some(next) if next.class == b => i..i,
                Some(next) if next.class == Class::Plain && next.to - next.from < SHORT_M => {
                    i + 1..i + 2
                }
                _ => continue,
            };
            let next = if between.is_empty() { i + 1 } else { i + 2 };
            let Some(second) = self.runs.get(next).filter(|run| run.class == b) else {
                continue;
            };
            let [one, other] = [&self.runs[i], second].map(|r| self.line.between(r.from, r.to));
            let angle = turn(one, other);
            let has_choice =
                (self.runs[i].end..=second.first).any(|i| !self.others(i, (0.0, 1.0)).is_empty());
            if angle.abs() > TURN_DEG && has_choice {
                continue;
            }
            let class = if a == Class::Stairs { b } else { a };
            for run in i..=next {
                self.set_class(run, class);
            }
            let (first, end) = (self.runs[i].first, self.runs[next].end);
            self.stretches[first + 1..end]
                .iter_mut()
                .for_each(|s| s.is_joined = true);
        }
        self.find_runs();
    }

    /// Whether the run is large enough, or special enough, to be named.
    fn is_worth_a_class(&self, run: usize) -> bool {
        let Run {
            class,
            first,
            end,
            from,
            to,
        } = self.runs[run];
        let has_name = || self.stretches[first..end].iter().any(|s| s.way.name() != 0);
        match class {
            Class::Bridge => {
                let has_stairs = self.stretches[first..end]
                    .iter()
                    .any(|s| s.way.kind() == Kind::Steps);
                to - from >= SHORT_M || has_stairs || has_name()
            }
            // At the start or the end there is nothing to go around.
            Class::Roundabout => run > 0 && run + 1 < self.runs.len(),
            Class::Cross => self.crosses_street(first, end),
            Class::Stairs => to - from >= MIN_STAIRS_M,
            _ => true,
        }
    }

    /// Whether the crossing over these stretches leads over a street, and not
    /// over the entrance of a yard, or from the middle of a street to its side.
    fn crosses_street(&self, first: usize, end: usize) -> bool {
        let before = first.checked_sub(1).map(|i| &self.stretches[i]);
        let ends = || before.into_iter().chain(self.stretches.get(end));
        let is_long = self.stretches[end - 1].to - self.stretches[first].from >= MIN_CROSSING_M;
        // Between the two halves of a wide street.
        let is_across = is_long && ends().all(|s| is_street(s.way.kind()));
        let mut inside = self.stretches[first + 1..end].iter();
        if is_across
            || inside.any(|s| {
                self.graph.mark(s.enter) == Some(Kind::SignalCrossing)
                    || self.streets_at(s.enter).next().is_some()
            })
        {
            return true;
        }
        end == first + 1 && is_long && ends().all(|s| s.way.is_for_walkers())
    }

    /// The streets at vertex `v`, with the direction in which they leave it.
    fn streets_at(&self, v: u32) -> impl Iterator<Item = (Way, Vector)> + '_ {
        self.graph.edges_at(v).filter_map(move |(e, to)| {
            let way = self.graph.way(e);
            let direction =
                is_street(way.kind()).then(|| self.leaving(e, to == self.graph.edge(e).a))??;
            Some((way, direction))
        })
    }

    /// Finds the street that each plain stretch belongs to: a short one to the
    /// street of the next.
    fn smooth(&mut self) {
        for run in self.runs.iter().filter(|run| run.class == Class::Plain) {
            let stretches = &mut self.stretches[run.first..run.end];
            let mut end = stretches.len();
            while end > 0 {
                let street = stretches[end - 1].street;
                let first = stretches[..end]
                    .iter()
                    .rposition(|s| s.street != street)
                    .map_or(0, |i| i + 1);
                let metres = stretches[end - 1].to - stretches[first].from;
                let next = stretches.get(end).map(|s| s.street);
                if let Some(next) = next.filter(|&next| metres < SHORT_M && next != 0) {
                    stretches[first..end]
                        .iter_mut()
                        .for_each(|s| s.street = next);
                }
                end = first;
            }
        }
    }

    /// Direction of the path before the place `at`.
    fn heading_before(&self, at: f64) -> Vector {
        self.line
            .between((at - WINDOW_M).max(self.runs[0].from), at)
    }

    /// The same after the place `at`.
    fn heading_after(&self, at: f64) -> Vector {
        let end = self.runs[self.runs.len() - 1].to;
        self.line.between(at, (at + WINDOW_M).min(end))
    }

    /// The change of direction from one place to another.
    fn bend(&self, from: f64, to: f64) -> f64 {
        turn(self.heading_before(from), self.heading_after(to))
    }

    /// The other ways to take where stretch `i` starts, with their angle to the
    /// direction `before`.
    fn others(&self, i: usize, before: Vector) -> Vec<(Way, f64)> {
        let (a, b) = (&self.stretches[i - 1], &self.stretches[i]);
        let edges = self.graph.edges_at(b.enter).filter(|&(e, _)| {
            e != a.edge && e != b.edge && self.graph.edge(e).street.access().is_walkable()
        });
        edges
            .filter_map(|(e, to)| {
                let direction = self.leaving(e, to == self.graph.edge(e).a)?;
                Some((self.graph.way(e), turn(before, direction)))
            })
            .collect()
    }

    /// Direction of edge `e` at the end where it starts.
    fn leaving(&self, e: u32, backward: bool) -> Option<Vector> {
        let mut points: Vec<[f64; 2]> = self.graph.edge_points(e).map(degrees).collect();
        if backward {
            points.reverse();
        }
        let line = Line::new(&points);
        let length = line.along[points.len() - 1];
        (length > 0.0).then(|| line.between(0.0, length.min(WINDOW_M)))
    }

    /// Where the steps start, without the first and the last one.
    fn events(&self) -> Vec<Event> {
        let mut events: Vec<Event> = Vec::new();
        // The street that the traveller follows.
        let mut street = self.street_from(0);
        for i in 0..self.stretches.len() {
            let found = if i > 0 {
                self.event(i, street)
            } else {
                self.first_event()
            };
            if let Some(event) = found {
                events.push(event);
                let run = self.runs[self.stretches[i].run];
                street = match run.class {
                    _ if event.maneuver == Maneuver::Continue => self.stretches[i].street,
                    Class::Cross | Class::Roundabout => self.street_from(run.end),
                    class if is_passage(class) => self.name_of(run).map_or(0, |s| s.way.name()),
                    _ => self.street_from(i),
                };
            }
            events.extend(self.sidewalk_corner(i));
        }
        // A corner is found after what comes behind it.
        events.sort_by(|a, b| a.at.total_cmp(&b.at));
        self.merge(events)
    }

    /// The first street that the path follows from stretch `i` on, if it is near.
    fn street_from(&self, i: usize) -> u32 {
        let Some(first) = self.stretches.get(i) else {
            return 0;
        };
        let near = self.stretches[i..]
            .iter()
            .take_while(|s| s.from - first.from <= NAME_WITHIN_M);
        near.map(|s| s.way.name())
            .find(|&name| name != 0)
            .unwrap_or(0)
    }

    /// The stretch that gives the name of a bridge, stairs or an underpass. That
    /// of a bridge is not the one of its stairs.
    fn name_of(&self, run: Run) -> Option<&Stretch> {
        let named = || {
            self.stretches[run.first..run.end]
                .iter()
                .filter(|s| s.way.name() != 0)
        };
        named()
            .find(|s| class(s.way) == run.class)
            .or(named().next())
    }

    /// The step of a path that starts with stairs or the like.
    fn first_event(&self) -> Option<Event> {
        let first = &self.stretches[0];
        let maneuver = special(first.class)?;
        let (point, at) = (first.first, first.from);
        Some(Event {
            stretch: 0,
            point,
            at,
            maneuver,
            angle: 0.0,
        })
    }

    /// Whether the path follows the street of stretch `i` for a while.
    fn lasts(&self, i: usize) -> bool {
        let street = self.stretches[i].street;
        let same = self.stretches[i..]
            .iter()
            .take_while(|s| s.street == street || s.class != Class::Plain);
        same.last()
            .is_some_and(|s| s.to - self.stretches[i].from >= MIN_STREET_M)
    }

    /// The step that starts with stretch `i`, if any.
    fn event(&self, i: usize, street: u32) -> Option<Event> {
        let (a, b) = (&self.stretches[i - 1], &self.stretches[i]);
        let at = b.from;
        let is_new_run = a.run != b.run;
        let run = self.runs[b.run];
        let is_ring = b.class == Class::Roundabout;
        let angle = self.bend(at, if is_ring { run.to } else { at });
        let event = |maneuver| {
            Some(Event {
                stretch: i,
                point: b.first,
                at,
                maneuver,
                angle,
            })
        };
        // The street after a bridge is told again: that is where the bridge ends.
        let is_end = is_new_run && is_passage(a.class);
        let street = if is_end { 0 } else { street };
        let name = b.street;
        let is_named_street = street != 0 && name == street;
        match b.class {
            // Inside there may be more than one way out.
            class if is_passage(class) && !is_new_run => {}
            Class::Plain => {}
            _ if !is_new_run => return None,
            Class::Roundabout => {
                let next = &self.stretches[run.end];
                let goes_on = angle.abs() <= TURN_DEG && next.street == street && street != 0;
                return if goes_on {
                    None
                } else {
                    event(Maneuver::Roundabout)
                };
            }
            class => {
                let maneuver = special(class)?;
                let is_passed = class == Class::Cross && self.goes_on(run, street, angle);
                return if is_passed { None } else { event(maneuver) };
            }
        }
        // The roundabout has told where to go.
        if a.class == Class::Roundabout {
            return None;
        }
        // Passing in front of a lift is not taking it.
        let changes_level =
            a.way.is_underpass() != b.way.is_underpass() || a.way.is_bridge() != b.way.is_bridge();
        if changes_level && self.graph.mark(b.enter) == Some(Kind::Elevator) {
            return event(Maneuver::Elevator);
        }
        let before = self.heading_before(at);
        if self.is_crossed_street(i, before) && !(is_named_street && angle.abs() <= TURN_DEG) {
            return event(Maneuver::Cross);
        }
        let is_new_name = name != 0 && name != street;
        if angle.abs() < FORK_DEG && !is_new_name {
            return None;
        }
        let mut others = self.others(i, before);
        // The sidewalk and the road of the same street lead to the same place.
        others.retain(|(way, other)| {
            let is_beside = way.is_for_walkers() != b.way.is_for_walkers();
            let is_same = name != 0 && way.name() == name && is_beside;
            !is_same || (other - angle).abs() > TURN_DEG
        });
        let is_jog = self.is_jog(at) || self.is_jog(at - SHORT_M);
        // At the end of a street both sides are open. A jog is worth a word only
        // when another way is the straighter one.
        let widest = match angle.abs() {
            angle if angle > SHARP_DEG || angle > TURN_DEG && !is_jog => 2.0 * SHARP_DEG,
            angle if is_jog => angle - FORK_MARGIN_DEG,
            angle => angle + FORK_MARGIN_DEG,
        };
        let is_fork = angle.abs() >= FORK_DEG && others.iter().any(|(_, o)| o.abs() < widest);
        // Off a crossing or a bridge there is always another way.
        let has_left = is_new_run && a.class != Class::Plain;
        let is_choice = has_left || !is_named_street && !others.is_empty();
        let is_turn = angle.abs() > TURN_DEG && (is_new_name || is_choice && !is_jog);
        if is_fork || is_turn {
            return event(Maneuver::Turn);
        }
        if is_new_name && self.lasts(i) {
            return event(Maneuver::Continue);
        }
        None
    }

    /// The street corner that a sidewalk goes around within stretch `i`: the
    /// traveller could as well cross there.
    fn sidewalk_corner(&self, i: usize) -> Option<Event> {
        let s = &self.stretches[i];
        if s.class != Class::Plain || !s.way.is_named_alongside() {
            return None;
        }
        let along = &self.line.along;
        let inside = along.partition_point(|&a| a <= s.from)..along.partition_point(|&a| a < s.to);
        let bends = inside.map(|point| (point, self.bend(along[point], along[point])));
        let (point, angle) = bends.max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))?;
        let at = along[point];
        let is_corner = angle.abs() > SHARP_DEG && !self.is_jog(at);
        let (point, maneuver) = (point as u32, Maneuver::Turn);
        is_corner.then_some(Event {
            stretch: i,
            point,
            at,
            maneuver,
            angle,
        })
    }

    /// Whether the path goes straight over the crossing `run`, which it enters with
    /// a turn of `angle`, along the same street.
    fn goes_on(&self, run: Run, street: u32, angle: f64) -> bool {
        let Some(next) = self.stretches.get(run.end) else {
            return false;
        };
        // The other side of the street is worth a word.
        if self.crossing(run.first).0 == street {
            return false;
        }
        let bends = [
            angle,
            self.bend(run.to, run.to),
            self.bend(run.from, run.to),
        ];
        let is_straight = bends.iter().all(|a| a.abs() <= TURN_DEG);
        is_straight && street != 0 && next.street == street
    }

    /// Whether the path crosses a street where stretch `i` starts, from one way
    /// for pedestrians to another that are no marked crossing.
    fn is_crossed_street(&self, i: usize, before: Vector) -> bool {
        let (a, b) = (&self.stretches[i - 1], &self.stretches[i]);
        if a.class != Class::Plain || !a.way.is_for_walkers() || !b.way.is_for_walkers() {
            return false;
        }
        let is_right = |direction| turn(before, direction) > 0.0;
        let sides: Vec<bool> = self
            .streets_at(b.enter)
            .map(|(_, direction)| is_right(direction))
            .collect();
        sides.contains(&true) && sides.contains(&false)
    }

    /// Whether the path only moves to one side after `from`, and [`SHORT_M`]
    /// later goes on as before.
    fn is_jog(&self, from: f64) -> bool {
        let (start, end) = (self.runs[0].from, self.runs[self.runs.len() - 1].to);
        let to = from + SHORT_M;
        if from - MIN_HEADING_M < start || to + MIN_HEADING_M > end {
            return false;
        }
        let before = self.line.between((from - WINDOW_M).max(start), from);
        let after = self.line.between(to, (to + WINDOW_M).min(end));
        let (x, y) = self.line.between(from, to);
        let aside = (before.0 * y - before.1 * x).abs() / before.0.hypot(before.1);
        turn(before, after).abs() <= TURN_DEG / 2.0 && aside < JOG_M
    }

    /// Joins events that the traveller sees as one.
    fn merge(&self, events: Vec<Event>) -> Vec<Event> {
        let (Some(first), Some(last)) = (self.runs.first(), self.runs.last()) else {
            return events;
        };
        let is_minor = |e: &Event| matches!(e.maneuver, Maneuver::Turn | Maneuver::Continue);
        let mut merged: Vec<Event> = Vec::new();
        for event in events {
            let is_start = merged.is_empty() && event.at - first.from < START_M;
            if is_minor(&event) && (is_start || last.to - event.at < MIN_HEADING_M) {
                continue;
            }
            let Some(before) = merged.last().copied().filter(|e| event.at - e.at < SHORT_M) else {
                merged.push(event);
                continue;
            };
            // Together they can turn back, or past it to the other side.
            let whole = self.bend(before.at, event.at);
            let is_same_side = before.angle * event.angle > 0.0
                && whole * event.angle > 0.0
                && (whole.abs() < 135.0 || event.at - before.at < MIN_HEADING_M);
            match (before.maneuver, event.maneuver) {
                (
                    Maneuver::Turn | Maneuver::Continue | Maneuver::Cross | Maneuver::Roundabout,
                    Maneuver::Continue,
                ) => {}
                (Maneuver::Continue, _) => {
                    merged.pop();
                    merged.push(event);
                }
                (Maneuver::Turn, maneuver) if is_same_side && maneuver != Maneuver::Roundabout => {
                    let is_event =
                        maneuver != Maneuver::Turn || event.angle.abs() > before.angle.abs();
                    let corner = if is_event { event } else { before };
                    let is_turn = whole.abs() >= FORK_DEG;
                    let angle = if is_turn { whole } else { corner.angle };
                    merged.pop();
                    merged.push(Event { angle, ..corner });
                }
                _ => merged.push(event),
            }
        }
        merged
    }

    fn steps(&self, path: &WalkPath, events: &[Event]) -> Vec<WalkStep> {
        let total = path.distance_m;
        let end_index = path
            .edges
            .last()
            .map_or(path.geometry.len() as u32 - 1, |e| e.last);
        let end = if path.edges.is_empty() {
            total
        } else {
            self.line.along[end_index as usize]
        };
        // Rounded from the start on, so that they add up.
        let metres =
            |from: f64, to: f64| to.min(total).round() as u32 - from.min(total).round() as u32;
        let to_of = |i: usize| events.get(i).map_or(end, |e| e.at);

        let mut steps = Vec::with_capacity(events.len() + 2);
        let taken = self.taken(0, to_of(0));
        let depart = WalkStep {
            maneuver: Maneuver::Depart,
            direction: None,
            start_index: 0,
            distance_m: metres(0.0, to_of(0)),
            ..self.way_of(taken, first_name(taken))
        };
        steps.push(depart);
        for (i, event) in events.iter().enumerate() {
            let taken = self.taken(event.stretch, to_of(i + 1));
            let first = &self.stretches[event.stretch];
            let named = match event.maneuver {
                Maneuver::Bridge | Maneuver::Stairs | Maneuver::Underpass => {
                    self.name_of(self.runs[first.run])
                }
                Maneuver::Continue => taken.iter().find(|s| s.way.name() == first.street),
                _ => first_name(taken),
            };
            let mut step = self.way_of(taken, named);
            step.way = step.way.or(Some(WayKind::Footway));
            if event.maneuver == Maneuver::Cross {
                let (street, has_lights) = self.crossing(event.stretch);
                step.crossed_street = self.graph.name(street).map(str::to_string);
                step.traffic_lights = has_lights;
            }
            steps.push(WalkStep {
                maneuver: event.maneuver,
                direction: Some(direction(event.angle)),
                start_index: event.point,
                distance_m: metres(event.at, to_of(i + 1)),
                ..step
            });
        }
        steps.push(WalkStep {
            maneuver: Maneuver::Arrive,
            direction: Some(self.side(path, end)),
            start_index: end_index,
            distance_m: metres(end, total),
            ..NOWHERE
        });
        steps
    }

    /// The name of the street crossed from stretch `i` on, and whether there are
    /// traffic lights.
    fn crossing(&self, i: usize) -> (u32, bool) {
        let run = self.runs[self.stretches[i].run];
        // An unmarked crossing is only the vertex.
        let (from, to, end) = match run.class {
            Class::Cross => (run.from, run.to, run.end),
            _ => (
                run.from.max(self.stretches[i].from - WINDOW_M),
                self.stretches[i].from,
                i,
            ),
        };
        let along = self.line.between(from, to);
        let inside = &self.stretches[i..=end.min(self.stretches.len() - 1)];
        // At a junction the one that leads to the side is crossed.
        let mut streets = inside.iter().flat_map(|s| self.streets_at(s.enter));
        let crossed = streets.find(|(way, direction)| {
            way.name() != 0 && (45.0..135.0).contains(&turn(along, *direction).abs())
        });
        let has_lights = inside.iter().any(|s| {
            self.graph.mark(s.enter) == Some(Kind::SignalCrossing)
                || s.run == self.stretches[i].run && s.way.kind() == Kind::SignalCrossing
        });
        (crossed.map_or(0, |(way, _)| way.name()), has_lights)
    }

    /// What the path takes from stretch `i` to the place `to`, after a crossing or
    /// a roundabout there.
    fn taken(&self, i: usize, to: f64) -> &[Stretch] {
        let ahead = &self.stretches[i..];
        let ahead = &ahead[..ahead.partition_point(|s| s.from < to)];
        let is_passed = |s: &Stretch| matches!(s.class, Class::Cross | Class::Roundabout);
        let first = ahead.iter().position(|s| !is_passed(s));
        &ahead[first.unwrap_or(ahead.len())..]
    }

    /// A step with the way that is taken and the name of `named`.
    fn way_of(&self, taken: &[Stretch], named: Option<&Stretch>) -> WalkStep {
        let way = match (taken.first(), named) {
            (Some(first), Some(named)) if first.class == Class::Plain => Some(named.way),
            (first, _) => first.map(|s| s.way),
        };
        WalkStep {
            way: way.map(way_kind),
            name: named
                .and_then(|s| self.graph.name(s.way.name()))
                .map(str::to_string),
            name_source: named.map(|s| match s.way.is_named_alongside() {
                true => NameSource::StreetAlongside,
                false => NameSource::Way,
            }),
            ..NOWHERE
        }
    }

    /// The side of the street where the destination is.
    fn side(&self, path: &WalkPath, end: f64) -> Direction {
        let off = self.line.between(end, path.distance_m);
        if self.runs.is_empty() || off.0.hypot(off.1) < MIN_SIDE_M {
            return Direction::Straight;
        }
        match turn(self.heading_before(end), off) {
            angle if angle.abs() < 30.0 => Direction::Straight,
            angle if angle > 0.0 => Direction::Right,
            _ => Direction::Left,
        }
    }
}

const NOWHERE: WalkStep = WalkStep {
    maneuver: Maneuver::Arrive,
    direction: None,
    start_index: 0,
    distance_m: 0,
    way: None,
    name: None,
    name_source: None,
    crossed_street: None,
    traffic_lights: false,
};

/// The stretch that gives a step its name: the first one near its start with a
/// name that is not left at once, else the first one with a name.
fn first_name(taken: &[Stretch]) -> Option<&Stretch> {
    let start = taken.first()?.from;
    let metres_of = |name: u32| -> f64 {
        let same = taken.iter().filter(|s| s.way.name() == name);
        same.map(|s| s.to - s.from).sum()
    };
    let near = taken.iter().take_while(|s| s.from - start <= NAME_WITHIN_M);
    let mut named = near.filter(|s| s.way.name() != 0);
    named
        .clone()
        .find(|s| metres_of(s.way.name()) >= SHORT_M)
        .or(named.next())
}

/// The step where a run of this class starts.
fn special(class: Class) -> Option<Maneuver> {
    Some(match class {
        Class::Cross => Maneuver::Cross,
        Class::Stairs => Maneuver::Stairs,
        Class::Elevator => Maneuver::Elevator,
        Class::Bridge => Maneuver::Bridge,
        Class::Underpass => Maneuver::Underpass,
        Class::Plain | Class::Roundabout => return None,
    })
}

/// A thing with a length and maybe a name of its own.
fn is_passage(class: Class) -> bool {
    matches!(class, Class::Bridge | Class::Stairs | Class::Underpass)
}

fn is_street(kind: Kind) -> bool {
    matches!(kind, Kind::Street | Kind::Roundabout)
}

fn way_kind(way: Way) -> WayKind {
    match way.kind() {
        Kind::Street | Kind::Roundabout | Kind::Service | Kind::Other => WayKind::Street,
        Kind::Pedestrian => WayKind::PedestrianStreet,
        Kind::Square => WayKind::Square,
        Kind::Cycleway => WayKind::Cycleway,
        Kind::Path | Kind::Track => WayKind::Path,
        Kind::Steps => WayKind::Steps,
        Kind::Footway | Kind::Crossing | Kind::SignalCrossing | Kind::Elevator => WayKind::Footway,
    }
}
