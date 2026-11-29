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

// A database from before migration 9 loses the gamepad maps saved by a model's name (from the day
// before controller profiles), and keeps keyboards, touch layouts and profiles.
func TestOldGamepadMapsGo(t *testing.T) {
	dir := t.TempDir()
	db, err := store.Open(dir)
	if err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	for _, q := range []string{
		`UPDATE store_meta SET value = '8' WHERE key = 'version'`,
		`INSERT INTO wittyplay_controls(user_id, console, kind, key, data, updated_at) VALUES (1, 'snes', 'gamepad', 'Some Pad (Vendor: 045e Product: 028e)', '{"8":{"b":1}}', 1), (1, 'snes', 'keyboard', '', '{"8":"KeyZ"}', 1), (1, 'snes', 'touch', 'phone/landscape', '{}', 1)`,
		`INSERT INTO wittyplay_profiles(user_id, name, kind, controller, console, game_id, raw, active, data, updated_at) VALUES (1, 'Mine', 'gamepad', '045e:028e', 'snes', 0, 0, 1, '{}', 1)`,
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
	for q, want := range map[string]int{
		`SELECT COUNT(*) FROM wittyplay_controls WHERE kind = 'gamepad'`: 0,
		`SELECT COUNT(*) FROM wittyplay_controls`:                        2,
		`SELECT COUNT(*) FROM wittyplay_profiles`:                        1,
	} {
		var n int
		if err := db.QueryRowContext(ctx, q).Scan(&n); err != nil {
			t.Fatal(q, err)
		}
		if n != want {
			t.Errorf("%s = %d, want %d", q, n, want)
		}
	}
}
