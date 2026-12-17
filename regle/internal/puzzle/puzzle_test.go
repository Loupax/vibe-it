package puzzle

import (
	"slices"
	"strings"
	"testing"
)

func TestEncryptDecryptRoundtrip(t *testing.T) {
	nonce := []byte{1, 2, 3, 4, 5, 6, 7, 8}
	enc, err := EncryptSecret("2026-12-16", "SHINY", []string{"SNOWY", "STONE"}, nonce)
	if err != nil {
		t.Fatalf("EncryptSecret: %v", err)
	}
	if strings.Contains(enc, "SHINY") || strings.Contains(enc, "SNOWY") {
		t.Fatalf("ciphertext leaked plaintext: %s", enc)
	}
	dec, err := DecryptSecret("2026-12-16", enc)
	if err != nil {
		t.Fatalf("DecryptSecret: %v", err)
	}
	if dec.Target != "SHINY" || !slices.Equal(dec.Jammers, []string{"SNOWY", "STONE"}) {
		t.Fatalf("mismatch: got %+v", dec)
	}
}

func TestPreparePlaintextHandcrafted(t *testing.T) {
	raw := RawPuzzle{
		ID:      "2026-10-31",
		Date:    "2026-10-31 · Halloween",
		Words:   []string{"ghost", "witch", "skull", "candy"},
		Target:  "ghost",
		Jammers: []string{"witch"},
	}
	p, err := Prepare(raw)
	if err != nil {
		t.Fatalf("Prepare: %v", err)
	}
	if p.JammerCount != 1 || p.MaxTurns != 7 || p.MaxLives != 1 || p.MaxRegexLen != 16 {
		t.Fatalf("unexpected defaults: %+v", p)
	}
	dec, err := DecryptSecret(p.ID, p.Secret)
	if err != nil {
		t.Fatalf("DecryptSecret: %v", err)
	}
	if dec.Target != "GHOST" || !slices.Equal(dec.Jammers, []string{"WITCH"}) {
		t.Fatalf("unexpected decrypted secret: %+v", dec)
	}
}

func TestPrepareRejectsInvalidTarget(t *testing.T) {
	raw := RawPuzzle{
		ID:      "bad",
		Words:   []string{"ALPHA", "BRAVO"},
		Target:  "ALPHA",
		Jammers: []string{"ALPHA"},
	}
	if _, err := Prepare(raw); err == nil {
		t.Fatal("expected error when target is also a jammer")
	}
}

func TestRenderHTML(t *testing.T) {
	p, err := Prepare(RawPuzzle{
		ID:      "2026-12-16",
		Words:   []string{"CRANE", "CHESS"},
		Target:  "CHESS",
		Jammers: []string{"CRANE"},
	})
	if err != nil {
		t.Fatal(err)
	}
	html, err := RenderHTML("<title>__PUZZLE_TITLE__</title><script>const P=__PUZZLE_JSON__;</script>", p)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(html, `"target"`) || strings.Contains(html, `"jammers"`) {
		t.Fatalf("plaintext secret leaked into HTML: %s", html)
	}
	if !strings.Contains(html, `"secret":`) {
		t.Fatalf("missing encrypted secret in HTML: %s", html)
	}
}
