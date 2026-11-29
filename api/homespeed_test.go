// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 WittyWilla and contributors

package api

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"github.com/wittywilla/wittymodule/host"
)

// The games home asked the server for each of its shelves one after another: recent, rated, six
// genres, six series and someone's own lists, about 17 answers in a row on every visit. On a small
// NAS with a TV on it each one takes a while. They're asked a few at a time now.
func TestGamesHomeAsksForShelvesTogether(t *testing.T) {
	const each = 40 * time.Millisecond
	var calls, now, most atomic.Int64
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		if n := now.Add(1); n > most.Load() {
			most.Store(n)
		}
		defer now.Add(-1)
		time.Sleep(each)
		w.Header().Set("X-Witty-Host", "1")
		p := strings.TrimPrefix(r.URL.Path, host.Base)
		switch p {
		case "/items/facets":
			var g, s []map[string]any
			for i := 0; i < 6; i++ {
				g = append(g, map[string]any{"value": fmt.Sprintf("Genre %d", i), "count": 10})
				s = append(s, map[string]any{"value": fmt.Sprintf("Series %d", i), "count": 5})
			}
			_ = json.NewEncoder(w).Encode(map[string]any{"genres": g, "series": s})
		case "/items":
			_ = json.NewEncoder(w).Encode(map[string]any{"items": []map[string]any{{"id": 7, "kind": "game", "title": "A game"}}, "total": 1})
		default:
			_ = json.NewEncoder(w).Encode(map[string]any{})
		}
	}))
	defer srv.Close()
	_, h := testApp(t, host.NewAt(srv.URL, "t", nil))
	start := time.Now()
	w := callRaw(t, h, "GET", "/games/home?library=1", 3, false, nil)
	took := time.Since(start)
	if w.Code != 200 || !strings.Contains(w.Body.String(), "Genre 5") || !strings.Contains(w.Body.String(), "Series 5") {
		t.Fatalf("home: %d %s", w.Code, w.Body.String()[:min(400, w.Body.Len())])
	}
	t.Logf("%d answers, at most %d at once, in %v", calls.Load(), most.Load(), took)
	if most.Load() > homeAtOnce {
		t.Errorf("%d asked at once, more than %d", most.Load(), homeAtOnce)
	}
	if serial := time.Duration(calls.Load()) * each; took > serial*2/3 {
		t.Errorf("took %v for %d answers of %v each: still one after another", took, calls.Load(), each)
	}
}
