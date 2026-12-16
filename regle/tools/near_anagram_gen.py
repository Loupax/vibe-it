#!/usr/bin/env python3
"""
near_anagram_gen.py — External near-anagram puzzle generator & feasibility benchmark.

Zero external dependencies (Python 3 standard library only).
Supports:
  1. Generating N near-anagram boards (minimizing word reuse & board overlap)
  2. Benchmarking 365-day / 730-day sustainability across corpora, word lengths,
     and alphabet sizes (K = 6..10).

Usage examples:
  # Generate 10 puzzles (16 words, 7-letter alphabet, 5-6L common words)
  python3 regle/tools/near_anagram_gen.py generate --count 10 --k 7 --min-len 5 --max-len 6

  # Run full feasibility benchmark and export JSON
  python3 regle/tools/near_anagram_gen.py benchmark --days 365 --out /tmp/bench.json
"""

from __future__ import annotations

import argparse
import collections
import itertools
import json
import math
import os
import random
import re
import sys
import time
from typing import Dict, List, Sequence, Set, Tuple

DEFAULT_SYS_DICT = "/usr/share/dict/words"
DEFAULT_FREQ_LIST = os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "data", "google-20k.txt"
)
LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZ"
LETTER_BIT = {ch: 1 << i for i, ch in enumerate(LETTERS)}


def word_mask(word: str) -> int:
    m = 0
    for ch in word:
        m |= LETTER_BIT[ch]
    return m


def mask_to_letters(mask: int) -> str:
    return "".join(LETTERS[i] for i in range(26) if mask & (1 << i))


def popcount(x: int) -> int:
    return x.bit_count()


def load_words(
    sys_dict_path: str = DEFAULT_SYS_DICT,
    freq_path: str | None = None,
    min_len: int = 5,
    max_len: int = 6,
    corpus: str = "common",
    exclude_plurals_heuristic: bool = False,
) -> List[str]:
    """Load strictly lowercase ASCII English words (no proper nouns, apostrophes, or abbreviations)."""
    sys_words: Set[str] = set()
    with open(sys_dict_path, encoding="utf-8", errors="ignore") as f:
        for line in f:
            w = line.strip()
            if min_len <= len(w) <= max_len and re.fullmatch(r"[a-z]+", w):
                sys_words.add(w.upper())

    if corpus == "common":
        if not freq_path or not os.path.exists(freq_path):
            raise FileNotFoundError(f"Frequency list required for corpus='common': {freq_path}")
        freq_words: Set[str] = set()
        with open(freq_path, encoding="utf-8", errors="ignore") as f:
            for line in f:
                w = line.strip()
                if min_len <= len(w) <= max_len and re.fullmatch(r"[a-z]+", w):
                    freq_words.add(w.upper())
        words = sys_words & freq_words
    elif corpus == "dict":
        words = sys_words
    else:
        raise ValueError(f"Unknown corpus: {corpus}")

    if exclude_plurals_heuristic:
        # Optional: drop trivial -S plurals whose singular root is also in the list
        filtered = set()
        for w in words:
            if w.endswith("S") and not w.endswith("SS") and w[:-1] in words:
                continue
            filtered.add(w)
        words = filtered

    return sorted(words)


