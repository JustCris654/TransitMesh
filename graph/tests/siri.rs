//! SIRI documents on the ids of `tests/fixtures/tiny`, read as the answers of a
//! server one after the other.

mod common;

use chrono::DateTime;
use common::*;
use tm_graph::realtime::{
    siri::{Index, Siri},
    AlertTarget, CallUpdate, Effect, Prediction, TripChange, TripRef, TripUpdate,
};
use tm_graph::Feed;

/// Wednesday, service `WK`.
const DAY: &str = "2026-12-16";

/// Unix time of a time of day on [`DAY`] in Rome.
fn at(time: &str) -> i64 {
    let time = format!("{DAY}T{time}+01:00");
    DateTime::parse_from_rfc3339(&time).unwrap().timestamp()
}

fn delivery(kind: &str, items: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
        <s:Siri xmlns:s="http://www.siri.org.uk/siri" version="2.0"><s:ServiceDelivery>
          <s:MoreData>false</s:MoreData>
          <s:{kind}Delivery version="2.0">{items}</s:{kind}Delivery>
        </s:ServiceDelivery></s:Siri>"#
    )
}

fn timetable(journeys: &str) -> String {
    let frame = format!("<EstimatedJourneyVersionFrame>{journeys}</EstimatedJourneyVersionFrame>");
    delivery("EstimatedTimetable", &frame)
}

/// A journey named by a trip id, recorded at 07:`minute`.
fn journey(trip: &str, minute: u8, rest: &str) -> String {
    format!(
        "<EstimatedVehicleJourney>
           <RecordedAtTime>{DAY}T07:{minute:02}:00+01:00</RecordedAtTime>
           <LineRef>R1</LineRef>
           <FramedVehicleJourneyRef>
             <DataFrameRef>{DAY}</DataFrameRef>
             <DatedVehicleJourneyRef>{trip}</DatedVehicleJourneyRef>
           </FramedVehicleJourneyRef>{rest}
         </EstimatedVehicleJourney>"
    )
}

/// R1_0800 leaves B, planned at 08:10, at `expected`.
fn at_bravo(expected: &str) -> String {
    format!(
        "<EstimatedCalls><EstimatedCall><StopPointRef>B</StopPointRef><Order>2</Order>
           <AimedDepartureTime>{DAY}T08:10:00+01:00</AimedDepartureTime>
           <ExpectedDepartureTime>{DAY}T{expected}+01:00</ExpectedDepartureTime>
         </EstimatedCall></EstimatedCalls>"
    )
}

fn run(trip: &str) -> TripRef {
    TripRef {
        trip_id: Some(trip.into()),
        start_date: Some(DAY.parse().unwrap()),
        is_date_exact: true,
        ..TripRef::default()
    }
}

/// A run of which only the date was given, without any time.
fn dated(trip: &str) -> TripRef {
    TripRef {
        is_date_exact: false,
        ..run(trip)
    }
}

/// `stop`: with the `stop_sequence`, if the run is in the timetable.
fn call(stop: (Option<u32>, &str), arrival: Option<&str>, departure: Option<&str>) -> CallUpdate {
    let time = |time: Option<&str>| time.map(|t| Prediction::At(at(t)));
    CallUpdate {
        stop_sequence: stop.0,
        stop_id: Some(stop.1.into()),
        arrival: time(arrival),
        departure: time(departure),
        ..CallUpdate::default()
    }
}

struct Server {
    feed: Feed,
    index: Index,
    siri: Siri,
}

impl Server {
    /// `query`: `""`, or `"?requestorId="` for a server that sends changes.
    fn new(query: &str) -> Server {
        let feed = load_fixture();
        Server {
            index: Index::new(&feed),
            siri: Siri::new(format!("http://siri.example/lite{query}").parse().unwrap()),
            feed,
        }
    }

    fn sends(&mut self, body: &str, time: &str) -> Result<bool, String> {
        let Server { feed, index, siri } = self;
        siri.read(feed, index, body.as_bytes(), at(time))
    }

