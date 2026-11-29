// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

package api

import (
	"context"
	"database/sql"
	"testing"

	_ "modernc.org/sqlite"

	"github.com/wittywilla/wittyplay/store"
)

// A database from before migration 8 with games and controls under the old documentation's
// names for GameCube comes out with them under "gc", and a row already there for gc is kept.
func TestOldGameCubeNamesBecomeGC(t *testing.T) {
	dir := t.TempDir()
	db, err := store.Open(dir)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	// Back to just before 8, with rows as an older WittyPlay left them.
	for _, q := range []string{
		`UPDATE store_meta SET value = '7' WHERE key = 'version'`,
		`INSERT INTO game_files(library, path, console, size, mtime, version, verdict) VALUES (1, 'a.iso', 'custom-gamecube', 1, 1, 1, 'ok'), (1, 'b.iso', 'custom-ngc', 1, 1, 1, 'ok'), (1, 'c.sfc', 'snes', 1, 1, 1, 'ok')`,
		`INSERT INTO wittyplay_controls(user_id, console, kind, key, data, updated_at) VALUES (1, 'custom-gamecube', 'keyboard', '', '{"old":1}', 1), (1, 'gc', 'keyboard', '', '{"new":1}', 2), (2, 'custom-ngc', 'keyboard', '', '{"x":1}', 1)`,
	} {
		if _, err := db.ExecContext(ctx, q); err != nil {
			t.Fatal(q, err)
		}
	}
	db.Close()
	if db, err = store.Open(dir); err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	count := func(q string) int {
		var n int
		if err := db.QueryRowContext(ctx, q).Scan(&n); err != nil {
			t.Fatal(q, err)
		}
		return n
	}
	if n := count(`SELECT COUNT(*) FROM game_files WHERE console = 'gc'`); n != 2 {
		t.Errorf("games moved to gc: %d, want 2", n)
	}
	if n := count(`SELECT COUNT(*) FROM game_files WHERE console = 'snes'`); n != 1 {
		t.Errorf("other consoles touched: %d", n)
	}
	if n := count(`SELECT COUNT(*) FROM wittyplay_controls WHERE console LIKE 'custom-%'`); n != 0 {
		t.Errorf("old names left: %d", n)
	}
	var data string
	if err := db.QueryRowContext(ctx, `SELECT data FROM wittyplay_controls WHERE user_id = 1 AND console = 'gc'`).Scan(&data); err != nil && err != sql.ErrNoRows {
		t.Fatal(err)
	}
	if data != `{"new":1}` {
		t.Errorf("the row already under gc wasn't kept: %s", data)
	}
	if n := count(`SELECT COUNT(*) FROM wittyplay_controls WHERE user_id = 2 AND console = 'gc'`); n != 1 {
		t.Errorf("user 2's controls not moved: %d", n)
	}
}
