package main

import (
	"bufio"
	crand "crypto/rand"
	"encoding/binary"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"math"
	"math/bits"
	"math/rand/v2"
	"os"
	"path/filepath"
	"slices"
	"sort"
	"strings"
	"time"

	"regle"
	"regle/internal/puzzle"
)

var blocklist = map[string]struct{}{
	"ANAL": {}, "ANUS": {}, "ARSE": {}, "ARSES": {}, "ASSES": {}, "BITCH": {},
	"BITCHES": {}, "BOOBS": {}, "BOOBY": {}, "COCKS": {}, "CRAPS": {}, "CUNTS": {},
	"DICKS": {}, "DILDO": {}, "DILDOS": {}, "DOUCHE": {}, "FAGOT": {}, "FARTS": {},
	"FUCKS": {}, "FUCKED": {}, "FUCKER": {}, "GOOGLE": {}, "HORNY": {}, "INCEST": {},
	"NAZIS": {}, "NIGGER": {}, "NIPPLE": {}, "NIPPLES": {}, "ORGASM": {}, "ORGY": {},
	"PENIS": {}, "PORNO": {}, "PUSSY": {}, "PUSSIES": {}, "RAPED": {}, "RAPES": {},
	"RAPIST": {}, "RECTUM": {}, "RETARD": {}, "SEMEN": {}, "SEXES": {}, "SHITS": {},
	"SHITTY": {}, "SLUTS": {}, "SPERM": {}, "TITTY": {}, "TITTIES": {}, "TURDS": {},
	"VAGINA": {}, "WHORE": {}, "WHORES": {}, "YAHOO": {},
}

func wordMask(w string) uint32 {
	var m uint32
	for i := 0; i < len(w); i++ {
		c := w[i]
		if c >= 'A' && c <= 'Z' {
			m |= 1 << (c - 'A')
		}
	}
	return m
}

func isLowerASCII(s string) bool {
	if len(s) == 0 {
		return false
	}
	for i := 0; i < len(s); i++ {
		if s[i] < 'a' || s[i] > 'z' {
			return false
		}
	}
	return true
}

func readWordSet(r io.Reader, minLen, maxLen int) (map[string]struct{}, error) {
	out := make(map[string]struct{})
	sc := bufio.NewScanner(r)
	for sc.Scan() {
		w := strings.TrimSpace(sc.Text())
		if len(w) >= minLen && len(w) <= maxLen && isLowerASCII(w) {
			out[strings.ToUpper(w)] = struct{}{}
		}
	}
	return out, sc.Err()
}

func loadDictionary(sysDictPath, freqPath string, minLen, maxLen int, allowPlurals bool) ([]string, error) {
	if sysDictPath == "" {
		for _, cand := range []string{"/usr/share/dict/words", "/usr/share/dict/american-english"} {
			if _, err := os.Stat(cand); err == nil {
				sysDictPath = cand
				break
			}
		}
	}
	if sysDictPath == "" {
		return nil, fmt.Errorf("system dictionary not found (install wamerican or pass -sys-dict)")
	}
	sf, err := os.Open(sysDictPath)
	if err != nil {
		return nil, fmt.Errorf("open sys-dict %q: %w", sysDictPath, err)
	}
	defer sf.Close()
	sysWords, err := readWordSet(sf, minLen, maxLen)
	if err != nil {
		return nil, err
	}

	var freqReader io.Reader
	if freqPath != "" {
		ff, err := os.Open(freqPath)
		if err != nil {
			return nil, fmt.Errorf("open freq-list %q: %w", freqPath, err)
		}
		defer ff.Close()
		freqReader = ff
	} else {
		freqReader = strings.NewReader(regle.DefaultFreqList)
	}
	freqWords, err := readWordSet(freqReader, minLen, maxLen)
	if err != nil {
		return nil, err
	}

	wordSet := make(map[string]struct{}, len(freqWords))
	for w := range freqWords {
		if _, ok := sysWords[w]; !ok {
			continue
		}
		if _, blocked := blocklist[w]; blocked {
			continue
		}
		wordSet[w] = struct{}{}
	}

	if !allowPlurals {
		filtered := make(map[string]struct{}, len(wordSet))
		for w := range wordSet {
			if strings.HasSuffix(w, "S") && !strings.HasSuffix(w, "SS") {
				if _, hasRoot := wordSet[w[:len(w)-1]]; hasRoot {
					continue
				}
			}
			filtered[w] = struct{}{}
		}
		wordSet = filtered
	}

	words := make([]string, 0, len(wordSet))
	for w := range wordSet {
		words = append(words, w)
	}
	slices.Sort(words)
	return words, nil
}

