// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

//! A network that isn't this machine, for measuring how a stream copes with one: its settings, and
//! the arithmetic the UDP and TCP relays share. Nothing here touches a socket.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// What the network does to what goes through it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Impairment {
    /// How long a round trip waits, split between the two ways.
    pub delay: Duration,
    /// How much more a packet may be held, from nothing up to this.
    pub jitter: Duration,
    /// How much of what reaches the browser is lost, from 0 to 1.
    pub loss: f64,
    /// How fast the link to the browser is, in kilobits a second; 0 for no limit.
    pub kbps: u32,
    /// How much a limited link may hold waiting before it loses what comes next.
    pub queue: Duration,
}

impl Default for Impairment {
    fn default() -> Self {
        Impairment { delay: Duration::ZERO, jitter: Duration::ZERO, loss: 0.0, kbps: 0, queue: Duration::from_millis(100) }
    }
}

/// Reads `delay=30,jitter=5,loss=2,kbps=3000,queue=100`: times in milliseconds, loss in percent, and
/// speed in kilobits a second. Nothing at all is a network with no fault in it.
pub fn parse_impairment(s: &str) -> Result<Impairment, String> {
    let mut im = Impairment::default();
    if s.is_empty() {
        return Ok(im);
    }
    for kv in s.split(',') {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        let n: f64 = v.parse().ok().filter(|n: &f64| n.is_finite() && *n >= 0.0).ok_or_else(|| format!("can't read {kv:?}"))?;
        let ms = || Duration::try_from_secs_f64(n / 1000.0).map_err(|_| format!("can't read {kv:?}"));
        match k {
            "delay" => im.delay = ms()?,
            "jitter" => im.jitter = ms()?,
            "loss" => im.loss = (n / 100.0).min(1.0),
            "kbps" => im.kbps = n.min(f64::from(u32::MAX)) as u32,
            "queue" => im.queue = ms()?,
            _ => return Err(format!("no such setting: {k}")),
        }
    }
    Ok(im)
}

impl Impairment {
    /// How long a packet waits for the one way it is going, before the link's own time: half the
    /// delay, and any jitter on top. `unit` is a number from 0 up to 1.
    pub fn one_way(&self, unit: f64) -> Duration {
        self.delay / 2 + self.jitter.mul_f64(unit.clamp(0.0, 1.0))
    }
}

/// A source of numbers from 0 up to 1 that any thread may use. It is for scattering packets, not
/// for secrets.
#[derive(Debug)]
pub struct Rng(AtomicU64);

impl Default for Rng {
    fn default() -> Self {
        Rng::new()
    }
}

impl Rng {
    /// Starts from a number the system chooses.
    pub fn new() -> Rng {
        let mut b = [0u8; 8];
        let seed = match getrandom::fill(&mut b) {
            Ok(()) => u64::from_le_bytes(b),
            Err(_) => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64),
        };
        Rng::seeded(seed)
    }

    /// Starts from this number, which gives the same run of numbers each time.
    pub fn seeded(seed: u64) -> Rng {
        Rng(AtomicU64::new(seed))
    }

    /// The next number, from 0 up to but not including 1.
    pub fn unit(&self) -> f64 {
        // SplitMix64: each call takes the next step of a counter and mixes it.
        let mut z = self.0.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed).wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// A link of limited speed, with a queue in front of it: when the time the queue holds is more than
/// it may, what comes next is lost.
#[derive(Debug, Default)]
pub struct Link {
    /// When the link is next free, in nanoseconds on the same clock as `now`.
    busy: i64,
}

impl Link {
    /// Puts a packet of this many bytes on the link at `now` (nanoseconds from some start) and says
    /// how long until it is off the other end, or `None` if the queue was too long and it is lost.
    /// `limit` is how long a queue may be; `None` queues without end, which is what a link does
    /// that pushes back on its sender instead.
    pub fn send(&mut self, now: i64, bytes: usize, kbps: u32, limit: Option<Duration>) -> Option<Duration> {
        if kbps == 0 {
            return Some(Duration::ZERO);
        }
        let free = self.busy.max(now);
        if let Some(q) = limit
            && free - now > i64::try_from(q.as_nanos()).unwrap_or(i64::MAX)
        {
            return None;
        }
        let took = (bytes as i64).saturating_mul(8).saturating_mul(1_000_000) / i64::from(kbps);
        self.busy = free.saturating_add(took);
        Some(Duration::from_nanos((self.busy - now).max(0) as u64))
    }
}

