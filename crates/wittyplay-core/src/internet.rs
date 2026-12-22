// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! Which addresses are on the public internet: what a fetch from an address someone typed (a core,
//! a file) may reach. One answer for every caller, so none is laxer than another.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Whether `ip` is on the public internet. False for this machine, private and link-local
/// networks, shared address space, documentation and benchmark ranges, and for the IPv6 addresses
/// that carry one of those for a gateway to unwrap (IPv4-mapped, NAT64, 6to4, Teredo).
pub fn on_the_internet(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v4_on_the_internet(v),
        IpAddr::V6(v) => v6_on_the_internet(v),
    }
}

fn v4_on_the_internet(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let in_net = |net: [u8; 4], bits: u32| (u32::from(ip) ^ u32::from(Ipv4Addr::from(net))) >> (32 - bits) == 0;
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_unspecified()
        || o[0] == 0 // 0.0.0.0/8
        || in_net([100, 64, 0, 0], 10) // shared address space
        || in_net([192, 0, 0, 0], 24)
        || in_net([192, 0, 2, 0], 24)
        || in_net([198, 18, 0, 0], 15) // benchmarks
        || in_net([198, 51, 100, 0], 24)
        || in_net([203, 0, 113, 0], 24)
        || o[0] >= 240) // reserved, and broadcast
}

fn v6_on_the_internet(ip: Ipv6Addr) -> bool {
    if let Some(m) = ip.to_ipv4_mapped() {
        return v4_on_the_internet(m);
    }
    let s = ip.segments();
    let o = ip.octets();
    let inner = |a: [u8; 4]| v4_on_the_internet(Ipv4Addr::from(a));
    if s[0] == 0x0064 && s[1] == 0xff9b {
        return inner([o[12], o[13], o[14], o[15]]); // NAT64
    }
    if s[0] == 0x2002 {
        return inner([o[2], o[3], o[4], o[5]]); // 6to4
    }
    if s[0] == 0x2001 && s[1] == 0 {
        return false; // Teredo
    }
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_unique_local()
        || ip.is_unicast_link_local()
        || (s[0] & 0xffc0) == 0xfec0 // site-local
        || (s[0] == 0x2001 && s[1] == 0x0db8)) // documentation
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A core fetched from an address someone typed can't be used to reach this machine or its
    /// network, however that address is written.
    #[test]
    fn fetched_addresses_are_on_the_internet() {
        for (addr, want) in [
            ("8.8.8.8", true),
            ("1.1.1.1", true),
            ("2606:4700:4700::1111", true),
            ("127.0.0.1", false),
            ("10.0.0.1", false),
            ("172.16.0.1", false),
            ("192.168.1.1", false),
            ("169.254.169.254", false),
            ("0.0.0.0", false),
            ("100.64.0.1", false),
            ("::1", false),
            ("::", false),
            ("fe80::1", false),
            ("fc00::1", false),
            ("ff02::1", false),
            ("::ffff:127.0.0.1", false),
            ("::ffff:169.254.169.254", false),
            ("64:ff9b::7f00:1", false),
            ("64:ff9b::a9fe:a9fe", false),
            ("64:ff9b::a00:1", false),
            ("2002:7f00:1::", false),
            ("2002:a00:1::", false),
            ("2001:0:0:0::1", false),
            ("198.18.0.1", false),
            ("192.0.2.1", false),
            ("240.0.0.1", false),
        ] {
            let ip: IpAddr = addr.parse().unwrap_or_else(|_| panic!("{addr} isn't an address"));
            assert_eq!(on_the_internet(ip), want, "{addr}");
        }
    }
}
