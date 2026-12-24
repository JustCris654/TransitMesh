//! Process configuration from CLI flags, then env vars, then defaults.

use std::path::PathBuf;

use crate::{
    bicycles::Rules, realtime::poll::Source, FeedMeta, DEFAULT_ADDR, DEFAULT_FEED_ID,
    DEFAULT_GTFS_PATH,
};

pub const USAGE: &str = "\
Usage: tm-graph [--addr HOST:PORT] [--port PORT] [--feed PATH] [--feed-id ID]
                [--name NAME] [--licence-name NAME] [--licence-url URL] [--attribution TEXT]
                [--bicycles JSON] [--realtime KIND=URL].. [--realtime-interval-s N]

  --bicycles JSON              rules that say which rides take a bicycle (env TM_BICYCLES,
                               default none: only the feed says it)
  --realtime KIND=URL          real-time source of the feed, repeatable (env TM_REALTIME,
                               comma-separated, default none); KIND is gtfs-rt, siri-et,
                               siri-vm or siri-sx
  --realtime-interval-s N      seconds between two requests (env TM_REALTIME_INTERVAL_S, default 30)
  --register-url URL[,URL..]   core URLs (env TM_REGISTER_URL, default disabled)
  --advertise-url URL          graph URL (env TM_ADVERTISE_URL, default from bind address)
  --register-interval-s N      heartbeat seconds (env TM_REGISTER_INTERVAL_S, default 30)
  TM_REGISTER_TOKEN            bearer token (env only)
  --addr HOST:PORT  bind address (env TM_GRAPH_ADDR, default 0.0.0.0:8081)
  --port PORT       override only the port of the bind address
  --feed PATH       GTFS zip or directory, or NeTEx dataset: XML file, plain, gzipped or
                    in a zip, or a directory of them (env TM_FEED_PATH, default
                    data/gtfs/actv_aut.zip); --gtfs and TM_GTFS_PATH mean the same
  --feed-id ID      feed_id reported by /v1/feed (env TM_FEED_ID, default actv-aut);
                    also picks built-in name and licence for actv-aut, mom-treviso,
                    trenitalia-veneto (other ids get the ACTV texts unless overridden)
  --name NAME             feed name (env TM_FEED_NAME)
  --licence-name NAME     licence name (env TM_FEED_LICENCE_NAME)
  --licence-url URL       licence URL (env TM_FEED_LICENCE_URL)
  --attribution TEXT      attribution line (env TM_FEED_ATTRIBUTION)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub register_urls: Vec<String>,
    pub advertise_url: String,
    pub register_interval_s: u64,
    pub register_token: Option<String>,
    pub addr: String,
    pub feed_path: PathBuf,
    pub feed_id: String,
    pub meta: MetaOverrides,
    pub bicycles: Rules,
    pub realtime: Vec<Source>,
    pub realtime_interval_s: u64,
}

/// Feed name and licence texts that replace the `feed_id` preset.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetaOverrides {
    pub name: Option<String>,
    pub licence_name: Option<String>,
    pub licence_url: Option<String>,
    pub attribution: Option<String>,
}

impl Config {
    /// [`FeedMeta::preset`] for the feed id, with the overrides and the rules applied.
    pub fn feed_meta(&self) -> FeedMeta {
        let mut meta = FeedMeta::preset(self.feed_id.clone());
        let o = self.meta.clone();
        if let Some(v) = o.name {
            meta.name = v;
        }
        if let Some(v) = o.licence_name {
            meta.licence.name = v;
        }
        if let Some(v) = o.licence_url {
            meta.licence.url = v;
        }
        if let Some(v) = o.attribution {
            meta.licence.attribution = v;
        }
        meta.bicycles = self.bicycles.clone();
        meta
    }
}

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Run(Box<Config>),
    Help,
}

