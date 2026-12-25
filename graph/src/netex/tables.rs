//! Resolves the references between NeTEx objects and fills the tables of a feed.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use chrono::{Datelike, NaiveDate, TimeDelta, Utc};
use tm_contract::{
    graph::{Route, Stop},
    Mode,
};

use super::records::{find, Dates, Day, Facilities, Line, Link, Pattern, Place, Records};
use crate::{
    calendar::Calendar,
    feed::{Agency, LoadStats, RawStopTime, RawTrip, Shape, StopRec, Tables, DAY},
    geometry::metres,
    gtfs::{load_error, LoadError},
};

/// GTFS `route_type` of a line whose journeys are numbered trains.
const RAIL: i32 = 2;

/// Some publishers write years like 1900 or 9999 for "always", and every day of
/// a period costs time and memory.
const MAX_PERIOD: TimeDelta = TimeDelta::days(3653);

pub fn link(mut records: Records) -> Result<(Tables, BTreeMap<String, Shape>), LoadError> {
    let mut journeys: Vec<_> = std::mem::take(&mut records.journeys).into_iter().collect();
    journeys.sort_by(|(a, _), (b, _)| a.cmp(b));
    let timezone = records
        .timezone
        .clone()
        .ok_or_else(|| load_error("no FrameDefaults with a TimeZone"))?;
    let mut linker = Linker::new(&records);
    let routes = linker.routes();
    let route_by_id: HashMap<&str, u32> = routes
        .iter()
        .enumerate()
        .map(|(i, route)| (route.route_id.as_str(), i as u32))
        .collect();
    let mut day_types = linker.day_types();
    let mut dated_journeys = linker.dated_journeys();

    let mut patterns: HashMap<String, Option<LinkedPattern>> = HashMap::new();
    let mut service_by_dates: HashMap<Vec<NaiveDate>, u32> = HashMap::new();
    // Of the journeys without a DatedServiceJourney; `None` when no date is left.
    let mut service_by_day_types: HashMap<Vec<String>, Option<u32>> = HashMap::new();
    let mut services = Vec::new();
    let mut trips = Vec::with_capacity(journeys.len());
    for (trip_id, (_, journey)) in journeys {
        let dated = dated_journeys.remove(trip_id.as_str());
        if journey.is_cancelled {
            linker.stats.skip("ServiceJourney: cancelled or replaced");
            continue;
        }
        if !patterns.contains_key(&journey.pattern) {
            let pattern = linker.pattern(&journey.pattern);
            patterns.insert(journey.pattern.clone(), pattern);
        }
        let Some(pattern) = &patterns[&journey.pattern] else {
            linker.stats.skip("ServiceJourney: unknown journey pattern");
            continue;
        };
        let line = journey.line.as_deref().or(pattern.line);
        let line = line.and_then(|id| route_by_id.get(id).zip(find(&records.lines, id)));
        let Some((&route, line)) = line else {
            linker.stats.skip("ServiceJourney: unknown Line");
            continue;
        };
        let bicycles = linker
            .bicycles(&journey.facilities)
            .or_else(|| linker.bicycles(&line.facilities));

        let known = service_by_day_types.get(&journey.day_types);
        let service = match known.filter(|_| dated.is_none()) {
            Some(service) => *service,
            None => {
                let dates = linker.dates(&journey.day_types, &mut day_types, dated.as_deref());
                let service = (!dates.is_empty()).then(|| {
                    *service_by_dates.entry(dates).or_insert_with(|| {
                        services.push(match dated {
                            Some(_) => trip_id.clone(),
                            None => journey.day_types.join("+"),
                        });
                        services.len() as u32 - 1
                    })
                });
                if dated.is_none() {
                    service_by_day_types.insert(journey.day_types, service);
                }
                service
            }
        };
        let Some(service) = service else {
            linker.stats.skip("ServiceJourney: runs on no date");
            continue;
        };

        let mut times = vec![None; pattern.point_count];
        for (i, (point, time)) in journey.points.lines().zip(&journey.times).enumerate() {
            let position = match point {
                "" => Some(i),
                id => pattern.positions.get(id).copied(),
            };
            match position.and_then(|position| times.get_mut(position)) {
                Some(slot) => *slot = *time,
                None => linker
                    .stats
                    .skip("TimetabledPassingTime: not at a point of the pattern"),
            }
        }
        infer_days(&mut times);
        let stop_times = pattern.stops.iter().map(|stop| {
            let time = times[stop.sequence as usize];
            RawStopTime {
                arrival: time.map(|(arrival, _)| arrival),
                departure: time.map(|(_, departure)| departure),
                ..stop.clone()
            }
        });
        let headsign = journey.display.and_then(|id| linker.display(&id));
        let is_train = routes[route as usize].route_type == RAIL;
        trips.push(RawTrip {
            trip_id,
            route,
            service,
            stop_headsign: None,
            headsign: headsign.or_else(|| pattern.headsign.clone()),
            short_name: journey.public_code.or(journey.number.filter(|_| is_train)),
            direction_id: journey.direction.or(pattern.direction),
            shape_id: pattern.has_shape.then(|| journey.pattern.clone()),
            bicycles: bicycles.unwrap_or_default(),
            stop_times: stop_times.collect(),
        });
    }
    drop(patterns);
    for _ in dated_journeys {
        let reason = "DatedServiceJourney: of a ServiceJourney that is missing";
        linker.stats.skip(reason);
    }
    if linker.stops.is_empty() && !trips.is_empty() {
        return Err(load_error(
            "no stop has coordinates: add the file with the StopPlaces to the dataset",
        ));
    }

    let mut calendar = Calendar::new(services.len());
    for (dates, service) in service_by_dates {
        for date in dates {
            calendar.add_exception(service, date, true);
        }
    }
    // The organisation with most lines speaks for the feed.
    let mut line_counts: BTreeMap<&str, u32> = BTreeMap::new();
    for id in routes.iter().filter_map(|route| route.agency_id.as_deref()) {
        *line_counts.entry(id).or_default() += 1;
    }
    let main_agency = line_counts
        .iter()
        .filter_map(|(id, count)| Some((count, find(&records.organisations, id)?)))
        .max_by_key(|(count, _)| *count);
    let tables = Tables {
        agency: Agency {
            name: main_agency.map_or(String::new(), |(_, agency)| agency.name.clone()),
            names: HashMap::new(),
            url: main_agency.and_then(|(_, agency)| agency.url.clone()),
            timezone,
            lang: records.language.clone(),
        },
        publisher: None,
        stops: linker.stops,
        stop_by_id: linker.stop_by_id,
        routes,
        services,
        calendar,
        trips,
        stats: linker.stats,
    };
    Ok((tables, linker.shapes))
}

