package puzzle

import (
	"encoding/json"
	"errors"
	"fmt"
	"html"
	"os"
	"path/filepath"
	"slices"
	"strings"
)

// Puzzle is the compiled, secret-encrypted JSON schema embedded in HTML.
type Puzzle struct {
	ID          string   `json:"id"`
	Date        string   `json:"date"`
	Words       []string `json:"words"`
	JammerCount int      `json:"jammerCount"`
	MaxTurns    int      `json:"maxTurns"`
	MaxRegexLen int      `json:"maxRegexLen"`
	MaxLives    int      `json:"maxLives"`
	Secret      string   `json:"secret"`
}

// RawPuzzle supports both pre-encrypted JSONs (Secret set) and hand-crafted
// JSONs (Target + Jammers set in plaintext, encrypted automatically on build).
type RawPuzzle struct {
	ID          string   `json:"id"`
	Date        string   `json:"date"`
	Words       []string `json:"words"`
	JammerCount *int     `json:"jammerCount"`
	MaxTurns    *int     `json:"maxTurns"`
	MaxRegexLen *int     `json:"maxRegexLen"`
	MaxLives    *int     `json:"maxLives"`
	Secret      string   `json:"secret"`
	Target      string   `json:"target"`
	Jammers     []string `json:"jammers"`
}

func intOr(p *int, fallback int) int {
	if p == nil {
		return fallback
	}
	return *p
}

// Prepare validates a RawPuzzle and ensures Secret is encrypted and consistent
// with Words (stripping any plaintext Target/Jammers).
func Prepare(raw RawPuzzle) (Puzzle, error) {
	id := strings.TrimSpace(raw.ID)
	date := strings.TrimSpace(raw.Date)
	if id == "" {
		id = date
	}
	if id == "" {
		return Puzzle{}, errors.New("puzzle JSON must contain 'id' or 'date'")
	}
	if date == "" {
		date = id
	}

	words := make([]string, 0, len(raw.Words))
	wordSet := make(map[string]struct{}, len(raw.Words))
	for _, w := range raw.Words {
		u := strings.ToUpper(strings.TrimSpace(w))
		if u == "" {
			continue
		}
		if _, dup := wordSet[u]; dup {
			continue
		}
		wordSet[u] = struct{}{}
		words = append(words, u)
	}
	if len(words) < 2 {
		return Puzzle{}, errors.New("puzzle JSON must contain at least 2 distinct words")
	}
	slices.Sort(words)

	var secretB64 string
	var jammerCount int

	if raw.Target != "" || len(raw.Jammers) > 0 {
		target := strings.ToUpper(strings.TrimSpace(raw.Target))
		if _, ok := wordSet[target]; !ok {
			return Puzzle{}, fmt.Errorf("target %q is not in words", target)
		}
		jammers := make([]string, 0, len(raw.Jammers))
		jSeen := make(map[string]struct{}, len(raw.Jammers))
		for _, j := range raw.Jammers {
			uj := strings.ToUpper(strings.TrimSpace(j))
			if _, ok := wordSet[uj]; !ok {
				return Puzzle{}, fmt.Errorf("jammer %q is not in words", uj)
			}
			if uj == target {
				return Puzzle{}, errors.New("target cannot also be a jammer")
			}
			if _, dup := jSeen[uj]; dup {
				continue
			}
			jSeen[uj] = struct{}{}
			jammers = append(jammers, uj)
		}
		if len(jammers) == 0 {
			return Puzzle{}, errors.New("at least one jammer is required")
		}
		slices.Sort(jammers)
		enc, err := EncryptSecret(id, target, jammers, nil)
		if err != nil {
			return Puzzle{}, err
		}
		secretB64 = enc
		jammerCount = len(jammers)
	} else if raw.Secret != "" {
		dec, err := DecryptSecret(id, raw.Secret)
		if err != nil {
			return Puzzle{}, fmt.Errorf("invalid secret: %w", err)
		}
		if _, ok := wordSet[dec.Target]; !ok {
			return Puzzle{}, errors.New("decrypted target is not in words")
		}
		if len(dec.Jammers) == 0 {
			return Puzzle{}, errors.New("decrypted secret has no jammers")
		}
		for _, j := range dec.Jammers {
			if _, ok := wordSet[j]; !ok || j == dec.Target {
				return Puzzle{}, errors.New("decrypted jammers do not match words")
			}
		}
		secretB64 = raw.Secret
		jammerCount = intOr(raw.JammerCount, len(dec.Jammers))
	} else {
		return Puzzle{}, errors.New("puzzle JSON must contain either 'secret' or 'target'+'jammers'")
	}

	return Puzzle{
		ID:          id,
		Date:        date,
		Words:       words,
		JammerCount: jammerCount,
		MaxTurns:    intOr(raw.MaxTurns, 7),
		MaxRegexLen: intOr(raw.MaxRegexLen, 12),
		MaxLives:    intOr(raw.MaxLives, 1),
		Secret:      secretB64,
	}, nil
}

// RenderHTML embeds the prepared puzzle JSON into the HTML template.
func RenderHTML(templateStr string, p Puzzle) (string, error) {
	if !strings.Contains(templateStr, "__PUZZLE_JSON__") {
		return "", errors.New("template is missing __PUZZLE_JSON__ placeholder")
	}
	b, err := json.Marshal(p)
	if err != nil {
		return "", err
	}
	// Escape </script> defensively in embedded JSON.
	safeJSON := strings.ReplaceAll(string(b), "</", "<\\/")
	title := html.EscapeString(p.Date)
	if title == "" {
		title = html.EscapeString(p.ID)
	}
	out := strings.ReplaceAll(templateStr, "__PUZZLE_TITLE__", title)
	out = strings.ReplaceAll(out, "__PUZZLE_JSON__", safeJSON)
	return out, nil
}

// WriteFileAtomic writes data to path via a temporary file in the same directory
// followed by os.Rename so concurrent readers (e.g. nginx) never see partial output.
func WriteFileAtomic(path string, data []byte, perm os.FileMode) error {
	dir := filepath.Dir(path)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	tmp, err := os.CreateTemp(dir, ".regle-*.tmp")
	if err != nil {
		return err
	}
	tmpName := tmp.Name()
	cleanup := true
	defer func() {
		if cleanup {
			_ = os.Remove(tmpName)
		}
	}()
	if _, err := tmp.Write(data); err != nil {
		_ = tmp.Close()
		return err
	}
	if err := tmp.Chmod(perm); err != nil {
		_ = tmp.Close()
		return err
	}
	if err := tmp.Close(); err != nil {
		return err
	}
	if err := os.Rename(tmpName, path); err != nil {
		return err
	}
	cleanup = false
	return nil
}
