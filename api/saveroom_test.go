// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

package api

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/wittywilla/wittyplay/stream"
)

// Bringing a state into a slot that has one counted the old file as well as the new one, so near
// the limit a state that only replaced another was refused as "full".
func TestReplacingASaveCountsOnlyWhatItAdds(t *testing.T) {
	dir := t.TempDir()
	old := filepath.Join(dir, "1.state")
	f, err := os.Create(old)
	if err != nil {
		t.Fatal(err)
	}
	// Sparse: the folder is nearly full without writing gigabytes.
	if err := f.Truncate(stream.MaxSaveBytes - 1000); err != nil {
		f.Close()
		t.Skipf("no large files here: %v", err)
	}
	f.Close()
	if !saveRoom(dir, 5000, old) {
		t.Fatal("replacing a slot with a slightly larger state was refused")
	}
	if saveRoom(dir, 5000, filepath.Join(dir, "2.state")) {
		t.Fatal("a new slot past the limit was let in")
	}
	if got := growth(old, 5000); got != 5000-(stream.MaxSaveBytes-1000) {
		t.Fatalf("growth %d", got)
	}
	if got := growth(filepath.Join(dir, "none"), 5000); got != 5000 {
		t.Fatalf("growth of a new file %d", got)
	}
}
