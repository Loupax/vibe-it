#!/usr/bin/env python3
"""
build_puzzle.py — Compile a puzzle JSON + regle/template.html into a small,
self-contained standalone HTML file.

Supports both:
  - Pre-encrypted JSONs produced by gen_puzzle.py (`secret` field)
  - Hand-crafted JSONs with plaintext `target` & `jammers` (encrypted
    automatically and stripped before embedding into HTML).

Writes atomically via `.tmp` + os.replace when --out is given, so cron jobs can
safely publish today's puzzle straight to `/var/www/regle/index.html`.

Examples:
  python3 regle/tools/build_puzzle.py puzzles/2026-12-16.json --out dist/2026-12-16.html
  python3 regle/tools/build_puzzle.py "puzzles/$(date +%F).json" --out /var/www/regle/index.html
"""

from __future__ import annotations

import argparse
import html
import json
import os
import sys

from puzzle_crypto import decrypt_secret, encrypt_secret

DEFAULT_TEMPLATE = os.path.join(
    os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "template.html"
)


def prepare_puzzle(raw: dict) -> dict:
    puzzle_id = str(raw.get("id") or raw.get("date") or "").strip()
    if not puzzle_id:
        raise ValueError("Puzzle JSON must contain 'id' or 'date'")

    words = [str(w).strip().upper() for w in raw.get("words", []) if str(w).strip()]
    if len(words) < 2:
        raise ValueError("Puzzle JSON must contain at least 2 words")

    secret_b64 = raw.get("secret")
    if "target" in raw or "jammers" in raw:
        # Hand-crafted plaintext puzzle: validate and encrypt on build
        target = str(raw["target"]).strip().upper()
        jammers = [str(j).strip().upper() for j in raw["jammers"]]
        if target not in words:
            raise ValueError(f"target {target!r} is not in words")
        if not jammers or any(j not in words for j in jammers):
            raise ValueError("every jammer must be in words")
        if target in jammers:
            raise ValueError("target cannot also be a jammer")
        secret_b64 = encrypt_secret(puzzle_id, target, sorted(jammers))
        jammer_count = len(jammers)
    elif secret_b64:
        # Verify encrypted secret decrypts cleanly and matches words
        dec = decrypt_secret(puzzle_id, secret_b64)
        target = dec["target"]
        jammers = dec["jammers"]
        if target not in words or any(j not in words for j in jammers) or target in jammers:
            raise ValueError("decrypted secret does not match puzzle words")
        jammer_count = int(raw.get("jammerCount", len(jammers)))
    else:
        raise ValueError("Puzzle JSON must contain either 'secret' or 'target'+'jammers'")

    return {
        "id": puzzle_id,
        "date": str(raw.get("date") or puzzle_id),
        "words": sorted(words),
        "jammerCount": jammer_count,
        "maxTurns": int(raw.get("maxTurns", 7)),
        "maxRegexLen": int(raw.get("maxRegexLen", 12)),
        "maxLives": int(raw.get("maxLives", 1)),
        "secret": secret_b64,
    }


def render_html(template_str: str, puzzle: dict) -> str:
    title = html.escape(puzzle["date"] or puzzle["id"])
    # Escape </script> defensively in JSON embed
    puzzle_json = json.dumps(puzzle, separators=(",", ":")).replace("</", "<\\/")
    if "__PUZZLE_JSON__" not in template_str:
        raise ValueError("Template is missing __PUZZLE_JSON__ placeholder")
    out = template_str.replace("__PUZZLE_TITLE__", title)
    out = out.replace("__PUZZLE_JSON__", puzzle_json)
    return out


def main() -> None:
    parser = argparse.ArgumentParser(description="Build a standalone Regle Jam HTML puzzle from JSON + template")
    parser.add_argument("puzzle_json", help="Path to puzzle JSON file")
    parser.add_argument("--template", default=DEFAULT_TEMPLATE, help="Path to template.html")
    parser.add_argument("--out", default="", help="Output HTML file path (prints to stdout if omitted)")
    args = parser.parse_args()

    with open(args.puzzle_json, encoding="utf-8") as f:
        raw = json.load(f)
    with open(args.template, encoding="utf-8") as f:
        template_str = f.read()

    puzzle = prepare_puzzle(raw)
    rendered = render_html(template_str, puzzle)

    if args.out:
        out_dir = os.path.dirname(os.path.abspath(args.out))
        os.makedirs(out_dir, exist_ok=True)
        tmp_path = f"{args.out}.tmp"
        with open(tmp_path, "w", encoding="utf-8") as f:
            f.write(rendered)
        os.replace(tmp_path, args.out)
    else:
        sys.stdout.write(rendered)


if __name__ == "__main__":
    main()