/// A journey pattern as its trips need it.
struct LinkedPattern<'a> {
    line: Option<&'a str>,
    direction: Option<u8>,
    headsign: Option<String>,
    point_count: usize,
    /// `StopPointInJourneyPattern` id -> position.
    positions: HashMap<&'a str, usize>,
    /// Without times. The position is the `sequence`; points without a known
    /// place are left out.
    stops: Vec<RawStopTime>,
    has_shape: bool,
}

struct Linker<'a> {
    records: &'a Records,
    stats: LoadStats,
    stops: Vec<StopRec>,
    stop_by_id: HashMap<String, u32>,
    /// By `ScheduledStopPoint` id; `None` when it has no known place.
    stop_of_point: HashMap<&'a str, Option<u32>>,
    /// Links with a geometry, by the `ScheduledStopPoint`s at their ends.
    links: HashMap<(&'a str, &'a str), &'a Link>,
    /// By journey pattern id.
    shapes: BTreeMap<String, Shape>,
}

impl<'a> Linker<'a> {
    fn new(records: &'a Records) -> Linker<'a> {
        let mut stats = LoadStats::default();
        for (reason, count) in &records.skipped {
            stats.skipped_rows.insert(reason.to_string(), *count);
        }
        // Of two links between the same points, the one with the lower id counts.
        let mut links: Vec<_> = records.links.iter().collect();
        links.retain(|(_, (_, link))| link.points.len() > 1);
        links.sort_by(|(a, _), (b, _)| b.cmp(a));
        Linker {
            records,
            stats,
            stops: Vec::new(),
            stop_by_id: HashMap::new(),
            stop_of_point: HashMap::new(),
            links: links
                .iter()
                .map(|(_, (_, link))| ((link.from.as_str(), link.to.as_str()), link))
                .collect(),
            shapes: BTreeMap::new(),
        }
    }

    fn display(&self, id: &str) -> Option<String> {
        find(&self.records.displays, id).cloned()
    }

    /// What the first of these facilities that names bicycles says of them.
    fn bicycles(&self, Facilities { bicycles, sets }: &Facilities) -> Option<bool> {
        let of_set = |id: &String| *find(&self.records.facility_sets, id)?;
        bicycles.or_else(|| sets.iter().find_map(of_set))
    }

    /// Every `Line`, sorted by id.
    fn routes(&self) -> Vec<Route> {
        let mut lines: Vec<(&String, &(u64, Line))> = self.records.lines.iter().collect();
        lines.sort_by_key(|(id, _)| *id);
        let route = |(id, (_, line)): (&String, &(u64, Line))| {
            let group = line.group.as_ref();
            let of_network = group.and_then(|id| find(&self.records.networks, id));
            let agency_id = line.authority.as_ref().or(of_network).or(line.operator.as_ref());
            let agency = agency_id.and_then(|id| find(&self.records.organisations, id));
            Route {
                route_id: id.clone(),
                agency_id: agency_id.cloned(),
                agency_name: agency.map(|agency| agency.name.clone()),
                short_name: line.code.clone(),
                long_name: line.name.clone().filter(|_| line.name != line.code),
                route_type: line.route_type,
                mode: Mode::from_gtfs_route_type(line.route_type),
                color: line.color.clone(),
                text_color: line.text_color.clone(),
                bicycles: false,
            }
        };
        lines.into_iter().map(route).collect()
    }

    fn date(&self, day: &Day) -> Option<NaiveDate> {
        match day {
            Day::Date(date) => Some(*date),
            Day::OperatingDay(id) => find(&self.records.operating_days, id).copied(),
        }
    }

    /// The dates of every `DayType`.
    fn day_types(&mut self) -> HashMap<String, BTreeSet<NaiveDate>> {
        let records = self.records;
        let mut day_types: HashMap<String, BTreeSet<NaiveDate>> = HashMap::new();
        let mut versions: HashMap<&str, u64> = HashMap::new();
        for assignment in &records.day_type_assignments {
            let version = versions.entry(&assignment.id).or_default();
            *version = assignment.version.max(*version);
        }
        let mut assignments: Vec<_> = records.day_type_assignments.iter().collect();
        assignments.retain(|a| a.id.is_empty() || a.version == versions[a.id.as_str()]);
        // A single day overrides a period, and "not available" what is available.
        assignments.sort_by_key(|a| (matches!(a.dates, Dates::Day(_)), !a.is_available));
        for assignment in assignments {
            let dates = match &assignment.dates {
                Dates::Day(day) => self.date(day).map(|date| vec![date]),
                Dates::Period(id) => self.period(id, &assignment.day_type),
            };
            let Some(dates) = dates else {
                self.stats.skip("DayTypeAssignment: unknown period or day");
                continue;
            };
            let day_type = day_types.entry(assignment.day_type.clone()).or_default();
            if assignment.is_available {
                day_type.extend(dates);
            } else {
                dates.iter().for_each(|date| {
                    day_type.remove(date);
                });
            }
        }
        day_types
    }

    /// The dates, in order, on which a journey with these day types and
    /// `DatedServiceJourney`s runs.
    fn dates(
        &mut self,
        ids: &[String],
        day_types: &mut HashMap<String, BTreeSet<NaiveDate>>,
        dated: Option<&[(NaiveDate, bool)]>,
    ) -> Vec<NaiveDate> {
        for id in ids {
            if !day_types.contains_key(id) {
                self.stats.skip("DayType: no dates");
                day_types.insert(id.clone(), BTreeSet::new());
            }
        }
        let dated = dated.unwrap_or_default();
        let running = dated.iter().filter(|run| run.1).map(|run| &run.0);
        let days = ids.iter().flat_map(|id| &day_types[id]);
        let mut dates: BTreeSet<NaiveDate> = days.chain(running).copied().collect();
        for (date, _) in dated.iter().filter(|run| !run.1) {
            dates.remove(date);
        }
        dates.into_iter().collect()
    }

    /// The dates of a day type in a period. `ValidDayBits` already names the
    /// days, so the weekdays count only without them.
    fn period(&mut self, id: &str, day_type: &str) -> Option<Vec<NaiveDate>> {
        let period = find(&self.records.periods, id)?;
        let (mut from, mut to) = (self.date(&period.from)?, self.date(&period.to)?);
        if period.bits.is_none() && to - from > MAX_PERIOD {
            self.stats
                .skip("OperatingPeriod: over 10 years, cut to 5 before and after today");
            let today = Utc::now().date_naive();
            (from, to) = (
                from.max(today - MAX_PERIOD / 2),
                to.min(today + MAX_PERIOD / 2),
            );
        }
        let days = from.iter_days().take_while(|d| *d <= to);
        Some(match &period.bits {
            Some(bits) => days
                .zip(bits)
                .filter(|(_, b)| **b)
                .map(|(d, _)| d)
                .collect(),
            None => {
                let weekdays = find(&self.records.day_types, day_type).unwrap_or(&[true; 7]);
                let is_served =
                    |d: &NaiveDate| weekdays[d.weekday().num_days_from_monday() as usize];
                days.filter(is_served).collect()
            }
        })
    }

    /// Dates of the `DatedServiceJourney`s of each journey, and whether it runs.
    fn dated_journeys(&mut self) -> HashMap<&'a str, Vec<(NaiveDate, bool)>> {
        let mut dates: HashMap<&str, Vec<(NaiveDate, bool)>> = HashMap::new();
        for file in &self.records.dated_journeys {
            let days = file.days.iter().map(|id| find(&self.records.operating_days, id));
            let days: Vec<Option<&NaiveDate>> = days.collect();
            for (journey, runs) in &file.runs {
                let list = dates.entry(journey).or_default();
                for &(day, is_running) in runs {
                    match days[day as usize] {
                        Some(&date) => list.push((date, is_running)),
                        None => self.stats.skip("DatedServiceJourney: unknown OperatingDay"),
                    }
                }
            }
        }
        dates
    }

