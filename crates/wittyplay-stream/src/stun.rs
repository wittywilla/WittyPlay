// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! The one thing WebRTC needs a STUN server for here: learning the address the internet sees this
//! machine at. A binding request goes out from the same socket that carries the media, and the
//! answer names the address.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

const MAGIC: u32 = 0x2112_A442;
const BINDING_REQUEST: u16 = 0x0001;
const BINDING_SUCCESS: u16 = 0x0101;
const XOR_MAPPED_ADDRESS: u16 = 0x0020;
const MAPPED_ADDRESS: u16 = 0x0001;

/// A binding request with this transaction id.
pub fn binding_request(tid: [u8; 12]) -> Vec<u8> {
    let mut b = Vec::with_capacity(20);
    b.extend_from_slice(&BINDING_REQUEST.to_be_bytes());
    b.extend_from_slice(&0u16.to_be_bytes());
    b.extend_from_slice(&MAGIC.to_be_bytes());
    b.extend_from_slice(&tid);
    b
}

/// Says whether a datagram looks like a STUN message at all (as opposed to DTLS or RTP).
pub fn looks_like_stun(p: &[u8]) -> bool {
    p.len() >= 20 && p[0] & 0xC0 == 0 && p[4..8] == MAGIC.to_be_bytes()
}

/// Reads a binding success response: its transaction id and the address it reports.
pub fn parse_binding_success(p: &[u8]) -> Option<([u8; 12], SocketAddr)> {
    if !looks_like_stun(p) || u16::from_be_bytes([p[0], p[1]]) != BINDING_SUCCESS {
        return None;
    }
    let len = u16::from_be_bytes([p[2], p[3]]) as usize;
    let body = p.get(20..20 + len)?;
    let tid: [u8; 12] = p[8..20].try_into().ok()?;
    let mut at = 0;
    let mut mapped = None;
    while at + 4 <= body.len() {
        let t = u16::from_be_bytes([body[at], body[at + 1]]);
        let l = u16::from_be_bytes([body[at + 2], body[at + 3]]) as usize;
        let v = body.get(at + 4..at + 4 + l)?;
        match t {
            XOR_MAPPED_ADDRESS => return decode(v, true, &tid).map(|a| (tid, a)),
            MAPPED_ADDRESS => mapped = decode(v, false, &tid),
            _ => {}
        }
        at += 4 + ((l + 3) & !3);
    }
    mapped.map(|a| (tid, a))
}

fn decode(v: &[u8], xor: bool, tid: &[u8; 12]) -> Option<SocketAddr> {
    if v.len() < 4 {
        return None;
    }
    let mut port = u16::from_be_bytes([v[2], v[3]]);
    if xor {
        port ^= (MAGIC >> 16) as u16;
    }
    match v[1] {
        1 if v.len() >= 8 => {
            let mut a: [u8; 4] = v[4..8].try_into().ok()?;
            if xor {
                for (x, m) in a.iter_mut().zip(MAGIC.to_be_bytes()) {
                    *x ^= m;
                }
            }
            Some(SocketAddr::new(IpAddr::V4(Ipv4Addr::from(a)), port))
        }
        2 if v.len() >= 20 => {
            let mut a: [u8; 16] = v[4..20].try_into().ok()?;
            if xor {
                let mut key = [0u8; 16];
                key[..4].copy_from_slice(&MAGIC.to_be_bytes());
                key[4..].copy_from_slice(tid);
                for (x, m) in a.iter_mut().zip(key) {
                    *x ^= m;
                }
            }
            Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::from(a)), port))
        }
        _ => None,
    }
}

/// The host and port of a `stun:host:port` (or `stuns:`) address; the port is 3478 when left out.
pub fn parse_server(url: &str) -> Option<(String, u16)> {
    let rest = url.strip_prefix("stun:").or_else(|| url.strip_prefix("stuns:"))?;
    let rest = rest.split('?').next().unwrap_or(rest);
    if let Some(v6) = rest.strip_prefix('[') {
        let (host, tail) = v6.split_once(']')?;
        let port = tail.strip_prefix(':').map_or(Some(3478), |p| p.parse().ok())?;
        return Some((host.to_string(), port));
    }
    match rest.rsplit_once(':') {
        Some((h, p)) => Some((h.to_string(), p.parse().ok()?)),
        None if !rest.is_empty() => Some((rest.to_string(), 3478)),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn success(tid: [u8; 12], addr: SocketAddr) -> Vec<u8> {
        let mut attr = vec![0u8, 1];
        let SocketAddr::V4(v4) = addr else { panic!("v4 only") };
        attr.extend_from_slice(&(v4.port() ^ (MAGIC >> 16) as u16).to_be_bytes());
        for (x, m) in v4.ip().octets().iter().zip(MAGIC.to_be_bytes()) {
            attr.push(x ^ m);
        }
        let mut b = Vec::new();
        b.extend_from_slice(&BINDING_SUCCESS.to_be_bytes());
        b.extend_from_slice(&((attr.len() + 4) as u16).to_be_bytes());
        b.extend_from_slice(&MAGIC.to_be_bytes());
        b.extend_from_slice(&tid);
        b.extend_from_slice(&XOR_MAPPED_ADDRESS.to_be_bytes());
        b.extend_from_slice(&(attr.len() as u16).to_be_bytes());
        b.extend_from_slice(&attr);
        b
    }

    #[test]
    fn a_binding_answer_names_the_address() {
        let tid = [7u8; 12];
        assert!(looks_like_stun(&binding_request(tid)));
        let addr: SocketAddr = "203.0.113.9:40001".parse().unwrap();
        assert_eq!(parse_binding_success(&success(tid, addr)), Some((tid, addr)));
        assert_eq!(parse_binding_success(&binding_request(tid)), None);
        assert_eq!(parse_binding_success(&[1, 2, 3]), None);
    }

    #[test]
    fn servers_are_read() {
        assert_eq!(parse_server("stun:stun.example.org:19302"), Some(("stun.example.org".into(), 19302)));
        assert_eq!(parse_server("stun:stun.example.org"), Some(("stun.example.org".into(), 3478)));
        assert_eq!(parse_server("stun:[2001:db8::1]:3479"), Some(("2001:db8::1".into(), 3479)));
        assert_eq!(parse_server("turn:x"), None);
    }
}
