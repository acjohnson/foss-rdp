use foss_rdp_core::cli::{parse, parse_port, resolve_endpoint, OptionSpec};
use foss_rdp_protocol::auth::AuthToken;
use std::sync::Arc;
use std::time::Duration;

const HELP: &str = "\
foss-rdp-client — connect to a foss-rdp server

USAGE: foss-rdp-client [ADDRESS] [OPTIONS]

ADDRESS is HOST[:PORT], IPv4, or [IPv6]:PORT (default 127.0.0.1:4891).

OPTIONS:
  -h, --help                 Print this help
  -V, --version              Print version
  -H, --host HOST            Server hostname or IP
  -p, --port PORT            Server port (1–65535)
  -a, --addr ADDRESS         Server address (alias: --address)
      --address ADDRESS      Server address (alias: --addr)
  -d, --display N            Remote display index (default 0)
      --name NAME            Client name sent in the handshake
      --timeout SECONDS      Connect, handshake, ping and stream-start timeout (default 45)
      --smoke                Headless handshake, pings and best-effort stream request
      --pings N              Number of smoke-test pings (default 3; requires --smoke)
      --frames N             Headless: decode N frames, then exit (N must be positive)
      --record FILE          Record a 30-second live video session to a new local file
      --replay-arrivals      Replay at recorded arrival offsets (requires the sidecar)
      --replay FILE          Play a local H.264 fixture at its declared fixed cadence, no TCP
      --replay-decode-only   Decode replay as fast as possible without a window
      --view-only            Do not forward input (interactive mode only)
      --max-fps N            Limit viewer refresh rate to 1–240 (interactive mode only)
      --auth-token-file PATH Present this token when the server requires one

CLI options override FOSS_RDP_SERVER, FOSS_RDP_CLIENT_NAME and
FOSS_RDP_AUTH_TOKEN_FILE. Host/port override individual address components.
ADDRESS/--addr/--address cannot be combined with --host; --port overrides the
address port. For IPv6 with a port, use [ADDRESS]:PORT.
";

