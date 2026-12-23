//! `tests/fixtures/tiny-netex` describes the service of `tests/fixtures/tiny`:
//! the graph must answer the same whichever of the two it loads.

mod common;

use std::{collections::BTreeMap, io::Write, path::PathBuf};

use axum::Router;
use common::*;
use serde_json::{json, Value};
use tm_graph::{app, AppState, Feed, FeedMeta};

fn netex_dir() -> PathBuf {
    fixture_dir().with_file_name("tiny-netex")
}

fn load(path: PathBuf) -> Feed {
    Feed::load(&path, FeedMeta::actv("tiny")).expect("dataset loads")
}

async fn ok(app: &Router, uri: &str, body: Option<Value>) -> Value {
    let (status, answer) = match body {
        Some(body) => post(app, uri, body).await,
        None => get(app, uri).await,
    };
    assert_eq!(status, 200, "{uri}: {answer}");
    answer
}

#[tokio::test]
async fn answers_as_the_same_service_in_gtfs() {
    let feed = load(netex_dir());
    assert_eq!(feed.stats.dropped_trips, 2, "X9_BROKEN and X9_GARBLED");
    let skipped = |reason: &str| feed.stats.skipped_rows.get(reason).copied();
    assert_eq!(skipped("ServiceJourney: unknown journey pattern"), Some(1));
    assert_eq!(skipped("ServiceJourney: unknown Line"), Some(1));
    assert_eq!(skipped("ServiceJourney: runs on no date"), Some(1));
    assert_eq!(skipped("ServiceJourney: cancelled or replaced"), Some(1));
    let (netex, gtfs) = (app(AppState::ready(feed)), fixture_app());

    let (feed, mut expected) = (
        ok(&netex, "/v1/feed", None).await,
        ok(&gtfs, "/v1/feed", None).await,
    );
    expected["feed_version"] = feed["feed_version"].clone();
    expected["counts"]["stops"] = json!(5); // without F, which no journey serves
    assert_eq!(feed, expected);

    let (stops, mut expected) = (
        ok(&netex, "/v1/stops", None).await,
        ok(&gtfs, "/v1/stops", None).await,
    );
    for field in ["stops", "stop_routes"] {
        expected[field].as_array_mut().unwrap().pop();
    }
    assert_eq!(stops, expected);
    let names: BTreeMap<String, Value> = stops["stops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|stop| {
            (
                stop["stop_id"].as_str().unwrap().into(),
                stop["name"].clone(),
            )
        })
        .collect();

    let (routes, mut expected) = (
        ok(&netex, "/v1/routes", None).await,
        ok(&gtfs, "/v1/routes", None).await,
    );
    let express = expected["routes"]
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap();
    express["route_type"] = json!(3); // 700 in the GTFS, a bus as well
    assert_eq!(routes, expected);

    let mut calendars = Vec::new();
    for app in [&netex, &gtfs] {
        let mut calendar = ok(app, "/v1/calendar?from=2026-11-15&to=2026-12-15", None).await;
        let rest = ok(app, "/v1/calendar?from=2026-12-16&to=2027-01-05", None).await;
        calendar["days"]
            .as_array_mut()
            .unwrap()
            .extend(rest["days"].as_array().unwrap().iter().cloned());
        // The days of DatedServiceJourneys have the id of a journey.
        for day in calendar["days"].as_array_mut().unwrap() {
            if day["date"] == "2026-12-20" {
                day["service_ids"] = json!([]);
            }
        }
        calendars.push(calendar);
    }
    assert_eq!(calendars[0], calendars[1]);

    // Monday, Saturday, the holiday and the day of the express.
    for date in ["2026-11-30", "2026-11-28", "2026-12-08", "2026-12-20"] {
        let body = json!({
            "stop_ids": ["A", "B", "C", "D", "E"],
            "date": date, "from_time": 0, "to_time": hm(26, 0)
        });
        let answer = ok(&netex, "/v1/patterns-by-stops", Some(body.clone())).await;
        let mut expected = ok(&gtfs, "/v1/patterns-by-stops", Some(body)).await;
        expected["feed_version"] = answer["feed_version"].clone();
        for route in expected["routes"].as_array_mut().unwrap() {
            if route["route_id"] == "X9" {
                route["route_type"] = json!(3);
            }
        }
        // A journey without a display goes by the name of its last stop.
        for pattern in expected["patterns"].as_array_mut().unwrap() {
            let last = pattern["stop_ids"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .clone();
            for trip in pattern["trips"].as_array_mut().unwrap() {
                if trip["headsign"].is_null() {
                    trip["headsign"] = names[last.as_str().unwrap()].clone();
                }
            }
        }
        assert_eq!(answer, expected, "{date}");
        assert!(!answer["patterns"].as_array().unwrap().is_empty());
    }

    let segment = |trip: &str, from: u32, to: u32| json!({"trip_id": trip, "from_index": from, "to_index": to});
    let body = json!({"segments": [
        segment("R1_0800", 0, 2),
        segment("R1_0805_SLOW", 0, 1),
        segment("R1_0810_FAST", 1, 2),
        segment("R1_BACK_0830", 0, 2),
        segment("T1_SA_1000", 0, 1),
        segment("X9_0800", 1, 2),
        segment("X9_0830", 0, 2),
    ]});
    assert_eq!(
        ok(&netex, "/v1/trip-segments", Some(body.clone())).await,
        ok(&gtfs, "/v1/trip-segments", Some(body)).await
    );
}

