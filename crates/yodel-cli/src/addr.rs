use std::{
    fmt,
    net::{IpAddr, Ipv6Addr},
    str::FromStr,
};

use anyhow::{Context, Error, Result, bail};
use yodel_proto::DEFAULT_PORT;

/// A server as typed by the user: `host`, `host:port`, or an IP address.
/// IPv6 needs brackets only when a port follows, e.g. `[::1]:5316`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerAddr {
    pub host: String,
    pub port: u16,
}

impl FromStr for ServerAddr {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self> {
        // First, because a bare IPv6 address is full of colons.
        if s.parse::<IpAddr>().is_ok() {
            return Ok(Self {
                host: s.to_string(),
                port: DEFAULT_PORT,
            });
        }

        let (host, port) = if let Some(rest) = s.strip_prefix('[') {
            let (host, after) = rest.split_once(']').context("missing ']'")?;
            host.parse::<Ipv6Addr>()
                .context("expected an IPv6 address inside []")?;
            match after {
                "" => (host, None),
                _ => (
                    host,
                    Some(after.strip_prefix(':').context("expected ':' after ']'")?),
                ),
            }
        } else {
            match s.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (s, None),
            }
        };

        if host.is_empty() {
            bail!("host is empty");
        }
        let port = match port {
            Some(port) => port.parse().context("invalid port")?,
            None => DEFAULT_PORT,
        };
        Ok(Self {
            host: host.to_string(),
            port,
        })
    }
}

impl fmt::Display for ServerAddr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.host.contains(':') {
            write!(f, "[{}]:{}", self.host, self.port)
        } else {
            write!(f, "{}:{}", self.host, self.port)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_addresses() {
        let cases = [
            ("example.com", "example.com", DEFAULT_PORT),
            ("example.com:99", "example.com", 99),
            ("10.0.0.1", "10.0.0.1", DEFAULT_PORT),
            ("10.0.0.1:99", "10.0.0.1", 99),
            ("::1", "::1", DEFAULT_PORT),
            ("[::1]", "::1", DEFAULT_PORT),
            ("[::1]:99", "::1", 99),
        ];
        for (input, host, port) in cases {
            let addr: ServerAddr = input.parse().unwrap();
            assert_eq!((addr.host.as_str(), addr.port), (host, port), "{input}");
        }
    }

    #[test]
    fn rejects_invalid_addresses() {
        for input in [
            "",
            ":99",
            "host:",
            "host:abc",
            "host:99999",
            "a:b:1",
            "[::1",
            "[::1]99",
            "[host]:1",
        ] {
            assert!(input.parse::<ServerAddr>().is_err(), "{input}");
        }
    }
}
