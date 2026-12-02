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

## 2026-12-02: Amazon.de order mails are read by a parser, not a model (AD-AMAZON)

The user expected rule-routed Amazon receipts to cost nothing; since #791 a rule
only labels them, and Haiku still writes the text (about 2.5k tokens in per mail).
User: "failure for emails we expect to be processed for free, should be loud and
visible even if we delegate to the next model. If we encounter emails with more
than one order, we should tweak our script to be able to handle them."

- A parser built into aide (Rust, `parser = "amazon.de"` on the route), not an
  external script: routes.toml is built in, and the parser is tested by `cargo test`.
- Order: parser, then the route's model with the route's `process`, then Sonnet with
  the same view. A failure never sends more of the mail than the route allows.
- The parser is all or nothing: order number(s), every item with its price, total and
  currency, and the figures add up; otherwise it fails with a reason.
- A parser failure is loud: a stderr line naming the mail and the reason, a
  `parser_failed` field in the record, a summary line at the end of the run, and a
  non-zero exit status, even when the model that stands in succeeds.
- Mails with several orders are handled by the parser (items paired to their order
  number); a layout it cannot pair is a parser failure to fix, not a normal path.
- Layout: the user provides scrubbed sample mails (English, German, "Ordered:"). They
  are never committed; the tests use made-up mails with the same structure.
- Old records: the user purges them once the parser lands and reprocesses; no code
  for keeping or comparing old Haiku texts.
- (later, 2026-12-02) The user allows reading the downloaded mails in
  `~/.cache/aide/raw/*.eml`: "All those are picked for testing purposes." Only
  those files; `~/.config/aide`, `~/.local/share/aide` and the rest of the cache
  stay off limits, and nothing from the mails is committed or quoted in a PR or
  issue (the repo is public). Tests still use made-up mails copying the structure.
- (later, 2026-12-02) The user reviews the AD-AMAZON PR before it merges: "this
  parser will dictate how aide is going to grow". The coordinator does not merge it
  until the user approves it.
- (later, 2026-12-02) Every one of the 117 parser failures was a gap in the mail
  itself, checked in text and HTML: 93 totals differ from the items with no line
  saying why (shipping or a coupon), and 24 older summaries list no items at all.
  A model sees the same text and cannot know more. The user accepted reading both
  (AD-AMAZON F1, F2): the record says the total differs and by how much, or that the
  items are not listed. A failure now means the parser does not understand the mail,
  which is what the loud warning is for. Also fixed: "N x" quantities in the older
  layout (F3).
- (later, 2026-12-02) A mail with totals but no item list: "classify them as unknown".
  Asked what that means, the user chose: it stays `receipt` (the totals count toward
  spending) and the text says "Items: unknown", with nothing taken from the subject
  (AD-AMAZON F6, replacing F2's subject lines).
- (later, 2026-12-02) The user approved merging #792 once AD-VIEW is done: "Once it's
  done merge it and I'll go back and forth viewing results between parsers." Merge
  order: #792 first, then AD-VIEW on top; the user reviews the parser's results in
  the viewer.

Not in the issue, decided while building it:

- A parser needs a `model` on its route, the stand-in; a parser with a script,
  or alone, is an error when the routes load.
- The parser reads only `message.txt`, the text `aide unpack` made. It quotes
  nothing from the mail in a failure's reason (order numbers, names and
  amounts stay out), so reasons are safe to print, keep and count.
- The layout was learnt from the downloaded mails (322 from Amazon.de, 2017 to
  2026): an older text layout and the newer "Ordered:" layout. In the older one
  a mail with several orders lists the numbers at the top and has one section
  per order without its number; the sections come in the order of the list,
  which the mails' HTML part confirmed for all 64 such mails. So they are
  paired by position, and a count that differs is a failure.
- In the newer layout an order sent in several deliveries repeats its number
  over each and has one total at the end; the price shown is for one, so the
  line costs price times quantity.
- With VAT shown (older order summaries), the subtotal and shipping are before
  VAT: the total must be the amount before VAT plus the VAT, and the items
  (which include VAT) must lie between the subtotal and the total.
- (Superseded by F1 and F2 below.) A total that is not the sum of the items
  failed at first, and so did an order summary without items.
- `--check-parser` exits with 2 when a parser failed; `aide process` exits with
  1 for a mail it could not process, 2 for a parser failure, 3 for both.
- stdout of `aide process` stays one record path per line, for scripts; what
  wrote each record goes on the stderr line under it, where the token counts
  were.
