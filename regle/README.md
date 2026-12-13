# regle

**Regle Jam** — a self-contained browser regex deduction game. No build step, no external dependencies: open [`index.html`](index.html) directly or run `./play.sh` (optional port argument, default `8765`) to serve it locally and open it in your default browser.

## How to play

Hidden on a 16-word board are **1 Target** and **1–3 Jammers (`⚡`)**. Write a JavaScript regex (`/pattern/giu`) to isolate the Target before running out of turns.

- **Clean probe (misses all Jammers):** Reports whether the Target matched (`MATCH ✓` / `MISS ✗`) and clears `⚡` risk from every matched card.
- **Jammed probe (hits ≥ 1 Jammer):** Burns the turn with no Target clue, but traps the hit Jammer(s) inside the matched cards and updates exact `⚡` probabilities across the board.
- **Direct click:** Click any bold Target suspect (or type its full word) to guess it directly — instant win if right, `-1 ♥` if wrong.
- **Daily & Practice:** `Daily` generates a deterministic daily board per date (`YYYY-MM-DD`) and saves progress locally; `Practice` and `Settings` unlock multi-jammer (`1–3 ⚡`), char-count clues, board sizes (`12–24`), board generators, and presets.

## Prototypes

Earlier design explorations from the brainstorming session are preserved under [`prototypes/`](prototypes/):

- [`regle_prototype.html`](prototypes/regle_prototype.html) — blind 2-word regex deduction (matched char counts)
- [`regle_themed_prototype.html`](prototypes/regle_themed_prototype.html) — blind 2-word regex deduction with 9 themed word pools
- [`regle_board_prototype.html`](prototypes/regle_board_prototype.html) — visible 16-word board, 2 hidden targets
- [`regle_avoid_prototype.html`](prototypes/regle_avoid_prototype.html) — visible board, 1 hidden target + visible red forbidden word(s)
- [`regle_jam_prototype.html`](prototypes/regle_jam_prototype.html) — original Version 2A hidden-jammer prototype
- [`letter_jam_prototype.html`](prototypes/letter_jam_prototype.html) — casual single-letter (`A–Z`) variant of Regle Jam
- [`letter_sweep_prototype.html`](prototypes/letter_sweep_prototype.html) — single-hidden-bomb push-your-luck variant
- [`letter_minesweeper_prototype.html`](prototypes/letter_minesweeper_prototype.html) — zero-luck word-number minesweeper variant
