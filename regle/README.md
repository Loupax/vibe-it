# regle

**Regle Jam** — a self-contained browser regex deduction game. No build step, no external dependencies: open [`index.html`](index.html) directly or run `./play.sh` (optional port argument, default `8765`) to serve it locally and open it in your default browser.

## How to play

Hidden on a fresh 16-word board are **1 Target** and **1 Jammer** (or 2–3 in Settings). Write a JavaScript regex (`/pattern/giu`) to isolate the Target before running out of turns.

- **Clean probe (misses the Jammer):** Reports whether the Target matched (`MATCH ✓` / `MISS ✗`) and strikes through eliminated words.
- **Jammed probe (hits the Jammer):** Burns the turn with no Target clue — watch the live **jam risk %** under the input before submitting.
- **Direct click:** Click any bold word (or type its full word) to guess it directly — instant win if right, costs **1 ♥** if wrong (default: 1 heart, configurable in Settings).
- **Random board every load:** Starts on a new board every time; `Settings` lets you adjust Jammers (`1–3`), clue mode (`Yes/No` or `0–N`), board size (`12–24`), board style, turn/regex caps, direct-click lives, and presets.

## Daily puzzle pipeline (Go + `Makefile`)

Single zero-runtime-dependency Go binary (`regle`) embedding [`data/google-20k.txt`](data/google-20k.txt), [`template.html`](template.html), and the editor UI via `//go:embed`, so it runs from any directory on your server:

```sh
cd regle
make install                  # installs regle to ~/.local/bin
# or: make install PREFIX=/usr/local
```

1. **Generate one daily near-anagram puzzle JSON** (`5–7L` Common English, `K=7`, encrypted `secret`, auto-avoids word repeats across existing JSONs in the directory):
   ```sh
   regle generate -date 2026-12-16 -out ~/.local/share/regle/puzzles/2026-12-16.json
   ```
   Loop for a full year (~15s total):
   ```sh
   for i in $(seq 0 364); do
     d=$(date -d "2026-01-01 +$i days" +%F)
     regle generate -date "$d" -out ~/.local/share/regle/puzzles/"$d.json"
   done
   ```
2. **Build a standalone HTML file** for public static hosting (no settings or theme switches, playable once per puzzle via `localStorage` + cookie fallback, atomic write — safe for cron):
   ```sh
   regle build -out /var/www/regle/index.html ~/.local/share/regle/puzzles/"$(date +%F).json"
   ```
   Hand-crafted holiday puzzles (e.g. `2026-10-31.json`) can specify plaintext `"target"` and `"jammers"` — `regle build` encrypts and strips them automatically when compiling.
3. **Browse, playtest, and edit stored puzzles locally** (internal use only; binds `127.0.0.1:8766` by default):
   ```sh
   regle serve                   # serves ~/.local/share/regle/puzzles (or $XDG_DATA_HOME/regle/puzzles)
   # or: regle serve -dir /var/lib/regle/puzzles -addr 127.0.0.1:8766
   ```
   Serves a filterable index of all stored puzzle JSONs, a puzzle-styled inline editor (live regex tester, click-to-edit words, `T`/`J` role toggles, atomic save with re-encrypted `secret`), and live `/play/<file>` previews.

## Deployment (`deploy/`)

Two standalone scripts support both **user-level** (no root) and **system-wide** (`root`/`sudo`) setups, and can run locally on the server or remotely from your machine via `--ssh user@host`:

- **[`deploy/setup-nginx.sh`](deploy/setup-nginx.sh)** — configures nginx to serve the daily `index.html` with `Cache-Control: no-cache, must-revalidate` (either a system site under `/etc/nginx/{sites-available,conf.d}` or a self-contained user-level nginx + `systemd --user` service on an unprivileged port).
- **[`deploy/setup-timer.sh`](deploy/setup-timer.sh)** — installs a systemd `.service` + `.timer` (`regle-daily`) that locates today's `<puzzles-dir>/**/YYYY-MM-DD.json` and atomically builds `<web-root>/index.html` via `regle build` every day after midnight (`Persistent=true`).

```sh
# Example 1: System nginx (port 80) + user-owned web root + user timer (run from laptop over SSH)
./deploy/setup-nginx.sh --ssh admin@myserver --scope system --server-name regle.example.com --owner regle
./deploy/setup-timer.sh --ssh regle@myserver --scope user --web-root /var/www/regle

# Example 2: Fully unprivileged user setup (no root; user nginx on port 8080 + user timer)
./deploy/setup-nginx.sh --ssh regle@myserver --scope user --port 8080
./deploy/setup-timer.sh --ssh regle@myserver --scope user

# Example 3: Fully system-wide root setup (reading /home/regle/.local/share/regle/puzzles)
./deploy/setup-nginx.sh --ssh root@myserver --scope system --server-name regle.example.com
./deploy/setup-timer.sh --ssh root@myserver --scope system --user regle
```

Both scripts accept `--dry-run` to preview generated configs and systemd units without touching the host.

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
