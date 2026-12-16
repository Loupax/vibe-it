package main

import (
	_ "embed"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"regle"
	"regle/internal/puzzle"
)

//go:embed editor.html
var editorHTML string

type puzzleSummary struct {
	File        string `json:"file"`
	ID          string `json:"id"`
	Date        string `json:"date"`
	WordCount   int    `json:"wordCount"`
	JammerCount int    `json:"jammerCount"`
	MaxTurns    int    `json:"maxTurns"`
	MaxRegexLen int    `json:"maxRegexLen"`
	MaxLives    int    `json:"maxLives"`
	Encrypted   bool   `json:"encrypted"`
	Error       string `json:"error,omitempty"`
}

type listResponse struct {
	Dir     string          `json:"dir"`
	Missing bool            `json:"missing"`
	Puzzles []puzzleSummary `json:"puzzles"`
}

type editablePuzzle struct {
	File         string   `json:"file"`
	ID           string   `json:"id"`
	Date         string   `json:"date"`
	Words        []string `json:"words"`
	Target       string   `json:"target"`
	Jammers      []string `json:"jammers"`
	MaxTurns     int      `json:"maxTurns"`
	MaxRegexLen  int      `json:"maxRegexLen"`
	MaxLives     int      `json:"maxLives"`
	WasPlaintext bool     `json:"wasPlaintext,omitempty"`
	RawJSON      string   `json:"rawJson"`
}

type saveRequest struct {
	ID          string   `json:"id"`
	Date        string   `json:"date"`
	Words       []string `json:"words"`
	Target      string   `json:"target"`
	Jammers     []string `json:"jammers"`
	MaxTurns    int      `json:"maxTurns"`
	MaxRegexLen int      `json:"maxRegexLen"`
	MaxLives    int      `json:"maxLives"`
}

func defaultPuzzlesDir() string {
	if xdg := strings.TrimSpace(os.Getenv("XDG_DATA_HOME")); xdg != "" {
		return filepath.Join(xdg, "regle", "puzzles")
	}
	home, err := os.UserHomeDir()
	if err != nil || home == "" {
		return filepath.Join(".local", "share", "regle", "puzzles")
	}
	return filepath.Join(home, ".local", "share", "regle", "puzzles")
}

func expandHome(path string) string {
	if path == "~" || strings.HasPrefix(path, "~/") {
		if home, err := os.UserHomeDir(); err == nil && home != "" {
			if path == "~" {
				return home
			}
			return filepath.Join(home, path[2:])
		}
	}
	return path
}

