//! What NeTEx files say about a timetable: one record per object that the
//! loader uses. References stay ids, because they may point to another file.

use std::{
    collections::{hash_map::Entry, BTreeMap, HashMap, HashSet},
    io::BufRead,
    sync::Arc,
};

use chrono::NaiveDate;

use super::xml::{is_utf16, Tag, Xml};
use crate::{
    feed::DAY,
    gtfs::{load_error, non_empty, parse_color, parse_time, LoadError},
};

/// Objects by id, each with its version.
pub type Table<T> = HashMap<String, (u64, T)>;

/// What a table has for an id.
pub fn find<'a, T>(table: &'a Table<T>, id: &str) -> Option<&'a T> {
    table.get(id).map(|(_, value)| value)
}

/// `Operator` or `Authority`.
#[derive(Default)]
pub struct Organisation {
    pub name: String,
    pub url: Option<String>,
}

/// `facilities` of a `Line` or a `ServiceJourney`.
#[derive(Default, PartialEq)]
pub struct Facilities {
    /// Whether they say that bicycles go on board.
    pub bicycles: Option<bool>,
    /// `ServiceFacilitySet`s that are elsewhere.
    pub sets: Vec<String>,
}

#[derive(Default)]
pub struct Line {
    pub name: Option<String>,
    pub code: Option<String>,
    /// GTFS `route_type`.
    pub route_type: i32,
    pub authority: Option<String>,
    /// `Network` or `GroupOfLines`.
    pub group: Option<String>,
    pub operator: Option<String>,
    pub color: Option<String>,
    pub text_color: Option<String>,
    pub facilities: Facilities,
}

#[derive(Default)]
pub struct Route {
    pub line: Option<String>,
    pub direction: Option<u8>,
}

/// `ScheduledStopPoint`, `StopPlace` or `Quay`.
#[derive(Default)]
pub struct Place {
    pub name: Option<String>,
    pub code: Option<String>,
    /// `[lon, lat]`.
    pub location: Option<[f64; 2]>,
    /// The `StopPlace` of a `Quay`.
    pub parent: Option<String>,
}

/// `PassengerStopAssignment`: where a `ScheduledStopPoint` is.
#[derive(Default)]
pub struct Assignment {
    pub quay: Option<String>,
    pub stop_place: Option<String>,
}

#[derive(Default)]
pub struct Link {
    pub from: String,
    pub to: String,
    /// `[lon, lat]`; empty when the file has no usable geometry.
    pub points: Vec<[f64; 2]>,
}

/// `JourneyPattern` or `ServiceJourneyPattern`.
#[derive(Default)]
pub struct Pattern {
    pub route: Option<String>,
    pub line: Option<String>,
    pub direction: Option<u8>,
    pub display: Option<String>,
    /// In travel order.
    pub points: Vec<PatternPoint>,
    /// `linksInSequence`, in travel order.
    pub links: Vec<String>,
}

/// `StopPointInJourneyPattern`.
#[derive(Default)]
pub struct PatternPoint {
    pub id: String,
    pub stop_point: String,
    pub no_boarding: bool,
    pub no_alighting: bool,
    pub display: Option<String>,
    pub onward_link: Option<String>,
}

pub enum Day {
    Date(NaiveDate),
    OperatingDay(String),
}

/// `OperatingPeriod` or `UicOperatingPeriod`, both ends included.
pub struct Period {
    pub from: Day,
    pub to: Day,
    /// `ValidDayBits`: one flag per day from `from`.
    pub bits: Option<Vec<bool>>,
}

pub enum Dates {
    Day(Day),
    Period(String),
}

pub struct DayTypeAssignment {
    /// Empty when the file gives none.
    pub id: String,
    pub version: u64,
    pub day_type: String,
    pub dates: Dates,
    pub is_available: bool,
}

/// `ServiceJourney`.
#[derive(Default, PartialEq)]
pub struct Journey {
    pub pattern: String,
    pub line: Option<String>,
    pub day_types: Vec<String>,
    pub direction: Option<u8>,
    pub display: Option<String>,
    pub public_code: Option<String>,
    /// `PrivateCode` or `Name` when it is a number: that of a train.
    pub number: Option<String>,
    /// Pattern point ids of `times`, one per line. Journeys of one pattern
    /// share the string.
    pub points: Arc<str>,
    /// Arrival and departure on the service-day clock.
    pub times: Vec<Option<(i32, i32)>>,
    pub facilities: Facilities,
    pub is_cancelled: bool,
}