/// Points a WebRTC answer's host candidates at the relay instead of the server's port, so that
/// everything the browser sends and receives goes through it.
pub fn point_at_relay(sdp: &str, server_port: u16, relay_port: u16) -> String {
    let mut out = String::with_capacity(sdp.len());
    for line in sdp.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        match rewrite_candidate(body, server_port, relay_port) {
            Some(new) => {
                out.push_str(&new);
                out.push_str(&line[body.len()..]);
            }
            None => out.push_str(line),
        }
    }
    out
}

fn rewrite_candidate(line: &str, server_port: u16, relay_port: u16) -> Option<String> {
    let rest = line.strip_prefix("a=candidate:")?;
    let relay = relay_port.to_string();
    let mut f: Vec<&str> = rest.split(' ').collect();
    if f.len() < 8 || !f[2].eq_ignore_ascii_case("udp") || f[5] != server_port.to_string() || f[6] != "typ" || f[7] != "host" {
        return None;
    }
    f[5] = relay.as_str();
    Some(format!("a=candidate:{}", f.join(" ")))
}

/// What one segment of a TCP stream carries on most networks.
pub const TCP_SEGMENT: usize = 1448;

/// Cuts what one read gave into the segments TCP would send, as (start, end).
pub fn segments(n: usize) -> Vec<(usize, usize)> {
    (0..n.div_ceil(TCP_SEGMENT)).map(|i| (i * TCP_SEGMENT, ((i + 1) * TCP_SEGMENT).min(n))).collect()
}

/// How long a lost segment arrives late, after TCP has noticed and sent it again. One with at least
/// three behind it is resent after a round trip (fast retransmit). One at the end of a burst has
/// nothing behind it to say it is missing, and is resent after a tail-loss probe: two round trips,
/// and one more for the resend. `left` counts it and what follows it in the burst. That is kinder
/// than real TCP, which also halves its window after a loss: it is the least a loss costs.
pub fn loss_wait(left: usize, rtt: Duration) -> Duration {
    if left > 3 { rtt } else { rtt * 3 }
}

