use crate::auth::AuthToken;
use foss_rdp_core::cli::{parse, resolve_endpoint, OptionSpec};
use std::sync::Arc;

const HELP: &str = "\
foss-rdp-server — stream this desktop to foss-rdp clients

USAGE: foss-rdp-server [OPTIONS]

OPTIONS:
  -h, --help                  Print this help
  -V, --version               Print version
  -H, --host HOST             Listen host or IP (default 0.0.0.0)
  -p, --port PORT             Listen port (default 4891; 0 selects a free port)
      --listen HOST:PORT      Listen address (aliases: --addr, --address)
  -a, --addr HOST:PORT        Listen address
      --address HOST:PORT     Listen address
      --fps N                 Frames per second, 1–240 (default 30)
      --encoder NAME          openh264 (default) or x264
      --x264-helper PATH      path to the separately built x264 helper (required for x264)
      --encoder-preset NAME   OpenH264: balanced (default), fast; x264: ultrafast (default), superfast
      --encoder-usage NAME    camera (default) or screen; experimental software tuning
      --encoder-frame-skip X  enabled (default) or disabled; codec skips only
      --encoder-slices N      single (default), 2 or 4 fixed slices; experimental
      --encoder-threads N     auto (default), 1, 2 or 4 requested threads
      --max-video-size WxH    Fit encoded pixels within this box; never upscale
      --bitrate BPS           H.264 bitrate in bits/sec (default 8000000)
      --name NAME             Server name announced to clients
      --display N             Force a display index instead of the client's selection
      --capture-backend NAME  auto, x11, wayland, dxgi, coregraphics, or screenkit (platform-dependent)
      --input-backend NAME    auto, x11, wayland, sendinput, or cgevent (platform-dependent)
      --request-capture-permission  Request Screen Recording locally before listening (macOS)
      --no-input              Ignore all remote input (view-only)
      --audio-monitor NAME    Choose Linux output .monitor (default: default output)
      --no-audio              Disable system-output audio
      --auth-token-file PATH  Require every client to present this token (mode 0600)
      --auth-token-generate   Create the token under $XDG_STATE_HOME/foss-rdp and require it
      --log FILTER            tracing filter, e.g. info or foss_rdp_server=debug

CLI options override FOSS_RDP_ADDR, FOSS_RDP_FPS, FOSS_RDP_BITRATE,
FOSS_RDP_NAME, FOSS_RDP_AUTH_TOKEN_FILE, and RUST_LOG. Host/port override
individual address components. Address options cannot be combined with --host
or --port.

Without --auth-token-file or --auth-token-generate this server has no
authentication and no encryption: use only on a trusted network. A token gates
who may connect but does not encrypt the connection, so a token-protected
server is still for trusted networks until TLS lands (ARCHITECTURE.md §5).
";

const SPECS: &[OptionSpec] = &[
    OptionSpec {
        name: "request-capture-permission",
        short: None,
        takes_value: false,
    },
    OptionSpec {
        name: "no-audio",
        short: None,
        takes_value: false,
    },
    OptionSpec {
        name: "audio-monitor",
        short: None,
        takes_value: true,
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
        name: "listen",
        short: None,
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
        name: "fps",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "encoder",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "x264-helper",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "encoder-preset",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "encoder-usage",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "encoder-frame-skip",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "encoder-slices",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "encoder-threads",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "max-video-size",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "bitrate",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "name",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "display",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "capture-backend",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "input-backend",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "no-input",
        short: None,
        takes_value: false,
    },
    OptionSpec {
        name: "log",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "auth-token-file",
        short: None,
        takes_value: true,
    },
    OptionSpec {
        name: "auth-token-generate",
        short: None,
        takes_value: false,
    },
];

