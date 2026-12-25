//! Process configuration from CLI flags, then env vars, then defaults.

use std::path::PathBuf;

use crate::{realtime::poll::Source, FeedMeta, DEFAULT_ADDR};

pub const USAGE: &str = "\
Usage: tm-graph --feed PATH --feed-id ID [--addr HOST:PORT] [--port PORT]
                [--name NAME] [--licence-name NAME] [--licence-url URL] [--attribution TEXT]
                [--realtime KIND=URL].. [--realtime-interval-s N]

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
                    in a zip, or a directory of them (env TM_FEED_PATH); --gtfs and
                    TM_GTFS_PATH mean the same
  --feed-id ID      name of the network for the core and its clients, unique under one
                    core (env TM_FEED_ID)
  --name NAME             name for people (env TM_FEED_NAME, default the id)
  --licence-name NAME     licence of the feed (env TM_FEED_LICENCE_NAME)
  --licence-url URL       its page (env TM_FEED_LICENCE_URL)
  --attribution TEXT      credit that clients show (env TM_FEED_ATTRIBUTION, default the
                          publisher named in the feed)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub register_urls: Vec<String>,
    pub advertise_url: String,
    pub register_interval_s: u64,
    pub register_token: Option<String>,
    pub addr: String,
    pub feed_path: PathBuf,
    pub meta: FeedMeta,
    pub realtime: Vec<Source>,
    pub realtime_interval_s: u64,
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
    let mut feed_path = env("TM_FEED_PATH").or_else(|| env("TM_GTFS_PATH"));
    let mut meta = FeedMeta {
        feed_id: env("TM_FEED_ID").unwrap_or_default(),
        name: env("TM_FEED_NAME"),
        licence_name: env("TM_FEED_LICENCE_NAME"),
        licence_url: env("TM_FEED_LICENCE_URL"),
        attribution: env("TM_FEED_ATTRIBUTION"),
    };
    let mut cores = env("TM_REGISTER_URL").unwrap_or_default();
    let mut advertised = env("TM_ADVERTISE_URL");
    let mut interval = env("TM_REGISTER_INTERVAL_S").unwrap_or_else(|| "30".into());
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
            "--feed" | "--gtfs" => feed_path = Some(value()?),
            "--feed-id" => meta.feed_id = value()?,
            "--name" => meta.name = Some(value()?),
            "--licence-name" => meta.licence_name = Some(value()?),
            "--licence-url" => meta.licence_url = Some(value()?),
            "--attribution" => meta.attribution = Some(value()?),
            _ => return Err(format!("unknown argument {flag:?}")),
        }
    }
    let feed_path = feed_path.filter(|path| !path.is_empty());
    let feed_path = feed_path.ok_or("no timetable: set --feed or TM_FEED_PATH")?;
    if meta.feed_id.is_empty() {
        return Err("the network has no name: set --feed-id or TM_FEED_ID".into());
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
        meta,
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
        let feed = [("TM_FEED_PATH", "a.zip"), ("TM_FEED_ID", "a")];
        let env = [env, &feed].concat();
        parse_config(args.iter().map(|a| a.to_string()), |key| {
            env.iter().find(|(k, _)| *k == key).map(|(_, v)| v.to_string())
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
            meta: FeedMeta::new(feed_id),
            realtime: vec![],
            realtime_interval_s: 30,
        }))
    }

    #[test]
    fn uses_defaults() {
        assert_eq!(run(&[], &[]), Ok(config("0.0.0.0:8081", "a.zip", "a")));
        for missing in ["TM_FEED_PATH", "TM_FEED_ID"] {
            assert!(run(&[], &[(missing, "")]).is_err(), "{missing}");
        }
    }

    #[test]
    fn cli_overrides_env() {
        let env = [("TM_GRAPH_ADDR", "127.0.0.1:9000")];
        assert_eq!(run(&[], &env), Ok(config("127.0.0.1:9000", "a.zip", "a")));
        assert_eq!(
            run(&["--port", "9100", "--gtfs=b.zip", "--feed-id", "x"], &env),
            Ok(config("127.0.0.1:9100", "b.zip", "x"))
        );
        assert_eq!(
            run(&["--feed", "c.xml"], &env),
            Ok(config("127.0.0.1:9000", "c.xml", "a"))
        );
        assert_eq!(
            run(&["--addr", "[::1]:1", "--port=2"], &[]),
            Ok(config("[::1]:2", "a.zip", "a"))
        );
    }

    #[test]
    fn texts_of_the_feed() {
        let env = [("TM_FEED_ATTRIBUTION", "Data: X"), ("TM_FEED_NAME", "Buses")];
        let Ok(Command::Run(c)) = run(&["--name", "Rail"], &env) else {
            panic!()
        };
        let texts = [&c.meta.name, &c.meta.attribution, &c.meta.licence_name];
        assert_eq!(texts.map(Option::as_deref), [Some("Rail"), Some("Data: X"), None]);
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