def mine_candidate_alphabets(
    words: Sequence[str],
    k: int,
    board_size: int = 16,
    max_alphabets: int = 6000,
    seed: int = 42,
) -> Tuple[List[Tuple[int, List[str]]], Dict[str, int]]:
    """
    Find tight K-letter alphabets that yield >= board_size words.

    Strategy:
      1. Group words by their exact letter-set bitmask.
      2. Mine K-letter supersets by expanding frequent word masks and sampling
         high-frequency letter subsets + exact exhaustive search over the top
         M most frequent letters (for K <= 7) plus guided local expansion over
         all 26 letters so uncommon consonants (B, G, K, M, P, W, V, Y, etc.)
         are well represented.
    """
    rng = random.Random(seed)
    masks = [(w, word_mask(w)) for w in words]

    # Pre-index by exact mask for ultra-fast subset aggregation
    by_exact: Dict[int, List[str]] = collections.defaultdict(list)
    for w, m in masks:
        if popcount(m) <= k:
            by_exact[m].append(w)

    exact_items = list(by_exact.items())

    # Letter frequencies among eligible words
    lfreq = collections.Counter()
    for w, m in masks:
        if popcount(m) <= k:
            for i in range(26):
                if m & (1 << i):
                    lfreq[i] += 1
    top_letters = [i for i, _ in lfreq.most_common()]

    tested: Set[int] = set()
    valid: List[Tuple[int, List[str]]] = []

    def eval_alpha(amask: int) -> None:
        if amask in tested or popcount(amask) != k:
            return
        tested.add(amask)
        # Collect all words whose letter mask is a subset of amask
        pool: List[str] = []
        for em, wlist in exact_items:
            if (em & ~amask) == 0:
                pool.extend(wlist)
        if len(pool) >= board_size:
            # Verify all k letters actually appear in the pool (true k-letter alphabet)
            union = 0
            for w in pool:
                union |= word_mask(w)
            if popcount(union) == k:
                valid.append((amask, pool))

    # Pass 1: Exhaustive for K=6 over top 18 letters; broad stratified sampling for K >= 7
    vowel_bits = [LETTER_BIT[v] for v in "AEIOU"]
    vowel_mask = sum(LETTER_BIT[v] for v in "AEIOUY")
    cons_bits = [1 << i for i in top_letters if (1 << i) not in vowel_bits][:19]

    if k == 6:
        pool_l = top_letters[:18]
        for comb in itertools.combinations(pool_l, k):
            am = 0
            for idx in comb:
                am |= 1 << idx
            if popcount(am & vowel_mask) < 2:
                continue
            eval_alpha(am)
    else:
        # Stratified sample across top 24 letters so rare consonants (B,G,K,M,P,V,W,Y) are covered!
        target_sample = int(max_alphabets * 0.75)
        for _ in range(max_alphabets * 4):
            if len(valid) >= target_sample:
                break
            nv = rng.choice([2, 3, 3, 4]) if k >= 8 else rng.choice([2, 2, 3])
            nv = min(nv, len(vowel_bits), k - 3)
            nc = k - nv
            if nc > len(cons_bits):
                continue
            # Mix high-freq and mid-freq consonants
            c_pool = cons_bits[:14] if rng.random() < 0.55 else cons_bits
            chosen = rng.sample(vowel_bits, nv) + rng.sample(c_pool, nc)
            am = 0
            for b in chosen:
                am |= b
            eval_alpha(am)

    # Pass 2: Seeded expansion from diverse words across the entire dictionary
    if len(valid) < max_alphabets:
        word_list = [w for w, m in masks if popcount(m) <= k]
        rng.shuffle(word_list)
        vowel_indices = [LETTERS.index(v) for v in "AEIOU"]
        for w in word_list[:3000]:
            if len(valid) >= max_alphabets:
                break
            base = word_mask(w)
            need = k - popcount(base)
            if need == 0:
                eval_alpha(base)
                continue
            for _ in range(3):
                am = base
                for _step in range(need):
                    vcount = sum(1 for vi in vowel_indices if am & (1 << vi))
                    if vcount < 2:
                        cands = [vi for vi in vowel_indices if not (am & (1 << vi))]
                        if cands:
                            am |= 1 << rng.choice(cands)
                            continue
                    cands = [i for i in top_letters[:18] if not (am & (1 << i))]
                    if not cands:
                        break
                    am |= 1 << rng.choice(cands[:10] if rng.random() < 0.7 else cands)
                if popcount(am) == k:
                    eval_alpha(am)

    covered_words: Set[str] = set()
    for _, pool in valid:
        covered_words.update(pool)

    meta = {
        "eligible_words": sum(len(v) for v in by_exact.values()),
        "alphabets_tested": len(tested),
        "valid_alphabets": len(valid),
        "unique_words_in_valid_pools": len(covered_words),
    }
    return valid, meta


