# regle

**Regle Jam** — a self-contained browser regex deduction game. No build step, no external dependencies: open [`index.html`](index.html) directly or run `./play.sh` (optional port argument, default `8765`) to serve it locally and open it in your default browser.

## How to play

Hidden on a fresh 16-word board are **1 Target** and **1 Jammer** (or 2–3 in Settings). Write a JavaScript regex (`/pattern/giu`) to isolate the Target before running out of turns.

- **Clean probe (misses all Jammers):** Reports whether the Target matched (`MATCH ✓` / `MISS ✗`) and strikes through eliminated words.
- **Jammed probe (hits a Jammer):** Burns the turn with no Target clue — the board shows how many Jammers are hidden and how many words your regex touches before submitting, leaving all Jammer deduction to the player.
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

One static `index.html`, served by the system nginx, rebuilt daily at 00:00 Europe/Berlin by a `systemd --user` timer. Needs `regle` in `~/.local/bin`, puzzles in `~/.local/share/regle/puzzles`, and `loginctl enable-linger $USER`.

```sh
# 1. root, once: web root owned by you + nginx vhost + reload
sudo deploy/install-nginx.sh

# 2. as your user: install + enable the timer and build today's page now
deploy/install.sh
```

Files: [`regle.nginx.conf`](deploy/regle.nginx.conf), [`regle-daily.service`](deploy/regle-daily.service) (runs `regle build`, atomic write), [`regle-daily.timer`](deploy/regle-daily.timer) (`Persistent=true`, so a missed midnight runs at next boot). Edit the paths in those files if yours differ.

Optional Cloudflare purge after each build: put `CF_ZONE_ID` and `CF_API_TOKEN_PURGE` (Zone > Cache Purge) in `~/.config/regle/cloudflare.env` (mode 600). Without it the purge step is skipped.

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