    fn pattern(&mut self, id: &str) -> Option<LinkedPattern<'a>> {
        let pattern = find(&self.records.patterns, id)?;
        let stops: Vec<Option<u32>> = pattern
            .points
            .iter()
            .map(|point| self.stop(&point.stop_point))
            .collect();
        let dists = self.shape(id, pattern, &stops);
        let route = pattern.route.as_ref();
        let route = route.and_then(|id| find(&self.records.routes, id));
        let display = pattern
            .points
            .first()
            .and_then(|point| point.display.as_ref());
        let last_stop = stops.iter().rev().find_map(|stop| *stop);
        let name_of = |stop: u32| self.stops[stop as usize].stop.name.clone();
        Some(LinkedPattern {
            line: pattern
                .line
                .as_deref()
                .or_else(|| route.and_then(|r| r.line.as_deref())),
            direction: pattern
                .direction
                .or_else(|| route.and_then(|r| r.direction)),
            headsign: display
                .or(pattern.display.as_ref())
                .and_then(|id| self.display(id))
                .or_else(|| last_stop.map(name_of)),
            point_count: pattern.points.len(),
            positions: pattern
                .points
                .iter()
                .enumerate()
                .map(|(i, point)| (point.id.as_str(), i))
                .collect(),
            stops: pattern
                .points
                .iter()
                .zip(&stops)
                .enumerate()
                .filter_map(|(i, (point, stop))| {
                    Some(RawStopTime {
                        sequence: i as u32,
                        stop: (*stop)?,
                        arrival: None,
                        departure: None,
                        dist: dists.as_ref().map(|dists| dists[i]),
                        no_pickup: point.no_boarding,
                        no_drop_off: point.no_alighting,
                    })
                })
                .collect(),
            has_shape: dists.is_some(),
        })
    }

    /// Joins the links between the points of a pattern into a shape, with
    /// straight lines where one is missing. Returns the distance of each point
    /// along it, or `None` when no link has a geometry.
    fn shape(&mut self, id: &str, pattern: &Pattern, stops: &[Option<u32>]) -> Option<Vec<f32>> {
        let records = self.records;
        let links_by_position =
            (pattern.links.len() + 1 == pattern.points.len()).then_some(&pattern.links);
        let mut shape_points: Vec<[f64; 2]> = Vec::new();
        let mut shape_dists = Vec::new();
        let mut stop_dists = vec![0.0];
        let mut length = 0.0;
        let mut has_geometry = false;
        for (i, pair) in pattern.points.windows(2).enumerate() {
            let reference = pair[0].onward_link.as_ref();
            let reference = reference.or(links_by_position.map(|links| &links[i]));
            let ends = (pair[0].stop_point.as_str(), pair[1].stop_point.as_str());
            let link = reference
                .and_then(|id| find(&records.links, id))
                .or_else(|| self.links.get(&ends).copied())
                .filter(|link| link.points.len() > 1);
            has_geometry |= link.is_some();
            let straight = || {
                let ends = stops[i..i + 2].iter().flatten();
                let stops = ends.map(|&stop| &self.stops[stop as usize].stop);
                stops.map(|stop| [stop.lon, stop.lat]).collect()
            };
            for point in link.map_or_else(straight, |link| link.points.clone()) {
                match shape_points.last() {
                    Some(&last) if last == point => continue,
                    Some(&last) => length += metres(last, point),
                    None => {}
                }
                shape_points.push(point);
                shape_dists.push(length as f32);
            }
            stop_dists.push(length as f32);
        }
        has_geometry.then(|| {
            let shape = Shape::new(&shape_points, shape_dists);
            self.shapes.insert(id.to_string(), shape);
            stop_dists
        })
    }

    /// The stop of a `ScheduledStopPoint`: the `Quay` assigned to it, else the
    /// `StopPlace`, else the point itself.
    fn stop(&mut self, point_id: &'a str) -> Option<u32> {
        if let Some(stop) = self.stop_of_point.get(point_id) {
            return *stop;
        }
        let records = self.records;
        let assignment = find(&records.assignments, point_id);
        let quay_id = assignment.and_then(|a| a.quay.as_ref());
        let quay = quay_id.and_then(|id| find(&records.quays, id));
        let stop_place_id = assignment
            .and_then(|a| a.stop_place.as_ref())
            .or_else(|| quay.and_then(|quay| quay.parent.as_ref()));
        let stop_place = stop_place_id.and_then(|id| find(&records.stop_places, id));
        let point = find(&records.stop_points, point_id);

        let places = [quay, stop_place, point];
        let id = quay_id.or(stop_place_id).map_or(point_id, String::as_str);
        let location = places.iter().flatten().find_map(|place| place.location);
        let stop = location.map(|location| {
            let parent = quay_id.and(stop_place_id).filter(|_| stop_place.is_some());
            if let Some(parent) = parent {
                self.add_stop(parent, &places[1..], location, None, false);
            }
            self.add_stop(id, &places, location, parent, true)
        });
        if stop.is_none() {
            self.stats.skip("ScheduledStopPoint: no coordinates");
        }
        self.stop_of_point.insert(point_id, stop);
        stop
    }

    /// Adds a stop once, described by the first of `places` that says something.
    fn add_stop(
        &mut self,
        id: &str,
        places: &[Option<&Place>],
        location: [f64; 2],
        parent: Option<&String>,
        is_boarding: bool,
    ) -> u32 {
        if let Some(&stop) = self.stop_by_id.get(id) {
            self.stops[stop as usize].is_boarding |= is_boarding;
            return stop;
        }
        let mut places = places.iter().flatten();
        let code = places.clone().next().and_then(|place| place.code.clone());
        let [lon, lat] = places.clone().find_map(|p| p.location).unwrap_or(location);
        self.stops.push(StopRec {
            stop: Stop {
                stop_id: id.to_string(),
                name: places.find_map(|p| p.name.clone()).unwrap_or_default(),
                lat,
                lon,
                code,
                parent_station: parent.cloned(),
            },
            is_boarding,
            timezone: None,
        });
        let stop = self.stops.len() as u32 - 1;
        self.stop_by_id.insert(id.to_string(), stop);
        stop
    }
}

/// Some files leave the day offsets out. Infer midnight from a jump back
/// of more than twelve hours, only for times without a day shift of their own.
fn infer_days(times: &mut [Option<(i32, i32)>]) {
    let (mut shift, mut previous) = (0, 0);
    for time in times.iter_mut().flatten().flat_map(|(a, d)| [a, d]) {
        if (0..DAY).contains(time) {
            *time += shift;
            if *time < previous - DAY / 2 && previous < shift + DAY {
                shift += DAY;
                *time += DAY;
            }
        }
        previous = *time;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midnight_does_not_move_a_time_with_its_own_day_offset() {
        let hour = 3600;
        let mut times = [
            Some((-14 * hour, -14 * hour)),
            Some((23 * hour, 23 * hour)),
            Some((hour, DAY + hour)),
        ];
        infer_days(&mut times);
        assert_eq!(times[0], Some((-14 * hour, -14 * hour)));
        assert_eq!(times[2], Some((DAY + hour, DAY + hour)));
    }
}
