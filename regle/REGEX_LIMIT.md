# Regex Length Limit — Design Rationale & Solvability Notes

Why Regle Jam caps regex length, why low caps provably break solvability, and
how to choose between `12` and `16` for 5–7 letter near-anagram boards.

Current experimental default: **`16` characters** (previously `12`, originally a
rough heuristic from the first visible-board prototype). Overridable per puzzle
via `regle generate -max-regex`, `maxRegexLen` in puzzle JSON, `regle serve`,
and the Settings menu in [`index.html`](index.html).

---

## 1. Why a character cap is needed (the ceiling)

On **Turn 1**, literal enumeration (`word1|word2|word3|word4`) has the exact
same Jammer probability as any other regex touching the same number of words.

On **Turns 2–7**, however, unlimited literal enumeration breaks the core game:

1. **Zero-effort Jammer dodging.** After a `JAMMED` probe pins a Jammer to a
   small subset (e.g. `{COACH, ROACH, THROAT, TOOTH}`), finding a structural
   regex that splits the remaining near-anagrams without clipping any suspect is
   the main regex puzzle. Unlimited `|` bypasses it completely by listing safe
   words verbatim.
2. **Guaranteed optimal splits.** Regexes rarely divide a near-anagram board
   50/50. Literal lists let a player pick an exact half-board every turn
   (`16 → 8 → 4 → 2 → 1` in 4 turns out of 7) with zero pattern-matching.
3. **Optimizing regex out of the game.** Once `w1|w2|w3|w4` is legal, words
   become opaque labels and the near-anagram alphabet no longer matters.

On 16-word, 7-turn boards with 5–7 letter words:
- **2-word literal lists (`11–15` chars)** are not a real exploit — probing 2
  words at a time eliminates at most 2 words on a miss, which is too slow to
  beat a 7-turn cap.
- **3–4+ word literal lists (`17–31` chars)** are where mechanical binary search
  takes over (`coach|roach|tooth` = 17 chars; 6–7L words = 20–23 chars for 3
  words).

---

## 2. Mathematical proofs that a low cap makes the game unsolvable (the floor)

A puzzle is **deductively unsolvable** at cap $L$ if no player — even one with
perfect logic — can guarantee isolating the Target $t$ without guessing.

### A. Constructive indistinguishability proofs (even with infinite turns)

If two worlds $(t, J)$ and $(d, J)$ yield the **exact same observation**
(`MATCH`, `MISS`, or `JAMMED`) for every valid JS `/giu` regex of length
$\le L$, then no player can beat a 50% coin flip regardless of turn count.

- **$L = 1$, 0 Jammers (true anagrams):** Any anagram pair such as `LISTEN` and
  `SILENT` shares the identical letter set `{e, i, l, n, s, t}`. Every valid
  1-char regex produces the same outcome on both words.
- **$L = 1$, 1 Jammer (no anagrams):** `Target = CAT`, `Decoy = BAT`,
  `Jammer = CAB`. The only length-1 regexes separating `CAT` and `BAT` are `c`
  and `b`; both hit `CAB` and return `JAMMED`.
- **$L = 2$, 2 Jammers:** `Target = CATS`, `Decoy = BATS`,
  `Jammers = {CAB, BAKE}`.
  - Because `CATS` and `BATS` share length 4 and the suffix `ATS`, any
    length-2 `/giu` regex separating them must contain `c` or `b` (quantifiers
    `c*`/`c?` match both; `[^x]` needs 4 chars; `a|b` needs 3 chars; `\w`,
    `\D`, `\S`, `\b`, `..` behave identically on both).
  - Every separating length-2 regex containing `c` is one of `c`, `^c`, `ca`,
    `c.`, `c+` — all 5 match `CAB` (`JAMMED`).
  - Every separating length-2 regex containing `b` is one of `b`, `^b`, `ba`,
    `b.`, `b+` — all 5 match `BAKE` (`JAMMED`).
  - Thus `(Target=CATS, Jammers={CAB, BAKE})` and
    `(Target=BATS, Jammers={CAB, BAKE})` produce the identical transcript under
    every valid length-2 regex forever.

*General condition ("Jammer Shadowing"):* whenever every length-$\le L$
separator of $\{t, d\}$ also matches at least one Jammer in $J$, $t$ and $d$
are permanently indistinguishable.

### B. General proof for any fixed cap $L$ (Pigeonhole Principle)

For any fixed cap $L$ and finite regex alphabet of size $A$, the set
$\mathcal{R}_L$ of valid regexes of length $\le L$ is finite
($|\mathcal{R}_L| \le A^{L+1}$). Each word maps to a binary signature in
$\{0, 1\}^{|\mathcal{R}_L|}$ recording which regexes match it. Once word length
$W$ satisfies $26^W > 2^{|\mathcal{R}_L|}$, the Pigeonhole Principle guarantees
two distinct words with identical match/miss results for every regex of length
$\le L$.

### C. Finite-turn Set Cover bound (real 16-word, 7-turn boards)

On real 5–7 letter English boards, playability breaks well before strict
indistinguishability because of the turn cap $T$:

- Each clean (non-jamming) probe $r \in \mathcal{R}_L$ eliminates some subset
  $E(r)$ of non-Jammer decoys (`MATCH` eliminates non-matches; `MISS`
  eliminates matches).
- Narrowing the board to $t$ within $T$ turns requires $\le T$ clean probes
  whose eliminated sets cover all decoys:
  $$\bigcup_{i=1}^{m} E(r_i) = \text{Decoys}, \quad m \le T$$
- If a tight cap forces every broad pattern to clip a Jammer so each clean
  probe eliminates at most $k$ decoys, then whenever $T \cdot k < |\text{Decoys}|$
  the board is provably unsolvable in $T$ turns.

---

## 3. Practical design bracket (5–7 letter near-anagram boards)

Anywhere from **10 to 16** is reliably solvable on 5–7 letter English boards, so
the choice inside that bracket is purely about game feel:

| Cap | Allows | Blocks | Feel |
|---|---|---|---|
| **8–10** | Substrings, simple anchors (`^a.*t$`), `[aeiou]{2}` (10) | `[^aeiou]{2}` (11), negative lookaheads | Cramped |
| **12** | `[^aeiou]{2}` (11), simple lookahead `(?!.*r)ch` (9), `(th\|ch)` (7) | AND-lookaheads `(?=.*a)(?=.*e)` (14), Jammer-dodge + pattern `^(?!.*o)[a-c]` (13), 3-word lists (17+) | Tight — one simple idea per turn |
| **14–16** | Jammer-dodging lookahead + pattern `^(?!.*o)[ac].*t$` (16), AND-lookaheads (14) | 3-word literal lists (`coach\|roach\|tooth` = 17; 6–7L words = 20–23) | Expressive — rewards regex craft without list cheese |
| **20+** | `word1\|word2\|word3` literal lists | Almost nothing | Too loose — invites mechanical binary search |

### Playtest question for `16` vs `12`
Playtest near-anagram boards at `16`:
- If players naturally use 13–16 chars for clever Jammer-dodging lookaheads or
  compound classes without resorting to literal lists, keep `16` (or tune to
  `14`).
- If `16` feels unnecessarily permissive or encourages ugly 2-word literal
  workarounds, dial it back to `12` or `14`.
