#!/usr/bin/env python3
"""
gen_puzzle.py — Generate a single daily near-anagram Regle Jam puzzle as JSON.

Designed to be run one day at a time (e.g. in a shell loop for a full year, or
from a cron job). Automatically reads existing *.json puzzles in the output
directory (or --history-dir) to enforce word reuse cooldowns and avoid board
overlap across days.

Secrets (target & jammers) are encrypted into the `secret` field so no
plaintext answers are stored in the JSON.

Example (generate a whole year in a loop):
  mkdir -p puzzles
  for i in $(seq 0 364); do
    d=$(date -d "2026-01-01 +$i days" +%F)
    python3 regle/tools/gen_puzzle.py --date "$d" --out "puzzles/$d.json"
  done
"""

from __future__ import annotations

import argparse
import collections
import datetime
import json
import os
import random
import re
import sys
from typing import Dict, List, Sequence, Set, Tuple

from puzzle_crypto import encrypt_secret

DEFAULT_SYS_DICT = "/usr/share/dict/words"
DEFAULT_FREQ_LIST = os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "data", "google-20k.txt"
)
LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
LETTER_BIT = {ch: 1 << i for i, ch in enumerate(LETTERS)}

# Small curation blocklist for NSFW/profanity and brand names present in Google 20k
BLOCKLIST = {
    "ANAL", "ANUS", "ARSE", "ARSES", "ASSES", "BITCH", "BITCHES", "BOOBS",
    "BOOBY", "COCKS", "CRAPS", "CUNTS", "DICKS", "DILDO", "DILDOS", "DOUCHE",
    "FAGOT", "FARTS", "FUCKS", "FUCKED", "FUCKER", "GOOGLE", "HORNY", "INCEST",
    "NAZIS", "NIGGER", "NIPPLE", "NIPPLES", "ORGASM", "ORGY", "PENIS", "PORNO",
    "PUSSY", "PUSSIES", "RAPED", "RAPES", "RAPIST", "RECTUM", "RETARD",
    "SEMEN", "SEXES", "SHITS", "SHITTY", "SLUTS", "SPERM", "TITTY", "TITTIES",
    "TURDS", "VAGINA", "WHORE", "WHORES", "YAHOO",
}


def word_mask(word: str) -> int:
    m = 0
    for ch in word:
        m |= LETTER_BIT[ch]
    return m


def mask_to_letters(mask: int) -> str:
    return "".join(LETTERS[i] for i in range(26) if mask & (1 << i))


def load_dictionary(
    sys_dict_path: str,
    freq_path: str,
    min_len: int = 5,
    max_len: int = 7,
    allow_plurals: bool = False,
) -> List[str]:
    sys_words: Set[str] = set()
    with open(sys_dict_path, encoding="utf-8", errors="ignore") as f:
        for line in f:
            w = line.strip()
            if min_len <= len(w) <= max_len and re.fullmatch(r"[a-z]+", w):
                sys_words.add(w.upper())

    freq_words: Set[str] = set()
    with open(freq_path, encoding="utf-8", errors="ignore") as f:
        for line in f:
            w = line.strip()
            if min_len <= len(w) <= max_len and re.fullmatch(r"[a-z]+", w):
                freq_words.add(w.upper())

    words = (sys_words & freq_words) - BLOCKLIST

    if not allow_plurals:
        filtered = set()
        for w in words:
            if w.endswith("S") and not w.endswith("SS") and w[:-1] in words:
                continue
            filtered.add(w)
        words = filtered

    return sorted(words)


def load_history(history_dir: str, current_id: str) -> Tuple[Dict[str, int], Dict[str, int], Dict[str, List[int]], Dict[int, int], Dict[int, int], int]:
    """
    Scan existing *.json puzzles in history_dir (excluding current_id) to track
    word usage counts, last-used day offsets, and alphabet usage.
    """
    word_counts: Dict[str, int] = collections.Counter()
    word_last_idx: Dict[str, int] = {}
    word_to_days: Dict[str, List[int]] = collections.defaultdict(list)
    alpha_counts: Dict[int, int] = collections.Counter()
    alpha_last_idx: Dict[int, int] = {}

    if not history_dir or not os.path.isdir(history_dir):
        return word_counts, word_last_idx, word_to_days, alpha_counts, alpha_last_idx, 0

    records: List[Tuple[str, List[str]]] = []
    for fname in sorted(os.listdir(history_dir)):
        if not fname.endswith(".json"):
            continue
        fpath = os.path.join(history_dir, fname)
        if not os.path.isfile(fpath):
            continue
        try:
            with open(fpath, encoding="utf-8") as f:
                data = json.load(f)
        except Exception:
            continue
        pid = str(data.get("id") or os.path.splitext(fname)[0])
        if pid == current_id:
            continue
        pwords = data.get("words")
        if isinstance(pwords, list) and pwords:
            records.append((pid, [str(w).upper() for w in pwords]))

    records.sort(key=lambda x: x[0])
    for idx, (_pid, pwords) in enumerate(records):
        amask = 0
        for w in pwords:
            word_counts[w] += 1
            word_last_idx[w] = idx
            word_to_days[w].append(idx)
            if all(ch in LETTER_BIT for ch in w):
                amask |= word_mask(w)
        if amask:
            alpha_counts[amask] += 1
            alpha_last_idx[amask] = idx

    return word_counts, word_last_idx, word_to_days, alpha_counts, alpha_last_idx, len(records)


