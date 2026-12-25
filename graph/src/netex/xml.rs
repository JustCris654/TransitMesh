//! A pull reader over one NeTEx file: walks the children of an element one
//! by one and skips what the caller does not read, so no tree is built.

use std::io::BufRead;

use quick_xml::{
    encoding::EncodingError, escape::resolve_predefined_entity, events::Event, Reader, XmlVersion,
};

use crate::gtfs::{load_error, LoadError};

macro_rules! tags {
    ($($name:ident)*) => {
        /// The element names the reader knows, without namespace prefix.
        #[allow(non_camel_case_types)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Tag {
            $($name,)*
            Other,
        }

        impl Tag {
            fn of(name: &[u8]) -> Tag {
                $(if name == stringify!($name).as_bytes() {
                    return Tag::$name;
                })*
                Tag::Other
            }
        }
    };
}

// The elements that a timetable repeats most come first.
tags! {
    TimetabledPassingTime StopPointInJourneyPatternRef PointInJourneyPatternRef
    ArrivalTime ArrivalDayOffset DepartureTime DepartureDayOffset
    DatedServiceJourney ServiceJourneyRef OperatingDayRef ServiceAlteration
    ServiceJourney passingTimes dayTypes DayTypeRef LineRef DirectionType Name PublicCode
    PrivateCode JourneyPatternRef ServiceJourneyPatternRef FlexibleLineView DestinationDisplayRef
    JourneyPattern ServiceJourneyPattern RouteRef RouteView pointsInSequence linksInSequence
    StopPointInJourneyPattern ScheduledStopPointRef ForBoarding ForAlighting OnwardServiceLinkRef
    ServiceLinkInJourneyPattern ServiceLinkRef
    ServiceLink FromPointRef ToPointRef projections LinkSequenceProjection LineString pos posList
    ScheduledStopPoint PassengerStopAssignment QuayRef StopPlaceRef StopPlace quays Quay
    Location Centroid Longitude Latitude
    Line ShortName TransportMode OperatorRef AuthorityRef additionalOperators
    facilities ServiceFacilitySetRef ServiceFacilitySet LuggageCarriageFacilityList
    RepresentedByGroupRef Presentation Colour TextColour Route DestinationDisplay FrontText
    Network groupsOfLines GroupOfLines Operator Authority ContactDetails Url
    DayType properties PropertyOfDay DaysOfWeek HolidayTypes
    WeeksOfMonth MonthOfYear DayOfMonth DayOfYear Seasons DayTypeAssignment OperatingPeriodRef
    UicOperatingPeriodRef Date isAvailable OperatingPeriod UicOperatingPeriod FromDate ToDate
    FromOperatingDayRef ToOperatingDayRef ValidDayBits OperatingDay CalendarDate
    TemplateServiceJourney FrameDefaults DefaultLocale TimeZone DefaultLanguage PublicationDelivery
}

/// Far more than a timetable needs. The reader of a file calls itself for
/// frames inside frames, so a file must not choose how deep that goes.
const MAX_DEPTH: u32 = 100;

/// Whether a file starts as XML in UTF-16, which the reader cannot decode.
pub fn is_utf16(start: &[u8]) -> bool {
    let xml: [&[u8]; 4] = [b"\xff\xfe<\0", b"\xfe\xff\0<", b"<\0", b"\0<"];
    xml.iter().any(|xml| start.starts_with(xml))
}

pub struct Xml<R> {
    reader: Reader<R>,
    buffer: Vec<u8>,
    /// Number of open elements.
    depth: u32,
    text: String,
    /// Attributes of the element that [`Xml::child`] returned last, empty or 0
    /// when it has none.
    pub id: String,
    pub reference: String,
    pub version: u64,
    pub order: u32,
    /// `srsDimension`: numbers per point of a geometry.
    pub dimension: usize,
}

