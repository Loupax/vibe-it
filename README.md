# vibe-it

Vibe-coded, suckless-inspired tools — drop-in replacements for things I use but
don't love. Features get added strictly on a per-need basis: no speculative
abstraction, no unused code paths, no building for hypothetical futures.

Prompts are no longer logged (user, 2026-11-24): the why behind a decision goes
in the project's `DECISIONS.md` (with the user's words), an item's result in its
PR and commit message. The existing `PROMPTS.md` files are frozen: add nothing
to them; they are being removed.

## Projects

- `wire2` — a streaming forward proxy whose traffic passes through external
  filters (HTTP servers on Unix sockets), decrypting only hosts a filter claims.
  It moved to its own repository (history preserved) on 2026-12-06.
- [`aide/`](aide/) — a personal assistant fed by mail: so far it downloads
  the mails under one Gmail label, and has Claude write a record of each; see
  [`aide/TODO.txt`](aide/TODO.txt).
- [`regle/`](regle/) — **Regle Jam**, a self-contained browser regex deduction
  game (hidden target + hidden jammers on a visible word board), plus earlier
  design prototypes in [`regle/prototypes/`](regle/prototypes/).
- [`snag/`](snag/) — fetches a page and inlines everything it links to
  (stylesheets, `@import`s, images) into one self-contained HTML file, a
  one-shot way to get a first page for the archived `scratchy`.
- [`snakes-and-ladders/`](snakes-and-ladders/) — **Snakes & Serenity**, a
  zero-backend browser Snakes and Ladders game where snakes trigger frustrating
  minigames and ladders trigger relaxing zen minigames.
- [`archived/`](archived/) — deprecated projects kept for the record (`scratchy`, `wire`, and `web`,
  which moved to [Loupax/web](https://github.com/Loupax/web)).