def board_quality(board: Sequence[str]) -> Dict[str, float]:
    """Compute near-anagram tightness / regex-difficulty metrics for a board."""
    n = len(board)
    letter_counts: Dict[str, int] = collections.Counter()
    sets = [set(w) for w in board]
    for s in sets:
        for ch in s:
            letter_counts[ch] += 1

    alpha_size = len(letter_counts)
    freqs = list(letter_counts.values())
    mean_coverage = sum(freqs) / (alpha_size * n) if alpha_size else 0.0
    dead_letters = sum(1 for c in freqs if c >= n - 2)  # hits almost whole board
    snipe_letters = sum(1 for c in freqs if c <= 2)     # cheap 1-2 word snipe

    # Average pairwise Jaccard similarity of letter sets
    j_sum = 0.0
    pairs = 0
    for i in range(n):
        si = sets[i]
        for j in range(i + 1, n):
            sj = sets[j]
            j_sum += len(si & sj) / len(si | sj)
            pairs += 1
    mean_jaccard = j_sum / pairs if pairs else 0.0

    # Strict anagram pairs on board
    sigs = collections.Counter("".join(sorted(w)) for w in board)
    anagram_words = sum(c for c in sigs.values() if c >= 2)

    return {
        "alpha_size": alpha_size,
        "mean_letter_coverage": round(mean_coverage, 4),
        "dead_letters": dead_letters,
        "snipe_letters": snipe_letters,
        "mean_jaccard": round(mean_jaccard, 4),
        "anagram_words": anagram_words,
    }


