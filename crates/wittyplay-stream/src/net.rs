// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Where the server can be reached: a container on its own network, the address a device reached
//! the server by, and which addresses WebRTC offers.

use std::net::IpAddr;
use std::path::Path;
use std::sync::OnceLock;

use crate::config::Config;

/// Says this runs in a container on its own private network (Docker's usual bridge), where WebRTC
/// can only offer that network's address and a port no one published: no browser gets through, and
/// trying first only delays the WebSocket, which uses the server's own port. A container on the
/// host's network sees the host's `docker0`; one that sees no `docker0` is bridged.
/// [`Config::behind_bridge`] overrides this, for tests.
pub fn behind_bridge() -> bool {
    static BRIDGED: OnceLock<bool> = OnceLock::new();
    *BRIDGED.get_or_init(|| {
        if !in_container() {
            return false;
        }
        match if_addrs::get_if_addrs() {
            Ok(list) => !list.iter().any(|i| i.name == "docker0"),
            Err(_) => false,
        }
    })
}

fn in_container() -> bool {
    if std::env::var("WMS_DOCKER").as_deref() == Ok("1") {
        return true;
    }
    ["/.dockerenv", "/run/.containerenv"].iter().any(|f| Path::new(f).exists())
}

impl Config {
    fn bridged(&self) -> bool {
        self.behind_bridge.unwrap_or_else(behind_bridge)
    }

    /// WebRTC can be offered to a device that reached the server at `reached` (an IP address, or
    /// ""). Behind a bridge it needs a UDP port published at the same number (Settings, Games), and
    /// an address to offer: the one set there, or else the one the device reached the server by,
    /// which is the host's when only ports are published.
    pub fn web_rtc_reachable(&self, reached: &str) -> bool {
        self.loopback_only || !self.bridged() || (self.udp_ports.is_some() && (!self.public_ips.is_empty() || !reached.is_empty()))
    }

    /// The addresses WebRTC offers a device as this machine's: the ones set in Settings, Games;
    /// behind a bridge with none set, the one the device reached the server by.
    pub fn offered_ips(&self, reached: &str) -> Vec<String> {
        if !self.public_ips.is_empty() {
            return self.public_ips.clone();
        }
        if !reached.is_empty() && !self.loopback_only && self.bridged() {
            return vec![reached.to_string()];
        }
        Vec::new()
    }
}

/// The IP address in an `X-Witty-Reached` value (`host:port`, `[v6]:port` or a bare host), or ""
/// when it names the server by a name rather than an address: WebRTC can only offer an address,
/// and looking a name up here could give a container's own.
pub fn reached_ip(v: &str) -> String {
    if v.is_empty() || v.len() > 300 {
        return String::new();
    }
    let mut host = v;
    if let Some(rest) = v.strip_prefix('[') {
        // [v6]:port or [v6]
        let Some(end) = rest.find(']') else { return String::new() };
        host = &rest[..end];
        let tail = &rest[end + 1..];
        if !tail.is_empty() {
            let Some(port) = tail.strip_prefix(':') else { return String::new() };
            if port.parse::<u16>().is_err() {
                return String::new();
            }
        }
    } else if v.matches(':').count() == 1 {
        let (h, port) = v.split_once(':').unwrap_or((v, ""));
        if port.parse::<u16>().is_err() {
            return String::new();
        }
        host = h;
    }
    if host.contains('%') {
        return String::new(); // a zone means nothing to another machine
    }
    let Ok(ip) = host.parse::<IpAddr>() else { return String::new() };
    if ip.is_unspecified() || ip.is_multicast() {
        return String::new();
    }
    let ip = match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(v6),
        },
        v4 => v4,
    };
    ip.to_string()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::{ClientKind, Manager};

    #[test]
    fn reached_ip_reads_as_go_does() {
        let long = "1".repeat(400);
        for (input, want) in [
            ("", ""),
            ("192.168.1.20:9797", "192.168.1.20"),
            ("192.168.1.20", "192.168.1.20"),
            ("[fd00::20]:9797", "fd00::20"),
            ("[::ffff:10.0.0.5]:9797", "10.0.0.5"),
            ("nas.local:9797", ""),
            ("media.example.com", ""),
            ("0.0.0.0:9797", ""),
            ("[::]:9797", ""),
            ("224.0.0.1:9797", ""),
            ("[fe80::1%eth0]:9797", ""),
            ("1.2.3.4:9797, 5.6.7.8", ""),
            (long.as_str(), ""),
        ] {
            assert_eq!(reached_ip(input), want, "reached_ip({input:?})");
        }
    }

    /// In a container on its own network with only a UDP port published, the address the device
    /// reached the server by is the host's, so WebRTC can be offered at it.
    #[test]
    fn web_rtc_behind_a_bridge_at_the_reached_address() {
        let enc: Arc<dyn Fn(&str) -> bool + Send + Sync> = Arc::new(|n| n == "libx264");
        let bridged = Config { have_encoder: enc.clone(), udp_ports: Some((9798, 9798)), behind_bridge: Some(true), ..Config::default() };
        let m = Manager::new(bridged.clone());
        assert_eq!(m.modes_at(ClientKind::Browser, "192.168.1.20")[0].id, "webrtc", "a published port and an address the device reached");
        assert_eq!(m.modes_at(ClientKind::Browser, "")[0].id, "ws-h264", "reached by a name, nothing to offer");
        let no_port = Manager::new(Config { udp_ports: None, ..bridged.clone() });
        assert_eq!(no_port.modes_at(ClientKind::Browser, "192.168.1.20")[0].id, "ws-h264", "no port published");
        let set = Config { public_ips: vec!["203.0.113.9".into()], ..bridged.clone() };
        assert_eq!(set.offered_ips("192.168.1.20"), vec!["203.0.113.9".to_string()], "an address set in Settings comes first");
        let host = Config { behind_bridge: Some(false), udp_ports: Some((9798, 9798)), ..bridged };
        assert!(host.offered_ips("192.168.1.20").is_empty(), "on the host's network its own addresses are right");
    }
}
