# Decisions

## 2026-12-13: keep real regex, drop custom syntax

Initial pitch: two words, write a regex that matches Word 1 and not Word 2.
After exploring a simplified custom query syntax for casual players, user:
"My gut tells me that thats still too complex for the casual player because
they still need to learn a language, and weirdly enough annoying for the regex
nerd because they have to relearn regex :/" and "Let's do regex. That was the
actual idea from the beginning and we can iterate on that later."

## 2026-12-13: visible board over blind dictionary

Blind 2-word deduction (`regle_prototype.html`, `regle_themed_prototype.html`)
proved solvable without broken exploits once capped at 12 regex chars and 12
turns, but felt too blank to play. User: "Just looking at the regle_prototype
and rege_themed_prototype causes my brain to blank out. The visible board one
looks much better and it gives you something to play even if you don't have
perfect knowledge."

## 2026-12-13: Regle Jam (hidden Target + 1–3 hidden Jammers)

Visible forbidden words (`regle_avoid_prototype.html`) gave clean board
clearing, leading to Version 2A where Word 2 is hidden and jams probes instead
of causing an unfair instant game over. User: "Basically word 1 matches give
you clear clues and word 2 matches give you cryptic clues. If you have a fixed
number of turns to win that's penalty enough I think." Multi-jammer support
(`1–3 ⚡` tracked via exact k-tuple combinations) hit the core loop: "add it,
I want to play around. I think we found the golden loop."

## 2026-12-13: strict /giu, 0-match guard, board generators, and click lives

- User: "Don't allow the form to submit when the regex isn't valid. I lost too
  many turns because } is too close to my enter key" — switched from `/gi` to
  strict `/giu` (which rejects lone `}` / `]` / `{2`) and blocked 0-match
  patterns on the board.
- Replaced 2-cluster board generation (which allowed trivial 1-letter cluster
  amputations) with single-family `Dense mesh` and `Shared alphabet` boards.