def generate_single_board(
    words: Sequence[str],
    k: int,
    board_size: int,
    cooldown: int,
    history: Tuple[Dict[str, int], Dict[str, int], Dict[str, List[int]], Dict[int, int], Dict[int, int], int],
    rng: random.Random,
    sample_target: int = 220,
    max_board_overlap: int = 6,
) -> Tuple[int, List[str]]:
    """Fast single-puzzle near-anagram selector (~50-120ms per call)."""
    word_counts, word_last_idx, word_to_days, alpha_counts, alpha_last_idx, day_idx = history

    by_exact: Dict[int, List[str]] = collections.defaultdict(list)
    lfreq = collections.Counter()
    eligible_words: List[Tuple[str, int]] = []
    for w in words:
        m = word_mask(w)
        if m.bit_count() <= k:
            by_exact[m].append(w)
            eligible_words.append((w, m))
            for i in range(26):
                if m & (1 << i):
                    lfreq[i] += 1

    exact_items = list(by_exact.items())
    top_letters = [i for i, _ in lfreq.most_common()]
    vowel_bits = [LETTER_BIT[v] for v in "AEIOU"]
    cons_bits = [1 << i for i in top_letters if (1 << i) not in vowel_bits][:19]

    tested: Set[int] = set()
    candidates: List[Tuple[int, List[str]]] = []

    def try_alpha(amask: int) -> None:
        if amask in tested or amask.bit_count() != k:
            return
        tested.add(amask)
        pool: List[str] = []
        for em, wlist in exact_items:
            if (em & ~amask) == 0:
                pool.extend(wlist)
        if len(pool) >= board_size:
            union = 0
            for w in pool:
                union |= word_mask(w)
            if union.bit_count() == k:
                candidates.append((amask, pool))

    # Stratified sampling across top letters + seeded expansion from fresh words
    for _ in range(sample_target * 5):
        if len(candidates) >= int(sample_target * 0.65):
            break
        nv = rng.choice([2, 3, 3, 4]) if k >= 8 else rng.choice([2, 2, 3])
        nv = min(nv, len(vowel_bits), max(1, k - 3))
        nc = k - nv
        if nc > len(cons_bits):
            continue
        c_pool = cons_bits[:14] if rng.random() < 0.55 else cons_bits
        am = 0
        for b in rng.sample(vowel_bits, nv) + rng.sample(c_pool, nc):
            am |= b
        try_alpha(am)

    # Seed from least-used words so the entire vocabulary gets tapped evenly over a year
    fresh_pool = sorted(
        eligible_words,
        key=lambda wm: (word_counts[wm[0]], -(day_idx - word_last_idx.get(wm[0], -10**6)), rng.random()),
    )
    vowel_indices = [LETTERS.index(v) for v in "AEIOU"]
    for _w, base in fresh_pool[:600]:
        if len(candidates) >= sample_target:
            break
        need = k - base.bit_count()
        if need == 0:
            try_alpha(base)
            continue
        am = base
        for _step in range(need):
            vcount = sum(1 for vi in vowel_indices if am & (1 << vi))
            if vcount < 2:
                vc = [vi for vi in vowel_indices if not (am & (1 << vi))]
                if vc:
                    am |= 1 << rng.choice(vc)
                    continue
            cc = [i for i in top_letters[:18] if not (am & (1 << i))]
            if not cc:
                break
            am |= 1 << rng.choice(cc[:10] if rng.random() < 0.7 else cc)
        if am.bit_count() == k:
            try_alpha(am)

    if not candidates:
        raise RuntimeError(f"Could not find any valid K={k} near-anagram board of size {board_size}.")

    best_choice = None
    best_score = float("inf")

    for amask, pool in candidates:
        def word_cost(w: str) -> Tuple[int, int, int, float]:
            last = word_last_idx.get(w, -10**6)
            gap = day_idx - last
            in_cd = 1 if gap < cooldown else 0
            return (in_cd, word_counts[w], -min(gap, 365), rng.random() * 0.01)

        chosen = sorted(pool, key=word_cost)[:board_size]

        reuse_pen = 0.0
        day_hits: Dict[int, int] = collections.Counter()
        for w in chosen:
            last = word_last_idx.get(w, -10**6)
            gap = day_idx - last
            if gap < cooldown:
                reuse_pen += 500.0 + (cooldown - gap) * 15.0
            cnt = word_counts[w]
            reuse_pen += (cnt ** 1.8) * 14.0
            if cnt > 0:
                reuse_pen += 20.0 / max(gap, 1)
                for pd in word_to_days[w]:
                    day_hits[pd] += 1

        max_ovlp = max(day_hits.values()) if day_hits else 0
        ovlp_pen = ((max_ovlp - max_board_overlap) ** 2) * 35.0 if max_ovlp > max_board_overlap else (max_ovlp * 3.0 if max_ovlp > 2 else 0.0)

        alast = alpha_last_idx.get(amask, -10**6)
        agap = day_idx - alast
        acnt = alpha_counts[amask]
        alpha_pen = (250.0 if agap < 30 else 30.0 / max(agap, 1)) + (acnt ** 2) * 45.0

        # Mild bonus for higher near-anagram letter coverage (tighter boards)
        lcounts = collections.Counter(ch for w in chosen for ch in set(w))
        cov = sum(lcounts.values()) / (len(lcounts) * board_size) if lcounts else 0.0
        tight_bonus = -cov * 12.0

        score = reuse_pen + ovlp_pen + alpha_pen + tight_bonus
        if score < best_score:
            best_score = score
            best_choice = (amask, sorted(chosen))

    return best_choice


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate a single daily near-anagram Regle Jam puzzle JSON")
    parser.add_argument("--date", default=datetime.date.today().isoformat(), help="Puzzle date / ID (YYYY-MM-DD, default: today)")
    parser.add_argument("--id", default="", help="Optional puzzle ID (defaults to --date)")
    parser.add_argument("--out", default="", help="Output JSON file path (prints to stdout if omitted)")
    parser.add_argument("--history-dir", default="", help="Directory of existing puzzle JSONs to avoid word reuse (default: dirname of --out)")
    parser.add_argument("--board-size", type=int, default=16, help="Words per puzzle (default: 16)")
    parser.add_argument("--k", type=int, default=7, help="Alphabet size per board (default: 7)")
    parser.add_argument("--min-len", type=int, default=5, help="Min word length (default: 5)")
    parser.add_argument("--max-len", type=int, default=7, help="Max word length (default: 7)")
    parser.add_argument("--allow-plurals", action="store_true", help="Allow trivial -S plural pairs")
    parser.add_argument("--jammers", type=int, default=1, help="Number of hidden jammers (default: 1)")
    parser.add_argument("--max-turns", type=int, default=7, help="Max turns (default: 7)")
    parser.add_argument("--max-regex", type=int, default=12, help="Max regex length (default: 12)")
    parser.add_argument("--lives", type=int, default=1, help="Direct click hearts (default: 1)")
    parser.add_argument("--cooldown", type=int, default=30, help="Min days before reusing a word (default: 30)")
    parser.add_argument("--seed", type=int, default=None, help="Optional PRNG seed")
    parser.add_argument("--sys-dict", default=DEFAULT_SYS_DICT)
    parser.add_argument("--freq-list", default=DEFAULT_FREQ_LIST)
    args = parser.parse_args()

    puzzle_id = args.id or args.date
    if args.jammers < 1 or args.jammers >= args.board_size:
        parser.error("--jammers must be between 1 and board-size - 1")

    rng = random.Random(args.seed) if args.seed is not None else random.SystemRandom()
    history_dir = args.history_dir or (os.path.dirname(os.path.abspath(args.out)) if args.out else "")

    words = load_dictionary(
        sys_dict_path=args.sys_dict,
        freq_path=args.freq_list,
        min_len=args.min_len,
        max_len=args.max_len,
        allow_plurals=args.allow_plurals,
    )
    history = load_history(history_dir, current_id=puzzle_id)
    amask, board = generate_single_board(
        words=words,
        k=args.k,
        board_size=args.board_size,
        cooldown=args.cooldown,
        history=history,
        rng=rng,
    )

    picked = list(board)
    rng.shuffle(picked)
    target = picked[0]
    jammers = sorted(picked[1 : 1 + args.jammers])
    secret = encrypt_secret(puzzle_id, target, jammers)

    puzzle = {
        "id": puzzle_id,
        "date": args.date,
        "words": board,
        "jammerCount": args.jammers,
        "maxTurns": args.max_turns,
        "maxRegexLen": args.max_regex,
        "maxLives": args.lives,
        "secret": secret,
    }

    payload = json.dumps(puzzle, indent=2) + "\n"
    if args.out:
        out_dir = os.path.dirname(os.path.abspath(args.out))
        os.makedirs(out_dir, exist_ok=True)
        tmp_path = f"{args.out}.tmp"
        with open(tmp_path, "w", encoding="utf-8") as f:
            f.write(payload)
        os.replace(tmp_path, args.out)
    else:
        sys.stdout.write(payload)


if __name__ == "__main__":
    main()
