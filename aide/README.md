# Aide

A personal assistant fed by mail: send yourself a photo or a note, label it
"Note to self", and ask questions about it later.

## Bird's-eye view

```
Gmail (label "Note to self")
  │  aide fetch    download            online: Gmail API, read-only
  ▼
~/.cache/aide/raw/<thread>/<msg>.eml   each mail of a thread, untouched
  │  aide unpack   split into parts    offline
  ▼
~/.cache/aide/work/<root msg>/         one thread: text, attachments, metadata
  │  aide process  classify + extract  online: Claude API
  ▼
~/.local/share/aide/records/<root>.txt  one plain-text record per thread
  │
  ▼
a Claude session                       you ask questions
```

Each step only reads what the one before it saved, so any step can be rerun or
replaced on its own.

## Where the important parts happen

### Downloading: `src/fetch.rs`

- `fetch()` lists every thread that has the label and saves the mails of each
  thread it does not have, **replies without the label included** (not drafts,
  trash or spam). A mail is `raw/<thread id>/<message id>.eml`, so an existing
  file means "skip". A mail saved flat (`raw/<message id>.eml`, from before
  threads) is moved into its thread folder, not downloaded again.
- Only `fetch` knows Gmail's thread ids. The folders under `raw/` are the
  boundary: a fetcher for another provider can write the same layout.
- `src/gauth.rs` signs in: approval in the browser once, then a stored token.
- It never changes the mailbox and never deletes local files.

### Classifying and processing: `src/process.rs`

Both happen in **one model call per mail**.

| What | Where |
|---|---|
| the labels (`food`, `receipt`, `notes`) | `Label` |
| what a record contains, and the rules (dates, groceries, brevity) | `src/instructions.txt` |
| the shape of the model's answer | `schema()` and `Answer` |
| what is sent to the model | `request()` |
| the model used | `routes.toml`, otherwise `MODEL`; or `--model` |
| the layout of a record | `record()` |

A mail that already has a record is skipped.

### Supporting parts

| File | Does |
|---|---|
| `src/main.rs` | the command line; calls into the modules below |
| `src/unpack.rs` | turns a thread (a folder of mails) into one folder: `message.txt`, `metadata.json` and the attachments of all its mails, byte for byte |
| `src/routes.rs` | picks a sender's model or script from `routes.toml` |
| `src/images.rs` | turns photos upright and downscales them before they are sent |
| `src/claude.rs` | `send()`, the only code that talks to a model |
| `src/files.rs` | where things live, how files are written (whole or not at all, owner only), and how other programs are run |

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
| `src/claude.rs` | one HTTP request from start to end |
| `src/fetch.rs` | structs for JSON, passing a function so tests can fake the network |
| `src/process.rs` | traits derived for types, `dyn Fn`, falling back on an error |
| `src/gauth.rs` | a custom error type, a tiny web server, closures |
| `src/unpack.rs` | recursion over a tree, borrowing and lifetimes (`'a`), `Cow` |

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
    aide process

Then ask questions:

    cd ~/.local/share/aide/records && claude

- The first `aide fetch` opens the browser to approve **read-only** mail access and
  keeps the token in `~/.config/aide/token.json`. Delete that file to sign in
  again; revoke access at <https://myaccount.google.com/permissions>.
- `aide unpack [file.eml | thread folder ...]` handles only those. Threads already
  unpacked are skipped; `--force` replaces them. `--work DIR` writes elsewhere.
- `aide process [folder ...]` handles only those folders. `--force` replaces
  existing records, **including any edits you made**. `--records DIR` writes
  elsewhere, which is handy for comparing models.

**Threads.** A thread is one unit: `aide unpack` makes one work folder from it,
named after its oldest mail, and `aide process` makes one record. With several
mails, `message.txt` lists them oldest first, with the text a reply quotes left
out, and the model is told that later mails correct earlier ones. So to correct
a record, reply to the mail in Gmail (the reply needs no label), then run
`aide fetch`, `aide unpack` (a thread with a new mail is unpacked again) and
`aide process --force work/<root>`. `process` skips a folder that already has a
record, so without `--force` the correction is not picked up. aide never sends
mail and never changes the mailbox; you write the reply yourself.

To try the steps without touching your own folders:

    aide unpack --work /tmp/aide/work
    aide process --records /tmp/aide/records /tmp/aide/work/<id>

### Choosing a model per sender

`routes.toml` gives the mails of a sender to another model, or to a script. The
one in this folder is built into the program. To change routes without
rebuilding, copy it to `~/.config/aide/routes.toml`, which then replaces it:

    [[route]]
    from = "noreply@steampowered.com"   # or "@domain" for everyone there
    model = "claude-haiku-5-5"          # or: script = "scripts/shop"

- Steam and Amazon.de order mails go to Haiku. Everything else uses the default.
- If a route fails (an error, or an unusable answer), the default model handles
  the mail and `aide process` says so. A wrong but well-formed answer is not
  noticed.
- A script is run with the unpacked mail's folder as its only argument. It
  prints JSON with `labels` (a list), `event_date` (a string or null) and `text`,
  and exits with 0.
- `--model` ignores the routes. Routes apply to mails processed from then on;
  use `--force` to redo a record.

## Things to know

- **Privacy:** the text, photos and PDFs of each mail go to the Claude API, which
  costs money. Other attachments are not sent, and the record names them. A
  question session sends whatever it reads, too.
- **Dates:** a record's `date` is the one stated in the caption or a picture.
  Without one it is when the mail was sent: pictures are taken right before
  eating or right after buying.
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
