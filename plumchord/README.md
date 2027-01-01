# plumchord

**Plumchord** — a touch chord synthesizer in one self-contained HTML file (Web Audio, no build step). Open
[`index.html`](index.html) in a browser; on a phone, serve the directory and open it there. It borrows the idea
of pocket chord machines such as the HiChord (seven chord buttons and a joystick), with its own look and sounds.

- **Pads:** the seven chords of the chosen key and scale.
- **Stick:** hold it while playing to change the chord. Up swaps major and minor, then clockwise: 7, maj7 (m7 on
  minor chords), 9, sus4, 6, dim, aug. Dragging off a held pad does the same with one thumb or a mouse.
- **Play:** Hold, Strum, Arp (sixteenths) or Pulse (eighths).
- **Loop:** records four bars from the next bar, then repeats them while you play on top, and keeps the sound and
  play mode it was recorded with. It follows later key changes. Tap again to clear.
- **Keyboard:** `1`–`7` are the pads, `W E D C X Z A Q` the stick, clockwise from up.

Settings are kept in `localStorage`. The Fredoka font comes from Google Fonts; offline, a system font is used.
