//! Small shared command-line helpers for the server and desktop CLI client.

use std::collections::{HashMap, HashSet};
use std::net::Ipv6Addr;

/// A recognized option. Short names are single characters, not clusters.
pub struct OptionSpec {
    pub name: &'static str,
    pub short: Option<char>,
    pub takes_value: bool,
}

/// Parsed options and positional arguments.
pub struct Arguments {
    values: HashMap<&'static str, String>,
    flags: HashSet<&'static str>,
    pub positional: Vec<String>,
}

impl Arguments {
    pub fn value(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    pub fn flag(&self, name: &str) -> bool {
        self.flags.contains(name)
    }
}

/// Parse options, accepting `--key=value`, `--key value`, and `-k value`.
/// Unknown, repeated, and incomplete options are errors, never ignored.
pub fn parse<I>(args: I, specs: &[OptionSpec]) -> Result<Arguments, String>
where
    I: IntoIterator<Item = String>,
{
    let mut result = Arguments {
        values: HashMap::new(),
        flags: HashSet::new(),
        positional: Vec::new(),
    };
    let mut args = args.into_iter();
    let mut positional_only = false;
    while let Some(arg) = args.next() {
        if positional_only {
            result.positional.push(arg);
            continue;
        }
        if arg == "--" {
            positional_only = true;
            continue;
        }
        let (spec, inline) = if let Some(long) = arg.strip_prefix("--") {
            let (name, value) = long
                .split_once('=')
                .map_or((long, None), |(k, v)| (k, Some(v)));
            let spec = specs
                .iter()
                .find(|spec| spec.name == name)
                .ok_or_else(|| format!("unknown option --{name}"))?;
            (spec, value)
        } else if let Some(short) = arg.strip_prefix('-') {
            if short.is_empty() {
                result.positional.push(arg);
                continue;
            }
            let mut chars = short.chars();
            let c = chars.next().unwrap();
            if chars.next().is_some() {
                return Err(format!("unknown option {arg}"));
            }
            let spec = specs
                .iter()
                .find(|spec| spec.short == Some(c))
                .ok_or_else(|| format!("unknown option -{c}"))?;
            (spec, None)
        } else {
            result.positional.push(arg);
            continue;
        };
        if result.values.contains_key(spec.name) || result.flags.contains(spec.name) {
            return Err(format!("--{} may only be specified once", spec.name));
        }
        if spec.takes_value {
            let value = match inline {
                Some(value) => value.to_owned(),
                None => args
                    .next()
                    .filter(|value| !value.starts_with('-'))
                    .ok_or_else(|| format!("--{} requires a value", spec.name))?,
            };
            if value.is_empty() {
                return Err(format!("--{} requires a nonempty value", spec.name));
            }
            result.values.insert(spec.name, value);
        } else {
            if inline.is_some() {
                return Err(format!("--{} does not take a value", spec.name));
            }
            result.flags.insert(spec.name);
        }
    }
    Ok(result)
}

/// Host and port for a listener or connection. IPv6 addresses are formatted
/// with brackets when converted to a `host:port` string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
}

impl Endpoint {
    /// Parse a hostname, IPv4, bracketed IPv6, or any of those with a port.
    /// Bare IPv6 is accepted only without a port; use brackets to supply one.
    pub fn parse(value: &str, default_port: u16, allow_zero: bool) -> Result<Self, String> {
        let (host, port) = if let Some(rest) = value.strip_prefix('[') {
            let (host, suffix) = rest
                .split_once(']')
                .ok_or("missing closing ']' in address")?;
            if host.parse::<Ipv6Addr>().is_err() {
                return Err("brackets are only valid around IPv6 addresses".into());
            }
            let port = if suffix.is_empty() {
                default_port
            } else {
                parse_port(
                    suffix
                        .strip_prefix(':')
                        .ok_or("expected :PORT after ']' in address")?,
                    allow_zero,
                )?
            };
            (host, port)
        } else if value.parse::<Ipv6Addr>().is_ok() {
            (value, default_port)
        } else if let Some((host, port)) = value.rsplit_once(':') {
            if host.contains(':') {
                return Err("bracket IPv6 addresses when specifying a port".into());
            }
            (host, parse_port(port, allow_zero)?)
        } else {
            (value, default_port)
        };
        validate_host(host)?;
        Ok(Self {
            host: host.to_owned(),
            port,
        })
    }

