//! Service-day resolution from `calendar.txt` + `calendar_dates.txt`.

use std::collections::HashMap;

use chrono::{Datelike, NaiveDate};

/// A `calendar.txt` row: weekday flags (Monday first) and an inclusive range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeeklyRule {
    pub weekdays: [bool; 7],
    pub start: NaiveDate,
    pub end: NaiveDate,
}

/// Indexed by service index; services are numbered by the feed loader.
#[derive(Debug, Clone, Default)]
pub struct Calendar {
    weekly: Vec<Option<WeeklyRule>>,
    added: HashMap<NaiveDate, Vec<u32>>,
    removed: HashMap<NaiveDate, Vec<u32>>,
}

impl Calendar {
    pub fn new(service_count: usize) -> Calendar {
        Calendar {
            weekly: vec![None; service_count],
            ..Calendar::default()
        }
    }

    pub fn set_weekly(&mut self, service: u32, rule: WeeklyRule) {
        self.weekly[service as usize] = Some(rule);
    }

    /// `exception_type` 1 adds the service on `date`, 2 removes it.
    pub fn add_exception(&mut self, service: u32, date: NaiveDate, is_added: bool) {
        let map = if is_added {
            &mut self.added
        } else {
            &mut self.removed
        };
        map.entry(date).or_default().push(service);
    }

    /// One flag per service: active on `date`.
    pub fn active_services(&self, date: NaiveDate) -> Vec<bool> {
        let weekday = date.weekday().num_days_from_monday() as usize;
        let mut active: Vec<bool> = self
            .weekly
            .iter()
            .map(|rule| {
                rule.is_some_and(|r| r.weekdays[weekday] && r.start <= date && date <= r.end)
            })
            .collect();
        for &service in self.removed.get(&date).into_iter().flatten() {
            active[service as usize] = false;
        }
        for &service in self.added.get(&date).into_iter().flatten() {
            active[service as usize] = true;
        }
        active
    }

    /// Whether one service is active on `date`.
    pub fn runs_on(&self, service: u32, date: NaiveDate) -> bool {
        let lists = |map: &HashMap<NaiveDate, Vec<u32>>| {
            map.get(&date).is_some_and(|services| services.contains(&service))
        };
        let weekday = date.weekday().num_days_from_monday() as usize;
        let is_weekly = self.weekly[service as usize]
            .is_some_and(|r| r.weekdays[weekday] && r.start <= date && date <= r.end);
        lists(&self.added) || (is_weekly && !lists(&self.removed))
    }

    /// Smallest range containing every date any rule or exception mentions.
    pub fn date_span(&self) -> Option<(NaiveDate, NaiveDate)> {
        let rule_dates = self.weekly.iter().flatten().flat_map(|r| [r.start, r.end]);
        let exception_dates = self.added.keys().copied();
        let mut dates = rule_dates.chain(exception_dates);
        let first = dates.next()?;
        Some(dates.fold((first, first), |(lo, hi), d| (lo.min(d), hi.max(d))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn combines_rules_and_exceptions() {
        let mut calendar = Calendar::new(3);
        calendar.set_weekly(
            0,
            WeeklyRule {
                weekdays: [true, true, true, true, true, false, false],
                start: date(2026, 11, 16),
                end: date(2026, 12, 31),
            },
        );
        calendar.add_exception(0, date(2026, 12, 8), false);
        calendar.add_exception(2, date(2026, 12, 8), true);

        assert_eq!(
            calendar.active_services(date(2026, 11, 30)),
            [true, false, false]
        );
        assert_eq!(
            calendar.active_services(date(2026, 11, 29)),
            [false, false, false]
        );
        assert_eq!(
            calendar.active_services(date(2026, 12, 8)),
            [false, false, true]
        );
        assert_eq!(
            calendar.active_services(date(2027, 1, 4)),
            [false, false, false]
        );
        assert_eq!(
            calendar.date_span(),
            Some((date(2026, 11, 16), date(2026, 12, 31)))
        );
    }
}
