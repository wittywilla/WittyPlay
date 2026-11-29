// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

package stream

import (
	"net"
	"os"
	"testing"

	"github.com/pion/webrtc/v4"
)

// Every socket these tests open is on 127.0.0.1: the manager's (loopbackSockets) and the test's own peers. A peer
// left to itself opens one on every network card, and Windows then asks, at every run, whether the test program may
// be let through the firewall.
func TestMain(m *testing.M) {
	loopbackSockets = true
	os.Exit(m.Run())
}

// loopbackEngine is a test peer's settings: loopback addresses only.
func loopbackEngine() webrtc.SettingEngine {
	var se webrtc.SettingEngine
	se.SetIncludeLoopbackCandidate(true)
	se.SetIPFilter(func(ip net.IP) bool { return ip.IsLoopback() })
	return se
}

// loopbackPeer is a browser's side of a connection, for a test.
func loopbackPeer() (*webrtc.PeerConnection, error) {
	return webrtc.NewAPI(webrtc.WithSettingEngine(loopbackEngine())).NewPeerConnection(webrtc.Configuration{})
}