    fn trips(&mut self, time: &str) -> Vec<TripUpdate> {
        self.siri.snapshot(at(time)).trips
    }
}

#[test]
fn a_timetable_with_every_kind_of_change() {
    let late = journey(
        "R1_0800",
        55,
        &format!(
            "<Cancellation>false</Cancellation>
             <RecordedCalls><RecordedCall><StopPointRef>A</StopPointRef><Order>1</Order>
               <AimedDepartureTime>{DAY}T08:00:00+01:00</AimedDepartureTime>
               <ExpectedDepartureTime>{DAY}T08:01:00+01:00</ExpectedDepartureTime>
               <ActualDepartureTime>{DAY}T08:02:00+01:00</ActualDepartureTime>
             </RecordedCall></RecordedCalls>
             <EstimatedCalls><EstimatedCall><StopPointRef>C</StopPointRef><Order>3</Order>
               <AimedArrivalTime>{DAY}T08:20:00+01:00</AimedArrivalTime>
               <ExpectedArrivalTime>{DAY}T07:25:30Z</ExpectedArrivalTime>
             </EstimatedCall><EstimatedCall><StopPointRef>B</StopPointRef><Order>2</Order>
               <Cancellation>true</Cancellation>
             </EstimatedCall></EstimatedCalls>"
        ),
    );
    // The ids of a NeTEx data set with the same codes, and a version.
    let cancelled = journey(
        "XY:ServiceJourney:R1_0805_SLOW:7",
        55,
        "<Cancellation>true</Cancellation>",
    );
    // An id that only its server knows, local times and the number of the line.
    let foreign = format!(
        "<EstimatedVehicleJourney><LineRef>1</LineRef>
           <DatedVehicleJourneyRef>8842</DatedVehicleJourneyRef><EstimatedCalls>
             <EstimatedCall><StopPointRef>XY:Quay:A</StopPointRef>
               <AimedDepartureTime>{DAY}T08:10:00</AimedDepartureTime>
               <ExpectedDepartureTime>{DAY}T08:14:00</ExpectedDepartureTime></EstimatedCall>
             <EstimatedCall><StopPointRef>XY:Quay:B</StopPointRef>
               <AimedArrivalTime>{DAY}T08:15:00</AimedArrivalTime></EstimatedCall>
             <EstimatedCall><StopPointRef>XY:Quay:other</StopPointRef>
               <AimedArrivalTime>{DAY}T08:25:00</AimedArrivalTime>
               <ExpectedArrivalTime>{DAY}T08:30:00</ExpectedArrivalTime></EstimatedCall>
         </EstimatedCalls></EstimatedVehicleJourney>"
    );
    // The replaced journey in it is not the extra one.
    let extra = format!(
        "<EstimatedVehicleJourney><LineRef>R1</LineRef><DirectionRef>0</DirectionRef>
           <EstimatedVehicleJourneyCode>BUS1</EstimatedVehicleJourneyCode>
           <ExtraJourney>true</ExtraJourney><VehicleJourneyRef>R1_0900</VehicleJourneyRef>
           <EstimatedCalls>
             <EstimatedCall><StopPointRef>A</StopPointRef>
               <AimedDepartureTime>{DAY}T09:05:00+01:00</AimedDepartureTime></EstimatedCall>
             <EstimatedCall><StopPointRef>C</StopPointRef>
               <AimedArrivalTime>{DAY}T09:30:00+01:00</AimedArrivalTime>
               <ExpectedArrivalTime>{DAY}T09:31:00+01:00</ExpectedArrivalTime></EstimatedCall>
         </EstimatedCalls></EstimatedVehicleJourney>"
    );
    let unknown = journey("nobody", 55, &at_bravo("08:11:00")).replace("R1<", "Z9<");

    let mut server = Server::new("");
    let body = timetable(&[late, cancelled, foreign, extra, unknown].concat());
    assert_eq!(server.sends(&body, "07:56:00"), Ok(false));
    let skipped = CallUpdate {
        skipped: true,
        ..call((Some(2), "B"), None, None)
    };
    let expected = [
        TripUpdate {
            trip: TripRef {
                route_id: Some("R1".into()),
                direction_id: Some(0),
                is_date_exact: false,
                ..run("BUS1")
            },
            change: TripChange::Added,
            calls: vec![
                call((None, "A"), None, Some("09:05:00")),
                call((None, "C"), Some("09:31:00"), None),
            ],
        },
        TripUpdate {
            trip: run("R1_0800"),
            change: TripChange::Updated,
            calls: vec![
                call((Some(1), "A"), None, Some("08:02:00")),
                skipped,
                call((Some(3), "C"), Some("08:25:30"), None),
            ],
        },
        TripUpdate {
            trip: dated("R1_0805_SLOW"),
            change: TripChange::Canceled,
            calls: vec![],
        },
        TripUpdate {
            trip: run("R1_0810_FAST"),
            change: TripChange::Updated,
            calls: vec![
                call((Some(1), "A"), None, Some("08:14:00")),
                call((Some(3), "C"), Some("08:30:00"), None),
            ],
        },
    ];
    assert_eq!(server.trips("07:56:00"), expected);
}

