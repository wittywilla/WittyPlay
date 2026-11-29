// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

package stream

import (
	"net"
	"net/netip"
	"os"
	"strconv"
	"sync"
)

// behindBridge says this runs in a container on its own private network (Docker's usual bridge),
// where WebRTC can only offer that network's address and a port no one published: no browser
// gets through, and trying first only delays the WebSocket, which uses the server's own port.
// A container on the host's network sees the host's docker0; one that sees no docker0 is bridged.
// It's a variable so tests can say either.
var behindBridge = sync.OnceValue(func() bool {
	if !inContainer() {
		return false
	}
	ifs, err := net.Interfaces()
	if err != nil {
		return false
	}
	for _, i := range ifs {
		if i.Name == "docker0" {
			return false
		}
	}
	return true
})

func inContainer() bool {
	if os.Getenv("WMS_DOCKER") == "1" {
		return true
	}
	for _, f := range []string{"/.dockerenv", "/run/.containerenv"} {
		if _, err := os.Stat(f); err == nil {
			return true
		}
	}
	return false
}

// webRTCReachable: WebRTC can be offered to a device that reached the server at reached (an IP
// address, or ""). Behind a bridge it needs a UDP port published at the same number (Settings,
// Games), and an address to offer: the one set there, or else the one the device reached the
// server by, which is the host's when only ports are published.
func (c Config) webRTCReachable(reached string) bool {
	return c.LoopbackOnly || !behindBridge() || c.UDPPort > 0 && (len(c.PublicIPs) > 0 || reached != "")
}

// offeredIPs are the addresses WebRTC offers a device as this machine's: the ones set in
// Settings, Games; behind a bridge with none set, the one the device reached the server by.
func (c Config) offeredIPs(reached string) []string {
	if len(c.PublicIPs) > 0 {
		return c.PublicIPs
	}
	if reached != "" && !c.LoopbackOnly && behindBridge() {
		return []string{reached}
	}
	return nil
}

// ReachedIP is the IP address in an X-Witty-Reached value ("host:port", "[v6]:port" or a bare
// host), or "" when it names the server by a name rather than an address: WebRTC can only offer
// an address, and looking a name up here could give a container's own.
func ReachedIP(v string) string {
	if v == "" || len(v) > 300 {
		return ""
	}
	host := v
	if h, port, err := net.SplitHostPort(v); err == nil {
		if _, err := strconv.ParseUint(port, 10, 16); err != nil {
			return ""
		}
		host = h
	}
	a, err := netip.ParseAddr(host)
	if err != nil || a.Zone() != "" || a.IsUnspecified() || a.IsMulticast() {
		return ""
	}
	return a.Unmap().String()
}

// BehindBridge is behindBridge for the log: why games come by WebSocket here.
func BehindBridge() bool { return behindBridge() }
