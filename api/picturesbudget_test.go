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

	"github.com/wittywilla/wittymodule/host"
	"github.com/wittywilla/wittymodule/service"
)

// Checking a .wittyplay file is open to every profile. Each game matched by its file name was a
// search for up to 500 games and up to 100 more questions to the server, one after another: a file
// of 2000 such games asked the server about 200,000 times. One check now asks at most
// matchCallsPerCheck times, and says when it stopped short.
func TestPicturesCheckAsksTheServerABoundedNumberOfTimes(t *testing.T) {
	var calls atomic.Int64
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls.Add(1)
		w.Header().Set("X-Witty-Host", "1")
		p := strings.TrimPrefix(r.URL.Path, host.Base)
		switch {
		case p == "/items":
			items := make([]service.Item, 500)
			for i := range items {
				items[i] = service.Item{ID: int64(i + 100), Kind: "game", Title: "Quest"}
			}
			_ = json.NewEncoder(w).Encode(map[string]any{"items": items, "total": len(items)})
		case strings.HasPrefix(p, "/items/"):
			_ = json.NewEncoder(w).Encode(service.Item{ID: 100, Kind: "game", Title: "Quest", Files: []service.File{{Path: "/games/other.sfc"}}})
		default:
			_ = json.NewEncoder(w).Encode(map[string]any{})
		}
	}))
	defer srv.Close()
	_, h := testApp(t, host.NewAt(srv.URL, "t", nil))
	var games []string
	for i := 0; i < 60; i++ {
		games = append(games, fmt.Sprintf(`{"match":{"file":"Quest %d.sfc"},"picture":"case"}`, i))
	}
	doc := []byte(`{"wittyplay":1,"games":[` + strings.Join(games, ",") + `]}`)
	w := callRaw(t, h, "POST", "/games/pictures/check", 3, false, doc)
	if w.Code != 200 {
		t.Fatalf("check: %d %s", w.Code, w.Body)
	}
	if n := calls.Load(); n > matchCallsPerCheck+10 {
		t.Fatalf("one check asked the server %d times", n)
	}
	if !strings.Contains(w.Body.String(), `"partial":true`) {
		t.Errorf("a check that stopped short didn't say so: %s", w.Body.String()[:min(300, w.Body.Len())])
	}
}
