# omnichord

**Chordplate**, an Omnichord-style instrument for a phone browser: hold a chord
with one thumb, swipe the strumplate with the other. Plain HTML and Web Audio,
with every sound synthesised in the page. No build step, no dependencies.

Open [`index.html`](index.html), or serve the directory and open it on a phone:

```sh
python3 -m http.server 8000 -d omnichord
```

- **Chords:** major, minor and seventh on 12 roots, in fifths from F. The pad
  sounds while you hold; with **Latch** on it stays until you tap it again.
- **Hints:** the first chord you play becomes home (outlined), and the chords
  that go with it stay bright. Playing a dimmed chord moves home there. To make
  a bright chord home, turn Hints off and on while it sounds.
- **Strumplate:** 13 plates of the current chord's notes, low at the bottom. It
  keeps the last chord after you let go. The first menu picks its
  sound: chime, guitar, harp or banjo.
- **Drums:** six rhythms, 50–200 bpm.
- **Fill:** plays a drum fill to the end of the bar, or through the next one if
  the bar is nearly over.
- **FX:** hold it for a dub echo on the drums, in time with the tempo. The echoes
  trail off when you let go.
- **Bass** (auto bass): while the drums run, the chord plays as a bass line and pulses
  in the rhythm instead of a steady pad.
- **On beat** (off at first): while the drums run, a chord you tap waits for the
  next beat, with a dashed outline until then. A tap just behind the beat counts
  at once. Letting go waits for the beat too, so there is no gap between chords.
- Works in landscape and portrait, with a mouse, and (chords only) from the
  keyboard: Tab, then hold Space or Enter.

To host it, copy `index.html`, `sw.js`, `manifest.webmanifest` and `icon.png`
to any static directory. Over HTTPS it also works offline after the first visit
and can be added to the home screen. An update shows on the second visit after
it is deployed, because the page is served from the cache first.
