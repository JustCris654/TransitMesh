//! The alerts of the feed, by what they are about.

use std::collections::{BTreeMap, HashMap};
use std::slice::from_ref;

use tm_contract::realtime as wire;

use super::{overlay::Clock, Alert, AlertTarget};
use crate::feed::{Feed, DAY};

/// Unix times in seconds, both included; `None`: no limit.
type Period = (Option<i64>, Option<i64>);

/// Indices of an alert and of one of its targets.
type TargetIndex = (u32, u32);

/// What an answer is about. An alert for one stop of a route counts for the
/// stop and for the route: a `None` does not exclude it.
#[derive(Debug, Default)]
pub struct Subject<'a> {
    pub trip_id: Option<&'a str>,
    pub route_id: Option<&'a str>,
    pub stop_ids: Option<Vec<&'a str>>,
    /// Those of the route, or of every route at the stop.
    pub agency_names: Vec<&'a str>,
}

impl Subject<'_> {
    fn is_met_by(&self, target: &wire::AlertTarget) -> bool {
        let is = |own: Option<&str>, wanted: &Option<String>| {
            own.zip(wanted.as_deref()).is_none_or(|(a, b)| a == b)
        };
        let has = |own: &Vec<&str>, wanted: &Option<String>| {
            wanted.as_deref().is_none_or(|id| own.contains(&id))
        };
        is(self.trip_id, &target.trip_id)
            && is(self.route_id, &target.route_id)
            && has(&self.agency_names, &target.agency_name)
            && self.stop_ids.as_ref().is_none_or(|s| has(s, &target.stop_id))
    }
}

#[derive(Debug, Default)]
pub struct Alerts {
    /// Sorted by `alert_id`. The answers get their times from the periods.
    list: Vec<(wire::Alert, Vec<Period>)>,
    /// Indices of `list`.
    whole_feed: Vec<u32>,
    by_stop: HashMap<String, Vec<TargetIndex>>,
    /// Each target under its trip, else its route, else its agency.
    by_trip: HashMap<String, Vec<TargetIndex>>,
    by_route: HashMap<String, Vec<TargetIndex>>,
    by_agency: HashMap<String, Vec<TargetIndex>>,
}

