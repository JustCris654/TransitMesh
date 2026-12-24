//! Process configuration (env vars from `docs/contracts.md` 1.2) and the
//! planner tunables (section 5).
//!
//! Graphs: `TM_GRAPHS_FILE` (JSON) wins over `TM_GRAPHS`, which wins over
//! `TM_GRAPH_URL` (one graph). See `docs/configuration.md`.
//! `TM_REGISTER_TOKEN` turns on graph registration (`docs/contracts.md` 3.5)
//! and then also allows an empty or all-optional static graph list.
//! `TM_BOUNDARIES_PATH` names the boundaries of the towns, `TM_PARKING_PATH` the
//! parking places, `TM_NO_BICYCLES_FILE` the areas without bicycles, and
//! `TM_SHARING_FILE` lists the sharing systems (`docs/contracts.md` 1.2).

use std::path::PathBuf;
use std::thread::available_parallelism;
use std::time::Duration;

use serde::Deserialize;
use tm_contract::plan::{DEFAULT_ACCESS_M, DEFAULT_SEARCH_WINDOW_S, DEFAULT_WALK_SPEED_MPS};

use crate::no_bicycles::NoBicycles;
use crate::sharing::{self, Polling, SystemSpec};

pub const DEFAULT_ADDR: &str = "0.0.0.0:8080";
pub const DEFAULT_GRAPH_URL: &str = "http://127.0.0.1:8081";
pub const DEFAULT_OSM_PATH: &str = "data/osm/actv-walk.osm.pbf";

/// One regional graph the core plans over.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphSpec {
    /// Expected `feed_id` of the graph. `None` (only from `TM_GRAPH_URL`):
    /// take whatever the graph reports. A mismatch is a startup error, so
    /// two swapped ports cannot go unnoticed.
    #[serde(default)]
    pub id: Option<String>,
    pub url: String,
    /// Optional graphs are waited for at most `Params::optional_graph_wait`
    /// at startup, then left out until restart. Required graphs are retried
    /// forever (the MVP behaviour).
    #[serde(default)]
    pub optional: bool,
}

impl GraphSpec {
    pub fn required(id: Option<&str>, url: &str) -> GraphSpec {
        GraphSpec {
            id: id.map(str::to_string),
            url: url.to_string(),
            optional: false,
        }
    }

    /// The configured id, or the URL for an unnamed graph (`TM_GRAPH_URL`).
    pub fn display_id(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.url)
    }
}

/// `TM_GRAPHS_FILE` content: `{"graphs": [{"id": .., "url": .., "optional": ..}]}`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphsFile {
    pub graphs: Vec<GraphSpec>,
}

/// Shared secret of the admin API (`TM_REGISTER_TOKEN`). `Debug` does not
/// print it, so logging a [`Config`] never leaks it.
#[derive(Clone, PartialEq, Eq)]
pub struct RegisterToken(String);

