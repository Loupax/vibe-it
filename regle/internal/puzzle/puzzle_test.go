package puzzle

import (
	"encoding/base64"
	"encoding/json"
	"slices"
	"strings"
	"testing"
)

func TestEncryptDecryptRoundtrip(t *testing.T) {
	nonce := []byte{1, 2, 3, 4, 5, 6, 7, 8}
	enc, err := EncryptSecret("2026-12-16", []string{"SNOWY", "STONE"}, nonce)
	if err != nil {
		t.Fatalf("EncryptSecret: %v", err)
	}
	if strings.Contains(enc, "SNOWY") || strings.Contains(enc, "STONE") {
		t.Fatalf("ciphertext leaked plaintext: %s", enc)
	}
	dec, err := DecryptSecret("2026-12-16", enc)
	if err != nil {
		t.Fatalf("DecryptSecret: %v", err)
	}
	if !slices.Equal(dec.Jammers, []string{"SNOWY", "STONE"}) {
		t.Fatalf("mismatch: got %+v", dec)
	}
}

func TestDecryptLegacySecretWithTarget(t *testing.T) {
	// Verify older encrypted JSONs that also encoded a "target" field still decrypt cleanly.
	nonce := []byte{9, 8, 7, 6, 5, 4, 3, 2}
	payload := []byte(`{"target":"SHINY","jammers":["SNOWY","STONE"]}`)
	ks := keystream("2026-12-16", nonce, len(payload))
	raw := make([]byte, 8+len(payload))
	copy(raw[:8], nonce)
	for i := range payload {
		raw[8+i] = payload[i] ^ ks[i]
	}
	enc := base64.StdEncoding.EncodeToString(raw)

	p, err := Prepare(RawPuzzle{
		ID:     "2026-12-16",
		Words:  []string{"SHINY", "SNOWY", "STONE", "STORY"},
		Secret: enc,
	})
	if err != nil {
		t.Fatalf("Prepare legacy secret: %v", err)
	}
	if p.JammerCount != 2 || p.MaxTurns != 8 || p.MaxRegexLen != 16 {
		t.Fatalf("unexpected prepared puzzle: %+v", p)
	}
	dec, err := DecryptSecret(p.ID, p.Secret)
	if err != nil {
		t.Fatalf("DecryptSecret: %v", err)
	}
	if !slices.Equal(dec.Jammers, []string{"SNOWY", "STONE"}) {
		t.Fatalf("unexpected jammers: %+v", dec.Jammers)
	}
}

func TestPreparePlaintextHandcrafted(t *testing.T) {
	raw := RawPuzzle{
		ID:      "2026-10-31",
		Date:    "2026-10-31 · Halloween",
		Words:   []string{"ghost", "witch", "skull", "candy"},
		Jammers: []string{"witch", "ghost"},
	}
	p, err := Prepare(raw)
	if err != nil {
		t.Fatalf("Prepare: %v", err)
	}
	if p.JammerCount != 2 || p.MaxTurns != 8 || p.MaxRegexLen != 16 {
		t.Fatalf("unexpected defaults: %+v", p)
	}
	dec, err := DecryptSecret(p.ID, p.Secret)
	if err != nil {
		t.Fatalf("DecryptSecret: %v", err)
	}
	if !slices.Equal(dec.Jammers, []string{"GHOST", "WITCH"}) {
		t.Fatalf("unexpected decrypted secret: %+v", dec)
	}
}

func TestPrepareRejectsAllWordsAsJammers(t *testing.T) {
	raw := RawPuzzle{
		ID:      "bad",
		Words:   []string{"ALPHA", "BRAVO"},
		Jammers: []string{"ALPHA", "BRAVO"},
	}
	if _, err := Prepare(raw); err == nil {
		t.Fatal("expected error when all words are jammers")
	}
}

func TestPrepareLegacyPlaintextJSON(t *testing.T) {
	var raw RawPuzzle
	legacy := `{"id":"2026-10-31","words":["GHOST","WITCH","SKULL"],"target":"GHOST","jammers":["WITCH"],"maxLives":1}`
	if err := json.Unmarshal([]byte(legacy), &raw); err != nil {
		t.Fatal(err)
	}
	p, err := Prepare(raw)
	if err != nil {
		t.Fatalf("Prepare legacy JSON: %v", err)
	}
	if p.JammerCount != 1 {
		t.Fatalf("expected 1 jammer, got %d", p.JammerCount)
	}
}

func TestRenderHTML(t *testing.T) {
	p, err := Prepare(RawPuzzle{
		ID:      "2026-12-16",
		Words:   []string{"CRANE", "CHESS"},
		Jammers: []string{"CRANE"},
	})
	if err != nil {
		t.Fatal(err)
	}
	html, err := RenderHTML("<title>__PUZZLE_TITLE__</title><script>const P=__PUZZLE_JSON__;</script>", p)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(html, `"jammers"`) {
		t.Fatalf("plaintext secret leaked into HTML: %s", html)
	}
	if !strings.Contains(html, `"secret":`) {
		t.Fatalf("missing encrypted secret in HTML: %s", html)
	}
}
