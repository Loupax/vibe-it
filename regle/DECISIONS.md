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
Daily (date-seeded) and Practice modes, light/dark theme toggle, regex cheat
sheet, terminal-style `↑`/`↓` history recall, and local stats.
