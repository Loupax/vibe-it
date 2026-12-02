# Aide

A personal assistant fed by mail: send yourself a photo or a note, label it
"Note to self", and ask questions about it later.

## Bird's-eye view

```
Gmail (label "Note to self")
  │  aide fetch    download            online: Gmail API, read-only
  ▼
~/.cache/aide/raw/<id>.eml             the mail, untouched
  │  aide unpack   split into parts    offline
  ▼
~/.cache/aide/work/<id>/               text, attachments, metadata
  │  aide label    labels by rule      offline: routes.toml
  ▼
~/.local/share/aide/records/<id>.txt   front matter, no text yet
  │  aide process  label + extract     a parser (offline), or the Claude API
  ▼
~/.local/share/aide/records/<id>.txt   front matter and text, one file per mail
  │
  ▼
a Claude session                       you ask questions
```

Each step only reads what the one before it saved, so any step can be rerun or
replaced on its own.

## Where the important parts happen

### Downloading: `src/fetch.rs`

- `fetch()` lists every mail under the label and saves those it does not have.
  The file name is Gmail's message id, so an existing file means "skip".
- `src/gauth.rs` signs in: approval in the browser once, then a stored token.
- Over Gmail's rate limit it waits and tries again, a few minutes in all.
- It never changes the mailbox and never deletes local files.

### Records: `src/record.rs`

One file per mail, TOML front matter and then the text:

    +++
    source = "1a2b3c"
    sent = "2026-11-29T12:40:00+01:00"
    subject = "Your order #12 is complete!"
    labels = ["receipt"]
    labelled_by = "rule"            # "rule", or the model that chose them
    date = "2026-11-28"             # only once processed
    processed_by = "claude-haiku-5-5"  # or "parser amazon.de"
    parser_failed = "order 1: no total"  # only if the route's parser failed
    not_processed = ["02-b.zip"]    # attachments the model never saw
    +++

    (the text)

- The labels are a fixed list in `Label` (`food`, `receipt`, `notes`). A key
  aide does not know or a label not in the list is an error when the file is
  read, so a typo in a hand edit is noticed.
- `date` is the date stated in the mail, otherwise when it was sent.
- A file is written whole or not at all.
- Records of the format before 2026-12-01 are not read. Start again with empty
  `~/.cache/aide` and `~/.local/share/aide`.

**Several attachments.** When the model is shown two or more attachments, each
becomes a part with labels and a date of its own, and the mail's `labels` is
their union (also checked when the file is read). The mail then has no `date`:

    [[part]]
    file = "01-Image_a.jpeg"
    labels = ["food"]
    date = "2026-11-29T12:40:00+01:00"   # when it was sent
    labelled_by = "claude-sonnet-5-5"

    [[part]]
    file = "02-Image_b.jpeg"
    labels = ["receipt"]
    date = "2026-11-28"                  # stated on the receipt
    labelled_by = "claude-sonnet-5-5"

The text then has a heading line `## <file>` for each part, so it can be split
again. `file` names a file in the work folder, which is a disposable cache; the
raw mail is the real source.

### Labelling by rule: `src/label.rs`

`aide label` reads each mail's sender and subject, and writes the front matter
with the labels of the matching route, or `labels = []`. It only fills empty
labels: labels set by a rule, a model or by hand stay, and so does the text. It
is safe to run again after adding a rule.

### Processing: `src/process.rs`

**One model call per mail**, or one script run, or none when a parser reads it.

| The record | Result |
|---|---|
| labels set by a rule | the route's parser, model (or script); a model is asked only for date and text |
| the route's parser fails | the route's model writes date and text; the failure is loud (below) |
| labels empty | the default model (Sonnet), asked for labels, date and text |
| the route's model fails or answers unusably | Sonnet writes date and text; the rule's labels stay |
| `processed_by` present | skipped |

| What | Where |
|---|---|
| what a record contains, and the rules (dates, groceries, brevity) | `src/instructions.txt` |
| what is asked for | `plan()` and `Ask` |
| the shape of the model's answer | `schema()`, `Whole` and `Split` |
| what is sent to the model | `request()` |
| the model used | `routes.toml`, otherwise `MODEL`; or `--model` |
| how the answer goes into the record | `fill()` |

- Without a record yet, `aide process` labels the mail first, as `aide label`
  does, so one command still works.
- A failed call leaves the file as `aide label` made it.
- When a sender has routes but none matches the subject, `aide process` says
  so, so that a changed subject format is noticed.

### Supporting parts