impl<R: BufRead> Xml<R> {
    pub fn new(input: R) -> Xml<R> {
        let mut reader = Reader::from_reader(input);
        reader.config_mut().expand_empty_elements = true;
        Xml {
            reader,
            buffer: Vec::new(),
            depth: 0,
            text: String::new(),
            id: String::new(),
            reference: String::new(),
            version: 0,
            order: 0,
            dimension: 0,
        }
    }

    pub fn depth(&self) -> u32 {
        self.depth
    }

    /// Opens the next child of the element at `parent` (its [`Xml::depth`]),
    /// skipping whatever is left of the child before it. `None`: the parent
    /// is closed.
    pub fn child(&mut self, parent: u32) -> Result<Option<Tag>, LoadError> {
        loop {
            self.buffer.clear();
            let event = self.reader.read_event_into(&mut self.buffer);
            let invalid = |e| invalid_xml(&self.reader, e);
            match event.map_err(invalid)? {
                Event::Start(start) => {
                    self.depth += 1;
                    if self.depth > MAX_DEPTH {
                        return Err(load_error("the XML is nested too deeply"));
                    }
                    if self.depth == parent + 1 {
                        let tag = Tag::of(start.local_name().as_ref());
                        self.id.clear();
                        self.reference.clear();
                        self.version = 0;
                        self.order = 0;
                        self.dimension = 0;
                        let decoder = self.reader.decoder();
                        for attribute in start.attributes().with_checks(false) {
                            let attribute = attribute.map_err(|e| invalid(e.into()))?;
                            let value = || {
                                attribute
                                    .decoded_and_normalized_value(XmlVersion::Implicit1_0, decoder)
                                    .map_err(invalid)
                            };
                            match attribute.key.as_ref() {
                                b"id" => self.id.push_str(&value()?),
                                b"ref" => self.reference.push_str(&value()?),
                                b"version" => self.version = value()?.parse().unwrap_or(0),
                                b"order" => self.order = value()?.parse().unwrap_or(0),
                                b"srsDimension" => {
                                    self.dimension = value()?.parse().unwrap_or(0);
                                }
                                _ => {}
                            }
                        }
                        return Ok(Some(tag));
                    }
                }
                Event::End(_) => {
                    self.depth -= 1;
                    if self.depth < parent {
                        return Ok(None);
                    }
                }
                Event::Eof if self.depth == 0 => return Ok(None),
                Event::Eof => return Err(load_error("the XML ends early")),
                _ => {}
            }
        }
    }

    /// The trimmed text of the element that [`Xml::child`] opened, with the
    /// text of its descendants.
    pub fn text(&mut self) -> Result<&str, LoadError> {
        let element = self.depth;
        self.text.clear();
        while self.depth >= element {
            self.buffer.clear();
            let event = self.reader.read_event_into(&mut self.buffer);
            let invalid = |e| invalid_xml(&self.reader, e);
            let invalid_text = |e: EncodingError| invalid(e.into());
            match event.map_err(invalid)? {
                Event::Start(_) => self.depth += 1,
                Event::End(_) => self.depth -= 1,
                Event::Text(text) => self.text.push_str(&text.decode().map_err(invalid_text)?),
                Event::CData(text) => self.text.push_str(&text.decode().map_err(invalid_text)?),
                Event::GeneralRef(entity) => match entity.resolve_char_ref() {
                    Ok(Some(c)) => self.text.push(c),
                    _ => {
                        let name = entity.decode().map_err(invalid_text)?;
                        let text = resolve_predefined_entity(&name)
                            .ok_or_else(|| load_error(format!("unknown XML entity &{name};")))?;
                        self.text.push_str(text);
                    }
                },
                Event::Eof => return Err(load_error("the XML ends early")),
                _ => {}
            }
        }
        Ok(self.text.trim())
    }
}

fn invalid_xml<R>(reader: &Reader<R>, error: quick_xml::Error) -> LoadError {
    let position = reader.buffer_position();
    load_error(format!("invalid XML before byte {position}: {error}"))
}