impl RegisterToken {
    /// `None` for an empty token (an empty `TM_REGISTER_TOKEN` means unset).
    pub fn new(token: &str) -> Option<RegisterToken> {
        (!token.is_empty()).then(|| RegisterToken(token.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for RegisterToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RegisterToken(<redacted>)")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub addr: String,
    /// Static graphs, ids unique. At least one is required unless
    /// registration is on (`register_token`), then the list may be empty or
    /// all optional. The first graph's timezone is the plan timezone.
    pub graphs: Vec<GraphSpec>,
    pub osm_path: PathBuf,
    /// `TM_BOUNDARIES_PATH`: the municipalities ([`crate::locality`]).
    pub boundaries_path: Option<PathBuf>,
    /// `TM_PARKING_PATH`: the parking places ([`crate::parking`]).
    pub parking_path: Option<PathBuf>,
    /// `TM_NO_BICYCLES_FILE`: where nobody may take one. Empty when not set.
    pub no_bicycles: NoBicycles,
    pub params: Params,
    /// `TM_REGISTER_TOKEN`: enables the `/admin/graphs` endpoints.
    pub register_token: Option<RegisterToken>,
    /// `TM_SHARING_FILE`: the sharing systems, by id. Empty when not set.
    pub sharing: Vec<SystemSpec>,
    pub sharing_polling: Polling,
    /// `TM_METRICS_ADDR`: where [`crate::metrics`] are, nowhere when not set.
    pub metrics_addr: Option<String>,
}

impl Config {
    /// Reads the process environment; exits with a message on bad config.
    pub fn from_env() -> Config {
        let read_file = |path: &str| std::fs::read_to_string(path).map_err(|e| e.to_string());
        match Config::from_lookup(|k| std::env::var(k).ok(), read_file) {
            Ok(config) => config,
            Err(e) => {
                eprintln!("invalid configuration: {e}");
                std::process::exit(2);
            }
        }
    }

    /// `TM_CORE_ADDR`, `TM_OSM_PATH`, `TM_BOUNDARIES_PATH`, `TM_PARKING_PATH`,
    /// the graphs (`TM_GRAPHS_FILE`, `TM_GRAPHS` or `TM_GRAPH_URL`),
    /// `TM_MAX_TRANSFERS`, `TM_CROSS_TRANSFER_M`, `TM_MAX_SEARCHES`,
    /// `TM_OPTIONAL_GRAPH_WAIT_S`, `TM_REGISTER_TOKEN`, `TM_NO_BICYCLES_FILE`,
    /// `TM_SHARING_FILE` and `TM_METRICS_ADDR`.
    pub fn from_lookup(
        env: impl Fn(&str) -> Option<String>,
        read_file: impl Fn(&str) -> Result<String, String>,
    ) -> Result<Config, String> {
        let var = |name: &str, default: &str| env(name).unwrap_or_else(|| default.into());
        let path = |name: &str| env(name).filter(|p| !p.is_empty()).map(PathBuf::from);
        let register_token = env("TM_REGISTER_TOKEN").and_then(|t| RegisterToken::new(&t));
        let registration = register_token.is_some();
        let graphs = if let Some(path) = env("TM_GRAPHS_FILE") {
            let raw = read_file(&path).map_err(|e| format!("TM_GRAPHS_FILE {path}: {e}"))?;
            parse_graphs_file(&raw, registration)
                .map_err(|e| format!("TM_GRAPHS_FILE {path}: {e}"))?
        } else if let Some(raw) = env("TM_GRAPHS") {
            parse_graphs(&raw, registration).map_err(|e| format!("TM_GRAPHS: {e}"))?
        } else {
            vec![GraphSpec::required(
                None,
                &var("TM_GRAPH_URL", DEFAULT_GRAPH_URL),
            )]
        };
        let mut params = Params::default();
        if let Some(raw) = env("TM_MAX_TRANSFERS") {
            params.max_transfers = parse_num(&raw, "TM_MAX_TRANSFERS", 0.0, 10.0)? as u32;
        }
        if let Some(raw) = env("TM_CROSS_TRANSFER_M") {
            params.max_cross_transfer_m = parse_num(&raw, "TM_CROSS_TRANSFER_M", 0.0, 2000.0)?;
        }
        if let Some(raw) = env("TM_MAX_SEARCHES") {
            params.max_searches = parse_num(&raw, "TM_MAX_SEARCHES", 1.0, 10_000.0)? as usize;
        }
        if let Some(raw) = env("TM_OPTIONAL_GRAPH_WAIT_S") {
            params.optional_graph_wait =
                Duration::from_secs_f64(parse_num(&raw, "TM_OPTIONAL_GRAPH_WAIT_S", 0.0, 3600.0)?);
        }
        let no_bicycles = match env("TM_NO_BICYCLES_FILE").filter(|path| !path.is_empty()) {
            Some(path) => read_file(&path)
                .and_then(|raw| NoBicycles::parse(&raw))
                .map_err(|e| format!("TM_NO_BICYCLES_FILE {path}: {e}"))?,
            None => NoBicycles::default(),
        };
        let sharing = match env("TM_SHARING_FILE").filter(|path| !path.is_empty()) {
            Some(path) => read_file(&path)
                .and_then(|raw| sharing::parse_catalog(&raw))
                .map_err(|e| format!("TM_SHARING_FILE {path}: {e}"))?,
            None => Vec::new(),
        };
        Ok(Config {
            addr: var("TM_CORE_ADDR", DEFAULT_ADDR),
            graphs,
            osm_path: var("TM_OSM_PATH", DEFAULT_OSM_PATH).into(),
            boundaries_path: path("TM_BOUNDARIES_PATH"),
            parking_path: path("TM_PARKING_PATH"),
            no_bicycles,
            params,
            register_token,
            sharing,
            sharing_polling: Polling::default(),
            metrics_addr: env("TM_METRICS_ADDR").filter(|a| !a.is_empty()),
        })
    }
}

fn parse_num(raw: &str, name: &str, min: f64, max: f64) -> Result<f64, String> {
    raw.trim()
        .parse::<f64>()
        .ok()
        .filter(|v| (min..=max).contains(v))
        .ok_or_else(|| format!("{name} must be a number in {min}..={max}, got {raw:?}"))
}

/// `TM_GRAPHS`: comma-separated `id=url` entries; `id?=url` marks an
/// optional graph. Whitespace around entries is ignored. At least one graph
/// must be required, unless graphs can register themselves (`registration`).
///
/// `actv-aut=http://127.0.0.1:8081,mom-treviso?=http://127.0.0.1:8082`
fn parse_graphs(raw: &str, registration: bool) -> Result<Vec<GraphSpec>, String> {
    let graphs = raw
        .split(',')
        .map(str::trim)
        .filter(|e| !e.is_empty())
        .map(|entry| {
            let (id, url) = entry
                .split_once('=')
                .ok_or_else(|| format!("entry {entry:?} is not id=url"))?;
            let (id, optional) = match id.trim().strip_suffix('?') {
                Some(id) => (id, true),
                None => (id.trim(), false),
            };
            Ok(GraphSpec {
                id: Some(id.trim().to_string()),
                url: url.trim().to_string(),
                optional,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    validate(graphs, registration)
}

/// `TM_GRAPHS_FILE`: see [`GraphsFile`]; `id` is required in the file. The
/// other rules are those of [`parse_graphs`].
fn parse_graphs_file(raw: &str, registration: bool) -> Result<Vec<GraphSpec>, String> {
    let file: GraphsFile = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    if file.graphs.iter().any(|g| g.id.is_none()) {
        return Err("every graph needs an id".into());
    }
    validate(file.graphs, registration)
}

/// A graph id: a non-empty slug of `[A-Za-z0-9._-]` (also the rule for
/// `feed_id` in `POST /admin/graphs`).
pub fn is_graph_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// A graph base URL: `http://` or `https://` (also the rule for `url` in
/// `POST /admin/graphs`).
pub fn is_graph_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn validate(graphs: Vec<GraphSpec>, registration: bool) -> Result<Vec<GraphSpec>, String> {
    if graphs.is_empty() && !registration {
        return Err("no graph configured (an empty list needs TM_REGISTER_TOKEN)".into());
    }
    for (i, g) in graphs.iter().enumerate() {
        let id = g.id.as_deref().unwrap_or_default();
        if !is_graph_id(id) {
            return Err(format!(
                "graph id {id:?} must be a non-empty slug of [A-Za-z0-9._-]"
            ));
        }
        if !is_graph_url(&g.url) {
            return Err(format!(
                "graph {id}: url {:?} must start with http://",
                g.url
            ));
        }
        if graphs[..i].iter().any(|o| o.id == g.id) {
            return Err(format!("graph id {id:?} is listed twice"));
        }
    }
    if !graphs.is_empty() && graphs.iter().all(|g| g.optional) && !registration {
        return Err(
            "at least one graph must be required (not `id?=`) unless TM_REGISTER_TOKEN is set"
                .into(),
        );
    }
    Ok(graphs)
}

/// Planner tunables.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    pub walk_speed_mps: f64,
    /// Max walk from the origin to a boarding stop (and from the last stop
    /// to the destination). Default of the per-request `max_access_m`.
    pub max_access_m: f64,
    /// Max walking transfer between two stops of the same graph.
    pub max_transfer_m: f64,
    /// Max walking transfer between stops of different graphs (station
    /// forecourts are larger than a bus stop pair).
    pub max_cross_transfer_m: f64,
    /// Origin/destination farther than this from a walkable way: 422.
    pub snap_radius_m: f64,
    /// Stops farther than this from a walkable way are not linked.
    pub stop_snap_radius_m: f64,
    /// Longest walk-only itinerary searched for.
    pub max_direct_walk_m: f64,
    /// Max transfers per itinerary (RAPTOR rounds = this + 1).
    pub max_transfers: u32,
    /// Time to change vehicles, on top of the walk between the two stops.
    pub min_transfer_s: u32,
    /// Default of the per-request `search_window_s`: how long after the
    /// requested departure a journey may leave.
    pub search_window_s: u32,
    /// A walk-only itinerary is always offered up to this distance.
    pub walk_itinerary_max_m: f64,
    /// Bridge graph selection: a stop is in the origin-destination corridor
    /// when `d(o, s) + d(s, d) <= corridor_detour * d(o, d) + corridor_margin_m`.
    pub corridor_detour: f64,
    pub corridor_margin_m: f64,
    /// Searches that run at once ([`crate::limit`]). Default: the processors.
    /// With twice as many a core under load makes hardly more plans, and each one
    /// takes twice the time.
    pub max_searches: usize,
    pub graph_timeout: Duration,
    /// Wait between graph connection attempts at startup.
    pub graph_retry: Duration,
    /// How often the static graphs are asked for their `feed_version`.
    pub graph_check: Duration,
    /// How long startup waits for an optional graph.
    pub optional_graph_wait: Duration,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            walk_speed_mps: DEFAULT_WALK_SPEED_MPS,
            max_access_m: DEFAULT_ACCESS_M as f64,
            max_transfer_m: 1000.0,
            max_cross_transfer_m: 1000.0,
            snap_radius_m: 500.0,
            stop_snap_radius_m: 500.0,
            max_direct_walk_m: 5_000.0,
            max_transfers: 10,
            min_transfer_s: 60,
            search_window_s: DEFAULT_SEARCH_WINDOW_S,
            walk_itinerary_max_m: 2000.0,
            corridor_detour: 1.5,
            corridor_margin_m: 2000.0,
            max_searches: available_parallelism().map_or(4, usize::from),
            graph_timeout: Duration::from_secs(5),
            graph_retry: Duration::from_secs(2),
            graph_check: Duration::from_secs(10),
            optional_graph_wait: Duration::from_secs(30),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(vars: &[(&str, &str)], file: Option<&str>) -> Result<Config, String> {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let file = file.map(str::to_string);
        Config::from_lookup(
            |k| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()),
            |_| file.clone().ok_or_else(|| "no such file".to_string()),
        )
    }

    #[test]
    fn single_graph_defaults_are_unchanged() {
        let c = config(&[], None).unwrap();
        assert_eq!(c.addr, DEFAULT_ADDR);
        assert_eq!(c.osm_path, PathBuf::from(DEFAULT_OSM_PATH));
        assert_eq!(c.graphs, [GraphSpec::required(None, DEFAULT_GRAPH_URL)]);
        let c = config(&[("TM_GRAPH_URL", "http://g:9")], None).unwrap();
        assert_eq!(c.graphs, [GraphSpec::required(None, "http://g:9")]);
        assert_eq!(c.params, Params::default());
    }

    #[test]
    fn parses_tm_graphs() {
        let c = config(
            &[
                (
                    "TM_GRAPHS",
                    " actv-aut=http://127.0.0.1:8081, mom-treviso?=http://127.0.0.1:8082 ,trenitalia-veneto=http://127.0.0.1:8083,",
                ),
                ("TM_GRAPH_URL", "http://ignored:1"),
                ("TM_MAX_TRANSFERS", "6"),
                ("TM_CROSS_TRANSFER_M", "650"),
                ("TM_OPTIONAL_GRAPH_WAIT_S", "1.5"),
            ],
            None,
        )
        .unwrap();
        let ids: Vec<(&str, &str, bool)> = c
            .graphs
            .iter()
            .map(|g| (g.id.as_deref().unwrap(), g.url.as_str(), g.optional))
            .collect();
        assert_eq!(
            ids,
            [
                ("actv-aut", "http://127.0.0.1:8081", false),
                ("mom-treviso", "http://127.0.0.1:8082", true),
                ("trenitalia-veneto", "http://127.0.0.1:8083", false),
            ]
        );
        assert_eq!(c.params.max_transfers, 6);
        assert_eq!(c.params.max_cross_transfer_m, 650.0);
        assert_eq!(c.params.optional_graph_wait, Duration::from_millis(1500));
    }

    #[test]
    fn graphs_file_wins() {
        let file = r#"{"graphs": [
            {"id": "actv-aut", "url": "http://a:1"},
            {"id": "trenitalia-veneto", "url": "http://b:2", "optional": true}
        ]}"#;
        let c = config(
            &[
                ("TM_GRAPHS_FILE", "graphs.json"),
                ("TM_GRAPHS", "x=http://x:1"),
            ],
            Some(file),
        )
        .unwrap();
        assert_eq!(c.graphs.len(), 2);
        assert!(c.graphs[1].optional && !c.graphs[0].optional);
        assert!(config(&[("TM_GRAPHS_FILE", "missing.json")], None)
            .unwrap_err()
            .contains("missing.json"));
        let unknown = r#"{"graphs": [{"id": "a", "url": "http://a:1", "port": 1}]}"#;
        assert!(config(&[("TM_GRAPHS_FILE", "f")], Some(unknown)).is_err());
        let no_id = r#"{"graphs": [{"url": "http://a:1"}]}"#;
        assert!(config(&[("TM_GRAPHS_FILE", "f")], Some(no_id)).is_err());
    }

    #[test]
    fn sharing_file() {
        assert!(config(&[], None).unwrap().sharing.is_empty());
        assert!(config(&[("TM_SHARING_FILE", "")], None).unwrap().sharing.is_empty());
        // The catalog of the repository, with the fields the core ignores.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../feeds/sharing.json");
        let catalog = std::fs::read_to_string(path).unwrap();
        let systems = config(&[("TM_SHARING_FILE", "f")], Some(&catalog)).unwrap().sharing;
        assert!(systems.windows(2).all(|s| s[0].id < s[1].id) && !systems.is_empty());
        for (from, to) in [("nextbike-bergamo", "odh-merano"), ("odh-merano\"", "a b\""), ("https:", "ftp:")] {
            let bad = catalog.replace(from, to);
            let error = config(&[("TM_SHARING_FILE", "f")], Some(&bad)).unwrap_err();
            assert!(error.starts_with("TM_SHARING_FILE f: "), "{error}");
        }
    }

    #[test]
    fn rejects_bad_graph_lists() {
        for bad in [
            "",
            "actv-aut",
            "a=http://x:1,a=http://y:2",
            "a b=http://x:1",
            "a=ftp://x",
            "=http://x:1",
            "a?=http://x:1",
        ] {
            assert!(config(&[("TM_GRAPHS", bad)], None).is_err(), "{bad:?}");
        }
        assert!(config(&[("TM_MAX_TRANSFERS", "many")], None).is_err());
        assert!(config(&[("TM_CROSS_TRANSFER_M", "-1")], None).is_err());
    }

    #[test]
    fn register_token() {
        let c = config(&[("TM_REGISTER_TOKEN", "s3cret")], None).unwrap();
        assert_eq!(
            c.register_token.as_ref().map(|t| t.as_str()),
            Some("s3cret")
        );
        assert!(!format!("{c:?}").contains("s3cret"), "token not in Debug");
        // Default graph unchanged with registration on.
        assert_eq!(c.graphs, [GraphSpec::required(None, DEFAULT_GRAPH_URL)]);
        // Empty means unset.
        let c = config(&[("TM_REGISTER_TOKEN", "")], None).unwrap();
        assert_eq!(c.register_token, None);
        assert_eq!(config(&[], None).unwrap().register_token, None);
    }

    #[test]
    fn empty_or_all_optional_lists_need_the_token() {
        let token = ("TM_REGISTER_TOKEN", "t");
        // Empty TM_GRAPHS.
        assert!(config(&[("TM_GRAPHS", "")], None).is_err());
        assert!(config(&[("TM_GRAPHS", " , ")], None).is_err());
        let c = config(&[("TM_GRAPHS", ""), token], None).unwrap();
        assert!(c.graphs.is_empty());
        // Empty file.
        let empty = r#"{"graphs": []}"#;
        assert!(config(&[("TM_GRAPHS_FILE", "f")], Some(empty)).is_err());
        let c = config(&[("TM_GRAPHS_FILE", "f"), token], Some(empty)).unwrap();
        assert!(c.graphs.is_empty());
        // All optional.
        let optional = "a?=http://a:1,b?=http://b:2";
        assert!(config(&[("TM_GRAPHS", optional)], None).is_err());
        let c = config(&[("TM_GRAPHS", optional), token], None).unwrap();
        assert!(c.graphs.iter().all(|g| g.optional) && c.graphs.len() == 2);
        let file = r#"{"graphs": [{"id": "a", "url": "http://a:1", "optional": true}]}"#;
        assert!(config(&[("TM_GRAPHS_FILE", "f")], Some(file)).is_err());
        assert!(config(&[("TM_GRAPHS_FILE", "f"), token], Some(file)).is_ok());
        // The other rules still apply with the token.
        for bad in ["a=ftp://x", "a=http://x:1,a=http://y:2", "a b=http://x:1"] {
            assert!(
                config(&[("TM_GRAPHS", bad), token], None).is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn graph_id_and_url_rules() {
        assert!(is_graph_id("mom-treviso") && is_graph_id("a.b_c-1"));
        assert!(!is_graph_id("") && !is_graph_id("a b") && !is_graph_id("a/b"));
        assert!(is_graph_url("http://x:1") && is_graph_url("https://x"));
        assert!(!is_graph_url("ftp://x") && !is_graph_url("x:1"));
    }
}
