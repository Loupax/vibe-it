# snakes-and-ladders

**Snakes & Serenity** — a self-contained, zero-backend browser Snakes and Ladders game where every snake triggers a frustrating minigame and every ladder triggers a relaxing zen break. Open [`index.html`](index.html) directly in any modern browser.

## How it works

- **Board:** Tight 6×6 boustrophedon board (squares 1–36) packed with 8 ladders and 8 snakes (nearly half of all tiles trigger a minigame), rendered in inline SVG with Web Audio synthesized sound effects (muteable).
- **Modes:** Solo Sprint, vs Serenity Bot, or 2-Player pass-and-play.
- **Snakes (Frustrating Minigames):** Landing on a snake opens one of 5 infuriating challenges. Beat it to catch yourself halfway down the snake (saving half the drop), or hit **Rage Quit** to take the full slide immediately:
  1. *The Uncooperative Escape Button* — chase a dodging button past fake decoys.
  2. *The Slippery Seesaw Slider* — fight gravity on a tilting slider to hold exact `50`.
  3. *The Trembling Wire* — steer a jittering bead through a narrow maze past sneezes.
  4. *Opposite Day Audit* — Stroop color/word swaps and opposite-direction prompts.
  5. *Pop-Up Hydra* — dismiss 6 nagging fake OS pop-ups with tricky `×` buttons.
- **Ladders (Relaxing Minigames):** Landing on a ladder opens one of 5 zero-fail, zero-timer soothing canvas experiences. Finishing earns **+1 Zen Roll** (rolls 2 dice and chooses the friendlier landing):
  1. *Zen Sand Garden* — rake sunlit grooves around mossy river stones.
  2. *Koi Pond Ripples* — send concentric water ripples to swimming koi.
  3. *Breathe With the Lotus* — two guided inhale/exhale cycles with a blooming lotus.
  4. *Firefly Meadow* — sweep drifting golden fireflies into a warm lantern.
  5. *Golden-Hour Cloud Drift* — dissolve pastel clouds into twilight starlight.
- **Try Minigames:** Use the **Try Minigames** button in the top bar to test any of the 10 minigames on demand without waiting for dice RNG.