type historyState struct {
	wordCounts   map[string]int
	wordLastIdx  map[string]int
	wordToDays   map[string][]int
	alphaCounts  map[uint32]int
	alphaLastIdx map[uint32]int
	dayIdx       int
}

func loadHistory(historyDir, currentID string) historyState {
	h := historyState{
		wordCounts:   make(map[string]int),
		wordLastIdx:  make(map[string]int),
		wordToDays:   make(map[string][]int),
		alphaCounts:  make(map[uint32]int),
		alphaLastIdx: make(map[uint32]int),
	}
	if historyDir == "" {
		return h
	}
	entries, err := os.ReadDir(historyDir)
	if err != nil {
		return h
	}

	type rec struct {
		id    string
		words []string
	}
	var recs []rec
	for _, e := range entries {
		if e.IsDir() || !strings.HasSuffix(e.Name(), ".json") {
			continue
		}
		b, err := os.ReadFile(filepath.Join(historyDir, e.Name()))
		if err != nil {
			continue
		}
		var doc struct {
			ID    string   `json:"id"`
			Words []string `json:"words"`
		}
		if err := json.Unmarshal(b, &doc); err != nil || len(doc.Words) == 0 {
			continue
		}
		pid := doc.ID
		if pid == "" {
			pid = strings.TrimSuffix(e.Name(), ".json")
		}
		if pid == currentID {
			continue
		}
		ups := make([]string, len(doc.Words))
		for i, w := range doc.Words {
			ups[i] = strings.ToUpper(w)
		}
		recs = append(recs, rec{id: pid, words: ups})
	}
	sort.Slice(recs, func(i, j int) bool { return recs[i].id < recs[j].id })

	for idx, r := range recs {
		var amask uint32
		for _, w := range r.words {
			h.wordCounts[w]++
			h.wordLastIdx[w] = idx
			h.wordToDays[w] = append(h.wordToDays[w], idx)
			amask |= wordMask(w)
		}
		if amask != 0 {
			h.alphaCounts[amask]++
			h.alphaLastIdx[amask] = idx
		}
	}
	h.dayIdx = len(recs)
	return h
}

type exactBucket struct {
	mask  uint32
	words []string
}

type alphaPool struct {
	mask  uint32
	words []string
}