const SPECS: &[OptionSpec] = &[
    OptionSpec {
        name: "record",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "replay-arrivals",
        short: None,
        takes_value: false,
    },
    OptionSpec {
        name: "replay",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "replay-decode-only",
        short: None,
        takes_value: false,
    },
    OptionSpec {
        name: "help",
        short: Some('h'),
        takes_value: false,
    },
    OptionSpec {
        name: "version",
        short: Some('V'),
        takes_value: false,
    },
    OptionSpec {
        name: "host",
        short: Some('H'),
        takes_value: true,
    },
    OptionSpec {
        name: "port",
        short: Some('p'),
        takes_value: true,
    },
    OptionSpec {
        name: "addr",
        short: Some('a'),
        takes_value: true,
    },
    OptionSpec {
        name: "address",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "display",
        short: Some('d'),
        takes_value: true,
    },
    OptionSpec {
        name: "name",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "timeout",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "smoke",
        short: None,
        takes_value: false,
    },
    OptionSpec {
        name: "pings",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "frames",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "view-only",
        short: None,
        takes_value: false,
    },
    OptionSpec {
        name: "max-fps",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "auth-token-file",
        short: None,
        takes_value: true,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Interactive,
    Smoke { pings: u32 },
    Frames(usize),
}

#[derive(Debug)]
pub struct Config {
    pub address: String,
    pub display: u32,
    pub name: String,
    pub timeout: Duration,
    pub mode: Mode,
    pub view_only: bool,
    pub max_fps: Option<u32>,
    pub replay: Option<std::path::PathBuf>,
    pub replay_decode_only: bool,
    pub record: Option<std::path::PathBuf>,
    pub replay_arrivals: bool,
    /// Shared gate for a server that sets `auth_required`.
    pub auth_token: Option<Arc<AuthToken>>,
}

pub enum Action {
    Run(Config),
    Help,
    Version,
}

pub fn parse_args<I>(args: I, env: impl Fn(&str) -> Option<String>) -> Result<Action, String>
where
    I: IntoIterator<Item = String>,
{
    let args = parse(args, SPECS)?;
    if args.flag("help") {
        return Ok(Action::Help);
    }
    if args.flag("version") {
        return Ok(Action::Version);
    }
    if args.positional.len() > 1 {
        return Err("only one server address may be supplied".into());
    }
    let addresses = [
        args.positional.first().map(String::as_str),
        args.value("addr"),
        args.value("address"),
    ];
    if addresses.iter().flatten().count() > 1 {
        return Err("supply only one of ADDRESS, --addr, and --address".into());
    }
    let env_addr = env("FOSS_RDP_SERVER");
    let address = addresses.into_iter().flatten().next();
    let mut endpoint = resolve_endpoint(
        address,
        args.value("host"),
        if address.is_some() {
            None
        } else {
            args.value("port")
        },
        env_addr.as_deref(),
        "127.0.0.1",
        false,
    )?;
    if address.is_some() {
        if let Some(port) = args.value("port") {
            endpoint.port = parse_port(port, false)?;
        }
    }
    let display = number("display", args.value("display"), 0u32)?;
    let timeout = number("timeout", args.value("timeout"), 45u64)?;
    if timeout == 0 {
        return Err("--timeout must be greater than zero".into());
    }
    if args.flag("smoke") && args.value("frames").is_some() {
        return Err("--smoke and --frames cannot be combined".into());
    }
    if !args.flag("smoke") && args.value("pings").is_some() {
        return Err("--pings requires --smoke".into());
    }
    let mode = if args.flag("smoke") {
        Mode::Smoke {
            pings: number("pings", args.value("pings"), 3u32)?,
        }
    } else if let Some(value) = args.value("frames") {
        let count = number("frames", Some(value), 0usize)?;
        if count == 0 {
            return Err("--frames must be greater than zero".into());
        }
        Mode::Frames(count)
    } else {
        Mode::Interactive
    };
    let max_fps = args
        .value("max-fps")
        .map(|v| number("max-fps", Some(v), 0u32))
        .transpose()?;
    if max_fps.is_some_and(|fps| !(1..=240).contains(&fps)) {
        return Err("--max-fps must be between 1 and 240".into());
    }
    if mode != Mode::Interactive && (args.flag("view-only") || max_fps.is_some()) {
        return Err("--view-only and --max-fps apply only to the interactive viewer".into());
    }
    let replay = args.value("replay").map(std::path::PathBuf::from);
    let replay_decode_only = args.flag("replay-decode-only");
    if replay_decode_only && replay.is_none() {
        return Err("--replay-decode-only requires --replay".into());
    }
    if replay.is_some() && (mode != Mode::Interactive || max_fps.is_some()) {
        return Err("--replay cannot be combined with --smoke, --frames or --max-fps".into());
    }
    let record = args.value("record").map(std::path::PathBuf::from);
    let replay_arrivals = args.flag("replay-arrivals");
    if replay_arrivals && (replay.is_none() || replay_decode_only) {
        return Err("--replay-arrivals requires paced --replay".into());
    }
    if record.is_some() && (replay.is_some() || mode != Mode::Interactive || args.flag("view-only"))
    {
        return Err("--record requires an interactive live stream".into());
    }
    let name = args
        .value("name")
        .map(str::to_owned)
        .or_else(|| env("FOSS_RDP_CLIENT_NAME"))
        .unwrap_or_else(|| "foss-rdp-cli".into());
    Ok(Action::Run(Config {
        address: endpoint.address(),
        display,
        name,
        timeout: Duration::from_secs(timeout),
        mode,
        view_only: args.flag("view-only"),
        max_fps,
        replay,
        replay_decode_only,
        record,
        replay_arrivals,
        auth_token: args
            .value("auth-token-file")
            .map(str::to_owned)
            .or_else(|| env("FOSS_RDP_AUTH_TOKEN_FILE"))
            .filter(|value| !value.is_empty())
            .map(|path| crate::auth::load(std::path::Path::new(&path)).map(Arc::new))
            .transpose()?,
    }))
}

fn number<T: std::str::FromStr>(name: &str, value: Option<&str>, default: T) -> Result<T, String> {
    match value {
        Some(value) => value
            .parse::<T>()
            .map_err(|_| format!("--{name} must be a non-negative integer")),
        None => Ok(default),
    }
}

pub fn help() -> String {
    let availability = if cfg!(all(target_os = "linux", feature = "native-gl")) {
        "available"
    } else {
        "unavailable (requires a Linux binary built with Cargo feature native-gl)"
    };
    format!("{HELP}\nRENDERING:\n  FOSS_RDP_RUST_RENDERER=software|gl-rgba|gl-yuv (default: software)\n  Native GL rendering in this binary: {availability}\n  --features is a Cargo build option, not a client runtime option.\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn help_reports_compiled_renderer_capability() {
        let text = help();
        assert!(text.contains("default: software"));
        let expected = if cfg!(all(target_os = "linux", feature = "native-gl")) {
            "Native GL rendering in this binary: available"
        } else {
            "Native GL rendering in this binary: unavailable"
        };
        assert!(text.contains(expected));
        assert!(text.contains("Cargo build option"));
    }
    fn config(args: &[&str], env: &[(&str, &str)]) -> Result<Config, String> {
        match parse_args(args.iter().map(|s| s.to_string()), |key| {
            env.iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_owned())
        })? {
            Action::Run(config) => Ok(config),
            _ => Err("expected config".into()),
        }
    }

    #[test]
    fn parses_connection_and_modes() {
        let default = config(&[], &[]).unwrap();
        assert_eq!(default.address, "127.0.0.1:4891");
        assert_eq!(default.mode, Mode::Interactive);
        let parsed = config(
            &[
                "--host",
                "::1",
                "--port",
                "5555",
                "--display",
                "3",
                "--name",
                "me",
                "--timeout",
                "5",
                "--smoke",
                "--pings",
                "2",
            ],
            &[("FOSS_RDP_SERVER", "old:1234")],
        )
        .unwrap();
        assert_eq!(parsed.address, "[::1]:5555");
        assert_eq!(
            (parsed.display, parsed.name.as_str(), parsed.timeout),
            (3, "me", Duration::from_secs(5))
        );
        assert_eq!(parsed.mode, Mode::Smoke { pings: 2 });
        assert_eq!(
            config(&["localhost:1234", "--port", "5000"], &[])
                .unwrap()
                .address,
            "localhost:5000"
        );
        assert_eq!(
            config(&["localhost:1234", "--frames", "5"], &[])
                .unwrap()
                .mode,
            Mode::Frames(5)
        );
    }

    #[test]
    fn rejects_invalid_and_conflicting_arguments() {
        for args in [
            &["--frames", "0"][..],
            &["--smoke", "--frames", "1"],
            &["--frames", "1", "--view-only"],
            &["--pings", "2"],
            &["--timeout", "0"],
            &["--port", "0"],
            &["--max-fps", "241"],
            &["--addr", "host:1", "--host", "other"],
            &["host:1", "other:2"],
            &["--bogus"],
        ] {
            assert!(config(args, &[]).is_err(), "accepted {args:?}");
        }
    }
}
