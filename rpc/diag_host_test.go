// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

package rpc

import (
	"context"
	"strings"
	"testing"

	"github.com/wittywilla/wittyplay/sandbox/docker"
)

// hereRuntime stands in for this machine's desktop: it answers, and runs nothing.
type hereRuntime struct{ docker.Runtime }

func (hereRuntime) Available(context.Context) docker.Status {
	return docker.Status{Available: true, Host: "this machine (a test)", OS: "windows", Arch: "amd64", CPUs: 8, MemoryMB: 16384}
}

// With emulators set to run on this machine's desktop, Diagnostics is about that: Docker isn't
// looked for or mentioned, however absent it is, the machine is sized up, the graphics card is
// the machine's own, and no container image is asked for.
func TestDiagnosticsOnThisMachinesDesktop(t *testing.T) {
	r := newRig(t)
	r.b.connect = func() (docker.Runtime, error) { return nil, docker.ErrUnavailable }
	r.b.Host = hereRuntime{}
	r.b.settings.Enabled, r.b.settings.Runtime = true, docker.RuntimeHost
	st, checks := r.b.Diagnostics(context.Background())
	if !st.Available {
		t.Errorf("the desktop's own answer wasn't used: %+v", st)
	}
	by := map[string]Check{}
	for _, c := range checks {
		by[c.ID] = c
		if strings.Contains(c.Label+c.Detail, "Docker") || c.State == "fail" {
			t.Errorf("check %q: %s, %q %q", c.ID, c.State, c.Label, c.Detail)
		}
	}
	if c := by["runtime"]; c.State != "ok" || !strings.Contains(c.Label, "desktop") {
		t.Errorf("runtime: %+v", c)
	}
	if c := by["machine"]; c.State != "ok" {
		t.Errorf("machine: %+v", c)
	}
	if c := by["gpu"]; c.State != "ok" {
		t.Errorf("graphics card: %+v", c)
	}
	if _, ok := by["images"]; ok {
		t.Error("a container image was asked for")
	}
	// A desktop that can't be used says why, as its own check.
	r.b.Host = nil
	_, checks = r.b.Diagnostics(context.Background())
	for _, c := range checks {
		if c.ID == "runtime" && (c.State != "fail" || strings.Contains(c.Detail, "Docker")) {
			t.Errorf("no desktop: %+v", c)
		}
	}
}