/// Resolves the configuration from `args` (without the program name) and
/// an env lookup.
pub fn parse_config(
    args: impl IntoIterator<Item = String>,
    env: impl Fn(&str) -> Option<String>,
) -> Result<Command, String> {
    let mut addr = env("TM_GRAPH_ADDR").unwrap_or_else(|| DEFAULT_ADDR.into());
    let mut feed_path = env("TM_FEED_PATH")
        .or_else(|| env("TM_GTFS_PATH"))
        .unwrap_or_else(|| DEFAULT_GTFS_PATH.into());
    let mut feed_id = env("TM_FEED_ID").unwrap_or_else(|| DEFAULT_FEED_ID.into());
    let mut meta = MetaOverrides {
        name: env("TM_FEED_NAME"),
        licence_name: env("TM_FEED_LICENCE_NAME"),
        licence_url: env("TM_FEED_LICENCE_URL"),
        attribution: env("TM_FEED_ATTRIBUTION"),
    };
    let mut cores = env("TM_REGISTER_URL").unwrap_or_default();
    let mut advertised = env("TM_ADVERTISE_URL");
    let mut interval = env("TM_REGISTER_INTERVAL_S").unwrap_or_else(|| "30".into());
    let mut bicycles = env("TM_BICYCLES");
    let mut realtime = Vec::new();
    let mut realtime_interval = env("TM_REALTIME_INTERVAL_S").unwrap_or_else(|| "30".into());
    let mut port = None;
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        let (name, inline) = match flag.split_once('=') {
            Some((name, value)) => (name.to_string(), Some(value.to_string())),
            None => (flag.clone(), None),
        };
        if matches!(name.as_str(), "-h" | "--help") {
            return Ok(Command::Help);
        }
        let mut value = || {
            inline
                .clone()
                .or_else(|| args.next())
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match name.as_str() {
            "--register-url" => cores = value()?,
            "--advertise-url" => advertised = Some(value()?),
            "--register-interval-s" => interval = value()?,
            "--bicycles" => bicycles = Some(value()?),
            "--realtime" => realtime.push(value()?),
            "--realtime-interval-s" => realtime_interval = value()?,
            "--addr" => addr = value()?,
            "--port" => {
                let raw = value()?;
                port = Some(
                    raw.parse::<u16>()
                        .map_err(|_| format!("invalid port {raw:?}"))?,
                );
            }
            "--feed" | "--gtfs" => feed_path = value()?,
            "--feed-id" => feed_id = value()?,
            "--name" => meta.name = Some(value()?),
            "--licence-name" => meta.licence_name = Some(value()?),
            "--licence-url" => meta.licence_url = Some(value()?),
            "--attribution" => meta.attribution = Some(value()?),
            _ => return Err(format!("unknown argument {flag:?}")),
        }
    }
    if let Some(port) = port {
        let host = addr
            .rsplit_once(':')
            .map_or(addr.as_str(), |(host, _)| host);
        addr = format!("{host}:{port}");
    }
    let register_urls = if cores.trim().is_empty() {
        vec![]
    } else {
        cores
            .split(',')
            .map(|s| base_url(s.trim(), true))
            .collect::<Result<_, _>>()?
    };
    let advertise_url = match advertised {
        Some(url) => base_url(&url, false)?,
        None => default_advertise(&addr),
    };
    let seconds = |raw: &str, max| raw.parse().ok().filter(|n| (1..=max).contains(n));
    let register_interval_s =
        seconds(&interval, 3600).ok_or("registration interval must be 1..=3600 seconds")?;
    let realtime_interval_s =
        seconds(&realtime_interval, 300).ok_or("real-time interval must be 1..=300 seconds")?;
    if realtime.is_empty() {
        let sources = env("TM_REALTIME").unwrap_or_default();
        let sources = sources.split(',').filter(|s| !s.trim().is_empty());
        realtime = sources.map(str::to_string).collect();
    }
    Ok(Command::Run(Box::new(Config {
        register_urls,
        advertise_url,
        register_interval_s,
        register_token: env("TM_REGISTER_TOKEN").filter(|s| !s.is_empty()),
        addr,
        feed_path: feed_path.into(),
        feed_id,
        meta,
        bicycles: bicycles.map_or(Ok(Rules::default()), |json| Rules::parse(&json))?,
        realtime: realtime
            .iter()
            .map(|source| source.parse())
            .collect::<Result<_, _>>()?,
        realtime_interval_s,
    })))
}