#[derive(Clone, Debug)]
pub struct Config {
    pub address: String,
    pub fps: u32,
    pub bitrate: u32,
    pub max_video_size: Option<(u32, u32)>,
    pub encoder_tuning: foss_rdp_core::codec::openh264::EncoderTuning,
    pub x264: Option<Box<(std::path::PathBuf, &'static str)>>,
    pub encoder_preset: foss_rdp_core::codec::openh264::EncoderPreset,
    pub name: String,
    pub display: Option<u32>,
    pub capture_backend: Option<String>,
    pub input_backend: Option<String>,
    pub no_input: bool,
    pub request_capture_permission: bool,
    pub audio_monitor: Option<String>,
    /// Shared gate for every connection; `None` leaves the transport open.
    pub auth: Option<Arc<AuthToken>>,
    pub log: String,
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
    if !args.positional.is_empty() {
        return Err("server does not accept positional arguments".into());
    }
    let addresses = [
        args.value("listen"),
        args.value("addr"),
        args.value("address"),
    ];
    if addresses.iter().flatten().count() > 1 {
        return Err("supply only one of --listen, --addr, and --address".into());
    }
    let listen = addresses.into_iter().flatten().next();
    let env_addr = env("FOSS_RDP_ADDR");
    let endpoint = resolve_endpoint(
        listen,
        args.value("host"),
        args.value("port"),
        env_addr.as_deref(),
        "0.0.0.0",
        true,
    )?;
    let fps = number("fps", args.value("fps"), env("FOSS_RDP_FPS"), 30)?;
    if !(1..=240).contains(&fps) {
        return Err("--fps must be between 1 and 240".into());
    }
    use foss_rdp_core::codec::openh264::EncoderPreset;
    let (encoder_preset, x264) = match args.value("encoder").unwrap_or("openh264") {
        "openh264" => {
            if args.value("x264-helper").is_some() {
                return Err("--x264-helper requires --encoder x264".into());
            }
            let profile = match args.value("encoder-preset").unwrap_or("balanced") {
                "balanced" => EncoderPreset::Balanced,
                "fast" => EncoderPreset::Fast,
                _ => return Err("OpenH264 --encoder-preset must be balanced or fast".into()),
            };
            (profile, None)
        }
        "x264" => {
            let profile = match args.value("encoder-preset").unwrap_or("ultrafast") {
                "ultrafast" => "ultrafast",
                "superfast" => "superfast",
                _ => return Err("x264 --encoder-preset must be ultrafast or superfast".into()),
            };
            let helper = args
                .value("x264-helper")
                .ok_or("--encoder x264 requires --x264-helper PATH")?;
            for flag in [
                "encoder-usage",
                "encoder-threads",
                "encoder-slices",
                "encoder-frame-skip",
            ] {
                if args.value(flag).is_some() {
                    return Err(format!("--{flag} only applies to OpenH264"));
                }
            }
            (
                EncoderPreset::Balanced,
                Some(Box::new((helper.into(), profile))),
            )
        }
        _ => return Err("--encoder must be openh264 or x264".into()),
    };
    let encoder_tuning = foss_rdp_core::codec::openh264::EncoderTuning {
        frame_skip: args
            .value("encoder-frame-skip")
            .unwrap_or("enabled")
            .parse()
            .map_err(|e| format!("--{e}"))?,
        slices: args
            .value("encoder-slices")
            .unwrap_or("single")
            .parse()
            .map_err(|e| format!("--{e}"))?,
        usage: args
            .value("encoder-usage")
            .unwrap_or("camera")
            .parse()
            .map_err(|e| format!("--{e}"))?,
        threads: args
            .value("encoder-threads")
            .unwrap_or("auto")
            .parse()
            .map_err(|e| format!("--{e}"))?,
    };
    let bitrate = number(
        "bitrate",
        args.value("bitrate"),
        env("FOSS_RDP_BITRATE"),
        8_000_000,
    )?;
    if bitrate == 0 {
        return Err("--bitrate must be greater than zero".into());
    }
    let display = args
        .value("display")
        .map(|value| {
            value
                .parse::<u32>()
                .map_err(|_| "--display must be a non-negative integer".to_string())
        })
        .transpose()?;
    let capture_backend = backend(
        args.value("capture-backend"),
        foss_rdp_core::platform::available_capture_backends(),
        "capture",
    )?;
    let input_backends: &[&str] = if cfg!(target_os = "linux") {
        &["x11", "wayland"]
    } else if cfg!(target_os = "windows") {
        &["sendinput"]
    } else {
        &["cgevent"]
    };
    let input_backend = backend(args.value("input-backend"), input_backends, "input")?;
    if args.flag("no-input") && input_backend.is_some() {
        return Err("--no-input cannot be combined with --input-backend".into());
    }
    let name = args
        .value("name")
        .map(str::to_owned)
        .or_else(|| env("FOSS_RDP_NAME"))
        .or_else(|| env("HOSTNAME"))
        .or_else(|| env("COMPUTERNAME"))
        .unwrap_or_else(|| "foss-rdp server".into());
    let log = args
        .value("log")
        .map(str::to_owned)
        .or_else(|| env("RUST_LOG"))
        .unwrap_or_else(|| "foss_rdp_server=info,info".into());
    if args.flag("no-audio") && args.value("audio-monitor").is_some() {
        return Err("--no-audio cannot be combined with --audio-monitor".into());
    }
    let audio_monitor = if args.flag("no-audio") {
        None
    } else {
        args.value("audio-monitor").map(str::to_owned).or_else(|| {
            if cfg!(target_os = "linux") {
                Some("@DEFAULT_MONITOR@".to_owned())
            } else if cfg!(target_os = "macos") {
                Some("@SYSTEM_OUTPUT@".to_owned())
            } else {
                None
            }
        })
    };
    if let Some(name) = &audio_monitor {
        #[cfg(target_os = "linux")]
        if !foss_rdp_core::audio::valid_monitor(name) {
            return Err("--audio-monitor requires an explicit output .monitor source".into());
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = name;
            if args.value("audio-monitor").is_some() {
                return Err("--audio-monitor is Linux-only".into());
            }
        }
    }
    if args.flag("request-capture-permission") && !cfg!(target_os = "macos") {
        return Err("--request-capture-permission is macOS-only".into());
    }
    let max_video_size = args
        .value("max-video-size")
        .map(parse_video_size)
        .transpose()?;
    // A token file and generation are two ways to name the same secret, so
    // supplying both is a mistake rather than a precedence rule to remember.
    let auth_file = args
        .value("auth-token-file")
        .map(str::to_owned)
        .or_else(|| env("FOSS_RDP_AUTH_TOKEN_FILE"))
        .filter(|value| !value.is_empty());
    let auth = match (auth_file, args.flag("auth-token-generate")) {
        (Some(_), true) => {
            return Err("--auth-token-file and --auth-token-generate are mutually exclusive".into())
        }
        (Some(path), false) => Some(Arc::new(crate::auth::load(std::path::Path::new(&path))?)),
        (None, true) => Some(Arc::new(crate::auth::generate_default()?)),
        (None, false) => None,
    };
    Ok(Action::Run(Config {
        address: endpoint.address(),
        fps,
        bitrate,
        max_video_size,
        x264,
        encoder_preset,
        encoder_tuning,
        name,
        display,
        capture_backend,
        input_backend,
        no_input: args.flag("no-input"),
        request_capture_permission: args.flag("request-capture-permission"),
        audio_monitor,
        auth,
        log,
    }))
}

fn parse_video_size(text: &str) -> Result<(u32, u32), String> {
    text.split_once('x')
        .and_then(|(width, height)| Some((width.parse::<u32>().ok()?, height.parse::<u32>().ok()?)))
        .filter(|&(width, height)| width >= 2 && height >= 2)
        .ok_or_else(|| "--max-video-size must be WxH with both dimensions at least 2".into())
}

fn number(
    name: &str,
    cli: Option<&str>,
    environment: Option<String>,
    default: u32,
) -> Result<u32, String> {
    match cli.or(environment.as_deref()) {
        Some(value) => value
            .parse::<u32>()
            .map_err(|_| format!("--{name} must be a non-negative integer")),
        None => Ok(default),
    }
}

fn backend(value: Option<&str>, available: &[&str], kind: &str) -> Result<Option<String>, String> {
    match value {
        None | Some("auto") => Ok(None),
        Some(value) if available.contains(&value) => Ok(Some(value.to_owned())),
        Some(value) => Err(format!(
            "invalid {kind} backend '{value}'; available: auto, {}",
            available.join(", ")
        )),
    }
}

pub fn help() -> &'static str {
    HELP
}