    pub fn set_host(&mut self, value: &str) -> Result<(), String> {
        let host = if value.starts_with('[') && value.ends_with(']') {
            let inner = &value[1..value.len() - 1];
            inner.parse::<Ipv6Addr>().map_err(|_| "invalid IPv6 host")?;
            inner
        } else {
            value
        };
        validate_host(host)?;
        if host.contains(':') && host.parse::<Ipv6Addr>().is_err() {
            return Err("--host must be a hostname or IP address, without a port".into());
        }
        self.host = host.to_owned();
        Ok(())
    }

    pub fn address(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }
}

/// Combine an explicit address or host/port overrides with an environment
/// default. Explicit CLI values take priority; address and host/port flags
/// cannot be mixed because doing so would be ambiguous.
pub fn resolve_endpoint(
    address: Option<&str>,
    host: Option<&str>,
    port: Option<&str>,
    env_address: Option<&str>,
    default_host: &str,
    allow_zero: bool,
) -> Result<Endpoint, String> {
    if address.is_some() && (host.is_some() || port.is_some()) {
        return Err("an address cannot be combined with --host or --port".into());
    }
    let default = Endpoint {
        host: default_host.to_owned(),
        port: 4891,
    };
    let mut endpoint = if let Some(address) = address {
        Endpoint::parse(address, 4891, allow_zero)?
    } else if host.is_some() && port.is_some() {
        default
    } else if let Some(address) = env_address {
        Endpoint::parse(address, 4891, allow_zero)?
    } else {
        default
    };
    if let Some(host) = host {
        endpoint.set_host(host)?;
    }
    if let Some(port) = port {
        endpoint.port = parse_port(port, allow_zero)?;
    }
    Ok(endpoint)
}

fn validate_host(host: &str) -> Result<(), String> {
    if host.is_empty() || host.chars().any(char::is_whitespace) || host.contains(['[', ']']) {
        return Err("host must be a nonempty hostname or IP address".into());
    }
    Ok(())
}

pub fn parse_port(value: &str, allow_zero: bool) -> Result<u16, String> {
    let port = value
        .parse::<u16>()
        .map_err(|_| "port must be an integer from 0 to 65535")?;
    if port == 0 && !allow_zero {
        return Err("port must be from 1 to 65535".into());
    }
    Ok(port)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_handles_hostnames_ipv4_and_ipv6() {
        assert_eq!(
            Endpoint::parse("example.org:1234", 4891, false)
                .unwrap()
                .address(),
            "example.org:1234"
        );
        assert_eq!(
            Endpoint::parse("127.0.0.1", 4891, false).unwrap().address(),
            "127.0.0.1:4891"
        );
        assert_eq!(
            Endpoint::parse("[::1]:5555", 4891, false)
                .unwrap()
                .address(),
            "[::1]:5555"
        );
        assert_eq!(
            Endpoint::parse("::1", 4891, false).unwrap().address(),
            "[::1]:4891"
        );
        for bad in ["", ":123", "host:abc", "[::1", "host:0", "host:65536"] {
            assert!(Endpoint::parse(bad, 4891, false).is_err(), "accepted {bad}");
        }
        assert_eq!(
            Endpoint::parse("[::]:0", 4891, true).unwrap().address(),
            "[::]:0"
        );
    }

    #[test]
    fn option_errors_are_reported() {
        let specs = [
            OptionSpec {
                name: "port",
                short: Some('p'),
                takes_value: true,
            },
            OptionSpec {
                name: "smoke",
                short: None,
                takes_value: false,
            },
        ];
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let parsed = parse(args(&["--port=123", "--smoke", "host"]), &specs).unwrap();
        assert_eq!(parsed.value("port"), Some("123"));
        assert!(parsed.flag("smoke"));
        assert_eq!(parsed.positional, ["host"]);
        for bad in [
            &["--port"][..],
            &["-p", "--smoke"],
            &["--port=1", "-p", "2"],
            &["--bogus"],
            &["--smoke=yes"],
        ] {
            assert!(parse(args(bad), &specs).is_err());
        }
    }
}
