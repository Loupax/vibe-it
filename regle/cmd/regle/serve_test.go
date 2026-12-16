package main

import (
	"bytes"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"regle/internal/puzzle"
)

func TestServeMissingDir(t *testing.T) {
	missing := filepath.Join(t.TempDir(), "does-not-exist")
	h := newServeHandler(missing, "")

	req := httptest.NewRequest(http.MethodGet, "/api/puzzles", nil)
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, req)

	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, want 200", rec.Code)
	}
	var got listResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &got); err != nil {
		t.Fatalf("decode: %v", err)
	}
	if !got.Missing || len(got.Puzzles) != 0 {
		t.Fatalf("got %+v, want missing=true and empty list", got)
	}
}

func TestServeIndexEditAndPlay(t *testing.T) {
	dir := t.TempDir()

	// 1. Encrypted daily puzzle
	sec, err := puzzle.EncryptSecret("2026-12-16", "SLATE", []string{"STALE"}, nil)
	if err != nil {
		t.Fatalf("encrypt: %v", err)
	}
	encDoc := puzzle.Puzzle{
		ID:          "2026-12-16",
		Date:        "2026-12-16",
		Words:       []string{"LEAST", "SLATE", "STALE", "STEAL"},
		JammerCount: 1,
		MaxTurns:    7,
		MaxRegexLen: 12,
		MaxLives:    1,
		Secret:      sec,
	}
	b1, _ := json.MarshalIndent(encDoc, "", "  ")
	if err := os.WriteFile(filepath.Join(dir, "2026-12-16.json"), b1, 0o644); err != nil {
		t.Fatal(err)
	}

	// 2. Plaintext hand-crafted holiday puzzle
	plainJSON := `{"id":"2026-10-31","date":"2026-10-31","words":["GHOST","WITCH","CANDY","BROOM"],"target":"GHOST","jammers":["WITCH"]}`
	if err := os.WriteFile(filepath.Join(dir, "2026-10-31.json"), []byte(plainJSON), 0o644); err != nil {
		t.Fatal(err)
	}

	// 3. Malformed JSON should show an error entry rather than breaking listing
	if err := os.WriteFile(filepath.Join(dir, "broken.json"), []byte("{bad"), 0o644); err != nil {
		t.Fatal(err)
	}

	h := newServeHandler(dir, "")

	// Index HTML
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/", nil))
	if rec.Code != http.StatusOK || !strings.Contains(rec.Body.String(), "Regle Jam") {
		t.Fatalf("GET / failed: code=%d", rec.Code)
	}

	// List API
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/api/puzzles", nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("GET /api/puzzles status=%d", rec.Code)
	}
	var list listResponse
	if err := json.Unmarshal(rec.Body.Bytes(), &list); err != nil {
		t.Fatal(err)
	}
	if len(list.Puzzles) != 3 {
		t.Fatalf("len(puzzles) = %d, want 3", len(list.Puzzles))
	}
	if list.Puzzles[0].File != "2026-10-31.json" || list.Puzzles[0].Encrypted {
		t.Fatalf("unexpected first puzzle: %+v", list.Puzzles[0])
	}
	if list.Puzzles[1].File != "2026-12-16.json" || !list.Puzzles[1].Encrypted {
		t.Fatalf("unexpected second puzzle: %+v", list.Puzzles[1])
	}
	if list.Puzzles[2].File != "broken.json" || list.Puzzles[2].Error == "" {
		t.Fatalf("expected error on broken.json: %+v", list.Puzzles[2])
	}

	// GET decrypted puzzle
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/api/puzzles/2026-12-16.json", nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("GET puzzle status=%d body=%s", rec.Code, rec.Body.String())
	}
	var ep editablePuzzle
	if err := json.Unmarshal(rec.Body.Bytes(), &ep); err != nil {
		t.Fatal(err)
	}
	if ep.Target != "SLATE" || len(ep.Jammers) != 1 || ep.Jammers[0] != "STALE" {
		t.Fatalf("unexpected decrypted puzzle: %+v", ep)
	}

	// PUT edit existing puzzle (change words, swap target, add 2nd jammer, update turns)
	update := saveRequest{
		ID:          "2026-12-16",
		Date:        "2026-12-16",
		Words:       []string{"tales", "slate", "stale", "steal", "least"},
		Target:      "tales",
		Jammers:     []string{"steal", "least"},
		MaxTurns:    8,
		MaxRegexLen: 14,
		MaxLives:    2,
	}
	body, _ := json.Marshal(update)
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodPut, "/api/puzzles/2026-12-16.json", bytes.NewReader(body)))
	if rec.Code != http.StatusOK {
		t.Fatalf("PUT status=%d body=%s", rec.Code, rec.Body.String())
	}

	// Verify file on disk is encrypted, sorted, and decrypts to new answers
	savedBytes, err := os.ReadFile(filepath.Join(dir, "2026-12-16.json"))
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(savedBytes), `"target"`) || strings.Contains(string(savedBytes), `"jammers"`) {
		t.Fatalf("saved JSON leaked plaintext secret keys:\n%s", string(savedBytes))
	}
	var saved puzzle.Puzzle
	if err := json.Unmarshal(savedBytes, &saved); err != nil {
		t.Fatal(err)
	}
	if saved.JammerCount != 2 || saved.MaxTurns != 8 || saved.MaxRegexLen != 14 || saved.MaxLives != 2 {
		t.Fatalf("unexpected saved metadata: %+v", saved)
	}
	dec, err := puzzle.DecryptSecret(saved.ID, saved.Secret)
	if err != nil {
		t.Fatalf("decrypt saved secret: %v", err)
	}
	if dec.Target != "TALES" || len(dec.Jammers) != 2 || dec.Jammers[0] != "LEAST" || dec.Jammers[1] != "STEAL" {
		t.Fatalf("unexpected decrypted saved secret: %+v", dec)
	}

	// Live /play preview compiles valid HTML with the updated puzzle
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/play/2026-12-16.json", nil))
	if rec.Code != http.StatusOK {
		t.Fatalf("GET /play status=%d body=%s", rec.Code, rec.Body.String())
	}
	playHTML := rec.Body.String()
	if !strings.Contains(playHTML, `"TALES"`) || strings.Contains(playHTML, "__PUZZLE_JSON__") {
		t.Fatalf("/play HTML did not embed updated puzzle properly")
	}
}

