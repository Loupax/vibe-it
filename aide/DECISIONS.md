# Decisions

## 2026-11-29: first step

User: "write a script that downloads those emails and stores them in my ~/.cache
folder raw. I can later put it in a cron job, but don't bother with that yet."

- Name: Aide, chosen by the user ("I like Aide").
- Python standard library only.

## 2026-11-29: OAuth instead of an app password

Google offered no app password for the account, with 2-step verification
already on. User: "lt's do the oauth thing". Gmail API, `gmail.readonly` scope.

## 2026-11-29: processing

User: "for now I'll use you for all use cases. We'll refine once we have
something working." Haiku 5.5 through the Claude API, one request per mail,
signed in with `ant`. Records are plain text files.

## 2026-11-29: dates

User: "if we can't extract datetime from the pictures, fallback on the date the
email got sent. It is safe to assume I took the picture right before I ate or
right after buying stuff".

## 2026-11-29: after comparing Haiku and Sonnet

User: "yes, do all three": groceries on a receipt are not food eaten; short
line-by-line records without payment-terminal filler; Sonnet 5.5 as default.
Haiku had read a quantity line wrongly on a receipt and counted the groceries
as nutrition.

## 2026-11-29: work list and feature requests

User: "mimic the TODO format we already use on web and wire2. I want to be able
to create feature requests using github issues." aide is an active project for
the coordinator; open items wait for the user until requested.

## 2026-11-30: rewritten in Rust

User: "Can you rewrite aide in Go? I find it much easier to deal with and
deploy", then, before any Go was written: "actually can we do it in Rust
instead? I'll take the opportunity to learn from reading a small project".
One binary, `aide fetch|unpack|process`, with the same files and formats, so
existing mails and records stay as they are. The code is meant to be read:
blocking calls (no async), one module per former script. Crates replace the
Python standard library (mail, HTML, HTTP, TOML parsing). ffmpeg and `ant` are
still used. Anthropic has no official Rust SDK, so the API call is plain HTTP.

## 2026-11-30: threads are grouped later, not by fetch (reverts #787)

Fetching whole threads cost one `threads.get` call per thread on every run,
which hit the Gmail quota. User: "we can revert the last PR, and make sure we
keep thread information in the parsing. Then we group threads on the database
layer once it's implemented." `fetch` downloads the mails under the label again
(`raw/<id>.eml`), and `metadata.json` keeps `in_reply_to` and `references`
next to `message_id`. These are standard mail headers, so grouping needs no
Gmail calls. Until then each mail has its own record, replies included.

## 2026-12-01: labels from rules, routes limit what the model sees, parts (#780)

A test re-did shop order mails with the other model: amounts and dates agreed,
but Haiku labelled two order confirmations `notes`, listed included discounts
as further deductions, and paired order numbers by position. Issue #780: "Labels
come from rules for known senders, with Sonnet as the fallback. A route says
what the model gets to see."

- Records are TOML front matter plus text, read with the TOML parser aide
  already has. The label list stays fixed in the code and is checked on read.
- `aide label` fills empty labels from routes.toml (`from` and `subject`
  prefixes), offline, and never changes labels or text already there.
- A rule-labelled mail's route model is asked for date and text only; a mail
  without labels goes to Sonnet for labels, date and text.
- A route's `process` (headers, body, attachments) only narrows what is sent.
- A mail with several attachments shown gets parts with labels and dates of
  their own; the mail's labels are their union.
- The instructions count order confirmations as receipts, mark included
  discounts as included, and say when order numbers cannot be paired.
- No backwards compatibility: the user purges `~/.cache/aide` and
  `~/.local/share/aide` and starts again, so there is no code for the old
  record format.

Not in the issue, decided while building it:

- `labels` is required on every route: labelling is the point of a rule, and a
  mail without labels goes to Sonnet anyway.
- An empty `subject` list, or an empty prefix, is an error (it would match
  nothing, or everything).
- The default model standing in for a failed model route sees no more than the
  route's `process` allows. Script routes ignore `process`, so their stand-in
  sees everything.
- Parts are made only when the model is shown two or more attachments. Then the
  mail has no `date` of its own; each part has one.
- The text of a mail in parts must have a `## <file>` line per part, or the
  answer is unusable.
- Mail-level labels that differ from the union of the parts make the file
  unreadable, like an unknown label.
- With `process` leaving out attachments, the model is not told their names
  either; the record still lists them under `not_processed`.
- A script prints `event_date` and `text`; its labels come from the route.