- F1, F2 (the fix): the gaps are read. The figures the mail shows still must
  agree with each other: with VAT shown, the amount before VAT plus the VAT
  must be the total, and items listed must agree with an item subtotal;
  otherwise it is a failure. The difference line compares the total with the
  items plus the shipping and minus the discounts shown.
- F2, as changed by F6: an order summary without items is read with every
  figure it shows and the line "Items: unknown"; nothing is taken from the
  subject, so the parser reads only `message.txt`. Every figure the mail shows
  is written, in every order, not only for summaries.
- F3: in the older layout "3 x Name" is a quantity, and the price shown is for
  one. Five of the downloaded mails have such items; neither their text, nor
  their HTML (which has no quantity lines in this layout), nor their subjects
  say which it is. The figures do: in one mail the items add up to the total
  exactly only with price times quantity, and in the other four price times
  quantity comes closer to the total than the price taken for the whole line.
  The newer layout gives the price of one too. So the parser multiplies, and
  writes "3 at 2.00 EUR each: 6.00 EUR". A "Quantity:" line in the older layout
  is a layout it does not know: a failure.
- F4: an amount next to "EUR" that cannot be read as a number is a failure
  rather than text, so an item is never dropped quietly. Gaps do not change
  the exit status; only failures do.
- Coverage after the fix, on the downloaded mails: 321 of 321 read; 205
  plainly, 92 with a total that differs, 24 with items unknown; none failed.

## 2026-12-02: `aide view`, a local read-only page (AD-VIEW)

User: "an easy way to visualize our work ... a web ui that shows the raw emails
along with their labeling and processed results", to find patterns in the
mails. Read-only, on this machine only, never published.

Not in the request, decided while building it:

- No new crate. The server is `std::net` with a thread per connection (a
  browser opens connections it may not use, so one at a time would stall),
  like the sign-in server in `gauth.rs`. The token comes from `getrandom`, as
  for the sign-in; the HTML part is cleaned with `html5gum`, which `unpack`
  already uses.
- The token is the first part of the path (`/<token>/...`), not a query, so
  the page's own links, script and frame carry it without code. A wrong token
  is a plain 404. A Host other than 127.0.0.1 or localhost with the port is a
  403, before anything else.
- The list is one JSON request built on every page load (about 0.15 s for 500
  made-up mails in a debug build), filtered, sorted and grouped in the browser.
  The free text search covers up to 20,000 characters of each text. The mail
  page is written in Rust, with every value escaped, and needs no script.
- The HTML part is served on its own address under a policy of
  `default-src 'none'` with images only as `data:` and inline styles, and the
  `sandbox` directive, and shown in an `<iframe sandbox="">`. It is also cleaned
  before it is served: scripts, frames, objects, forms, meta, link and base
  elements, event attributes, `srcset`, `ping` and script links are taken out,
  and anything that loads (`src`, `background`, ...) is kept only for the
  mail's own `cid:` images, which become `data:` URLs. The policy alone would
  block the loads; the cleaning keeps them from being tried.
- The outcome: a parser failure kept in a processed record wins; otherwise a
  mail whose route has a parser is read by it in memory, processed or not, as
  `--check-parser` does. Other mails say `processed`, `not processed` or `not
  unpacked`. The stage (not unpacked, unpacked, labelled, processed) is a
  column of its own.
- Order numbers for grouping: Amazon's `123-1234567-1234567` anywhere, and a
  number after "order", "Bestellung" or "Bestellnummer" followed by "#", ":",
  "no." and the like, in the subject, the text aide extracted and the record's
  text.
- A mail is listed if any of the three places has it. Only names of letters,
  digits, `-` and `_` count as ids, so an id is safe in a path and an address.
- `unpack` was split so the same code takes a mail apart in memory
  (`unpack::read`) and on disk; parsers got `read_text` for text in memory.

## 2026-12-02: the Amazon.de route takes only "Ordered:" subjects (AD-ORDERED)

User: "I was including too many emails from amazon. I should only pick those whose
subject starts with "Ordered"." The Gmail label now holds 88 Amazon.de mails, all
"Ordered: ...". The route's subject list becomes `["Ordered:"]`; other Amazon.de
subjects get the default path and the "known sender, unknown subject" warning.
GOG and Steam routes stay as they are.
- (later, 2026-12-02) Live run on the user's mail after #794: the 88 Amazon.de
  "Ordered:" mails were written by the parser, the other 19 by Sonnet. User: "I think
  I'm happy with this, even those with the mismatch cost total are the best we can get."