/// The `DatedServiceJourney` elements of one file. There may be one per
/// journey and day, so days are numbers.
#[derive(Default)]
pub struct DatedJourneys {
    /// `OperatingDay` ids.
    pub days: Vec<String>,
    /// Journey id -> index into `days`, and whether the journey runs then.
    pub runs: HashMap<String, Vec<(u32, bool)>>,
}

#[derive(Default)]
pub struct Records {
    pub timezone: Option<String>,
    pub language: Option<String>,
    pub organisations: Table<Organisation>,
    /// Authority of each `Network` and `GroupOfLines`.
    pub networks: Table<String>,
    /// Of each `ServiceFacilitySet`, as [`Facilities::bicycles`].
    pub facility_sets: Table<Option<bool>>,
    pub lines: Table<Line>,
    pub routes: Table<Route>,
    pub displays: Table<String>,
    pub stop_points: Table<Place>,
    pub stop_places: Table<Place>,
    pub quays: Table<Place>,
    /// By `ScheduledStopPoint` id.
    pub assignments: Table<Assignment>,
    pub links: Table<Link>,
    pub patterns: Table<Pattern>,
    /// Weekdays of each `DayType`, Monday first.
    pub day_types: Table<[bool; 7]>,
    pub periods: Table<Period>,
    pub operating_days: Table<NaiveDate>,
    pub day_type_assignments: Vec<DayTypeAssignment>,
    pub journeys: Table<Journey>,
    pub dated_journeys: Vec<DatedJourneys>,
    /// Reason -> number of objects without usable content.
    pub skipped: BTreeMap<&'static str, u32>,
}

/// Files repeat the objects they share. The higher version counts, and the
/// first of two equal ones.
fn put<T>(table: &mut Table<T>, id: String, version: u64, value: T) {
    match table.entry(id) {
        Entry::Occupied(entry) if entry.get().0 >= version => {}
        entry => {
            entry.insert_entry((version, value));
        }
    }
}

fn put_all<T>(table: &mut Table<T>, other: Table<T>) {
    if table.is_empty() {
        *table = other;
        return;
    }
    for (id, (version, value)) in other {
        put(table, id, version, value);
    }
}

impl Records {
    /// Reads one XML file.
    pub fn read(mut input: impl BufRead) -> Result<Records, LoadError> {
        let start = input
            .fill_buf()
            .map_err(|e| load_error(format!("cannot read: {e}")))?;
        if is_utf16(start) {
            return Err(load_error("XML in UTF-16 is not supported"));
        }
        let mut file = File {
            xml: Xml::new(input),
            records: Records::default(),
            point_lists: HashSet::new(),
            day_numbers: HashMap::new(),
            dated: DatedJourneys::default(),
        };
        if file.xml.child(0)? != Some(Tag::PublicationDelivery) {
            return Err(load_error("not a NeTEx file: no PublicationDelivery"));
        }
        file.frames()?;
        // Up to the end of the file, where a zip or gzip proves its checksum.
        if file.xml.child(0)?.is_some() {
            return Err(load_error("there is more after the PublicationDelivery"));
        }
        file.records.dated_journeys.push(file.dated);
        Ok(file.records)
    }

    /// Adds the records of a file that comes later in the dataset.
    pub fn merge(&mut self, other: Records) {
        self.timezone = self.timezone.take().or(other.timezone);
        self.language = self.language.take().or(other.language);
        put_all(&mut self.organisations, other.organisations);
        put_all(&mut self.networks, other.networks);
        put_all(&mut self.facility_sets, other.facility_sets);
        put_all(&mut self.lines, other.lines);
        put_all(&mut self.routes, other.routes);
        put_all(&mut self.displays, other.displays);
        put_all(&mut self.stop_points, other.stop_points);
        put_all(&mut self.stop_places, other.stop_places);
        put_all(&mut self.quays, other.quays);
        put_all(&mut self.assignments, other.assignments);
        put_all(&mut self.links, other.links);
        put_all(&mut self.patterns, other.patterns);
        put_all(&mut self.day_types, other.day_types);
        put_all(&mut self.periods, other.periods);
        put_all(&mut self.operating_days, other.operating_days);
        self.day_type_assignments.extend(other.day_type_assignments);
        for (id, (version, journey)) in other.journeys {
            self.put_journey(id, version, journey);
        }
        self.dated_journeys.extend(other.dated_journeys);
        for (reason, count) in other.skipped {
            *self.skipped.entry(reason).or_default() += count;
        }
    }