func validateFilename(name string) error {
	if name == "" || name == "." || name == ".." {
		return errors.New("invalid filename")
	}
	if strings.ContainsAny(name, `/\`) || filepath.Base(name) != name {
		return errors.New("invalid filename")
	}
	if !strings.HasSuffix(strings.ToLower(name), ".json") {
		return errors.New("filename must end with .json")
	}
	return nil
}

func intOrDefault(p *int, fallback int) int {
	if p == nil {
		return fallback
	}
	return *p
}

func readRegularJSON(dir, name string) (string, []byte, int, error) {
	if err := validateFilename(name); err != nil {
		return "", nil, http.StatusBadRequest, err
	}
	fullPath := filepath.Join(dir, name)
	info, err := os.Stat(fullPath)
	if err != nil {
		if os.IsNotExist(err) {
			return "", nil, http.StatusNotFound, fmt.Errorf("puzzle %q not found", name)
		}
		return "", nil, http.StatusInternalServerError, err
	}
	if !info.Mode().IsRegular() {
		return "", nil, http.StatusBadRequest, fmt.Errorf("%q is not a regular file", name)
	}
	rawBytes, err := os.ReadFile(fullPath)
	if err != nil {
		return "", nil, http.StatusInternalServerError, err
	}
	return fullPath, rawBytes, http.StatusOK, nil
}

func loadEditable(dir, name string) (editablePuzzle, int, error) {
	_, rawBytes, status, err := readRegularJSON(dir, name)
	if err != nil {
		return editablePuzzle{}, status, err
	}

	var raw puzzle.RawPuzzle
	if err := json.Unmarshal(rawBytes, &raw); err != nil {
		return editablePuzzle{}, http.StatusUnprocessableEntity, fmt.Errorf("parse JSON: %w", err)
	}

	id := strings.TrimSpace(raw.ID)
	date := strings.TrimSpace(raw.Date)
	if id == "" {
		id = date
	}
	if date == "" {
		date = id
	}

	words := make([]string, 0, len(raw.Words))
	for _, w := range raw.Words {
		u := strings.ToUpper(strings.TrimSpace(w))
		if u != "" {
			words = append(words, u)
		}
	}

	var target string
	var jammers []string
	wasPlaintext := false

	if raw.Target != "" || len(raw.Jammers) > 0 {
		wasPlaintext = true
		target = strings.ToUpper(strings.TrimSpace(raw.Target))
		jammers = make([]string, 0, len(raw.Jammers))
		for _, j := range raw.Jammers {
			uj := strings.ToUpper(strings.TrimSpace(j))
			if uj != "" {
				jammers = append(jammers, uj)
			}
		}
	} else if raw.Secret != "" {
		dec, err := puzzle.DecryptSecret(id, raw.Secret)
		if err != nil {
			return editablePuzzle{}, http.StatusUnprocessableEntity, fmt.Errorf("decrypt secret: %w", err)
		}
		target = strings.ToUpper(strings.TrimSpace(dec.Target))
		jammers = make([]string, 0, len(dec.Jammers))
		for _, j := range dec.Jammers {
			uj := strings.ToUpper(strings.TrimSpace(j))
			if uj != "" {
				jammers = append(jammers, uj)
			}
		}
	} else {
		return editablePuzzle{}, http.StatusUnprocessableEntity, errors.New("puzzle JSON has neither 'secret' nor 'target'+'jammers'")
	}

	return editablePuzzle{
		File:         name,
		ID:           id,
		Date:         date,
		Words:        words,
		Target:       target,
		Jammers:      jammers,
		MaxTurns:     intOrDefault(raw.MaxTurns, 7),
		MaxRegexLen:  intOrDefault(raw.MaxRegexLen, 12),
		MaxLives:     intOrDefault(raw.MaxLives, 1),
		WasPlaintext: wasPlaintext,
		RawJSON:      strings.TrimSpace(string(rawBytes)),
	}, http.StatusOK, nil
}

func summarizeFile(dir, name string) puzzleSummary {
	sum := puzzleSummary{File: name}
	fullPath := filepath.Join(dir, name)
	rawBytes, err := os.ReadFile(fullPath)
	if err != nil {
		sum.Error = err.Error()
		return sum
	}
	var raw puzzle.RawPuzzle
	if err := json.Unmarshal(rawBytes, &raw); err != nil {
		sum.Error = "invalid JSON"
		return sum
	}
	id := strings.TrimSpace(raw.ID)
	date := strings.TrimSpace(raw.Date)
	if id == "" {
		id = date
	}
	if date == "" {
		date = id
	}
	sum.ID = id
	sum.Date = date
	sum.WordCount = len(raw.Words)
	sum.MaxTurns = intOrDefault(raw.MaxTurns, 7)
	sum.MaxRegexLen = intOrDefault(raw.MaxRegexLen, 12)
	sum.MaxLives = intOrDefault(raw.MaxLives, 1)
	sum.Encrypted = raw.Secret != "" && raw.Target == "" && len(raw.Jammers) == 0

	if raw.JammerCount != nil {
		sum.JammerCount = *raw.JammerCount
	} else if len(raw.Jammers) > 0 {
		sum.JammerCount = len(raw.Jammers)
	} else if raw.Secret != "" {
		if dec, err := puzzle.DecryptSecret(id, raw.Secret); err == nil {
			sum.JammerCount = len(dec.Jammers)
		} else {
			sum.Error = "cannot decrypt secret"
		}
	}
	return sum
}

func writeJSON(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}

func writeErr(w http.ResponseWriter, status int, msg string) {
	writeJSON(w, status, map[string]string{"error": msg})
}

func newServeHandler(dir, templateStr string) http.Handler {
	if templateStr == "" {
		templateStr = regle.DefaultTemplate
	}
	mux := http.NewServeMux()

	mux.HandleFunc("GET /{$}", func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		w.Header().Set("Cache-Control", "no-store")
		_, _ = io.WriteString(w, editorHTML)
	})

	// Playtest any stored puzzle live using the compiled template.
	mux.HandleFunc("GET /play/{name}", func(w http.ResponseWriter, r *http.Request) {
		name := r.PathValue("name")
		_, rawBytes, status, err := readRegularJSON(dir, name)
		if err != nil {
			http.Error(w, err.Error(), status)
			return
		}
		var raw puzzle.RawPuzzle
		if err := json.Unmarshal(rawBytes, &raw); err != nil {
			http.Error(w, fmt.Sprintf("parse JSON: %v", err), http.StatusUnprocessableEntity)
			return
		}
		p, err := puzzle.Prepare(raw)
		if err != nil {
			http.Error(w, fmt.Sprintf("invalid puzzle: %v", err), http.StatusUnprocessableEntity)
			return
		}
		rendered, err := puzzle.RenderHTML(templateStr, p)
		if err != nil {
			http.Error(w, fmt.Sprintf("render html: %v", err), http.StatusInternalServerError)
			return
		}
		w.Header().Set("Content-Type", "text/html; charset=utf-8")
		w.Header().Set("Cache-Control", "no-store")
		_, _ = io.WriteString(w, rendered)
	})

	mux.HandleFunc("GET /api/puzzles", func(w http.ResponseWriter, r *http.Request) {
		entries, err := os.ReadDir(dir)
		if err != nil {
			if os.IsNotExist(err) {
				writeJSON(w, http.StatusOK, listResponse{
					Dir:     dir,
					Missing: true,
					Puzzles: []puzzleSummary{},
				})
				return
			}
			writeErr(w, http.StatusInternalServerError, fmt.Sprintf("read puzzles directory: %v", err))
			return
		}

		names := make([]string, 0, len(entries))
		for _, e := range entries {
			if e.IsDir() {
				continue
			}
			name := e.Name()
			if strings.HasSuffix(strings.ToLower(name), ".json") {
				names = append(names, name)
			}
		}
		slices.Sort(names)

		items := make([]puzzleSummary, 0, len(names))
		for _, name := range names {
			items = append(items, summarizeFile(dir, name))
		}
		writeJSON(w, http.StatusOK, listResponse{
			Dir:     dir,
			Missing: false,
			Puzzles: items,
		})
	})

	mux.HandleFunc("GET /api/puzzles/{name}", func(w http.ResponseWriter, r *http.Request) {
		name := r.PathValue("name")
		ep, status, err := loadEditable(dir, name)
		if err != nil {
			writeErr(w, status, err.Error())
			return
		}
		writeJSON(w, http.StatusOK, ep)
	})

	mux.HandleFunc("PUT /api/puzzles/{name}", func(w http.ResponseWriter, r *http.Request) {
		name := r.PathValue("name")
		fullPath, _, status, err := readRegularJSON(dir, name)
		if err != nil {
			writeErr(w, status, err.Error())
			return
		}

		body := http.MaxBytesReader(w, r.Body, 1<<20)
		defer body.Close()

		var req saveRequest
		if err := json.NewDecoder(body).Decode(&req); err != nil {
			writeErr(w, http.StatusBadRequest, fmt.Sprintf("invalid JSON body: %v", err))
			return
		}

		if req.MaxTurns < 1 || req.MaxTurns > 50 {
			writeErr(w, http.StatusBadRequest, "maxTurns must be between 1 and 50")
			return
		}
		if req.MaxRegexLen < 1 || req.MaxRegexLen > 128 {
			writeErr(w, http.StatusBadRequest, "maxRegexLen must be between 1 and 128")
			return
		}
		if req.MaxLives < 1 || req.MaxLives > 20 {
			writeErr(w, http.StatusBadRequest, "maxLives must be between 1 and 20")
			return
		}

		seen := make(map[string]struct{}, len(req.Words))
		cleanWords := make([]string, 0, len(req.Words))
		for i, wStr := range req.Words {
			u := strings.ToUpper(strings.TrimSpace(wStr))
			if u == "" {
				writeErr(w, http.StatusBadRequest, fmt.Sprintf("word #%d is empty", i+1))
				return
			}
			if _, dup := seen[u]; dup {
				writeErr(w, http.StatusBadRequest, fmt.Sprintf("duplicate word %q", u))
				return
			}
			seen[u] = struct{}{}
			cleanWords = append(cleanWords, u)
		}

		maxTurns := req.MaxTurns
		maxRegexLen := req.MaxRegexLen
		maxLives := req.MaxLives
		raw := puzzle.RawPuzzle{
			ID:          strings.TrimSpace(req.ID),
			Date:        strings.TrimSpace(req.Date),
			Words:       cleanWords,
			Target:      strings.TrimSpace(req.Target),
			Jammers:     req.Jammers,
			MaxTurns:    &maxTurns,
			MaxRegexLen: &maxRegexLen,
			MaxLives:    &maxLives,
		}

		prepared, err := puzzle.Prepare(raw)
		if err != nil {
			writeErr(w, http.StatusBadRequest, err.Error())
			return
		}

		outBytes, err := json.MarshalIndent(prepared, "", "  ")
		if err != nil {
			writeErr(w, http.StatusInternalServerError, err.Error())
			return
		}
		outBytes = append(outBytes, '\n')

		if err := puzzle.WriteFileAtomic(fullPath, outBytes, 0o644); err != nil {
			writeErr(w, http.StatusInternalServerError, fmt.Sprintf("write %s: %v", name, err))
			return
		}

		ep, status, err := loadEditable(dir, name)
		if err != nil {
			writeErr(w, status, err.Error())
			return
		}
		writeJSON(w, http.StatusOK, ep)
	})

	return mux
}

func runServe(args []string) int {
	fs := flag.NewFlagSet("serve", flag.ContinueOnError)
	dirFlag := fs.String("dir", defaultPuzzlesDir(), "directory containing puzzle JSON files")
	addrFlag := fs.String("addr", "127.0.0.1:8766", "HTTP listen address")
	templateFlag := fs.String("template", "", "path to template.html for /play preview (default: embedded template.html)")
	fs.Usage = func() {
		fmt.Fprintf(os.Stderr, "usage: regle serve [flags]\n")
		fs.PrintDefaults()
	}

	if err := fs.Parse(args); err != nil {
		if err == flag.ErrHelp {
			return 0
		}
		return 2
	}

	dir := expandHome(*dirFlag)
	if abs, err := filepath.Abs(dir); err == nil {
		dir = abs
	}

	tplStr := regle.DefaultTemplate
	if *templateFlag != "" {
		tplPath := expandHome(*templateFlag)
		b, err := os.ReadFile(tplPath)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: read template %s: %v\n", tplPath, err)
			return 1
		}
		tplStr = string(b)
	}

	fmt.Fprintf(os.Stderr, "regle serve: %s -> http://%s\n", dir, *addrFlag)
	if err := http.ListenAndServe(*addrFlag, newServeHandler(dir, tplStr)); err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		return 1
	}
	return 0
}