#[cfg(test)]
mod tests {
    #[test]
    fn video_size_cap_is_opt_in_and_validated() {
        assert_eq!(config(&[], &[]).unwrap().max_video_size, None);
        assert_eq!(
            config(&["--max-video-size", "1920x1200"], &[])
                .unwrap()
                .max_video_size,
            Some((1920, 1200))
        );
        for bad in [
            "1920",
            "axb",
            "0x1200",
            "1920x1",
            "1920x1200x4",
            "4294967296x1200",
        ] {
            assert!(super::parse_video_size(bad).is_err(), "accepted {bad}");
        }
    }

    use super::*;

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
    fn capture_consent_is_explicit_local_and_platform_scoped() {
        assert!(!config(&[], &[]).unwrap().request_capture_permission);
        assert!(
            !config(&[], &[("FOSS_RDP_REQUEST_CAPTURE_PERMISSION", "1")])
                .unwrap()
                .request_capture_permission
        );
        let requested = config(&["--request-capture-permission"], &[]);
        if cfg!(target_os = "macos") {
            assert!(requested.unwrap().request_capture_permission);
        } else {
            assert!(requested.unwrap_err().contains("macOS-only"));
        }
    }

    #[test]
    fn defaults_and_environment_precedence() {
        let parsed = config(
            &[
                "--host",
                "::1",
                "--fps",
                "60",
                "--bitrate",
                "1000000",
                "--name",
                "office",
                "--display",
                "2",
            ],
            &[
                ("FOSS_RDP_ADDR", "0.0.0.0:5000"),
                ("FOSS_RDP_FPS", "20"),
                ("FOSS_RDP_NAME", "old"),
            ],
        )
        .unwrap();
        assert_eq!(parsed.address, "[::1]:5000");
        assert_eq!(
            (parsed.fps, parsed.bitrate, parsed.display),
            (60, 1_000_000, Some(2))
        );
        assert_eq!(parsed.name, "office");
        assert_eq!(config(&[], &[]).unwrap().address, "0.0.0.0:4891");
        assert_eq!(
            config(&["--address", "localhost:5000"], &[])
                .unwrap()
                .address,
            "localhost:5000"
        );
    }