    fn skip(&mut self, reason: &'static str) {
        *self.skipped.entry(reason).or_default() += 1;
    }

    fn put_journey(&mut self, id: String, version: u64, journey: Journey) {
        let known = self.journeys.get(&id);
        if known.is_some_and(|known| known.0 == version && known.1 != journey) {
            self.skip("ServiceJourney: another one has the same id and version");
        }
        put(&mut self.journeys, id, version, journey);
    }
}

/// An XML file while it is read.
struct File<R> {
    xml: Xml<R>,
    records: Records,
    /// Distinct `Journey::points`.
    point_lists: HashSet<Arc<str>>,
    /// `OperatingDay` id -> index into `dated.days`.
    day_numbers: HashMap<String, u32>,
    dated: DatedJourneys,
}

impl<R: BufRead> File<R> {
    /// Reads the objects inside the open element, through frames, nested
    /// frames and lists.
    fn frames(&mut self) -> Result<(), LoadError> {
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::FrameDefaults => self.each(Tag::DefaultLocale, |file| {
                    let depth = file.xml.depth();
                    while let Some(tag) = file.xml.child(depth)? {
                        match tag {
                            Tag::TimeZone if file.records.timezone.is_none() => {
                                file.records.timezone = file.text()?;
                            }
                            Tag::DefaultLanguage if file.records.language.is_none() => {
                                file.records.language = file.text()?;
                            }
                            _ => {}
                        }
                    }
                    Ok(())
                })?,
                Tag::Operator | Tag::Authority => self.organisation()?,
                Tag::Network => self.network()?,
                Tag::ServiceFacilitySet => {
                    self.named_facility_set()?;
                }
                Tag::Line => self.line()?,
                Tag::Route => self.route()?,
                Tag::DestinationDisplay => self.destination_display()?,
                Tag::ScheduledStopPoint | Tag::StopPlace | Tag::Quay => self.place(tag, None)?,
                Tag::PassengerStopAssignment => self.stop_assignment()?,
                Tag::ServiceLink => self.service_link()?,
                Tag::JourneyPattern | Tag::ServiceJourneyPattern => self.journey_pattern()?,
                Tag::DayType => self.day_type()?,
                Tag::OperatingPeriod | Tag::UicOperatingPeriod => self.operating_period()?,
                Tag::OperatingDay => self.operating_day()?,
                Tag::DayTypeAssignment => self.day_type_assignment()?,
                Tag::ServiceJourney => self.service_journey()?,
                Tag::DatedServiceJourney => self.dated_service_journey()?,
                Tag::TemplateServiceJourney => {
                    self.records.skip("TemplateServiceJourney: not supported");
                }
                _ => self.frames()?,
            }
        }
        Ok(())
    }

    /// Runs `read` on the children of the open element that are a `wanted`.
    fn each(
        &mut self,
        wanted: Tag,
        mut read: impl FnMut(&mut Self) -> Result<(), LoadError>,
    ) -> Result<(), LoadError> {
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            if tag == wanted {
                read(self)?;
            }
        }
        Ok(())
    }

    /// Id and version of the open element.
    fn key(&mut self) -> (String, u64) {
        (std::mem::take(&mut self.xml.id), self.xml.version)
    }

    fn reference(&self) -> Option<String> {
        non_empty(&self.xml.reference)
    }

    fn text(&mut self) -> Result<Option<String>, LoadError> {
        Ok(non_empty(self.xml.text()?))
    }

    /// ForBoarding, ForAlighting and isAvailable all default to true,
    /// including when the element is present but empty.
    fn is_true(&mut self) -> Result<bool, LoadError> {
        Ok(matches!(self.xml.text()?, "" | "true" | "1"))
    }

    /// The date of an `xsd:date` or `xsd:dateTime`, as written.
    fn date(&mut self) -> Result<Option<Day>, LoadError> {
        let raw = self.xml.text()?;
        let date = raw.get(..10).unwrap_or(raw).parse().ok();
        Ok(date.map(Day::Date))
    }

    /// Seconds of an `xsd:time`, without its fraction and zone; `None` when it
    /// is not one.
    fn time(&mut self) -> Result<Option<i32>, LoadError> {
        let raw = self.xml.text()?;
        let time = parse_time(raw.get(..8).unwrap_or(raw));
        if time.is_err() {
            self.records.skip("TimetabledPassingTime: invalid time");
        }
        Ok(time.ok().flatten())
    }

    /// Seconds of a day offset; `None` when no journey can have it.
    fn day_offset(&mut self) -> Result<Option<i32>, LoadError> {
        let days = self.text()?.map_or(Ok(0), |days| days.parse());
        let days = days.ok().filter(|days| (-1..=30).contains(days));
        if days.is_none() {
            self.records
                .skip("TimetabledPassingTime: invalid day offset");
        }
        Ok(days.map(|days| days * DAY))
    }

    /// `outbound` is direction 0 and `inbound` 1; a circle has neither.
    fn direction(&mut self) -> Result<Option<u8>, LoadError> {
        Ok(match self.xml.text()? {
            "outbound" => Some(0),
            "inbound" => Some(1),
            _ => None,
        })
    }

    fn organisation(&mut self) -> Result<(), LoadError> {
        let (id, version) = self.key();
        let mut organisation = Organisation::default();
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::Name => organisation.name = self.xml.text()?.to_string(),
                Tag::ContactDetails => self.each(Tag::Url, |file| {
                    organisation.url = file.text()?;
                    Ok(())
                })?,
                _ => {}
            }
        }
        put(&mut self.records.organisations, id, version, organisation);
        Ok(())
    }

    fn network(&mut self) -> Result<(), LoadError> {
        let (id, version) = self.key();
        let mut authority = None;
        let mut ids = vec![id];
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::AuthorityRef => authority = self.reference(),
                Tag::groupsOfLines => self.each(Tag::GroupOfLines, |file| {
                    ids.push(file.key().0);
                    Ok(())
                })?,
                _ => {}
            }
        }
        if let Some(authority) = authority {
            for id in ids {
                put(&mut self.records.networks, id, version, authority.clone());
            }
        }
        Ok(())
    }

    fn facilities(&mut self) -> Result<Facilities, LoadError> {
        let mut facilities = Facilities::default();
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::ServiceFacilitySetRef => facilities.sets.extend(self.reference()),
                Tag::ServiceFacilitySet => {
                    let said = self.named_facility_set()?;
                    facilities.bicycles = said.or(facilities.bicycles);
                }
                _ => {}
            }
        }
        Ok(facilities)
    }

    /// What a set says of bicycles. One inside a journey or line can also be named by
    /// another one.
    fn named_facility_set(&mut self) -> Result<Option<bool>, LoadError> {
        let (id, version) = self.key();
        let mut bicycles = None;
        self.facility_set(&mut bicycles)?;
        if !id.is_empty() {
            put(&mut self.records.facility_sets, id, version, bicycles);
        }
        Ok(bicycles)
    }

    /// Changes `bicycles` when a `ServiceFacilitySet` says something of them.
    fn facility_set(&mut self, bicycles: &mut Option<bool>) -> Result<(), LoadError> {
        self.each(Tag::LuggageCarriageFacilityList, |file| {
            for facility in file.xml.text()?.split_ascii_whitespace() {
                match facility {
                    "noCycles" => *bicycles = Some(false),
                    _ if facility.starts_with("cyclesAllowed") => *bicycles = Some(true),
                    _ => {}
                }
            }
            Ok(())
        })
    }

    fn line(&mut self) -> Result<(), LoadError> {
        let (id, version) = self.key();
        let mut line = Line {
            route_type: route_type(""),
            ..Line::default()
        };
        let mut short_name = None;
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::Name => line.name = self.text()?,
                Tag::PublicCode => line.code = self.text()?,
                Tag::ShortName => short_name = self.text()?,
                Tag::TransportMode => line.route_type = route_type(self.xml.text()?),
                Tag::AuthorityRef => line.authority = self.reference(),
                Tag::RepresentedByGroupRef => line.group = self.reference(),
                Tag::OperatorRef => line.operator = self.reference(),
                Tag::facilities => line.facilities = self.facilities()?,
                Tag::additionalOperators => self.each(Tag::OperatorRef, |file| {
                    line.operator = line.operator.take().or(file.reference());
                    Ok(())
                })?,
                Tag::Presentation => {
                    let depth = self.xml.depth();
                    while let Some(tag) = self.xml.child(depth)? {
                        match tag {
                            Tag::Colour => line.color = parse_color(self.xml.text()?),
                            Tag::TextColour => line.text_color = parse_color(self.xml.text()?),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        line.code = line.code.or(short_name);
        put(&mut self.records.lines, id, version, line);
        Ok(())
    }

    fn route(&mut self) -> Result<(), LoadError> {
        let (id, version) = self.key();
        let mut route = Route::default();
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::LineRef => route.line = self.reference(),
                Tag::DirectionType => route.direction = self.direction()?,
                _ => {}
            }
        }
        put(&mut self.records.routes, id, version, route);
        Ok(())
    }

    fn destination_display(&mut self) -> Result<(), LoadError> {
        let (id, version) = self.key();
        let (mut front_text, mut name) = (None, None);
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::FrontText => front_text = self.text()?,
                Tag::Name => name = self.text()?,
                _ => {}
            }
        }
        if let Some(text) = front_text.or(name) {
            put(&mut self.records.displays, id, version, text);
        }
        Ok(())
    }

    fn place(&mut self, kind: Tag, parent: Option<String>) -> Result<(), LoadError> {
        let (id, version) = self.key();
        let mut place = Place {
            parent,
            ..Place::default()
        };
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::Name => place.name = self.text()?,
                Tag::PublicCode => place.code = self.text()?,
                Tag::Location => place.location = self.location()?,
                Tag::Centroid => self.each(Tag::Location, |file| {
                    place.location = file.location()?;
                    Ok(())
                })?,
                Tag::quays => {
                    self.each(Tag::Quay, |file| file.place(Tag::Quay, Some(id.clone())))?
                }
                _ => {}
            }
        }
        let table = match kind {
            Tag::StopPlace => &mut self.records.stop_places,
            Tag::Quay => &mut self.records.quays,
            _ => &mut self.records.stop_points,
        };
        put(table, id, version, place);
        Ok(())
    }

    fn location(&mut self) -> Result<Option<[f64; 2]>, LoadError> {
        let (mut lon, mut lat) = (None, None);
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::Longitude => lon = self.xml.text()?.parse().ok(),
                Tag::Latitude => lat = self.xml.text()?.parse().ok(),
                _ => {}
            }
        }
        Ok(lon.zip(lat).map(|(lon, lat)| [lon, lat]).filter(is_wgs84))
    }

    fn stop_assignment(&mut self) -> Result<(), LoadError> {
        let version = self.xml.version;
        let mut stop_point = None;
        let mut assignment = Assignment::default();
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::ScheduledStopPointRef => stop_point = self.reference(),
                Tag::QuayRef => assignment.quay = self.reference(),
                Tag::StopPlaceRef => assignment.stop_place = self.reference(),
                _ => {}
            }
        }
        if let Some(id) = stop_point {
            put(&mut self.records.assignments, id, version, assignment);
        }
        Ok(())
    }

    fn service_link(&mut self) -> Result<(), LoadError> {
        let (id, version) = self.key();
        let mut link = Link::default();
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::FromPointRef => link.from = std::mem::take(&mut self.xml.reference),
                Tag::ToPointRef => link.to = std::mem::take(&mut self.xml.reference),
                Tag::LineString => link.points = self.line_string()?,
                Tag::projections => self.each(Tag::LinkSequenceProjection, |file| {
                    file.each(Tag::LineString, |file| {
                        link.points = file.line_string()?;
                        Ok(())
                    })
                })?,
                _ => {}
            }
        }
        if !link.points.iter().all(is_wgs84) {
            link.points = Vec::new();
            self.records
                .skip("ServiceLink: geometry that is not in WGS84 degrees");
        }
        put(&mut self.records.links, id, version, link);
        Ok(())
    }

    /// `posList` or a list of `pos`, latitude first.
    fn line_string(&mut self) -> Result<Vec<[f64; 2]>, LoadError> {
        let mut points = Vec::new();
        let dimension = self.xml.dimension;
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            if matches!(tag, Tag::pos | Tag::posList) {
                let dimension = self.xml.dimension.max(dimension).max(2);
                let numbers = self.xml.text()?.split_ascii_whitespace();
                let numbers: Vec<f64> = numbers.map(|n| n.parse().unwrap_or(f64::NAN)).collect();
                points.extend(numbers.chunks_exact(dimension).map(|p| [p[1], p[0]]));
            }
        }
        Ok(points)
    }

    fn journey_pattern(&mut self) -> Result<(), LoadError> {
        let (id, version) = self.key();
        let mut pattern = Pattern::default();
        // Some files list the points by id, so "10" comes before "2".
        let mut points: Vec<(u32, PatternPoint)> = Vec::new();
        let mut links: Vec<(u32, String)> = Vec::new();
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::RouteRef => pattern.route = self.reference(),
                Tag::RouteView => pattern.line = self.line_ref()?,
                Tag::DirectionType => pattern.direction = self.direction()?,
                Tag::DestinationDisplayRef => pattern.display = self.reference(),
                Tag::pointsInSequence => self.each(Tag::StopPointInJourneyPattern, |file| {
                    points.push((file.xml.order, file.pattern_point()?));
                    Ok(())
                })?,
                Tag::linksInSequence => self.each(Tag::ServiceLinkInJourneyPattern, |file| {
                    let order = file.xml.order;
                    file.each(Tag::ServiceLinkRef, |file| {
                        links.push((order, std::mem::take(&mut file.xml.reference)));
                        Ok(())
                    })
                })?,
                _ => {}
            }
        }
        points.sort_by_key(|(order, _)| *order);
        links.sort_by_key(|(order, _)| *order);
        pattern.points = points.into_iter().map(|(_, point)| point).collect();
        pattern.links = links.into_iter().map(|(_, link)| link).collect();
        put(&mut self.records.patterns, id, version, pattern);
        Ok(())
    }

    fn pattern_point(&mut self) -> Result<PatternPoint, LoadError> {
        let mut point = PatternPoint {
            id: self.key().0,
            ..PatternPoint::default()
        };
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::ScheduledStopPointRef => {
                    point.stop_point = std::mem::take(&mut self.xml.reference);
                }
                Tag::ForBoarding => point.no_boarding = !self.is_true()?,
                Tag::ForAlighting => point.no_alighting = !self.is_true()?,
                Tag::DestinationDisplayRef => point.display = self.reference(),
                Tag::OnwardServiceLinkRef => point.onward_link = self.reference(),
                _ => {}
            }
        }
        Ok(point)
    }

    /// The `LineRef` inside a `RouteView` or `FlexibleLineView`.
    fn line_ref(&mut self) -> Result<Option<String>, LoadError> {
        let mut line = None;
        self.each(Tag::LineRef, |file| {
            line = file.reference();
            Ok(())
        })?;
        Ok(line)
    }

    fn day_type(&mut self) -> Result<(), LoadError> {
        let (id, version) = self.key();
        // Every day unless it says otherwise.
        let mut weekdays: Option<[bool; 7]> = None;
        let mut not_every_week = false;
        self.each(Tag::properties, |file| {
            file.each(Tag::PropertyOfDay, |file| {
                // What one property says holds together; one property is enough.
                let mut days: Option<[bool; 7]> = None;
                let depth = file.xml.depth();
                while let Some(tag) = file.xml.child(depth)? {
                    match tag {
                        Tag::DaysOfWeek => {
                            for name in file.text()?.iter().flat_map(|s| s.split_ascii_whitespace())
                            {
                                let named = days_of_week(name).unwrap_or_else(|| {
                                    file.records.skip("DayType: unknown DaysOfWeek");
                                    [false; 7]
                                });
                                days = Some(either(days, named));
                            }
                        }
                        // Which days are holidays is not in the file: weekdays that are no
                        // holidays stay, of the holidays only the assigned single days.
                        Tag::HolidayTypes => {
                            let on_weekdays = match file.xml.text()? {
                                "" | "AnyDay" => continue,
                                "WorkingDay" | "SchoolDay" | "NotHoliday" => true,
                                _ => false,
                            };
                            file.records.skip("DayType: HolidayTypes are not supported");
                            days = days.filter(|_| on_weekdays).or(Some([false; 7]));
                        }
                        Tag::WeeksOfMonth | Tag::Seasons
                            if matches!(file.xml.text()?, "EveryWeek" | "Perennially") => {}
                        Tag::WeeksOfMonth
                        | Tag::Seasons
                        | Tag::MonthOfYear
                        | Tag::DayOfMonth
                        | Tag::DayOfYear => {
                            file.records
                                .skip("DayType: days of a month or year are not supported");
                            not_every_week = true;
                        }
                        _ => {}
                    }
                }
                if let Some(days) = days {
                    weekdays = Some(either(weekdays, days));
                }
                Ok(())
            })
        })?;
        let weekdays = match weekdays {
            _ if not_every_week => [false; 7],
            named => named.unwrap_or([true; 7]),
        };
        put(&mut self.records.day_types, id, version, weekdays);
        Ok(())
    }

    fn operating_period(&mut self) -> Result<(), LoadError> {
        let (id, version) = self.key();
        let (mut from, mut to, mut bits) = (None, None, None);
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::FromDate => from = self.date()?,
                Tag::ToDate => to = self.date()?,
                Tag::FromOperatingDayRef => from = self.reference().map(Day::OperatingDay),
                Tag::ToOperatingDayRef => to = self.reference().map(Day::OperatingDay),
                Tag::ValidDayBits => {
                    bits = Some(self.xml.text()?.bytes().map(|b| b == b'1').collect());
                }
                _ => {}
            }
        }
        match from.zip(to) {
            Some((from, to)) => {
                let period = Period { from, to, bits };
                put(&mut self.records.periods, id, version, period);
            }
            None => self.records.skip("OperatingPeriod: no start or no end"),
        }
        Ok(())
    }

    fn operating_day(&mut self) -> Result<(), LoadError> {
        let (id, version) = self.key();
        self.each(Tag::CalendarDate, |file| {
            if let Some(Day::Date(date)) = file.date()? {
                put(&mut file.records.operating_days, id.clone(), version, date);
            }
            Ok(())
        })
    }

    fn day_type_assignment(&mut self) -> Result<(), LoadError> {
        let (id, version) = self.key();
        let (mut day_type, mut dates, mut is_available) = (None, None, true);
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::DayTypeRef => day_type = self.reference(),
                Tag::OperatingPeriodRef | Tag::UicOperatingPeriodRef => {
                    dates = self.reference().map(Dates::Period);
                }
                Tag::OperatingDayRef => {
                    dates = self
                        .reference()
                        .map(|day| Dates::Day(Day::OperatingDay(day)));
                }
                Tag::Date => dates = self.date()?.map(Dates::Day),
                Tag::isAvailable => is_available = self.is_true()?,
                _ => {}
            }
        }
        match day_type.zip(dates) {
            Some((day_type, dates)) => {
                self.records.day_type_assignments.push(DayTypeAssignment {
                    id,
                    version,
                    day_type,
                    dates,
                    is_available,
                });
            }
            None => self
                .records
                .skip("DayTypeAssignment: no day type or no date"),
        }
        Ok(())
    }

    fn service_journey(&mut self) -> Result<(), LoadError> {
        let (id, version) = self.key();
        let mut journey = Journey::default();
        let mut points = String::new();
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::JourneyPatternRef | Tag::ServiceJourneyPatternRef => {
                    journey.pattern = std::mem::take(&mut self.xml.reference);
                }
                Tag::LineRef => journey.line = self.reference(),
                Tag::FlexibleLineView => journey.line = self.line_ref()?,
                Tag::DirectionType => journey.direction = self.direction()?,
                Tag::DestinationDisplayRef => journey.display = self.reference(),
                Tag::PublicCode => journey.public_code = self.text()?,
                Tag::PrivateCode | Tag::Name => {
                    let is_number = |s: &String| s.bytes().all(|b| b.is_ascii_digit());
                    journey.number = self.text()?.filter(is_number).or(journey.number);
                }
                Tag::ServiceAlteration => journey.is_cancelled = !runs(self.xml.text()?),
                Tag::facilities => journey.facilities = self.facilities()?,
                Tag::dayTypes => self.each(Tag::DayTypeRef, |file| {
                    journey.day_types.extend(file.reference());
                    Ok(())
                })?,
                Tag::passingTimes => self.each(Tag::TimetabledPassingTime, |file| {
                    journey.times.push(file.passing_time(&mut points)?);
                    points.push('\n');
                    Ok(())
                })?,
                _ => {}
            }
        }
        journey.points = match self.point_lists.get(points.as_str()) {
            Some(list) => list.clone(),
            None => {
                let list: Arc<str> = points.into();
                self.point_lists.insert(list.clone());
                list
            }
        };
        journey.times.shrink_to_fit();
        self.records.put_journey(id, version, journey);
        Ok(())
    }

    /// Arrival and departure, each standing in for the other when it is
    /// missing. Adds the id of the pattern point to `points`.
    fn passing_time(&mut self, points: &mut String) -> Result<Option<(i32, i32)>, LoadError> {
        let (mut arrival, mut departure) = (None, None);
        let (mut arrival_offset, mut departure_offset) = (Some(0), Some(0));
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::StopPointInJourneyPatternRef | Tag::PointInJourneyPatternRef => {
                    points.push_str(&self.xml.reference);
                }
                Tag::ArrivalTime => arrival = self.time()?,
                Tag::ArrivalDayOffset => arrival_offset = self.day_offset()?,
                Tag::DepartureTime => departure = self.time()?,
                Tag::DepartureDayOffset => departure_offset = self.day_offset()?,
                _ => {}
            }
        }
        let arrival = arrival.zip(arrival_offset).map(|(t, offset)| t + offset);
        let departure = departure
            .zip(departure_offset)
            .map(|(t, offset)| t + offset);
        Ok(arrival.or(departure).zip(departure.or(arrival)))
    }

    fn dated_service_journey(&mut self) -> Result<(), LoadError> {
        let (mut journey, mut day, mut is_running) = (None, None, true);
        let depth = self.xml.depth();
        while let Some(tag) = self.xml.child(depth)? {
            match tag {
                Tag::ServiceJourneyRef => journey = self.reference(),
                Tag::OperatingDayRef => {
                    day = match self.day_numbers.get(&self.xml.reference) {
                        Some(&number) => Some(number),
                        None => {
                            let number = self.dated.days.len() as u32;
                            self.dated.days.push(self.xml.reference.clone());
                            self.day_numbers.insert(self.xml.reference.clone(), number);
                            Some(number)
                        }
                    };
                }
                Tag::ServiceAlteration => is_running = runs(self.xml.text()?),
                _ => {}
            }
        }
        match journey.zip(day) {
            Some((journey, day)) => {
                let runs = self.dated.runs.entry(journey).or_default();
                runs.push((day, is_running));
            }
            None => self
                .records
                .skip("DatedServiceJourney: no journey or no day"),
        }
        Ok(())
    }
}