#[test]
fn changes_add_up_until_the_journeys_are_over() {
    let mut server = Server::new("?requestorId=me&maxSize=9");
    let first = timetable(
        &[
            journey("R1_0800", 50, &at_bravo("08:12:00")),
            journey("R1_0900", 50, "<Cancellation>true</Cancellation>"),
        ]
        .concat(),
    );
    server.sends(&first, "07:51:00").unwrap();
    let second = timetable(&journey("R1_0800", 52, &at_bravo("08:15:00")));
    server.sends(&second, "07:53:00").unwrap();
    // A document from before the last one, an error page and half a document.
    let late = timetable(&journey("R1_0800", 51, &at_bravo("08:13:00")));
    server.sends(&late, "07:53:00").unwrap();
    assert!(server.sends("<html></html>", "07:53:00").is_err());
    assert!(server.sends(&first[..900], "07:53:00").is_err());

    let trips = server.trips("07:53:00");
    let changes: Vec<_> = trips.iter().map(|t| (&t.trip, t.change)).collect();
    let (delayed, cancelled) = (run("R1_0800"), dated("R1_0900"));
    assert_eq!(
        changes,
        [
            (&delayed, TripChange::Updated),
            (&cancelled, TripChange::Canceled)
        ]
    );
    assert_eq!(
        trips[0].calls,
        [call((Some(2), "B"), None, Some("08:15:00"))]
    );

    // R1_0800 ends at 08:20, R1_0900 at 09:20; each is kept for half an hour.
    assert_eq!(server.trips("08:49:00").len(), 2);
    assert_eq!(server.trips("08:51:00").len(), 1);
    assert_eq!(server.trips("09:51:00"), []);

    // An answer got lost: the next one is whole and may come in parts.
    let old_uri = server.siri.uri().to_string();
    assert!(!old_uri.contains("=me&") && old_uri.ends_with("&maxSize=9"));
    server.sends(&first, "07:54:00").unwrap();
    server.siri.restart();
    assert_ne!(server.siri.uri().to_string(), old_uri);
    let part = second.replace("<s:MoreData>false", "<s:MoreData>true");
    assert_eq!(server.sends(&part, "07:55:00"), Ok(true));
    assert_eq!(server.trips("07:55:00").len(), 1);

    // Every answer of a server that does not know its clients is whole.
    let mut server = Server::new("");
    server.sends(&first, "07:51:00").unwrap();
    server.sends(&second, "07:53:00").unwrap();
    assert_eq!(server.trips("07:53:00").len(), 1);
    assert!(server.sends(&part, "07:53:00").is_err());
}

