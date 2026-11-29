// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

package stream

import (
	"log/slog"
	"net"
	"strings"
	"testing"

	"github.com/pion/webrtc/v4"
)

func TestReachedIP(t *testing.T) {
	for in, want := range map[string]string{
		"":                       "",
		"192.168.1.20:9797":      "192.168.1.20",
		"192.168.1.20":           "192.168.1.20",
		"[fd00::20]:9797":        "fd00::20",
		"[::ffff:10.0.0.5]:9797": "10.0.0.5",
		"nas.local:9797":         "", // a name: WebRTC can only offer an address
		"media.example.com":      "",
		"0.0.0.0:9797":           "",
		"[::]:9797":              "",
		"224.0.0.1:9797":         "",
		"[fe80::1%eth0]:9797":    "", // a zone means nothing to another machine
		"1.2.3.4:9797, 5.6.7.8":  "",
		strings.Repeat("1", 400): "",
	} {
		if got := ReachedIP(in); got != want {
			t.Errorf("ReachedIP(%q) = %q, want %q", in, got, want)
		}
	}
}

// In a container on its own network with only a UDP port published, the address the device
// reached the server by is the host's, so WebRTC can be offered at it (WittyPlay #130).
func TestWebRTCBehindABridgeAtTheReachedAddress(t *testing.T) {
	was := behindBridge
	t.Cleanup(func() { behindBridge = was })
	behindBridge = func() bool { return true }
	enc := func(n string) bool { return n == "libx264" }
	m := NewManager(Config{HaveEncoder: enc, UDPPort: 9798})
	if got := m.ModesAt(ClientBrowser, "192.168.1.20"); got[0].ID != "webrtc" {
		t.Fatalf("a published port and an address the device reached: %+v", got)
	}
	if got := m.ModesAt(ClientBrowser, ""); got[0].ID != "ws-h264" {
		t.Fatalf("reached by a name, nothing to offer: %+v", got)
	}
	if got := NewManager(Config{HaveEncoder: enc}).ModesAt(ClientBrowser, "192.168.1.20"); got[0].ID != "ws-h264" {
		t.Fatalf("no port published: %+v", got)
	}
	set := Config{PublicIPs: []string{"203.0.113.9"}, UDPPort: 9798}
	if got := set.offeredIPs("192.168.1.20"); len(got) != 1 || got[0] != "203.0.113.9" {
		t.Fatalf("an address set in Settings comes first: %v", got)
	}
	behindBridge = func() bool { return false }
	if got := (Config{UDPPort: 9798}).offeredIPs("192.168.1.20"); got != nil {
		t.Fatalf("on the host's network its own addresses are right: %v", got)
	}
}

// The peer connection really offers the reached address as this machine's.
func TestNetworkingOffersTheReachedAddress(t *testing.T) {
	was := behindBridge
	t.Cleanup(func() { behindBridge = was })
	behindBridge = func() bool { return true }
	l, err := net.ListenPacket("udp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	port := l.LocalAddr().(*net.UDPAddr).Port
	l.Close()
	m := NewManager(Config{UDPPort: port})
	t.Cleanup(func() {
		if m.udp != nil {
			_ = m.udp.mux.Close()
		}
	})
	se, _ := m.networking(slog.Default(), "198.51.100.7")
	pc, err := webrtc.NewAPI(webrtc.WithSettingEngine(se)).NewPeerConnection(webrtc.Configuration{})
	if err != nil {
		t.Fatal(err)
	}
	defer pc.Close()
	if _, err := pc.CreateDataChannel("input", nil); err != nil {
		t.Fatal(err)
	}
	offer, err := pc.CreateOffer(nil)
	if err != nil {
		t.Fatal(err)
	}
	gathered := webrtc.GatheringCompletePromise(pc)
	if err := pc.SetLocalDescription(offer); err != nil {
		t.Fatal(err)
	}
	<-gathered
	sdp := pc.LocalDescription().SDP
	if !strings.Contains(sdp, "198.51.100.7") {
		t.Fatalf("the reached address isn't offered:\n%s", sdp)
	}
}
