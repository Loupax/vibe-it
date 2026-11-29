# Aide

A personal assistant fed by mail: send yourself a photo or a note, label it
"Note to self", and ask questions about it later.

## Bird's-eye view

```
Gmail (label "Note to self")
  │  fetch.py      download            online: Gmail API, read-only
  ▼
~/.cache/aide/raw/<id>.eml             the mail, untouched
  │  unpack.py     split into parts    offline
  ▼
~/.cache/aide/work/<id>/               text, attachments, metadata
  │  process.py    classify + extract  online: Claude API
  ▼
~/.local/share/aide/records/<id>.txt   one plain-text record per mail
  │
  ▼
a Claude session                       you ask questions
```

Each step only reads what the one before it saved, so any step can be rerun or
replaced on its own.

## Where the important parts happen

### Downloading: `fetch.py`

- `fetch()` lists every mail under the label and saves those it does not have.
  The file name is Gmail's message id, so an existing file means "skip".
- `gauth.py` signs in: approval in the browser once, then a stored token.
- It never changes the mailbox and never deletes local files.

### Classifying and processing: `process.py`

Both happen in **one model call per mail**.

| What | Where |
|---|---|
| the labels (`food`, `receipt`, `notes`) | `LABELS` |
| what a record contains, and the rules (dates, groceries, brevity) | `INSTRUCTIONS` |
| the shape of the model's answer | `SCHEMA` |
| what is sent to the model | `request()` |
| the model used | `routes.toml`, otherwise `MODEL`; or `--model` |
| the layout of a record | `record()` |

A mail that already has a record is skipped.

### Supporting parts

| File | Does |
|---|---|
| `unpack.py` | splits a mail into `message.txt`, `metadata.json` and its attachments, byte for byte |
| `routes.py` | picks a sender's model or script from `routes.toml` |
| `images.py` | turns photos upright and downscales them before they are sent |
| `claude.py` | `send()`, the only code that talks to a model |
| `files.py` | where things live, and how files are written (whole or not at all, owner only) |

## Setup (once)

Needs Python 3 (standard library only), `ffmpeg`, and Anthropic's `ant` CLI (or
an API key).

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

    ./fetch.py
    for f in ~/.cache/aide/raw/*.eml; do ./unpack.py "$f"; done
    ./process.py

Then ask questions:

    cd ~/.local/share/aide/records && claude

- The first `fetch.py` opens the browser to approve **read-only** mail access and
  keeps the token in `~/.config/aide/token.json`. Delete that file to sign in
  again; revoke access at <https://myaccount.google.com/permissions>.
- The loop unpacks every mail again, replacing earlier output. That is harmless.
- `process.py [folder ...]` handles only those folders. `--force` replaces
  existing records, **including any edits you made**. `--records DIR` writes
  elsewhere, which is handy for comparing models.

### Choosing a model per sender

`routes.toml` gives the mails of a sender to another model, or to a script:

    [[route]]
    from = "noreply@steampowered.com"   # or "@domain" for everyone there
    model = "claude-haiku-5-5"          # or: script = "scripts/shop.py"

- Steam and Amazon.de order mails go to Haiku. Everything else uses the default.
- If a route fails (an error, or an unusable answer), the default model handles
  the mail and `process.py` says so. A wrong but well-formed answer is not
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
   else needs a second version of `claude.send()`, and `request()` and `parse()`
   adapted, since all three speak the Claude API.
3. **Use local AI wherever possible**, since the raw mails are kept and can be
   reprocessed at any time.

## Test

    python3 -m unittest