func generateBoard(words []string, k, boardSize, cooldown int, hist historyState, rng *rand.Rand) (uint32, []string, error) {
	byExact := make(map[uint32][]string)
	var lfreq [26]int
	type wm struct {
		w string
		m uint32
	}
	eligible := make([]wm, 0, len(words))

	for _, w := range words {
		m := wordMask(w)
		if bits.OnesCount32(m) <= k {
			byExact[m] = append(byExact[m], w)
			eligible = append(eligible, wm{w: w, m: m})
			for i := 0; i < 26; i++ {
				if m&(1<<i) != 0 {
					lfreq[i]++
				}
			}
		}
	}

	buckets := make([]exactBucket, 0, len(byExact))
	for m, wl := range byExact {
		buckets = append(buckets, exactBucket{mask: m, words: wl})
	}

	topLetters := make([]int, 26)
	for i := range topLetters {
		topLetters[i] = i
	}
	sort.Slice(topLetters, func(i, j int) bool {
		if lfreq[topLetters[i]] != lfreq[topLetters[j]] {
			return lfreq[topLetters[i]] > lfreq[topLetters[j]]
		}
		return topLetters[i] < topLetters[j]
	})

	vowelIndices := []int{'A' - 'A', 'E' - 'A', 'I' - 'A', 'O' - 'A', 'U' - 'A'}
	isVowel := func(idx int) bool {
		return idx == 'A'-'A' || idx == 'E'-'A' || idx == 'I'-'A' || idx == 'O'-'A' || idx == 'U'-'A'
	}
	var consIndices []int
	for _, idx := range topLetters {
		if !isVowel(idx) {
			consIndices = append(consIndices, idx)
			if len(consIndices) == 19 {
				break
			}
		}
	}

	const sampleTarget = 240
	tested := make(map[uint32]struct{}, sampleTarget*4)
	candidates := make([]alphaPool, 0, sampleTarget)

	tryAlpha := func(amask uint32) {
		if bits.OnesCount32(amask) != k {
			return
		}
		if _, seen := tested[amask]; seen {
			return
		}
		tested[amask] = struct{}{}
		var pool []string
		for _, b := range buckets {
			if (b.mask & ^amask) == 0 {
				pool = append(pool, b.words...)
			}
		}
		if len(pool) < boardSize {
			return
		}
		var union uint32
		for _, w := range pool {
			union |= wordMask(w)
		}
		if bits.OnesCount32(union) == k {
			candidates = append(candidates, alphaPool{mask: amask, words: pool})
		}
	}

	// Pass 1: Stratified sampling across top letters
	stratTarget := (sampleTarget * 65) / 100
	for attempt := 0; attempt < sampleTarget*6 && len(candidates) < stratTarget; attempt++ {
		var nv int
		if k >= 8 {
			opts := []int{2, 3, 3, 4}
			nv = opts[rng.IntN(len(opts))]
		} else {
			opts := []int{2, 2, 3}
			nv = opts[rng.IntN(len(opts))]
		}
		if nv > len(vowelIndices) {
			nv = len(vowelIndices)
		}
		if k-3 > 0 && nv > k-3 {
			nv = k - 3
		}
		if nv < 1 {
			nv = 1
		}
		nc := k - nv
		if nc > len(consIndices) {
			continue
		}
		cLimit := len(consIndices)
		if rng.Float64() < 0.55 && cLimit > 14 {
			cLimit = 14
		}
		vPerm := rng.Perm(len(vowelIndices))
		cPerm := rng.Perm(cLimit)
		var am uint32
		for i := 0; i < nv; i++ {
			am |= 1 << vowelIndices[vPerm[i]]
		}
		for i := 0; i < nc; i++ {
			am |= 1 << consIndices[cPerm[i]]
		}
		tryAlpha(am)
	}

	// Pass 2: Seeded expansion from least-used words so the full vocabulary gets tapped evenly
	type scoredWM struct {
		wm
		cnt int
		gap int
		tie float64
	}
	fresh := make([]scoredWM, len(eligible))
	for i, item := range eligible {
		last, ok := hist.wordLastIdx[item.w]
		gap := 1_000_000
		if ok {
			gap = hist.dayIdx - last
		}
		fresh[i] = scoredWM{wm: item, cnt: hist.wordCounts[item.w], gap: gap, tie: rng.Float64()}
	}
	sort.Slice(fresh, func(i, j int) bool {
		if fresh[i].cnt != fresh[j].cnt {
			return fresh[i].cnt < fresh[j].cnt
		}
		if fresh[i].gap != fresh[j].gap {
			return fresh[i].gap > fresh[j].gap
		}
		return fresh[i].tie < fresh[j].tie
	})

	limitFresh := min(len(fresh), 700)
	for _, item := range fresh[:limitFresh] {
		if len(candidates) >= sampleTarget {
			break
		}
		base := item.m
		need := k - bits.OnesCount32(base)
		if need == 0 {
			tryAlpha(base)
			continue
		}
		am := base
		for step := 0; step < need; step++ {
			vcount := 0
			for _, vi := range vowelIndices {
				if am&(1<<vi) != 0 {
					vcount++
				}
			}
			if vcount < 2 {
				var vc []int
				for _, vi := range vowelIndices {
					if am&(1<<vi) == 0 {
						vc = append(vc, vi)
					}
				}
				if len(vc) > 0 {
					am |= 1 << vc[rng.IntN(len(vc))]
					continue
				}
			}
			var cc []int
			for _, li := range topLetters[:18] {
				if am&(1<<li) == 0 {
					cc = append(cc, li)
				}
			}
			if len(cc) == 0 {
				break
			}
			pickLimit := len(cc)
			if rng.Float64() < 0.7 && pickLimit > 10 {
				pickLimit = 10
			}
			am |= 1 << cc[rng.IntN(pickLimit)]
		}
		if bits.OnesCount32(am) == k {
			tryAlpha(am)
		}
	}

	if len(candidates) == 0 {
		return 0, nil, fmt.Errorf("no valid K=%d near-anagram board of size %d found", k, boardSize)
	}

	const maxBoardOverlap = 6
	bestScore := math.Inf(1)
	var bestMask uint32
	var bestBoard []string

	type wRank struct {
		w    string
		inCD int
		cnt  int
		gap  int
		tie  float64
	}

	for _, cand := range candidates {
		ranked := make([]wRank, len(cand.words))
		for i, w := range cand.words {
			last, ok := hist.wordLastIdx[w]
			gap := 1_000_000
			if ok {
				gap = hist.dayIdx - last
			}
			inCD := 0
			if gap < cooldown {
				inCD = 1
			}
			cappedGap := min(gap, 365)
			ranked[i] = wRank{w: w, inCD: inCD, cnt: hist.wordCounts[w], gap: cappedGap, tie: rng.Float64()}
		}
		sort.Slice(ranked, func(i, j int) bool {
			if ranked[i].inCD != ranked[j].inCD {
				return ranked[i].inCD < ranked[j].inCD
			}
			if ranked[i].cnt != ranked[j].cnt {
				return ranked[i].cnt < ranked[j].cnt
			}
			if ranked[i].gap != ranked[j].gap {
				return ranked[i].gap > ranked[j].gap
			}
			return ranked[i].tie < ranked[j].tie
		})

		chosen := make([]string, boardSize)
		var reusePen float64
		dayHits := make(map[int]int)
		var lcounts [26]int

		for i := 0; i < boardSize; i++ {
			w := ranked[i].w
			chosen[i] = w
			last, ok := hist.wordLastIdx[w]
			gap := 1_000_000
			if ok {
				gap = hist.dayIdx - last
			}
			if gap < cooldown {
				reusePen += 500.0 + float64(cooldown-gap)*15.0
			}
			cnt := hist.wordCounts[w]
			if cnt > 0 {
				reusePen += math.Pow(float64(cnt), 1.8) * 14.0
				reusePen += 20.0 / float64(max(gap, 1))
				for _, pd := range hist.wordToDays[w] {
					dayHits[pd]++
				}
			}
			m := wordMask(w)
			for b := 0; b < 26; b++ {
				if m&(1<<b) != 0 {
					lcounts[b]++
				}
			}
		}

		maxOvlp := 0
		for _, hits := range dayHits {
			if hits > maxOvlp {
				maxOvlp = hits
			}
		}
		var ovlpPen float64
		if maxOvlp > maxBoardOverlap {
			diff := float64(maxOvlp - maxBoardOverlap)
			ovlpPen = diff * diff * 35.0
		} else if maxOvlp > 2 {
			ovlpPen = float64(maxOvlp) * 3.0
		}

		agap := 1_000_000
		if alast, ok := hist.alphaLastIdx[cand.mask]; ok {
			agap = hist.dayIdx - alast
		}
		acnt := hist.alphaCounts[cand.mask]
		var alphaPen float64
		if agap < 30 {
			alphaPen = 250.0
		} else {
			alphaPen = 30.0 / float64(max(agap, 1))
		}
		alphaPen += float64(acnt*acnt) * 45.0

		alphaSize := 0
		covSum := 0
		for _, c := range lcounts {
			if c > 0 {
				alphaSize++
				covSum += c
			}
		}
		var tightBonus float64
		if alphaSize > 0 {
			tightBonus = -float64(covSum) / float64(alphaSize*boardSize) * 12.0
		}

		score := reusePen + ovlpPen + alphaPen + tightBonus
		if score < bestScore {
			bestScore = score
			bestMask = cand.mask
			slices.Sort(chosen)
			bestBoard = chosen
		}
	}

	return bestMask, bestBoard, nil
}