/// Stops come from a zip and the rest from a gzipped file in ISO-8859-1, both
/// without a telling name; `T1` runs past midnight without a day offset.
#[test]
fn reads_archives_in_a_directory() {
    let dir = std::env::temp_dir().join(format!("tm-graph-netex-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("lines")).unwrap();
    let text = |name: &str| std::fs::read_to_string(netex_dir().join(name)).unwrap();
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut writer = zip::ZipWriter::new(std::fs::File::create(dir.join("export")).unwrap());
    for name in ["stops.xml", "shared.xml"] {
        writer.start_file(format!("data/{name}"), options).unwrap();
        writer.write_all(text(name).as_bytes()).unwrap();
    }
    for name in ["licence.pdf", "__MACOSX/data/._stops.xml"] {
        writer.start_file(name, options).unwrap();
        writer.write_all(b"not XML").unwrap();
    }
    writer.finish().unwrap();
    let file = std::fs::File::create(dir.join("lines/T1")).unwrap();
    let mut gzip = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
    let line = text("lines/X9-T1.xml")
        .replace(
            "<n:DepartureTime>10:00:00</n:DepartureTime><n:DepartureDayOffset>0<",
            "<n:DepartureTime>23:50:00</n:DepartureTime><n:DepartureDayOffset>0<",
        )
        .replace("UTF-8", "ISO-8859-1")
        .replace("Delta &#45; Echo", "Citt\u{e0} &#45; Echo");
    let line = line.trim_start_matches('\u{feff}').chars();
    gzip.write_all(&line.map(|c| c as u8).collect::<Vec<u8>>())
        .unwrap();
    gzip.finish().unwrap();

    let feed = load(dir.clone());
    // One broken file stops the load, however it is broken.
    let nested = format!("<PublicationDelivery>{}", "<a>".repeat(100_000));
    for (content, expected) in [
        ("<PublicationDelivery><dataObjects>", "the XML ends early"),
        (&nested, "the XML is nested too deeply"),
        ("<PublicationDelivery><Line id=R1/>", "attribute value"),
        ("<PublicationDelivery/><Line/>", "more after the Publication"),
        ("<\0?\0x\0m\0l\0", "XML in UTF-16 is not supported"),
    ] {
        std::fs::write(dir.join("lines/T1"), content).unwrap();
        let error = Feed::load(&dir, FeedMeta::actv("tiny")).err().unwrap().0;
        assert!(error.contains("lines/T1: "), "{error}");
        assert!(error.contains(expected), "{error}");
    }
    // GTFS, although there is XML next to it.
    std::fs::write(dir.join("stops.txt"), "").unwrap();
    let error = Feed::load(&dir, FeedMeta::actv("tiny")).err().unwrap().0;
    assert!(error.contains("agency.txt"), "{error}");
    std::fs::remove_dir_all(&dir).unwrap();

    assert_eq!(feed.stats.skipped_rows["file: not XML"], 2);
    let route = feed.routes.iter().find(|r| r.route_id == "T1").unwrap();
    assert_eq!(route.long_name.as_deref(), Some("Citt\u{e0} - Echo"));
    let trip = &feed.trips[feed.trip_by_id["T1_SA_1000"] as usize];
    let pattern = &feed.patterns[trip.pattern as usize];
    assert_eq!(
        pattern.departures(trip.row as usize),
        [hm(23, 50), hm(34, 15)]
    );
}
