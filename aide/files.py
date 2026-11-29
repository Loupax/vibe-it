"""Shared by the Aide scripts: where things live and how they are written."""

import os
from pathlib import Path


class AideError(Exception):
    pass


def _xdg(variable, fallback):
    return Path(os.environ.get(variable) or Path.home() / fallback) / "aide"


def config_dir():
    return _xdg("XDG_CONFIG_HOME", ".config")


def raw_dir():
    return _xdg("XDG_CACHE_HOME", ".cache") / "raw"


def work_dir():
    return _xdg("XDG_CACHE_HOME", ".cache") / "work"


def records_dir():
    data = os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share"
    return Path(data) / "aide" / "records"


def save(path, content):
    """Write whole or not at all, readable by the owner only."""
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    partial = path.with_suffix(".part")
    fd = os.open(partial, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "wb") as f:
        f.write(content)
        f.flush()
        os.fsync(f.fileno())
    partial.replace(path)