#[test]
fn vehicles_in_json_on_a_journey_known_from_its_timetable() {
    let mut server = Server::new("");
    let journey = timetable(&journey("8842", 55, &at_bravo("08:12:00")));
    server.sends(&journey, "07:56:00").unwrap();
    let vehicle = |vehicle: &str, line: &str, journey: &str| {
        format!(
            r#"{{"RecordedAtTime": "{DAY}T08:05:00+01:00",
                 "ValidUntilTime": "{DAY}T08:15:00+01:00",
                 "MonitoredVehicleJourney": {{
                   "LineRef": {{"value": "{line}"}},
                   "FramedVehicleJourneyRef": {{
                     "DataFrameRef": "{DAY}", "DatedVehicleJourneyRef": "{journey}"}},
                   "VehicleLocation": {{"Longitude": 12.235, "Latitude": "45.486"}},
                   "Bearing": "90", "VehicleRef": "{vehicle}",
                   "MonitoredCall": {{"StopPointRef": "B"}}}}}}"#
        )
    };
    let body = format!(
        r#"{{"Siri": {{"ServiceDelivery": {{"VehicleMonitoringDelivery": [
             {{"VehicleActivity": [{}, {}, {}]}}]}}}}}}"#,
        vehicle("12", "1", "8842"),
        vehicle("13", "X9", "9999"),
        vehicle("14", "Z9", "9998"),
    );
    server.sends(&body, "08:05:10").unwrap();
    let vehicles = server.siri.snapshot(at("08:05:10")).vehicles;
    let ids: Vec<&str> = vehicles.iter().map(|v| v.vehicle_id.as_str()).collect();
    assert_eq!(ids, ["12", "13"], "14 is on a line of another feed");
    assert_eq!(vehicles[0].trip, Some(run("R1_0800")));
    assert_eq!((vehicles[0].lat, vehicles[0].lon), (45.486, 12.235));
    assert_eq!(vehicles[0].bearing, Some(90.0));
    assert_eq!(vehicles[0].stop_id.as_deref(), Some("B"));
    assert_eq!(vehicles[0].measured_at, at("08:05:00"));
    let on_line = vehicles[1].trip.as_ref().unwrap();
    assert_eq!(on_line.route_id.as_deref(), Some("X9"));
    assert_eq!(on_line.trip_id.as_deref(), Some("9999"));
    assert_eq!(server.siri.snapshot(at("08:15:01")).vehicles, []);
}

