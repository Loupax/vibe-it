#!/usr/bin/env python3
"""Download every mail under one Gmail label, raw, into the cache folder.

Read-only on the mailbox. Already downloaded mails are skipped.
"""

import argparse
import base64
import json
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

import gauth
from files import AideError, raw_dir, save

API = "https://gmail.googleapis.com/gmail/v1/users/me/"
DEFAULT_LABEL = "Note to self"


def gmail(token):
    """Return get(path, **parameters) -> decoded JSON."""
    def get(path, **parameters):
        url = API + path + "?" + urllib.parse.urlencode(parameters)
        request = urllib.request.Request(
            url, headers={"Authorization": f"Bearer {token}"})
        try:
            with urllib.request.urlopen(request, timeout=gauth.TIMEOUT) as r:
                return json.load(r)
        except urllib.error.HTTPError as e:
            body = e.read().decode(errors="replace")
            raise AideError(f"Gmail {path}: {e.code} {body}")
    return get


def label_id(get, name):
    for label in get("labels").get("labels", []):
        if label["name"].casefold() == name.casefold():
            return label["id"]
    raise AideError(f"no label {name!r} in this account")


def message_ids(get, label):
    page = {}
    while True:
        answer = get("messages", labelIds=label, maxResults=500, **page)
        for message in answer.get("messages", []):
            yield message["id"]
        if "nextPageToken" not in answer:
            return
        page = {"pageToken": answer["nextPageToken"]}


def raw_message(get, message_id):
    data = get(f"messages/{message_id}", format="raw")["raw"]
    return base64.urlsafe_b64decode(data + "=" * (-len(data) % 4))


def fetch(get, label, directory):
    """Return (downloaded, already present)."""
    new = old = 0
    for message_id in message_ids(get, label_id(get, label)):
        path = directory / f"{message_id}.eml"
        if path.exists():
            old += 1
            continue
        save(path, raw_message(get, message_id))
        print(path)
        new += 1
    return new, old


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--label", default=DEFAULT_LABEL,
                        help="Gmail label (default: %(default)s)")
    parser.add_argument("--dir", type=Path, default=raw_dir(),
                        help="where to store the mails (default: %(default)s)")
    args = parser.parse_args()
    try:
        get = gmail(gauth.access_token())
        new, old = fetch(get, args.label, args.dir)
    except (AideError, OSError) as e:
        sys.exit(f"aide: {e}")
    except KeyboardInterrupt:
        sys.exit(130)
    print(f"{new} downloaded, {old} already present", file=sys.stderr)


if __name__ == "__main__":
    main()
