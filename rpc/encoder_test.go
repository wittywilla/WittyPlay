// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

package rpc

import "testing"

// An emulator's stream is encoded on the graphics card unless someone chose otherwise: "auto",
// and a setting nobody saved, take the first hardware encoder found working that this system's
// capture can use, and the processor when there is none or the emulator is in a container.
func TestAnEmulatorsStreamUsesTheGraphicsCardFirst(t *testing.T) {
	windows := []string{"x264", "nvenc", "qsv", "amf"}
	for _, c := range []struct {
		name, chosen string
		working      []string
		offered      []string
		onHost       bool
		want         string
	}{
		{"auto, NVENC and Quick Sync work", "auto", []string{"h264_nvenc", "h264_qsv"}, windows, true, "nvenc"},
		{"never saved", "", []string{"h264_qsv"}, windows, true, "qsv"},
		{"auto, nothing works", "auto", nil, windows, true, "x264"},
		{"auto, only an encoder this system's capture can't use", "auto", []string{"h264_vaapi"}, windows, true, "x264"},
		{"auto on a Mac", "auto", []string{"h264_videotoolbox"}, []string{"x264", "videotoolbox"}, true, "videotoolbox"},
		{"auto in a container", "auto", []string{"h264_nvenc"}, []string{"x264"}, false, "x264"},
		{"the processor, chosen", "x264", []string{"h264_nvenc"}, windows, true, "x264"},
		{"a card, chosen, though it isn't known to work", "amf", nil, windows, true, "amf"},
		{"VA-API in a container, chosen", "vaapi", nil, []string{"x264"}, false, "vaapi"},
	} {
		if got := emulatorEncoder(c.chosen, c.working, c.offered, c.onHost); got != c.want {
			t.Errorf("%s: %q, want %q", c.name, got, c.want)
		}
	}
	// It comes as "auto", and that is one of the choices.
	auto := false
	for _, ch := range encoderChoices() {
		auto = auto || ch.Value == encoderAuto
	}
	if !auto {
		t.Error("\"auto\" isn't among the choices")
	}
}
