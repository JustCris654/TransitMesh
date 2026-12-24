//! A page of metrics in the text format of Prometheus.
//!
//! Its labels name a method, a feed or a system, never a stop, a trip or a
//! place of a request.

use std::collections::BTreeMap;
use std::fmt::{self, Write};

use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};

/// Metrics by name.
#[derive(Debug, Default)]
pub struct Page(BTreeMap<String, Metric>);

#[derive(Debug, Default)]
struct Metric {
    /// The `HELP` and `TYPE` lines.
    head: String,
    samples: String,
}

impl Page {
    /// Something that goes up and down.
    pub fn gauge(&mut self, name: &'static str, help: &str) -> Samples<'_> {
        self.metric(name, "gauge", help)
    }

    /// Something that only grows, until the process starts again. Its name ends
    /// in `_total`.
    pub fn counter(&mut self, name: &'static str, help: &str) -> Samples<'_> {
        self.metric(name, "counter", help)
    }

    /// `counts` has the values up to each of `bounds`, and in one more place
    /// those above, each value once.
    pub fn histogram(&mut self, name: &'static str, help: &str, bounds: &[f64], counts: &[u64], sum: f64) {
        let mut samples = self.metric(name, "histogram", help);
        let mut total = 0;
        let bounds = bounds.iter().map(f64::to_string).chain(["+Inf".to_string()]);
        for (bound, count) in bounds.zip(counts) {
            total += count;
            samples.line("_bucket", &[("le", &bound)], total as f64);
        }
        samples.line("_sum", &[], sum);
        samples.line("_count", &[], total as f64);
    }

    fn metric(&mut self, name: &'static str, kind: &str, help: &str) -> Samples<'_> {
        let metric = self.0.entry(name.to_string()).or_default();
        metric.head = format!("# HELP {name} {help}\n# TYPE {name} {kind}\n");
        Samples { name, metric }
    }

    /// Adds the metrics of the page `text` whose names start with `prefix`.
    /// Every metric is in one piece then, as the format wants.
    pub fn merge(&mut self, text: &str, prefix: &str) {
        let mut lines = text.lines().peekable();
        while let Some(line) = lines.next() {
            let name = line.strip_prefix("# HELP ").and_then(|l| l.split(' ').next());
            let Some(name) = name.filter(|n| n.starts_with(prefix)) else {
                continue;
            };
            let metric = self.0.entry(name.to_string()).or_default();
            let kind = lines.next().unwrap_or_default();
            metric.head = format!("{line}\n{kind}\n");
            while let Some(sample) = lines.next_if(|l| l.starts_with(name)) {
                metric.samples += sample;
                metric.samples.push('\n');
            }
        }
    }
}

/// The samples of one metric.
pub struct Samples<'a> {
    name: &'static str,
    metric: &'a mut Metric,
}

impl Samples<'_> {
    pub fn add(&mut self, labels: &[(&str, &str)], value: f64) {
        self.line("", labels, value);
    }

    fn line(&mut self, suffix: &str, labels: &[(&str, &str)], value: f64) {
        let samples = &mut self.metric.samples;
        let _ = write!(samples, "{}{suffix}", self.name);
        for (i, (name, text)) in labels.iter().enumerate() {
            let text = text.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
            let _ = write!(samples, "{}{name}=\"{text}\"", if i == 0 { '{' } else { ',' });
        }
        if !labels.is_empty() {
            samples.push('}');
        }
        let _ = writeln!(samples, " {value}");
    }
}

impl fmt::Display for Page {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.values().try_for_each(|m| write!(f, "{}{}", m.head, m.samples))
    }
}

impl IntoResponse for Page {
    fn into_response(self) -> Response {
        ([(CONTENT_TYPE, "text/plain; version=0.0.4; charset=utf-8")], self.to_string()).into_response()
    }
}