func TestServeValidationAndSecurity(t *testing.T) {
	dir := t.TempDir()
	plainJSON := `{"id":"2026-12-16","date":"2026-12-16","words":["SLATE","STALE"],"target":"SLATE","jammers":["STALE"]}`
	if err := os.WriteFile(filepath.Join(dir, "2026-12-16.json"), []byte(plainJSON), 0o644); err != nil {
		t.Fatal(err)
	}
	h := newServeHandler(dir, "")

	// Cannot PUT a nonexistent file
	validBody, _ := json.Marshal(saveRequest{
		ID: "new", Date: "new", Words: []string{"ALPHA", "BRAVO"},
		Target: "ALPHA", Jammers: []string{"BRAVO"},
		MaxTurns: 7, MaxRegexLen: 12, MaxLives: 1,
	})
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodPut, "/api/puzzles/new.json", bytes.NewReader(validBody)))
	if rec.Code != http.StatusNotFound {
		t.Fatalf("PUT nonexistent status=%d, want 404", rec.Code)
	}

	// Rejects non-.json filename
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/api/puzzles/secret.txt", nil))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("GET .txt status=%d, want 400", rec.Code)
	}

	// Rejects duplicate words on PUT
	dupBody, _ := json.Marshal(saveRequest{
		ID: "2026-12-16", Date: "2026-12-16", Words: []string{"SLATE", "slate", "STALE"},
		Target: "SLATE", Jammers: []string{"STALE"},
		MaxTurns: 7, MaxRegexLen: 12, MaxLives: 1,
	})
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodPut, "/api/puzzles/2026-12-16.json", bytes.NewReader(dupBody)))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("PUT duplicate status=%d, want 400", rec.Code)
	}

	// Rejects missing jammer
	noJammerBody, _ := json.Marshal(saveRequest{
		ID: "2026-12-16", Date: "2026-12-16", Words: []string{"SLATE", "STALE"},
		Target: "SLATE", Jammers: []string{},
		MaxTurns: 7, MaxRegexLen: 12, MaxLives: 1,
	})
	rec = httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodPut, "/api/puzzles/2026-12-16.json", bytes.NewReader(noJammerBody)))
	if rec.Code != http.StatusBadRequest {
		t.Fatalf("PUT no-jammer status=%d, want 400", rec.Code)
	}
}