| File | Does |
|---|---|
| `src/main.rs` | the command line; calls into the modules below |
| `src/unpack.rs` | splits a mail into `message.txt`, `metadata.json` (with the headers that link a reply to its thread) and its attachments, byte for byte |
| `src/routes.rs` | finds the route for a sender and subject in `routes.toml` |
| `src/parsers/` | parsers built into aide: `amazon_de.rs` reads Amazon.de order mails |
| `src/images.rs` | turns photos upright and downscales them before they are sent |
| `src/claude.rs` | `send()`, the only code that talks to a model |
| `src/files.rs` | where things live, how files are written (whole or not at all, owner only), and how other programs are run |
| `src/view/` | `aide view`: the local page over the mails (below); its HTML, CSS and JavaScript are built into the program |

The instructions and `routes.toml` are built into the program, so rebuild after
changing them.

## Reading the code

Each module ends with its tests, which show how it is used. A good order, from
plain to involved:

| Read | To see |
|---|---|
| `src/main.rs` | modules, `enum` and `match`, a command line derived from types |
| `src/files.rs` | `Result` and `?`, ownership of paths and bytes, threads |
| `src/images.rs` | `Option` and `?` for parsing bytes that may be damaged |
| `src/routes.rs` | `serde` decoding TOML into types; an `enum` that carries data |
| `src/record.rs` | `serde` both ways: a struct written as TOML and read back |
| `src/label.rs` | a small command built from the modules above |
| `src/claude.rs` | one HTTP request from start to end |
| `src/fetch.rs` | structs for JSON, passing a function so tests can fake the network |
| `src/process.rs` | traits derived for types, `dyn Fn`, falling back on an error |
| `src/gauth.rs` | a custom error type, a tiny web server, closures |
| `src/unpack.rs` | recursion over a tree, borrowing and lifetimes (`'a`), `Cow` |
| `src/view/` | a small web server on `std::net`, threads sharing state with `Arc` |

`cargo doc --document-private-items --open` shows the comments as web pages.

## Setup (once)

Building needs Rust (1.88 or newer). Running needs `ffmpeg`, and Anthropic's
`ant` CLI (or an API key).

    cargo install --path .

This puts `aide` in `~/.cargo/bin`.