def schedule_daily_puzzles(
    valid_alphabets: Sequence[Tuple[int, List[str]]],
    days: int = 365,
    board_size: int = 16,
    cooldown: int = 30,
    max_board_overlap: int = 6,
    seed: int = 42,
) -> Dict:
    """
    Simulate generating `days` consecutive daily near-anagram puzzles while
    minimizing word reuse and avoiding repetitive boards.
    """
    rng = random.Random(seed)
    if not valid_alphabets:
        return {"days_generated": 0, "puzzles": [], "summary": {"feasible": False}}

    word_use_count: Dict[str, int] = collections.Counter()
    word_last_day: Dict[str, int] = {}
    alpha_use_count: Dict[int, int] = collections.Counter()
    alpha_last_day: Dict[int, int] = {}

    puzzles = []
    daily_series = []
    reuse_gaps: List[int] = []
    past_word_sets: List[Set[str]] = []
    # Inverted index: word -> list of past day indices where it appeared (fast overlap calc!)
    word_to_days: Dict[str, List[int]] = collections.defaultdict(list)
    max_jaccard_seen = 0.0
    max_shared_seen = 0
    cooldown_violations = 0
    sample_k = min(len(valid_alphabets), 180)

    for day in range(days):
        cands = valid_alphabets if len(valid_alphabets) <= sample_k else rng.sample(valid_alphabets, sample_k)

        best_choice = None
        best_score = float("inf")

        for amask, pool in cands:
            def word_cost(w: str) -> Tuple[int, int, int, float]:
                last = word_last_day.get(w, -10**6)
                gap = day - last
                in_cd = 1 if gap < cooldown else 0
                cnt = word_use_count[w]
                return (in_cd, cnt, -min(gap, 365), rng.random() * 0.01)

            chosen = sorted(pool, key=word_cost)[:board_size]

            cd_viol = 0
            reuse_pen = 0.0
            day_hits: Dict[int, int] = collections.Counter()
            for w in chosen:
                last = word_last_day.get(w, -10**6)
                gap = day - last
                if gap < cooldown:
                    cd_viol += 1
                    reuse_pen += 500.0 + (cooldown - gap) * 15.0
                cnt = word_use_count[w]
                reuse_pen += (cnt ** 1.8) * 14.0
                if cnt > 0:
                    reuse_pen += 20.0 / max(gap, 1)
                    for pd in word_to_days[w]:
                        day_hits[pd] += 1

            max_ovlp = max(day_hits.values()) if day_hits else 0
            # Strongly discourage repeating the same cluster of words as any earlier day!
            ovlp_pen = 0.0
            if max_ovlp > max_board_overlap:
                ovlp_pen = ((max_ovlp - max_board_overlap) ** 2) * 35.0
            elif max_ovlp > 2:
                ovlp_pen = max_ovlp * 3.0

            alast = alpha_last_day.get(amask, -10**6)
            agap = day - alast
            acnt = alpha_use_count[amask]
            alpha_pen = (250.0 if agap < 30 else 30.0 / max(agap, 1)) + (acnt ** 2) * 45.0

            score = reuse_pen + ovlp_pen + alpha_pen

            if score < best_score:
                best_score = score
                best_choice = (amask, sorted(chosen), cd_viol, max_ovlp)

        amask, board, cd_viol, day_max_shared = best_choice
        cooldown_violations += cd_viol

        if day_max_shared > max_shared_seen:
            max_shared_seen = day_max_shared
        day_max_jacc = day_max_shared / (2 * board_size - day_max_shared) if day_max_shared else 0.0
        if day_max_jacc > max_jaccard_seen:
            max_jaccard_seen = day_max_jacc

        new_words_today = 0
        min_gap_today = None
        for w in board:
            if word_use_count[w] == 0:
                new_words_today += 1
            else:
                g = day - word_last_day[w]
                reuse_gaps.append(g)
                if min_gap_today is None or g < min_gap_today:
                    min_gap_today = g
            word_use_count[w] += 1
            word_last_day[w] = day
            word_to_days[w].append(day)
        alpha_last_day[amask] = day
        alpha_use_count[amask] += 1
        past_word_sets.append(set(board))

        q = board_quality(board)
        puzzles.append({
            "day": day + 1,
            "alphabet": mask_to_letters(amask),
            "words": board,
            "new_words": new_words_today,
            "max_overlap_prev": day_max_shared,
            "min_repeat_gap": min_gap_today,
            "quality": q,
        })

        daily_series.append({
            "day": day + 1,
            "cum_unique_words": len(word_use_count),
            "new_words": new_words_today,
            "reused_words": board_size - new_words_today,
            "max_overlap_prev": day_max_shared,
            "min_repeat_gap": min_gap_today,
        })

    # Aggregate distributions
    use_hist = collections.Counter(word_use_count.values())
    total_slots = days * board_size
    unique_used = len(word_use_count)
    sorted_gaps = sorted(reuse_gaps)

    def pct(arr: List[int], p: float) -> float | None:
        if not arr:
            return None
        idx = min(len(arr) - 1, max(0, int(round((len(arr) - 1) * p))))
        return arr[idx]

    avg_q = {
        key: round(sum(p["quality"][key] for p in puzzles) / len(puzzles), 3)
        for key in ["alpha_size", "mean_letter_coverage", "dead_letters", "snipe_letters", "mean_jaccard", "anagram_words"]
    }

    # First day where a word repeats within cooldown, or first day any word repeats
    first_repeat_day = next((d["day"] for d in daily_series if d["reused_words"] > 0), None)
    first_cd_violation_day = next(
        (d["day"] for d in daily_series if d["min_repeat_gap"] is not None and d["min_repeat_gap"] < cooldown),
        None,
    )

    summary = {
        "days": days,
        "board_size": board_size,
        "total_word_slots": total_slots,
        "unique_words_used": unique_used,
        "avg_uses_per_word": round(total_slots / unique_used, 2) if unique_used else 0,
        "max_uses_single_word": max(word_use_count.values()) if word_use_count else 0,
        "top_repeated_words": word_use_count.most_common(8),
        "use_histogram": {str(k): v for k, v in sorted(use_hist.items())},
        "total_reuses": len(reuse_gaps),
        "first_repeat_day": first_repeat_day,
        "first_cooldown_violation_day": first_cd_violation_day,
        "cooldown_violations": cooldown_violations,
        "gap_min": sorted_gaps[0] if sorted_gaps else None,
        "gap_p10": pct(sorted_gaps, 0.10),
        "gap_median": pct(sorted_gaps, 0.50),
        "gap_mean": round(sum(sorted_gaps) / len(sorted_gaps), 1) if sorted_gaps else None,
        "max_shared_words_any_two_days": max_shared_seen,
        "avg_max_overlap_prev": round(sum(d["max_overlap_prev"] for d in daily_series) / days, 2),
        "distinct_alphabets_used": len(alpha_last_day),
        "avg_quality": avg_q,
    }

    # Keep representative samples (Day 1, Day 30, Day 180, Day 365)
    sample_indices = sorted(set([0, min(29, days - 1), min(179, days - 1), days - 1]))
    samples = [puzzles[i] for i in sample_indices]

    # Downsample daily_series to ~73 points (every 5 days + day 1 + last day) for compact charts
    chart_series = [d for d in daily_series if d["day"] == 1 or d["day"] % 5 == 0 or d["day"] == days]

    return {
        "summary": summary,
        "samples": samples,
        "chart_series": chart_series,
        "all_puzzles": puzzles,
    }