/// `ServiceAlteration`: a replaced journey does not run, another one does.
fn runs(alteration: &str) -> bool {
    !matches!(alteration, "cancellation" | "replaced")
}

fn is_wgs84([lon, lat]: &[f64; 2]) -> bool {
    lon.abs() <= 180.0 && lat.abs() <= 90.0
}

/// GTFS `route_type` of a `TransportMode`; like an unknown one, a missing
/// mode is a bus.
fn route_type(mode: &str) -> i32 {
    match mode {
        "tram" => 0,
        "metro" | "urbanRail" => 1,
        "rail" | "intercityRail" => 2,
        "water" | "ferry" => 4,
        "cableway" => 6,
        "funicular" => 7,
        "trolleyBus" => 11,
        "coach" => 200,
        "air" => 1100,
        "taxi" => 1500,
        _ => 3,
    }
}

fn either(days: Option<[bool; 7]>, more: [bool; 7]) -> [bool; 7] {
    let days = days.unwrap_or_default();
    std::array::from_fn(|i| days[i] || more[i])
}

/// Weekdays of one `DaysOfWeek` value, Monday first; `None` when it is unknown.
fn days_of_week(name: &str) -> Option<[bool; 7]> {
    let day = |n: usize| std::array::from_fn(|i| i == n);
    Some(match name {
        "Monday" => day(0),
        "Tuesday" => day(1),
        "Wednesday" => day(2),
        "Thursday" => day(3),
        "Friday" => day(4),
        "Saturday" => day(5),
        "Sunday" => day(6),
        "Weekdays" => std::array::from_fn(|i| i < 5),
        "Weekend" => std::array::from_fn(|i| i >= 5),
        "Everyday" => [true; 7],
        "none" => [false; 7],
        _ => return None,
    })
}