- Kept direct card clicking to avoid dead-man-walking states ("I don't think we
  should remove the card clicking because this allows for dead-man-walking
  situations") and added configurable direct-click lives (`♥`) vs turn-cost.

## 2026-12-13: focus on the regex variant, keep prototypes in-repo

Casual non-regex spin-offs (`letter_jam`, `letter_sweep`, `letter_minesweeper`)
were playtested separately. User: "Let's focus on the Regex variant. Create a
PR with all our prototypes in a folder, but let's polish Regle Jam."

Polished [`index.html`](index.html) is a single zero-dependency HTML file with
light/dark theme toggle, regex cheat sheet, terminal-style `↑`/`↓` history
recall, and local stats.

## 2026-12-15: strip thunder card feedback, 1 heart default, random board on load

After playtesting on mobile, showing `⚡` risk badges on individual cards,
crossed-out jammer-only cards, and separate Target/Jammer status panels felt
cluttered and contradictory. User: "Remove the thunder feedback. It's
confusing. The main information should be just the grid of words and the
history. Words that are confirmed to not be the match can be striked through.
Keep the live feedback of how likely it is to keep the jammer." and "set one
heart as the default and update the 'polished' version accordingly. Have the
polished version start with a random grid of words every time."

- Removed all `⚡` card icons, top status cards, and Daily mode from
  [`index.html`](index.html); every load starts with a fresh random grid.
- Kept only two card states during play (bold vs. striked through) plus the
  exact live jam-risk `%` under the regex input.
- Default direct-click rule set to `1` heart (sudden death).

## 2026-12-16: near-anagram daily JSON generator + minimal standalone template

After benchmarking 365-day & 730-day sustainability (`Common English 5–7L ·
K=7` with `--no-plurals` sustains 2+ years with 0 30-day cooldown violations
and >5-month median repeat gaps), user: "Create a script that generates a
single json file, we can run it in a loop for every day of the year. Create a
template that contains the core gameplay. No settings or darkmode switches.
Only what's needed to play, the design and color scheme is on us. The puzzle
should only be playable once (keep state in local storage or cookie) and the
secret words (jammers, target) should be encrypted."

- [`tools/gen_puzzle.py`](tools/gen_puzzle.py) generates one near-anagram
  puzzle JSON at a time, automatically scanning existing `*.json` files in the
  target folder to enforce the 30-day word cooldown and avoid board overlap.
- [`template.html`](template.html) strips out all settings, theme switches,
  and generators, using a fixed warm paper-and-ink palette and persisting
  single-play progress per puzzle ID in `localStorage` with cookie fallback.
- [`tools/build_puzzle.py`](tools/build_puzzle.py) compiles a JSON +
  [`template.html`](template.html) atomically into a standalone HTML file
  (and auto-encrypts hand-crafted plaintext holiday JSONs on build).
- [`tools/puzzle_crypto.py`](tools/puzzle_crypto.py) uses a pure-stdlib
  synchronous stream cipher with a per-puzzle 8-byte nonce so decryption works
  identically on `file://`, `http://`, and `https://` without WebCrypto.

## 2026-12-16: rewrite daily tools in Go with Makefile

User: "can you do the scripts in go? I don't want having to install python on
my server just for that. Add a make file so that make install builds/installs
all of them."

- Replaced the Python tools under `tools/` with a zero-dependency Go module
  ([`go.mod`](go.mod)) and shared [`internal/puzzle`](internal/puzzle/).
- Embedded [`template.html`](template.html) and
  [`data/google-20k.txt`](data/google-20k.txt) via `//go:embed`
  ([`assets.go`](assets.go)) so the installed binary runs from any working
  directory without external asset paths (flags `-template` and `-freq-list`
  still allow overrides).
- Added [`Makefile`](Makefile) with `build`, `install` (`PREFIX`/`BINDIR`/
  `DESTDIR`), `uninstall`, `test`, and `clean`.

## 2026-12-16: unify CLI into single `regle` binary with internal `regle serve`

User: "A web-server backed frontend that allows to navigate the puzzles stored
in ~/.local/share/regle/puzzles and allows for editing an existing JSON, but
from a UI that looks similar to the puzzle" and "actually keep everything
behind a single binary. regle generate, regle build and regle serve. regle
serve should serve an index of all puzzles, along with their editors. regle
server is for internal usage, on the internet we are going to just serve html
files as already discussed"

- Consolidated `regle-gen`, `regle-build`, and the new server into a single
  binary [`cmd/regle`](cmd/regle/main.go) with subcommands `generate`, `build`,
  and `serve`.
- `regle serve` defaults to `$XDG_DATA_HOME/regle/puzzles` (falling back to
  `~/.local/share/regle/puzzles`) on `127.0.0.1:8766`, serving a filterable
  index of all stored puzzles, a puzzle-styled inline editor (live regex test
  bar, 4×4 word grid, `T`/`J` role toggles, atomic save with re-encrypted
  `secret`), and live `/play/<file>` previews compiled from
  [`template.html`](template.html).

## 2026-12-16: Signal Intercept dark-purple visual style and Ink Slash elimination

User: "I want the stiking through of the images to be impactful. I'm thinking an
punchy animation that quickly changes their color and then crosses them out with
an animated line", "I like the ink slash the most. also let's go with a dark
purple theme", "Put the title in the middle with a not-serrifed font. put the
date under the bottom right side of the title in a small discreet font", "ah
also go with the Signal Intercept design", and "Remove the numbers from the word
buttons".

- Styled [`template.html`](template.html) and
  [`cmd/regle/editor.html`](cmd/regle/editor.html) with the Signal Intercept
  dark-purple theme (subtle violet scanlines, centered large uppercase
  sans-serif `REGLE JAM` title with discreet bottom-right date, phosphor regex
  bar, corner-ticked word cards without numeric indices).
- Added the staggered **Ink Slash** CSS elimination animation (`26ms` per newly
  eliminated word, rose-crimson flash + left-to-right animated `.strike-bar`
  settling into dashed muted cards, with `prefers-reduced-motion` support and
  no replay on reload).

## 2026-12-16: plain nginx vhost + user systemd timer deploy

User: "I want script that sets up nginx to host the daily html file and a
separate script that creates an nginx timer unit that updates the index.html
with the relevant puzzle from ~/.local/shared/**/date.json. It should be up to
the admin to decide if they want to set those up in a user account or root. I
should be able to run this locally, assuming I have SSH access to the server"

- Started with full-featured user/system SSH scripts, then simplified down to a
  plain 15-line nginx vhost ([`deploy/regle.nginx.conf`](deploy/regle.nginx.conf)),
  a oneshot service ([`deploy/regle-daily.service`](deploy/regle-daily.service)),
  a daily `00:00 Europe/Berlin` timer
  ([`deploy/regle-daily.timer`](deploy/regle-daily.timer)), and two minimal
  installers ([`deploy/install-nginx.sh`](deploy/install-nginx.sh) for root
  nginx setup and [`deploy/install.sh`](deploy/install.sh) for the user-level
  timer).

## 2026-12-17: remove hidden Jammer solver and live jam risk %

After playtesting a 2-jammer board where `checkAutoDeductions()` silently
crossed out `COACH` and `TOOTH` on `/r/` (`MISS ✗`) because earlier jammed
probes had mathematically confirmed them as Jammers, user: "I think the game
does too much thinking behind the scenes. This logic should be the players job,
not the games." and "yes, the board shouldn't auto-deduct anything. As for 2,
let's drop the jam risk. The user can see how many jammers are in the board,
and can see how many words their probe potentially touches. Same information
given to the player but requiring more engagement."

- Removed `jammerTuples`, `generateCombinations`, `confirmedJammers`,
  `checkAutoDeductions`, and the live `jam risk %` badge from
  [`template.html`](template.html) and [`index.html`](index.html) (and dropped
  `T1 risk %` from [`cmd/regle/editor.html`](cmd/regle/editor.html)).
- Added a visible `N Jammer(s)` chip in the header and replaced `jam risk %`
  with pure regex match counts (`Touches X/16` across the full board, plus
  `Matches A/B left` once words are eliminated).
- Crossing-out is now strictly 1-to-1 with clean probe results (`MATCH ✓`
  strikes non-matches, `MISS ✗` strikes matches, `JAMMED` strikes nothing).

## 2026-12-17: bump default regex length cap from 12 to 16

After reviewing the ceiling (blocking 3–4+ word literal enumeration on Turns
2–7), mathematical unsolvability proofs for low caps, and what 12 vs 16 allows
on 5–7 letter near-anagram boards, user: "Let's bump it to 16 for now. I'll
play around and decide. Put your findings in an artifact in the repo so we can
reference it in the future".

- Bumped the default `maxRegexLen` from `12` to `16` across
  [`cmd/regle/generate.go`](cmd/regle/generate.go),
  [`internal/puzzle/puzzle.go`](internal/puzzle/puzzle.go),
  [`cmd/regle/serve.go`](cmd/regle/serve.go),
  [`cmd/regle/editor.html`](cmd/regle/editor.html),
  [`template.html`](template.html), and [`index.html`](index.html).
- Documented the full design rationale, solvability proofs, and 12 vs 16
  comparison in [`REGEX_LIMIT.md`](REGEX_LIMIT.md).

## 2026-12-17: bump default Jammers to 4 and trim jammed notice

After playtesting the 4-Jammer demo, user: "it feels better. let's leave it
like this for a bit. One small change, on this error `Jammed — /ss/ hit a
Jammer (no Target clue).` removed the (no Target clue) part".

- Bumped default `-jammers` from `1` to `4` in
  [`cmd/regle/generate.go`](cmd/regle/generate.go) and added/selected `4
  jammers` by default in [`index.html`](index.html) (topping up preset boards
  when fewer hardcoded jammers are listed).
- Shortened the jammed probe message to `Jammed — /pattern/ hit a Jammer.` in
  [`template.html`](template.html) and [`index.html`](index.html) (and
  `Probe would be JAMMED.` in [`cmd/regle/editor.html`](cmd/regle/editor.html)).

## 2026-12-18: post-probe golden-yellow match border and tap-to-inspect history

User: "One UI improvement for regle. When the user taps on a history entry,
they should see all the words it matched. After a probe show the matched words
with a discreet golden-yellow border."

- Stored `matchedWords` on each history entry and highlighted the latest probe's
  matched words on the board with a discreet `1px` golden-yellow border (solid
  on active words, dashed on eliminated words, layering cleanly beneath purple
  live typing previews, and settling cleanly after Ink Slash eliminations on
  `MISS ✗`).
- Made every history row clickable/keyboard-accessible (including post-game) to
  highlight all matched words on the board and expand an inline chip list with a
  `Use in bar ↗` button, across [`template.html`](template.html) and
  [`index.html`](index.html).

## 2026-12-18: let unused hearts act as a final direct guess after max turns

Previously, spending the last probe turn (`7/7`) immediately ended the game
(`Out of turns`) even when `1 ♥` was still unused, making Turn 7 unable to win
unless it narrowed the board to 1 word. User: "I think we should implement the
last bullet right now".

- Updated [`template.html`](template.html) and [`index.html`](index.html) so
  reaching `maxTurns` with `livesLeft > 0` transitions into a final-guess phase
  instead of ending the game: the regex input bar locks (`No probes left — click
  any bold word (final ♥ guess).`), history inspection stays active, and the
  player can spend remaining `♥` on direct word clicks.
- Preserved `Out of turns` when `maxLives === 0` (turn-cost direct click mode)
  and verified saved-move replay accepts the final direct-click word after the
  7th probe.

## 2026-12-27: streamline to Jammer-only hunt with all-or-nothing lock-in & FX

To simplify the mental model into a finished zero-luck daily puzzle, user:
"Regarding regle, I think we should streamline the game a bit and call it done.
Remove the word that needs to be found. The goal is to actually find the
jammers.", "I'm thinking an all-or-nothing approach. Let's say the player has
to find 4 jammers, they have to click 4 words and lock them in with a 'submit
button'. The feeling I have in mind is that each button tap makes a sound of
increasing pitch, like a scale, and when they submit they get a satisfying
explosion effect. If proving reveals the jammers, the game can do it
automatically to give a rewarding audio-visual cue to the player." and "Sure go
with 8. Do whatever needs to be done in one PR".

- Removed the hidden Target word and hearts (`♥`) across
  [`internal/puzzle/crypto.go`](internal/puzzle/crypto.go),
  [`internal/puzzle/puzzle.go`](internal/puzzle/puzzle.go),
  [`cmd/regle/generate.go`](cmd/regle/generate.go),
  [`cmd/regle/serve.go`](cmd/regle/serve.go),
  [`cmd/regle/editor.html`](cmd/regle/editor.html),
  [`template.html`](template.html), and [`index.html`](index.html), while
  staying backwards-compatible with legacy JSONs containing `target`/`maxLives`.
- Bumped default `maxTurns` from `7` to `8` for 4 Jammers on 16-word boards.
- Probes report exact Jammer hit counts (`0–N HITS`): `0 HITS` slashes matched
  words as safe; matching all `N` Jammers slashes unmatched words; partial hits
  leave deduction to the player via history inspection.
- Added all-or-nothing Lock-In bar with a rising-pitch Web Audio harmonic scale
  as words are armed, a canvas + shockwave + synthesized explosion effect on
  Submit (with hit/miss reveal on failure), a header mute toggle, and an
  automatic staggered lock-in + explosion cascade when probing leaves only the
  hidden Jammers unslashed.

## 2026-12-28: anonymous play metrics via nginx beacon log

User wanted numbers before deciding whether 4 Jammers is too hard, on their own
infra and cheap, behind Cloudflare.

- [`template.html`](template.html) sends a bodyless `sendBeacon` POST to
  `/m?...` on the first probe (`e=start`) and in `recordGameResult` (`e=end`:
  win, probes used, lock-in vs auto-solve, Jammers correct, per-probe hit
  counts). Skipped on `file://` and localhost. The only identifier is a random
  per-browser id in `localStorage`.
- [`deploy/regle.nginx.conf`](deploy/regle.nginx.conf) answers `/m` with 204
  and logs the query string only (no IP, no user agent) to
  `/var/log/nginx/regle-metrics.log`.
  [`deploy/metrics.sh`](deploy/metrics.sh) summarizes it with awk.
- Cloudflare never caches POSTs, so no rule is needed; exclude `/m` if a
  "Cache Everything" rule is ever added.
- Comparing 3 vs 4 Jammers is confounded by board difficulty while one puzzle is
  served per day; a per-player split would need both variants built per day.