def run_benchmark(args: argparse.Namespace) -> None:
    t_start = time.time()
    configs = [
        # (id, label, corpus, min_len, max_len, k_list)
        ("common_5", "Common English · 5L only", "common", 5, 5, [6, 7, 8, 9]),
        ("common_56", "Common English · 5–6L", "common", 5, 6, [6, 7, 8, 9]),
        ("common_57", "Common English · 5–7L", "common", 5, 7, [6, 7, 8, 9]),
        ("common_67", "Common English · 6–7L", "common", 6, 7, [6, 7, 8, 9]),
        ("dict_5", "System Dict · 5L only", "dict", 5, 5, [6, 7, 8]),
        ("dict_56", "System Dict · 5–6L", "dict", 5, 6, [6, 7, 8]),
        ("dict_57", "System Dict · 5–7L", "dict", 5, 7, [6, 7, 8]),
    ]

    results = []
    for cid, label, corpus, min_l, max_l, k_list in configs:
        words = load_words(
            sys_dict_path=args.sys_dict,
            freq_path=args.freq_list,
            min_len=min_l,
            max_len=max_l,
            corpus=corpus,
        )
        print(f"[{cid}] loaded {len(words)} words ({label})", file=sys.stderr)
        for k in k_list:
            t0 = time.time()
            valid, meta = mine_candidate_alphabets(
                words, k=k, board_size=args.board_size, max_alphabets=4000, seed=args.seed
            )
            sim = schedule_daily_puzzles(
                valid,
                days=args.days,
                board_size=args.board_size,
                cooldown=args.cooldown,
                seed=args.seed,
            )
            dt = round(time.time() - t0, 2)
            # Strip full puzzle list from benchmark JSON to keep it compact
            entry = {
                "id": f"{cid}_k{k}",
                "group": cid,
                "label": label,
                "corpus": corpus,
                "min_len": min_l,
                "max_len": max_l,
                "k": k,
                "dict_size": len(words),
                "mining": meta,
                "summary": sim["summary"],
                "samples": sim["samples"],
                "chart_series": sim["chart_series"],
                "elapsed_s": dt,
            }
            results.append(entry)
            s = sim["summary"]
            print(
                f"  K={k}: valid_alpha={meta['valid_alphabets']:4d} | "
                f"pool_words={meta['unique_words_in_valid_pools']:5d} | "
                f"used_365d={s.get('unique_words_used', 0):4d} | "
                f"max_use={s.get('max_uses_single_word', 0):3d} | "
                f"gap_med={str(s.get('gap_median')):>5s} | "
                f"cd_viol={s.get('cooldown_violations', 0):4d} | "
                f"max_ovlp={s.get('max_shared_words_any_two_days', 0):2d}/16 | "
                f"cov={s.get('avg_quality', {}).get('mean_letter_coverage', 0):.2f} ({dt}s)",
                file=sys.stderr,
            )

    payload = {
        "generated_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "params": {
            "days": args.days,
            "board_size": args.board_size,
            "cooldown": args.cooldown,
            "seed": args.seed,
        },
        "total_elapsed_s": round(time.time() - t_start, 2),
        "results": results,
    }

    if args.out:
        with open(args.out, "w", encoding="utf-8") as f:
            json.dump(payload, f, indent=2)
        print(f"Wrote benchmark report to {args.out}", file=sys.stderr)
    else:
        print(json.dumps(payload, indent=2))