    #[test]
    fn rejects_invalid_or_conflicting_values() {
        for args in [
            &["--fps", "0"][..],
            &["--fps", "241"],
            &["--bitrate", "0"],
            &["--display", "-1"],
            &["--listen", "x:9", "--port", "1"],
            &["--listen", "x:9", "--address", "x:10"],
            &["--no-input", "--input-backend", "x11"],
            &["--capture-backend", "bogus"],
            &["--unknown"],
        ] {
            assert!(config(args, &[]).is_err(), "accepted {args:?}");
        }
        assert!(config(&[], &[("FOSS_RDP_FPS", "bad")]).is_err());
        assert_eq!(
            config(&["--fps", "15"], &[("FOSS_RDP_FPS", "bad")])
                .unwrap()
                .fps,
            15
        );
    }
    #[test]
    fn audio_defaults_and_explicit_disable_are_platform_correct() {
        let default = config(&[], &[]).unwrap();
        if cfg!(target_os = "linux") {
            assert_eq!(default.audio_monitor.as_deref(), Some("@DEFAULT_MONITOR@"));
            assert_eq!(
                config(&["--audio-monitor", "test.monitor"], &[])
                    .unwrap()
                    .audio_monitor
                    .as_deref(),
                Some("test.monitor")
            );
        } else if cfg!(target_os = "macos") {
            assert_eq!(default.audio_monitor.as_deref(), Some("@SYSTEM_OUTPUT@"));
            assert!(config(&["--audio-monitor", "test.monitor"], &[]).is_err());
        } else {
            assert!(default.audio_monitor.is_none());
            assert!(config(&["--audio-monitor", "test.monitor"], &[]).is_err());
        }
        assert!(config(&["--no-audio"], &[])
            .unwrap()
            .audio_monitor
            .is_none());
        assert!(config(&["--no-audio", "--audio-monitor", "test.monitor"], &[]).is_err());
        assert!(config(&["--audio-monitor", "@DEFAULT_SOURCE@"], &[]).is_err());
    }
    #[test]
    fn tuning_is_bounded_explicit_and_default_preserving() {
        use foss_rdp_core::codec::openh264::{EncoderThreads, EncoderTuning, EncoderUsage};
        assert_eq!(
            config(&[], &[]).unwrap().encoder_tuning,
            EncoderTuning::default()
        );
        for usage in ["camera", "screen"] {
            for threads in ["auto", "1", "2", "4"] {
                let tuning = config(
                    &["--encoder-usage", usage, "--encoder-threads", threads],
                    &[],
                )
                .unwrap()
                .encoder_tuning;
                assert_eq!(tuning.usage, usage.parse::<EncoderUsage>().unwrap());
                assert_eq!(tuning.threads, threads.parse::<EncoderThreads>().unwrap());
            }
        }
        for value in ["0", "3", "-1", "65536", "no"] {
            assert!(config(&["--encoder-threads", value], &[]).is_err());
        }
        for skip in ["enabled", "disabled"] {
            assert_eq!(
                config(&["--encoder-frame-skip", skip], &[])
                    .unwrap()
                    .encoder_tuning
                    .frame_skip
                    .name(),
                skip
            );
        }
        for skip in ["false", "0", "off", "", "auto"] {
            assert!(config(&["--encoder-frame-skip", skip], &[]).is_err());
        }
        assert!(config(&["--encoder-frame-skip"], &[]).is_err());
        for slices in ["single", "2", "4"] {
            assert_eq!(
                config(&["--encoder-slices", slices], &[])
                    .unwrap()
                    .encoder_tuning
                    .slices
                    .name(),
                slices
            );
        }
        for slices in ["0", "1", "3", "8", "auto", ""] {
            assert!(config(&["--encoder-slices", slices], &[]).is_err());
        }
        assert!(config(&["--encoder-slices"], &[]).is_err());
        assert!(config(&["--encoder-usage", "other"], &[]).is_err());
        assert!(config(&["--encoder-usage"], &[]).is_err());
    }

