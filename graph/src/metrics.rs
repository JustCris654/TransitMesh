//! `GET /metrics`: the timetable and the real-time sources in numbers.

use axum::extract::State;
use chrono::{NaiveDate, NaiveTime};
use tm_contract::metrics::Page;

use crate::{query::QueryError, AppState};

pub(crate) async fn page(State(state): State<AppState>) -> Result<Page, QueryError> {
    let info = &state.feed()?.info;
    let feed = ("feed_id", info.feed_id.as_str());
    let midnight = |day: NaiveDate| day.and_time(NaiveTime::MIN).and_utc().timestamp() as f64;
    let mut page = Page::default();
    page.gauge("tm_graph_first_day_timestamp_seconds", "First day of the timetable, 00:00 UTC.")
        .add(&[feed], midnight(info.valid_from));
    page.gauge("tm_graph_last_day_timestamp_seconds", "Last day of the timetable, 00:00 UTC.")
        .add(&[feed], midnight(info.valid_to));
    page.gauge("tm_graph_stops", "Stops of the timetable.")
        .add(&[feed], info.counts.stops.into());
    page.gauge("tm_graph_trips", "Trips of the timetable.")
        .add(&[feed], info.counts.trips.into());

    // With a number: the name leaves out the query, which can be all that
    // two sources differ in.
    let sources: Vec<_> = (1..).map(|n: u32| n.to_string()).zip(state.sources()).collect();
    let mut answers = page.gauge(
        "tm_graph_realtime_answer_timestamp_seconds",
        "Last good answer of a real-time source, 0 before the first.",
    );
    for (n, source) in &sources {
        let labels = [feed, ("n", n), ("source", &source.name)];
        answers.add(&labels, source.answered_at as f64);
    }
    let mut errors = page.counter(
        "tm_graph_realtime_errors_total",
        "Requests to a real-time source without a good answer.",
    );
    for (n, source) in &sources {
        errors.add(&[feed, ("n", n), ("source", &source.name)], source.errors as f64);
    }
    if let Some(overlay) = state.overlay(None) {
        let mut trips = page.gauge(
            "tm_graph_realtime_trips",
            "Trips that the real-time sources tell about, by whether they fit the timetable.",
        );
        trips.add(&[feed, ("matched", "true")], overlay.matched as f64);
        trips.add(&[feed, ("matched", "false")], overlay.unmatched as f64);
    }
    Ok(page)
}
