// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Where the daemon is: `DOCKER_HOST`, or the platform's default.

use std::path::PathBuf;

use crate::Error;

/// A daemon's address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// A Unix socket.
    Unix(PathBuf),
    /// Plain TCP, as `host:port`.
    Tcp(String),
    /// A Windows named pipe, as `\\.\pipe\name`.
    Pipe(String),
}

impl Endpoint {
    /// Says where it is, for a settings page.
    pub fn describe(&self) -> String {
        match self {
            Endpoint::Unix(p) => format!("unix://{}", p.display()),
            Endpoint::Tcp(a) => format!("tcp://{a}"),
            Endpoint::Pipe(n) => format!("npipe://{}", n.replace('\\', "/")),
        }
    }
}

/// Reads a `DOCKER_HOST` value. Empty is the platform's default socket.
pub fn parse_host(host: &str) -> Result<Endpoint, Error> {
    if host.is_empty() {
        #[cfg(windows)]
        return Ok(Endpoint::Pipe(r"\\.\pipe\docker_engine".to_string()));
        #[cfg(not(windows))]
        return Ok(Endpoint::Unix(PathBuf::from("/var/run/docker.sock")));
    }
    let (scheme, rest) = host
        .split_once("://")
        .ok_or_else(|| Error::msg(format!("the Docker address {host:?} isn't one: it needs unix://, tcp:// or npipe://")))?;
    match scheme {
        "unix" => {
            if rest.is_empty() {
                return Err(Error::msg("the Docker address names no socket"));
            }
            Ok(Endpoint::Unix(PathBuf::from(rest)))
        }
        "tcp" | "http" => {
            if rest.is_empty() {
                return Err(Error::msg("the Docker address names no host"));
            }
            let rest = rest.trim_end_matches('/');
            let addr = if rest.contains(':') { rest.to_string() } else { format!("{rest}:2375") };
            if std::env::var("DOCKER_TLS_VERIFY").is_ok_and(|v| !v.is_empty()) {
                return Err(Error::msg("Docker over TLS isn't supported here; use the daemon's socket"));
            }
            Ok(Endpoint::Tcp(addr))
        }
        "npipe" => Ok(Endpoint::Pipe(rest.replace('/', "\\"))),
        other => Err(Error::msg(format!("Docker over {other} isn't supported here; use the daemon's socket"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn docker_host_is_read() {
        assert_eq!(parse_host("unix:///run/user/1000/docker.sock").unwrap(), Endpoint::Unix("/run/user/1000/docker.sock".into()));
        assert_eq!(parse_host("tcp://10.0.0.2:2376").unwrap(), Endpoint::Tcp("10.0.0.2:2376".into()));
        assert_eq!(parse_host("tcp://10.0.0.2").unwrap(), Endpoint::Tcp("10.0.0.2:2375".into()));
        assert_eq!(parse_host("npipe:////./pipe/docker_engine").unwrap(), Endpoint::Pipe(r"\\.\pipe\docker_engine".into()));
        assert!(parse_host("ssh://me@host").is_err());
        assert!(parse_host("nonsense").is_err());
        assert!(parse_host("").is_ok());
    }
}