impl Alerts {
    pub(super) fn new<'a>(
        feed: &Feed,
        clock: &Clock,
        alerts: impl Iterator<Item = &'a Alert>,
    ) -> Alerts {
        // Two sources can use the same id; a page of the list ends at one.
        let mut by_id: BTreeMap<String, &Alert> = BTreeMap::new();
        let mut counts: HashMap<&str, u32> = HashMap::new();
        for alert in alerts {
            let mut id = alert.alert_id.clone();
            while by_id.contains_key(&id) {
                let count = counts.entry(&alert.alert_id).or_insert(1);
                *count += 1;
                id = format!("{}#{count}", alert.alert_id);
            }
            by_id.insert(id, alert);
        }
        let mut all = Alerts::default();
        for (id, alert) in by_id {
            let targets = alert.targets.iter().flat_map(|t| in_feed(feed, t));
            let targets: Vec<wire::AlertTarget> = targets.collect();
            if targets.is_empty() && !alert.targets.is_empty() {
                continue;
            }
            let mut active = alert.active.clone();
            if active.is_empty() {
                // About runs of some days only: in force on those days.
                let days = alert.targets.iter().map(|t| day_of_run(feed, clock, t));
                active = days.collect::<Option<_>>().unwrap_or_default();
            }
            all.add(id, alert, targets, active);
        }
        all
    }

    fn add(
        &mut self,
        alert_id: String,
        alert: &Alert,
        targets: Vec<wire::AlertTarget>,
        active: Vec<Period>,
    ) {
        let index = self.list.len() as u32;
        if targets.is_empty() || targets.contains(&wire::AlertTarget::default()) {
            self.whole_feed.push(index);
        }
        for (target, position) in targets.iter().zip(0..) {
            let ids = [
                (&mut self.by_trip, &target.trip_id),
                (&mut self.by_route, &target.route_id),
                (&mut self.by_agency, &target.agency_name),
            ];
            let narrowest = ids.into_iter().find(|(_, id)| id.is_some());
            let stop = (&mut self.by_stop, &target.stop_id);
            for (map, id) in narrowest.into_iter().chain([stop]) {
                if let Some(id) = id {
                    map.entry(id.clone()).or_default().push((index, position));
                }
            }
        }
        let listed = wire::Alert {
            alert_id,
            header: alert.header.clone(),
            description: alert.description.clone(),
            url: alert.url.clone(),
            effect: alert.effect,
            starts_at: None,
            ends_at: None,
            targets,
        };
        self.list.push((listed, active));
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Every alert in force at unix time `now`.
    pub fn in_force(&self, now: i64) -> Vec<wire::Alert> {
        self.select(0..self.list.len() as u32, (now, now))
    }

    /// The alerts about `subject` or the whole feed that are in force at some
    /// moment of `during` (unix times).
    pub fn about(&self, subject: &Subject, during: (i64, i64)) -> Vec<wire::Alert> {
        self.about_any(from_ref(subject), during)
    }

    /// Those [`about`](Self::about) one or more of `subjects`, each once.
    pub fn about_any(&self, subjects: &[Subject], during: (i64, i64)) -> Vec<wire::Alert> {
        let mut found = self.whole_feed.clone();
        for subject in subjects {
            let lists = (subject.stop_ids.iter().flatten().map(|&id| (&self.by_stop, id)))
                .chain(subject.trip_id.map(|id| (&self.by_trip, id)))
                .chain(subject.route_id.map(|id| (&self.by_route, id)))
                .chain(subject.agency_names.iter().map(|&id| (&self.by_agency, id)));
            found.extend(
                lists
                    .filter_map(|(map, id)| map.get(id))
                    .flatten()
                    .filter(|&&(alert, target)| {
                        let (alert, _) = &self.list[alert as usize];
                        subject.is_met_by(&alert.targets[target as usize])
                    })
                    .map(|&(alert, _)| alert),
            );
        }
        found.sort_unstable();
        found.dedup();
        self.select(found, during)
    }

    fn select(
        &self,
        indices: impl IntoIterator<Item = u32>,
        (from, to): (i64, i64),
    ) -> Vec<wire::Alert> {
        let in_force = |&(start, end): &Period| {
            start.is_none_or(|t| t <= to) && end.is_none_or(|t| t >= from)
        };
        indices
            .into_iter()
            .filter_map(|index| {
                let (alert, periods) = &self.list[index as usize];
                let (starts_at, ends_at) = match periods.is_empty() {
                    true => (None, None),
                    false => *periods.iter().find(|p| in_force(p))?,
                };
                Some(wire::Alert {
                    starts_at,
                    ends_at,
                    ..alert.clone()
                })
            })
            .collect()
    }
}

/// The calendar day on which the run of `target` starts, if it has a date.
fn day_of_run(feed: &Feed, clock: &Clock, target: &AlertTarget) -> Option<Period> {
    let start = clock.start_of(target.start_date?);
    let trip = target.trip_id.as_ref().and_then(|id| feed.trip_by_id.get(id));
    let days = trip.map_or(0, |&t| {
        let trip = &feed.trips[t as usize];
        let pattern = &feed.patterns[trip.pattern as usize];
        pattern.first_departure(trip.row as usize).div_euclid(DAY)
    });
    let start = start + i64::from(days * DAY);
    Some((Some(start), Some(start + i64::from(DAY) - 1)))
}

/// `target` as the answers have it: an agency by its name, and a type of route
/// as the routes of that type, of which the feed may have none.
fn in_feed(feed: &Feed, target: &AlertTarget) -> Vec<wire::AlertTarget> {
    let agency_id = target.agency_id.as_deref();
    let named = wire::AlertTarget {
        agency_name: agency_id.map(|id| feed.agency_name(id).unwrap_or(id).to_string()),
        route_id: target.route_id.clone(),
        trip_id: target.trip_id.clone(),
        stop_id: target.stop_id.clone(),
    };
    let is_narrower = named.route_id.is_some() || named.trip_id.is_some();
    let Some(route_type) = target.route_type.filter(|_| !is_narrower) else {
        return vec![named];
    };
    let agency = &named.agency_name;
    let routes = feed.routes.iter().filter(|r| {
        r.route_type == route_type && (agency.is_none() || r.agency_name == *agency)
    });
    routes
        .map(|r| wire::AlertTarget {
            route_id: Some(r.route_id.clone()),
            ..named.clone()
        })
        .collect()
}