fn default_advertise(addr: &str) -> String {
    match addr.rsplit_once(':') {
        Some(("0.0.0.0" | "[::]", port)) => format!("http://127.0.0.1:{port}"),
        _ => format!("http://{addr}"),
    }
}

fn base_url(value: &str, core: bool) -> Result<String, String> {
    let uri = value
        .parse::<hyper::Uri>()
        .map_err(|_| "invalid registration URL")?;
    if !(uri.scheme_str() == Some("http") || (!core && uri.scheme_str() == Some("https")))
        || uri.host().unwrap_or_default().is_empty()
        || uri.query().is_some()
        || value.contains('#')
        || uri.authority().is_some_and(|a| a.as_str().contains('@'))
    {
        return Err("expected an absolute base URL (core URLs require http://)".into());
    }
    Ok(value.trim_end_matches('/').into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str], env: &[(&str, &str)]) -> Result<Command, String> {
        let env: Vec<(String, String)> = env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        parse_config(args.iter().map(|a| a.to_string()), |key| {
            env.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
        })
    }

    fn config(addr: &str, feed_path: &str, feed_id: &str) -> Command {
        Command::Run(Box::new(Config {
            register_urls: vec![],
            advertise_url: default_advertise(addr),
            register_interval_s: 30,
            register_token: None,
            addr: addr.into(),
            feed_path: feed_path.into(),
            feed_id: feed_id.into(),
            meta: MetaOverrides::default(),
            bicycles: Rules::default(),
            realtime: vec![],
            realtime_interval_s: 30,
        }))
    }

    #[test]
    fn uses_defaults() {
        assert_eq!(
            run(&[], &[]),
            Ok(config("0.0.0.0:8081", "data/gtfs/actv_aut.zip", "actv-aut"))
        );
    }

    #[test]
    fn cli_overrides_env() {
        let env = [
            ("TM_GRAPH_ADDR", "127.0.0.1:9000"),
            ("TM_GTFS_PATH", "a.zip"),
        ];
        assert_eq!(
            run(&[], &env),
            Ok(config("127.0.0.1:9000", "a.zip", "actv-aut"))
        );
        assert_eq!(
            run(&["--port", "9100", "--gtfs=b.zip", "--feed-id", "x"], &env),
            Ok(config("127.0.0.1:9100", "b.zip", "x"))
        );
        assert_eq!(
            run(&["--feed", "c.xml"], &env),
            Ok(config("127.0.0.1:9000", "c.xml", "actv-aut"))
        );
        assert_eq!(
            run(&["--addr", "[::1]:1", "--port=2"], &[]),
            Ok(config("[::1]:2", "data/gtfs/actv_aut.zip", "actv-aut"))
        );
    }

    #[test]
    fn feed_meta_presets_and_overrides() {
        let Ok(Command::Run(c)) = run(&["--feed-id", "mom-treviso"], &[]) else {
            panic!()
        };
        let meta = c.feed_meta();
        assert_eq!(meta.feed_id, "mom-treviso");
        assert!(meta.name.contains("MOM"));
        assert_eq!(meta.licence.name, "CC BY 4.0");
        let Ok(Command::Run(c)) = run(
            &["--feed-id=trenitalia-veneto", "--name", "Rail"],
            &[("TM_FEED_ATTRIBUTION", "Dati: X")],
        ) else {
            panic!()
        };
        let meta = c.feed_meta();
        assert_eq!(
            (meta.name.as_str(), meta.licence.attribution.as_str()),
            ("Rail", "Dati: X")
        );
        assert!(meta.licence.url.contains("creativecommons"));
        let Ok(Command::Run(c)) = run(&[], &[]) else {
            panic!()
        };
        assert_eq!(c.feed_meta(), FeedMeta::actv("actv-aut"));
    }

    #[test]
    fn registration_configuration() {
        let Ok(Command::Run(c)) = run(
            &[
                "--register-url=http://a/, http://b",
                "--register-interval-s=1",
                "--addr=[::]:123",
            ],
            &[
                ("TM_REGISTER_URL", "bad"),
                ("TM_REGISTER_INTERVAL_S", "invalid"),
                ("TM_REGISTER_TOKEN", "secret"),
            ],
        ) else {
            panic!()
        };
        assert_eq!(c.register_urls, ["http://a", "http://b"]);
        assert_eq!(c.advertise_url, "http://127.0.0.1:123");
        assert_eq!(c.register_interval_s, 1);
        assert_eq!(c.register_token.as_deref(), Some("secret"));
        let Ok(Command::Run(c)) = run(
            &["--register-url=", "--advertise-url=https://graph/"],
            &[("TM_REGISTER_URL", "http://a"), ("TM_REGISTER_TOKEN", "")],
        ) else {
            panic!()
        };
        assert!(c.register_urls.is_empty());
        assert_eq!(c.register_token, None);
        assert_eq!(c.advertise_url, "https://graph");
        for flag in [
            "--register-url=https://core",
            "--advertise-url=ftp://a",
            "--register-interval-s=0",
            "--register-interval-s=3601",
        ] {
            assert!(run(&[flag], &[]).is_err());
        }
    }

    #[test]
    fn bicycle_rules() {
        let rule = r#"[{"mode": "rail", "state": "allowed", "source_url": "https://a"}]"#;
        let rules = |args: &[&str], env: &str| match run(args, &[("TM_BICYCLES", env)]) {
            Ok(Command::Run(c)) => Ok(c.feed_meta().bicycles),
            other => Err(format!("{other:?}")),
        };
        assert_eq!(rules(&[], rule), Rules::parse(rule));
        assert_eq!(rules(&["--bicycles", "[]"], rule), Ok(Rules::default()));
        for bad in [
            "",
            r#"[{"state": "allowed"}]"#,
            r#"[{"state": "maybe", "source_url": "https://a"}]"#,
            r#"[{"state": "allowed", "source_url": "https://a", "route": ["1"]}]"#,
        ] {
            assert!(rules(&[], bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn realtime_sources() {
        let sources = |args: &[&str], env: &[(&str, &str)]| match run(args, env) {
            Ok(Command::Run(c)) => c.realtime.iter().map(|s| s.uri.to_string()).collect(),
            other => vec![format!("{other:?}")],
        };
        let env = [("TM_REALTIME", "gtfs-rt=http://a/tu?k=1, gtfs-rt=https://a/vp")];
        assert_eq!(sources(&[], &env), ["http://a/tu?k=1", "https://a/vp"]);
        let args = ["--realtime", "gtfs-rt=http://b/?x=y", "--realtime=siri-et=http://c/"];
        assert_eq!(sources(&args, &env), ["http://b/?x=y", "http://c/"]);
        for bad in ["http://a", "nope=http://a", "gtfs-rt=ftp://a", "gtfs-rt=a.pb"] {
            assert!(run(&["--realtime", bad], &[]).is_err(), "{bad}");
        }
        assert!(run(&["--realtime-interval-s=0"], &[]).is_err());
    }

    #[test]
    fn rejects_bad_arguments() {
        assert!(run(&["--port", "x"], &[]).is_err());
        assert!(run(&["--gtfs"], &[]).is_err());
        assert!(run(&["--nope"], &[]).is_err());
        assert_eq!(run(&["--help"], &[]), Ok(Command::Help));
    }
}