#[test]
fn situations_become_alerts_on_what_they_affect() {
    let situation = |number: &str, rest: &str| {
        format!(
            "<PtSituationElement><CreationTime>{DAY}T06:00:00+01:00</CreationTime>
               <SituationNumber>{number}</SituationNumber>{rest}</PtSituationElement>"
        )
    };
    let affects_line = |line: &str, rest: &str| {
        format!(
            "<Affects><Networks><AffectedNetwork><AffectedOperator>
               <OperatorRef>XY:Operator:TA</OperatorRef></AffectedOperator><AffectedLine>
               <LineRef>{line}</LineRef>{rest}</AffectedLine>
             </AffectedNetwork></Networks></Affects>"
        )
    };
    let stops = |ids: &[&str]| {
        let stop = |id: &&str| {
            format!("<AffectedStopPoint><StopPointRef>{id}</StopPointRef></AffectedStopPoint>")
        };
        format!(
            "<StopPoints>{}</StopPoints>",
            ids.iter().map(stop).collect::<String>()
        )
    };
    let detour = situation(
        "S1",
        &format!(
            r#"<ValidityPeriod><StartTime>{DAY}T07:00:00+01:00</StartTime></ValidityPeriod>
               <Summary xml:lang="DE">Umleitung</Summary>
               <Summary xml:lang="IT">Deviazione &amp; ritardi</Summary>
               <Description xml:lang="NO">Omkjøring</Description>
               <Description xml:lang="EN"><![CDATA[Detour <b>1</b>]]></Description>
               <InfoLinks><InfoLink><Uri>https://tiny.example/s1?a=1&amp;b=2</Uri></InfoLink></InfoLinks>
               <Affects>{}</Affects><Consequences><Consequence>
                 <Condition>diverted</Condition>{}</Consequence></Consequences>"#,
            stops(&["A", "B", "C"]),
            affects_line(
                "XY:Line:R1",
                &format!(
                    "<Routes><AffectedRoute>{}</AffectedRoute></Routes>",
                    stops(&["B", "C"])
                )
            )
        ),
    );
    let closed_station = situation(
        "S2",
        &format!(
            "<ValidityPeriod><StartTime>{DAY}T07:00:00+01:00</StartTime>
               <EndTime>{DAY}T09:00:00+01:00</EndTime></ValidityPeriod>
             <Severity>severe</Severity><Summary>Station</Summary><Affects>
               <StopPlaces><AffectedStopPlace><StopPlaceRef>STA</StopPlaceRef></AffectedStopPlace>
               </StopPlaces><VehicleJourneys><AffectedVehicleJourney>
                 <FramedVehicleJourneyRef><DataFrameRef>{DAY}</DataFrameRef>
                   <DatedVehicleJourneyRef>R1_0900</DatedVehicleJourneyRef>
                 </FramedVehicleJourneyRef>{}</AffectedVehicleJourney>
               </VehicleJourneys></Affects>",
            stops(&["B"])
        ),
    );
    let elsewhere = situation(
        "S3",
        &format!("<Summary>Elsewhere</Summary>{}", affects_line("Z9", "")),
    );
    let strike = situation(
        "S4",
        &format!("<Summary>Strike</Summary>{}", affects_line("R1", ""))
            .replace("AffectedLine>", "Ignored>"),
    );
    let mut server = Server::new("?requestorId=");
    let body = [&detour, &closed_station, &elsewhere, &strike].map(String::as_str);
    let body = delivery(
        "SituationExchange",
        &format!("<Situations>{}</Situations>", body.concat()),
    );
    server.sends(&body, "07:30:00").unwrap();
    let alerts = server.siri.snapshot(at("07:30:00")).alerts;
    assert_eq!(alerts.len(), 3);
    let id = |id: &str| Some(id.to_string());
    let route_at = |stop: &str| AlertTarget {
        route_id: id("R1"),
        stop_id: id(stop),
        ..AlertTarget::default()
    };
    let detour_alert = &alerts[0];
    assert_eq!(detour_alert.alert_id, "S1");
    assert_eq!(detour_alert.header, "Deviazione & ritardi");
    assert_eq!(detour_alert.description, "Detour <b>1</b>");
    assert_eq!(
        detour_alert.url.as_deref(),
        Some("https://tiny.example/s1?a=1&b=2")
    );
    assert_eq!(detour_alert.effect, Effect::Detour);
    assert_eq!(detour_alert.active, [(Some(at("07:00:00")), None)]);
    assert_eq!(detour_alert.targets, [route_at("B"), route_at("C")]);
    assert_eq!(alerts[1].effect, Effect::SignificantDelays);
    let stop = |stop: &str| AlertTarget {
        stop_id: id(stop),
        ..AlertTarget::default()
    };
    let trip_at_b = AlertTarget {
        trip_id: id("R1_0900"),
        start_date: Some(DAY.parse().unwrap()),
        ..stop("B")
    };
    assert_eq!(alerts[1].targets, [stop("STA"), stop("A"), trip_at_b]);
    let agency = AlertTarget {
        agency_id: id("TA"),
        ..AlertTarget::default()
    };
    assert_eq!(alerts[2].targets, [agency]);

    let closed = detour.replace(
        "<ValidityPeriod>",
        "<Progress>closed</Progress><ValidityPeriod>",
    );
    let body = delivery(
        "SituationExchange",
        &format!("<Situations>{closed}</Situations>"),
    );
    server.sends(&body, "08:00:00").unwrap();
    let left = |server: &mut Server, time| server.siri.snapshot(at(time)).alerts.len();
    assert_eq!(left(&mut server, "08:00:00"), 2);
    assert_eq!(left(&mut server, "09:00:01"), 1);
}