**For another machine,** such as a server, make a static build. It needs no
system libraries (this one needs the C library's static files to be installed):

    RUSTFLAGS="-C target-feature=+crt-static" cargo build --release \
        --target x86_64-unknown-linux-gnu --target-dir target/static

Copy `target/static/x86_64-unknown-linux-gnu/release/aide` to an x86-64 Linux
machine. The Rust libraries, HTTPS certificates, model instructions and default
routes are inside it. That machine also needs:

- `ffmpeg`
- model access: `ANTHROPIC_API_KEY`, or `ant` and its login
- mail access: `client.json` and `token.json` in `~/.config/aide`, readable by
  you only (copying them from this machine is untested)
- any route scripts, with the `routes.toml` that names them

To keep the mails and records you have, copy `~/.cache/aide` and
`~/.local/share/aide` too. Otherwise every mail is downloaded and processed
again, which costs money.

**Mail access.** In the [Google Cloud console](https://console.cloud.google.com),
signed in to the account that has the mails:

1. Create a project and enable the **Gmail API** (APIs & Services > Library).
2. Under **Google Auth Platform**, set up the app with the audience **Internal**
   (Workspace accounts). With "External" in testing mode, the approval expires
   after 7 days.
3. Under **Clients**, create a client of type **Desktop app**, download its JSON
   file and save it:

       mkdir -p ~/.config/aide
       mv ~/Downloads/client_secret_*.json ~/.config/aide/client.json
       chmod 600 ~/.config/aide/client.json

**Model access.** `ant auth login`, or set `ANTHROPIC_API_KEY`.

## Use

    aide fetch
    aide unpack
    aide label
    aide process

`aide label` is optional: `aide process` labels what has no record yet.

Then ask questions:

    cd ~/.local/share/aide/records && claude

Tell the question session that a record with front matter but no text (no
`processed_by`) is a mail not processed yet: while there are any, totals are
incomplete.

- The first `aide fetch` opens the browser to approve **read-only** mail access and
  keeps the token in `~/.config/aide/token.json`. Delete that file to sign in
  again; revoke access at <https://myaccount.google.com/permissions>.
- `aide unpack [file.eml ...]` handles only those mails. Mails already unpacked
  are skipped; `--force` replaces them. `--work DIR` writes elsewhere.
- `aide label [folder ...]` and `aide process [folder ...]` handle only those
  folders. `--records DIR` writes elsewhere, which is handy for comparing
  models.
- `aide process` skips records that have `processed_by`. `--force` redoes their
  date and text, **replacing any edits you made to the text**; the labels stay.

To try the steps without touching your own folders:

    aide unpack --work /tmp/aide/work
    aide process --records /tmp/aide/records /tmp/aide/work/<id>

### Looking through the mails: `aide view`

    aide view

prints an address such as `http://127.0.0.1:41215/<token>/` and opens it in
the browser (`--no-open` only prints it). Ctrl-C stops it. The page lists every
mail aide has, newest first: date, sender, subject, labels, `labelled_by`,
`processed_by`, how far aide got (not unpacked, unpacked, labelled, processed)
and the outcome:

- for a mail whose route has a parser: `read`, `read: total differs`, `read:
  items unknown` or `failed: <reason>`. The failure a record keeps wins;
  otherwise the parser is run on the mail in memory, as `aide process
  --check-parser` does, also for mails not processed yet;
- for the others: `processed`, `not processed` or `not unpacked`.

Filter by sender, label, handler (`processed_by`), outcome and free text (the
subject, sender, order numbers, the text aide extracted and the record's
text); sort by date; group by subject (without "Re:" and the like) or by order
number, to see the same subject or order in several mails. The filters are
kept in the address, so Back from a mail keeps them.

A mail's page shows its headers, the text aide extracted (`message.txt`), the
HTML part, its attachments by name, a link to it in Gmail, and beside it the
record: its front matter and text, as in the file.

It only reads: it unpacks nothing, writes nothing, and never calls Gmail or a
model. A mail not unpacked yet is taken apart in memory from
`~/.cache/aide/raw/<id>.eml`; a mail missing from some of the three places is
shown with what there is. `--raw`, `--work`, `--records` and `--routes` read
other folders.

What keeps it private:

- It listens on 127.0.0.1 only, on a port the system picks, and answers only
  addresses that start with the random token printed, so neither another user
  of the machine nor a web page can guess them.
- It answers only GET, and only when the browser asked for 127.0.0.1 or
  localhost with that port, so a web page cannot reach it under a name of its
  own (DNS rebinding).
- What comes from a mail is untrusted. The list puts it on the page as text
  only, and the mail's page escapes it. The HTML part is shown in a sandboxed
  frame without scripts, under a Content-Security-Policy that loads nothing
  from anywhere: no tracking pixels, no fonts, no styles from elsewhere. Images
  the mail carries itself (`cid:`) are shown; scripts, forms, frames and event
  attributes are taken out first as well. A link in the mail opens only when
  clicked.
- The pages send no referrer, so a link clicked does not reveal the address.

### Rules for known senders

`routes.toml` gives the mails of a known sender their labels, and a parser,
model or script that writes the text. The one in this folder is built into the program.
To change routes without rebuilding, copy it to `~/.config/aide/routes.toml`,
which then replaces it:

    [[route]]
    from    = "noreply@steampowered.com"             # or "@domain"
    subject = ["Thank you for your Steam purchase!"] # optional
    labels  = ["receipt"]
    model   = "claude-haiku-5-5"                     # or: script = "scripts/shop"
    process = ["headers", "body"]                    # optional

- `from` and `subject` must both match. `subject` is a list of prefixes; a
  subject matches when it starts with one of them, ignoring case and spaces at
  either end. Nothing else: no wildcards or patterns. Without `subject`, any
  subject matches. A different kind of mail from the same sender falls through
  to the default model.
- `labels` is required: the labels the mail gets.
- `process` says what the model sees: `headers` (the date and subject), `body`
  (the text of the mail) and `attachments` (each one a model can read; the
  others are still named under `not_processed`). Without it, all three. An
  empty list or another value is an error. A route can only narrow what is sent,
  so a forged sender gets at most its own mail mislabelled or left out.
- Steam and GOG order mails go to Haiku, with headers and body only. Amazon.de
  mails whose subject starts with "Ordered:" are read by a parser, with Haiku
  standing in; other Amazon.de subjects use the default. Everything else
  uses the default.
- If a route fails (an error, or an unusable answer), the default model writes
  the text, the rule's labels stay, and `aide process` says so. For a model
  route it sees no more than the route allows. A wrong but well-formed answer
  is not noticed.
- A script is run with the unpacked mail's folder as its only argument and
  ignores `process`. It prints JSON with `event_date` (a string or null) and
  `text`, and exits with 0. The labels come from the route.
- `--model` ignores the routes; labels already in a record still count. Routes
  apply to mails processed from then on; use `--force` to redo a record.

**Parsers.** `parser = "amazon.de"` on a route with a `model` has code built
into aide read the mail, with no model and no cost. The model is the stand-in:

1. the parser reads `message.txt`, the text `aide unpack` made;
2. if it fails, the route's model, seeing what `process` allows;
3. if that fails too, Sonnet, seeing the same.

A failure never sends more of the mail than the route allows. An unknown
parser name, or a parser on a route without a model, is an error when the
routes are read.

A parser reads what the mail has, or fails: the order number(s), a total and
the currency, every item listed with its price, and figures that agree with
each other. The text it writes has the vendor, the order date if the mail
states one (then also the record's `date`), each order number with its items,
one per line with the price ("3 at 2.00 EUR each: 6.00 EUR" with a quantity),
every figure the mail shows (item subtotal, shipping, discounts, subtotal
before VAT, VAT), the total, and the payment method if stated. With several
orders in a mail, each item is put under its own order's number.

Two gaps in a mail itself are read and said in the text, not failed, since a
model reading the same mail would not know more either:

- **total differs:** the total is not what the items, shipping and discounts
  shown add up to (Amazon leaves out a coupon or the shipping at times). That
  order's total line reads `Total 18.81 EUR differs from the items (19.80 EUR)
  by -0.99 EUR; the mail does not say why`.
- **items unknown:** an order summary with figures only. It stays a
  `receipt`, with every figure it shows, and the text says `Items: unknown`
  where the items would be. Nothing is taken from the subject.

A failure means the parser does not understand the mail: no order number, no
total, a layout it does not know, orders it cannot pair with their items, an
amount it cannot read, or figures that contradict each other. The reason
quotes nothing from the mail. A failure is loud, also when the stand-in
succeeds:

- a line on stderr naming the mail and the reason,
- `parser_failed = "<reason>"` in the record (gone once a parser reads it),
- under each record written, the line naming what wrote it, such as
  `by parser amazon.de, no model`, `by parser amazon.de (total differs), no
  model` or `by claude-haiku-5-5 (parser amazon.de failed: <reason>): ...
  tokens`,
- a count at the end of the run, which also counts each kind of gap, and
- the exit status: 1 if a mail could not be processed, 2 if a parser failed,
  3 for both. Gaps do not change it.

To see how a parser does on the mails you have, without a model or writing
anything:

    aide process --check-parser

prints `<id>: read`, `<id>: read: total differs`, `<id>: read: items
unknown` or `<id>: failed: <reason>` for each unpacked mail whose route has a
parser, counts each at the end, and exits with 2 if any failed.

The Amazon.de parser knows two layouts, described at the top of
`src/parsers/amazon_de.rs`; every place that knows them is marked `LAYOUT:`.

## Things to know

- **Privacy:** the text, photos and PDFs of each mail go to the Claude API, which
  costs money, unless a route's `process` leaves some out. Other attachments are
  not sent, and the record names them. A question session sends whatever it
  reads, too.
- **Dates:** a record's (or a part's) `date` is the one stated in the caption or
  a picture. Without one it is when the mail was sent: pictures are taken right
  before eating or right after buying.
- **Estimates:** nutrition figures marked "estimated" are rough and vary between
  runs.
- **Safety fallback:** if a safety filter declines a mail, the default model lets
  the API try another one; the record names the model that answered.
- **Backups:** `~/.cache` is treated as disposable by some cleanup tools. A mail
  deleted from Gmail cannot be fetched again, and the records are not versioned.

## Next steps

Nothing below is built yet. The work list is [TODO.txt](TODO.txt); request a
feature with a GitHub issue titled "aide: ..." and labelled `ready`. The
repository is public, so keep personal data out of issues.

1. **Run it centrally**, perhaps on a home "brick" server. To sort out:
   - one command for the three steps, run on a schedule
   - mail sign-in without a browser there: probably by copying `client.json` and
     `token.json` from this machine (untested)
   - model sign-in that lasts unattended: an API key rather than `ant`'s login
   - durable places for the raw mails and records, with backups
   - a way to ask questions from other devices
2. **Swap models and compare.** `--model` covers other Claude models. Anything
   else needs a second version of `claude::send()`, and `request()` and `parse()`
   adapted, since all three speak the Claude API.
3. **Use local AI wherever possible**, since the raw mails are kept and can be
   reprocessed at any time.

## Test

    cargo test
