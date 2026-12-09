// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

package ui

import (
	"bytes"
	"flag"
	"os"
	"slices"
	"testing"

	"github.com/wittywilla/wittymodule/sdui"
	core "github.com/wittywilla/wittymodule/sdui/core"
)

var update = flag.Bool("update-sdui", false, "write sdui.json from the module's Go definition")

// sdui.json is this definition, with its commands, and passes the server's own checks. Run with
// -update-sdui to write it again.
func TestSDUIFile(t *testing.T) {
	for _, is := range sdui.Check(UI(), Module) {
		t.Errorf("%s", is)
	}
	want, err := JSON()
	if err != nil {
		t.Fatal(err)
	}
	// The whole file, commands and all, as the server reads and checks it.
	ui, err := core.ParseModuleUI(want)
	if err != nil {
		t.Fatal(err)
	}
	if len(ui.Commands) != len(Commands()) {
		t.Fatalf("%d commands read back, of %d", len(ui.Commands), len(Commands()))
	}
	for _, is := range core.ValidateModuleUI(ui, Module, core.ModuleChecks{ColorToken: func(s string) bool { return slices.Contains(sdui.ColorTokens, s) }}) {
		if is.Severity == "error" {
			t.Errorf("%s: %s", is.Path, is.Message)
		}
	}
	if *update {
		if err := os.WriteFile("../sdui.json", want, 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	got, err := os.ReadFile("../sdui.json")
	if err != nil || !bytes.Equal(bytes.ReplaceAll(got, []byte("\r\n"), []byte("\n")), want) {
		t.Errorf("../sdui.json is not the module's Go definition: run go test -run %s -update-sdui", t.Name())
	}
}

// The home's Recent tab: on a phone a plain row of games, a tap on one playing it; elsewhere the row whose chosen game grows with
// its details under it. Exactly one of the two is sent to any device.
func TestRecentRowByDevice(t *testing.T) {
	var recent *sdui.Section
	for _, p := range UI().Pages {
		if p.ID != PageOnline {
			continue
		}
		for i := range p.Sections[0].Children {
			if p.Sections[0].Children[i].ID == "recent" {
				recent = &p.Sections[0].Children[i]
			}
		}
	}
	if recent == nil || len(recent.Children) != 2 {
		t.Fatalf("the Recent tab should hold a row for phones and one for the rest: %+v", recent)
	}
	for _, s := range recent.Children {
		phone := s.When != nil && slices.Equal(s.When.FormFactor, []string{"phone"})
		other := s.When != nil && s.When.Not != nil && slices.Equal(s.When.Not.FormFactor, []string{"phone"})
		if phone == other {
			t.Fatalf("%s: shown on phones or on everything else, never both or neither: %+v", s.ID, s.When)
		}
		if s.Component != "Shelf" || s.Source == nil || s.Source.Type() != SourceRecent {
			t.Errorf("%s: a Shelf of the recent games, got %s %+v", s.ID, s.Component, s.Source)
		}
		grows, details := s.Props["focusGrow"] == true, s.Props["detail"] == true
		if phone && (grows || details) {
			t.Errorf("%s: a phone's row has no details and no chosen tile, or a first tap only chooses", s.ID)
		}
		if other && (!grows || !details) {
			t.Errorf("%s: a bigger screen keeps the chosen game large with its details", s.ID)
		}
	}
}