func newRNG(seed int64, hasSeed bool) (*rand.Rand, error) {
	if hasSeed {
		return rand.New(rand.NewPCG(uint64(seed), uint64(seed)^0x9e3779b97f4a7c15)), nil
	}
	var b [16]byte
	if _, err := crand.Read(b[:]); err != nil {
		return nil, err
	}
	return rand.New(rand.NewPCG(binary.LittleEndian.Uint64(b[:8]), binary.LittleEndian.Uint64(b[8:]))), nil
}

func runGenerate(args []string) int {
	fs := flag.NewFlagSet("generate", flag.ContinueOnError)
	dateFlag := fs.String("date", time.Now().Format("2006-01-02"), "puzzle date / default ID (YYYY-MM-DD)")
	idFlag := fs.String("id", "", "optional puzzle ID (defaults to -date)")
	outFlag := fs.String("out", "", "output JSON file path (writes to stdout if omitted)")
	historyDirFlag := fs.String("history-dir", "", "directory of existing puzzle JSONs to avoid word reuse (default: dirname of -out)")
	boardSizeFlag := fs.Int("board-size", 16, "words per puzzle")
	kFlag := fs.Int("k", 7, "alphabet size per board")
	minLenFlag := fs.Int("min-len", 5, "minimum word length")
	maxLenFlag := fs.Int("max-len", 7, "maximum word length")
	allowPluralsFlag := fs.Bool("allow-plurals", false, "allow trivial -S plural pairs")
	jammersFlag := fs.Int("jammers", 1, "number of hidden jammers")
	maxTurnsFlag := fs.Int("max-turns", 7, "max turns")
	maxRegexFlag := fs.Int("max-regex", 16, "max regex length")
	livesFlag := fs.Int("lives", 1, "direct click hearts")
	cooldownFlag := fs.Int("cooldown", 30, "minimum days before reusing a word")
	seedFlag := fs.Int64("seed", 0, "optional deterministic PRNG seed")
	sysDictFlag := fs.String("sys-dict", "", "path to system words dictionary (default: /usr/share/dict/words)")
	freqListFlag := fs.String("freq-list", "", "path to frequency wordlist (default: embedded google-20k.txt)")
	fs.Usage = func() {
		fmt.Fprintf(os.Stderr, "usage: regle generate [flags]\n")
		fs.PrintDefaults()
	}

	if err := fs.Parse(args); err != nil {
		if err == flag.ErrHelp {
			return 0
		}
		return 2
	}

	hasSeed := false
	fs.Visit(func(f *flag.Flag) {
		if f.Name == "seed" {
			hasSeed = true
		}
	})

	if *jammersFlag < 1 || *jammersFlag >= *boardSizeFlag {
		fmt.Fprintf(os.Stderr, "error: -jammers must be between 1 and board-size - 1\n")
		return 2
	}

	puzzleID := *idFlag
	if puzzleID == "" {
		puzzleID = *dateFlag
	}
	historyDir := *historyDirFlag
	if historyDir == "" && *outFlag != "" {
		historyDir = filepath.Dir(expandHome(*outFlag))
	}

	rng, err := newRNG(*seedFlag, hasSeed)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: init rng: %v\n", err)
		return 1
	}

	words, err := loadDictionary(*sysDictFlag, *freqListFlag, *minLenFlag, *maxLenFlag, *allowPluralsFlag)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		return 1
	}
	hist := loadHistory(expandHome(historyDir), puzzleID)

	_, board, err := generateBoard(words, *kFlag, *boardSizeFlag, *cooldownFlag, hist, rng)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		return 1
	}

	picked := slices.Clone(board)
	rng.Shuffle(len(picked), func(i, j int) { picked[i], picked[j] = picked[j], picked[i] })
	target := picked[0]
	jammers := slices.Clone(picked[1 : 1+*jammersFlag])
	slices.Sort(jammers)

	secret, err := puzzle.EncryptSecret(puzzleID, target, jammers, nil)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: encrypt secret: %v\n", err)
		return 1
	}

	p := puzzle.Puzzle{
		ID:          puzzleID,
		Date:        *dateFlag,
		Words:       board,
		JammerCount: *jammersFlag,
		MaxTurns:    *maxTurnsFlag,
		MaxRegexLen: *maxRegexFlag,
		MaxLives:    *livesFlag,
		Secret:      secret,
	}

	payload, err := json.MarshalIndent(p, "", "  ")
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: marshal json: %v\n", err)
		return 1
	}
	payload = append(payload, '\n')

	if *outFlag != "" {
		outPath := expandHome(*outFlag)
		if err := puzzle.WriteFileAtomic(outPath, payload, 0o644); err != nil {
			fmt.Fprintf(os.Stderr, "error: write %s: %v\n", outPath, err)
			return 1
		}
	} else {
		_, _ = os.Stdout.Write(payload)
	}
	return 0
}