/// A round trip, which is never taken as less than ten milliseconds.
pub fn round_trip(delay: Duration) -> Duration {
    delay.max(Duration::from_millis(10))
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 1_000_000;

    #[test]
    fn every_setting_is_read() {
        let im = parse_impairment("delay=30,jitter=5,loss=2,kbps=3000,queue=250").unwrap();
        assert_eq!(im.delay, Duration::from_millis(30));
        assert_eq!(im.jitter, Duration::from_millis(5));
        assert!((im.loss - 0.02).abs() < 1e-12);
        assert_eq!(im.kbps, 3000);
        assert_eq!(im.queue, Duration::from_millis(250));
    }

    #[test]
    fn nothing_given_is_a_clean_network_with_a_hundred_millisecond_queue() {
        let im = parse_impairment("").unwrap();
        assert_eq!(im, Impairment::default());
        assert_eq!(im.queue, Duration::from_millis(100));
        assert_eq!(im.kbps, 0);
    }

    #[test]
    fn bad_settings_say_which() {
        assert_eq!(parse_impairment("delay").unwrap_err(), "can't read \"delay\"");
        assert_eq!(parse_impairment("delay=x").unwrap_err(), "can't read \"delay=x\"");
        assert_eq!(parse_impairment("delay=-1").unwrap_err(), "can't read \"delay=-1\"");
        assert_eq!(parse_impairment("delay=inf").unwrap_err(), "can't read \"delay=inf\"");
        assert_eq!(parse_impairment("speed=5").unwrap_err(), "no such setting: speed");
    }

    #[test]
    fn loss_is_a_percentage_that_cant_pass_everything() {
        assert_eq!(parse_impairment("loss=250").unwrap().loss, 1.0);
        assert_eq!(parse_impairment("loss=0").unwrap().loss, 0.0);
    }

    #[test]
    fn a_packet_waits_half_the_delay_each_way_plus_up_to_the_jitter() {
        let im = parse_impairment("delay=40,jitter=10").unwrap();
        assert_eq!(im.one_way(0.0), Duration::from_millis(20));
        assert_eq!(im.one_way(1.0), Duration::from_millis(30));
        assert_eq!(im.one_way(0.5), Duration::from_millis(25));
        assert_eq!(im.one_way(7.0), Duration::from_millis(30), "a number past 1 is held to 1");
    }

    #[test]
    fn the_numbers_are_spread_and_repeat_from_a_seed() {
        let a = Rng::seeded(7);
        let b = Rng::seeded(7);
        let mut below = 0;
        for _ in 0..2000 {
            let (x, y) = (a.unit(), b.unit());
            assert_eq!(x, y);
            assert!((0.0..1.0).contains(&x));
            if x < 0.25 {
                below += 1;
            }
        }
        assert!((350..650).contains(&below), "about a quarter are below a quarter: {below}");
        assert!((0.0..1.0).contains(&Rng::new().unit()));
    }

    #[test]
    fn a_limited_link_spaces_packets_and_loses_what_the_queue_cant_hold() {
        // 1000 kbit/s: a 1250 byte packet takes 10 ms.
        let mut l = Link::default();
        let q = Some(Duration::from_millis(25));
        assert_eq!(l.send(0, 1250, 1000, q), Some(Duration::from_millis(10)));
        assert_eq!(l.send(0, 1250, 1000, q), Some(Duration::from_millis(20)), "it waits for the first");
        assert_eq!(l.send(0, 1250, 1000, q), Some(Duration::from_millis(30)), "20 ms ahead is inside the 25 ms queue");
        assert_eq!(l.send(0, 1250, 1000, q), None, "30 ms ahead is not");
        assert_eq!(l.send(100 * MS, 1250, 1000, q), Some(Duration::from_millis(10)), "later, the link is free again");
    }

    #[test]
    fn a_link_with_no_limit_on_its_queue_never_loses() {
        let mut l = Link::default();
        let mut last = Duration::ZERO;
        for _ in 0..50 {
            let w = l.send(0, 1250, 1000, None).unwrap();
            assert_eq!(w, last + Duration::from_millis(10));
            last = w;
        }
        assert_eq!(Link::default().send(5, 100, 0, None), Some(Duration::ZERO), "no speed means no link");
    }

    #[test]
    fn only_the_servers_host_candidate_is_pointed_at_the_relay() {
        let sdp = "v=0\r\na=candidate:1 1 udp 2130706431 127.0.0.1 40000 typ host\r\n\
                   a=candidate:2 1 udp 1694498815 203.0.113.9 40000 typ srflx raddr 0.0.0.0 rport 40000\r\n\
                   a=candidate:3 1 udp 2130706431 127.0.0.1 40001 typ host\r\na=end-of-candidates\r\n";
        let got = point_at_relay(sdp, 40000, 51234);
        assert!(got.contains("a=candidate:1 1 udp 2130706431 127.0.0.1 51234 typ host\r\n"), "{got}");
        assert!(got.contains("203.0.113.9 40000 typ srflx"), "a candidate that is not a host one stays");
        assert!(got.contains("127.0.0.1 40001 typ host"), "so does one for another port");
        assert!(got.ends_with("a=end-of-candidates\r\n"));
        assert_eq!(got.len(), sdp.len(), "the port has as many digits");
        assert_eq!(point_at_relay("no candidates here", 1, 2), "no candidates here");
    }

    #[test]
    fn a_read_is_cut_into_segments_of_the_size_tcp_sends() {
        assert!(segments(0).is_empty());
        assert_eq!(segments(10), vec![(0, 10)]);
        assert_eq!(segments(TCP_SEGMENT), vec![(0, TCP_SEGMENT)]);
        assert_eq!(segments(3000), vec![(0, 1448), (1448, 2896), (2896, 3000)]);
    }

    #[test]
    fn a_loss_late_in_a_burst_costs_more_than_one_early() {
        let rtt = round_trip(Duration::from_millis(40));
        assert_eq!(loss_wait(10, rtt), rtt);
        assert_eq!(loss_wait(4, rtt), rtt);
        assert_eq!(loss_wait(3, rtt), rtt * 3);
        assert_eq!(loss_wait(1, rtt), rtt * 3);
        assert_eq!(round_trip(Duration::ZERO), Duration::from_millis(10));
    }
}