def run_generate(args: argparse.Namespace) -> None:
    words = load_words(
        sys_dict_path=args.sys_dict,
        freq_path=args.freq_list,
        min_len=args.min_len,
        max_len=args.max_len,
        corpus=args.corpus,
        exclude_plurals_heuristic=args.no_plurals,
    )
    valid, meta = mine_candidate_alphabets(
        words, k=args.k, board_size=args.board_size, max_alphabets=4000, seed=args.seed
    )
    sim = schedule_daily_puzzles(
        valid,
        days=args.count,
        board_size=args.board_size,
        cooldown=args.cooldown,
        seed=args.seed,
    )

    if args.json:
        out = {
            "meta": meta,
            "summary": sim["summary"],
            "puzzles": sim["all_puzzles"],
        }
        print(json.dumps(out, indent=2))
    else:
        s = sim["summary"]
        print(
            f"Corpus: {args.corpus} ({len(words)} words, {args.min_len}-{args.max_len}L) | "
            f"K={args.k} | Valid alphabets: {meta['valid_alphabets']} | "
            f"Unique words used: {s['unique_words_used']}/{s['total_word_slots']} slots "
            f"(max repeat: {s['max_uses_single_word']}x, median gap: {s['gap_median']}d)\n"
        )
        for p in sim["all_puzzles"]:
            q = p["quality"]
            print(
                f"Day {p['day']:3d} [{p['alphabet']}] "
                f"(cov={q['mean_letter_coverage']:.0%}, jacc={q['mean_jaccard']:.2f}, "
                f"new={p['new_words']}/{args.board_size}, max_ovlp={p['max_overlap_prev']}):"
            )
            print("  " + "  ".join(p["words"]))


def main() -> None:
    parser = argparse.ArgumentParser(description="Near-anagram puzzle generator & feasibility benchmark")
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_gen = sub.add_parser("generate", help="Generate N near-anagram puzzles")
    p_gen.add_argument("--count", type=int, default=10, help="Number of puzzles to generate")
    p_gen.add_argument("--board-size", type=int, default=16, help="Words per puzzle (default: 16)")
    p_gen.add_argument("--k", type=int, default=7, help="Max alphabet size per board (default: 7)")
    p_gen.add_argument("--min-len", type=int, default=5, help="Minimum word length (default: 5)")
    p_gen.add_argument("--max-len", type=int, default=6, help="Maximum word length (default: 6)")
    p_gen.add_argument("--corpus", choices=["common", "dict"], default="common", help="Word source")
    p_gen.add_argument("--no-plurals", action="store_true", help="Drop trivial -S plurals")
    p_gen.add_argument("--cooldown", type=int, default=30, help="Min days before reusing a word")
    p_gen.add_argument("--seed", type=int, default=42, help="PRNG seed")
    p_gen.add_argument("--sys-dict", default=DEFAULT_SYS_DICT)
    p_gen.add_argument("--freq-list", default=DEFAULT_FREQ_LIST)
    p_gen.add_argument("--json", action="store_true", help="Output JSON")

    p_bench = sub.add_parser("benchmark", help="Run full multi-regime 365-day feasibility benchmark")
    p_bench.add_argument("--days", type=int, default=365, help="Days to simulate (default: 365)")
    p_bench.add_argument("--board-size", type=int, default=16, help="Words per puzzle (default: 16)")
    p_bench.add_argument("--cooldown", type=int, default=30, help="Word reuse cooldown in days (default: 30)")
    p_bench.add_argument("--seed", type=int, default=42, help="PRNG seed")
    p_bench.add_argument("--sys-dict", default=DEFAULT_SYS_DICT)
    p_bench.add_argument("--freq-list", default=DEFAULT_FREQ_LIST)
    p_bench.add_argument("--out", default="", help="Write JSON output to file")

    args = parser.parse_args()
    if args.cmd == "generate":
        run_generate(args)
    else:
        run_benchmark(args)


if __name__ == "__main__":
    main()