    #[test]
    fn x264_profiles_require_a_helper_and_reject_openh264_options() {
        let base = ["--encoder", "x264", "--x264-helper", "./x264-helper"];
        assert_eq!(config(&base, &[]).unwrap().x264.unwrap().1, "ultrafast");
        assert!(config(&["--encoder", "x264"], &[]).is_err());
        for extra in [["--encoder-preset", "balanced"], ["--encoder-threads", "2"]] {
            assert!(config(&[base.as_slice(), &extra].concat(), &[]).is_err());
        }
        assert_eq!(
            config(
                &[base.as_slice(), &["--encoder-preset", "superfast"]].concat(),
                &[]
            )
            .unwrap()
            .x264
            .unwrap()
            .1,
            "superfast"
        );
    }

    #[test]
    fn encoder_preset_is_explicit_and_defaults_to_balanced() {
        use foss_rdp_core::codec::openh264::EncoderPreset;
        assert_eq!(
            config(&[], &[]).unwrap().encoder_preset,
            EncoderPreset::Balanced
        );
        assert_eq!(
            config(&["--encoder-preset", "fast"], &[])
                .unwrap()
                .encoder_preset,
            EncoderPreset::Fast
        );
        assert!(config(&["--encoder-preset", "unknown"], &[]).is_err());
    }
}
