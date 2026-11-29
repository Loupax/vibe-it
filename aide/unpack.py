#!/usr/bin/env python3
"""Split one .eml into its text, its attachments and its metadata.

OUT/message.txt    the body as plain text
OUT/metadata.json  headers, and the list of attachments
OUT/NN-name        each image or other attached file, byte for byte
"""

import argparse
import email
import email.policy
import email.utils
import json
import re
import shutil
import sys
import tempfile
from html.parser import HTMLParser
from pathlib import Path

from files import AideError, save, work_dir


_CURRENCY = r"(?:[€$£]|\b(?:EUR|USD|GBP)\b)"
AMOUNT = re.compile(rf"{_CURRENCY}\s?\d|\d(?:,--)?\s?{_CURRENCY}")


class _Text(HTMLParser):
    BREAKS = {"br", "p", "div", "li", "tr", "h1", "h2", "h3", "h4", "table"}
    HIDDEN = {"head", "script", "style", "title"}

    def __init__(self):
        super().__init__()
        self.chunks = []
        self.hidden = 0

    def handle_starttag(self, tag, attrs):
        if tag in self.HIDDEN:
            self.hidden += 1
        elif tag in self.BREAKS:
            self.chunks.append("\n")
        elif tag in ("td", "th"):
            self.chunks.append(" ")

    def handle_endtag(self, tag):
        if tag in self.HIDDEN:
            self.hidden = max(0, self.hidden - 1)
        elif tag in self.BREAKS:
            self.chunks.append("\n")

    def handle_data(self, data):
        if not self.hidden:
            self.chunks.append(re.sub(r"\s+", " ", data))


def html_to_text(html):
    parser = _Text()
    parser.feed(html)
    parser.close()
    lines = (line.strip() for line in "".join(parser.chunks).split("\n"))
    return "\n".join(line for line in lines if line)


def decoded(part):
    try:
        return part.get_content()
    except (LookupError, ValueError):  # unknown or wrong charset
        return part.get_payload(decode=True).decode("utf-8", "replace")


def split(part, texts, attachments):
    """Sort the leaves of a MIME tree into body text and attached files."""
    kind = part.get_content_type()
    attached = part.get_content_disposition() == "attachment"
    if part.get_content_maintype() == "multipart":
        children = list(part.iter_parts())
        if kind != "multipart/alternative":
            for child in children:
                split(child, texts, attachments)
            return
        # Versions of one body: keep one text, but keep every file found in
        # any of them.
        children.sort(key=lambda c: c.get_content_type() != "text/plain")
        versions = []
        for child in children:
            found = []
            split(child, found, attachments)
            if any(t.strip() for t in found):
                versions.append(found)
        if versions:
            # Plain text comes first, as HTML can garble prices and shorten
            # names. But some shops leave the prices out of it.
            priced = [v for v in versions if any(map(AMOUNT.search, v))]
            texts.extend((priced or versions)[0])
    elif kind in ("text/plain", "text/html") and not attached:
        text = decoded(part)
        texts.append(html_to_text(text) if kind == "text/html" else text)
    elif part.get_content_maintype() == "message":
        inner = b"".join(m.as_bytes() for m in part.get_payload())
        attachments.append((part, inner))
    else:
        attachments.append((part, part.get_payload(decode=True) or b""))


def file_name(number, part):
    """A safe local name: the sender chose the original one."""
    original = part.get_filename() or ""
    safe = re.sub(r"[^\w.-]+", "_", re.split(r"[/\\]", original)[-1])
    if not safe.strip("._"):
        safe = "attachment." + (part.get_content_subtype() or "bin")
        safe = re.sub(r"[^\w.-]+", "_", safe)
    # Shorten from the front, which keeps the extension. 200 bytes at most.
    while len(safe.encode()) > 200:
        safe = safe[1:]
    return f"{number:02d}-{safe}"


def header(message, name):
    value = message[name]
    return None if value is None else str(value)


def iso_date(value):
    try:
        return email.utils.parsedate_to_datetime(value).isoformat()
    except (TypeError, ValueError):
        return None


def unpack(source, out):
    """Write the parts of the mail in source to the directory out."""
    message = email.message_from_bytes(
        source.read_bytes(), policy=email.policy.default)
    if not message.keys():
        raise AideError(f"{source} is not a mail")
    # Replace only what an earlier run made.
    if out.exists() and not (out / "metadata.json").is_file():
        if not out.is_dir() or any(out.iterdir()):
            raise AideError(f"{out} exists and was not made by unpack")

    texts, attachments = [], []
    split(message, texts, attachments)
    metadata = {
        "id": source.stem,
        "date": iso_date(header(message, "Date")),
        "from": header(message, "From"),
        "to": header(message, "To"),
        "subject": header(message, "Subject"),
        "message_id": header(message, "Message-ID"),
        "attachments": [],
    }
    out.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    # Build beside the target, so a failed run leaves no half result.
    building = Path(tempfile.mkdtemp(dir=out.parent, prefix=".unpack-"))
    try:
        for number, (part, content) in enumerate(attachments, 1):
            name = file_name(number, part)
            save(building / name, content)
            metadata["attachments"].append({
                "file": name, "original_name": part.get_filename(),
                "type": part.get_content_type(), "bytes": len(content),
            })
        text = "\n\n".join(t.strip() for t in texts if t.strip())
        text = text.replace("\r\n", "\n")
        save(building / "message.txt",
             (text + "\n" if text else "").encode(errors="replace"))
        save(building / "metadata.json", (json.dumps(
            metadata, indent=2, ensure_ascii=False) + "\n"
        ).encode(errors="replace"))
        if out.exists():
            shutil.rmtree(out)
        building.rename(out)
    finally:
        shutil.rmtree(building, ignore_errors=True)
    return metadata


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("eml", type=Path)
    parser.add_argument("out", type=Path, nargs="?",
                        help=f"output directory (default: {work_dir()}/<name>)")
    args = parser.parse_args()
    out = args.out or work_dir() / args.eml.stem
    try:
        unpack(args.eml, out)
    except (AideError, OSError) as e:
        sys.exit(f"aide: {e}")
    print(out)


if __name__ == "__main__":
    main()
