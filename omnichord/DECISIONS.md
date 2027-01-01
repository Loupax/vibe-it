# Decisions

## 2027-01-01: HTML + Web Audio, not Godot

User: "I want to mimic an omnicord for a mobile website", first asking about
Godot. A Godot 4.7.1 web export of an empty project was 39.5 MB of engine (10 MB
gzipped), and it has no built-in synth voices. User: "build it as HTML + Web
Audio in omnichord/".

## 2027-01-01: first version

- The page is called Chordplate: Omnichord is Suzuki's trademark. The look and
  sounds are original.
- Roots run in fifths from F, not from D♭ as on the instrument, so the common
  keys are nearest the left thumb. In portrait they run upward for the same
  reason.
- A start screen, because browsers allow audio only after a completed tap, and
  holding a chord is not one.

## 2027-01-01: hints

User: "I don't know music theory", then "add the beginner aid that highlights
matching chords". Hints are on by default. They light the chords of one key and
keep it until a dimmed chord is played: lighting the matches of every chord
pressed would drift to another key as you follow them.

## 2027-01-01: auto bass

User: "Shouldn't the chords also affect the drums?", then "yes, add auto bass,
on by default". The drums ignore the chord; the chord follows the drums. A new
chord sounds at once instead of waiting for its next step, so pressing one never
feels late.

## 2027-01-01: on beat

User: "Have a toggle that, when on, the chord changes with the beat, not the
moment the button is tappped". It waits for the next beat, not the next bar. Off
by default, because it was asked for as an option.

## 2027-01-01: more strum sounds

User: "can we also add other strumming instuments?" Guitar, harp and banjo are
simulated strings (Karplus-Strong), not samples, so the page stays one small
file. Each has its own register; all keep the 13 plates.

## 2027-01-01: drum FX

User: "maybe also a drum fx button?" Offered a held dub echo, a tapped fill, a
held stutter, or a cycle of effects; the user chose "Hold for dub echo".

## 2027-01-01: drum fill

User, after trying the echo: "I was thinking something similar to the drum fill
button". Added Fill, with one fill per rhythm; FX stays beside it.
