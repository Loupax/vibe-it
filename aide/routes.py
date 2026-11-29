"""Which model or script handles the mails of a sender: routes.toml."""

import email.utils
import json
import subprocess
import tomllib
from pathlib import Path

from files import AideError

DEFAULT = Path(__file__).resolve().parent / "routes.toml"
SCRIPT_TIMEOUT = 60


def load(path):
    """Return the routes in path. A script path becomes absolute."""
    try:
        routes = tomllib.loads(path.read_text()).get("route", [])
    except (OSError, ValueError) as e:
        raise AideError(f"cannot read {path}: {e}")
    if not isinstance(routes, list):
        raise AideError(f"{path}: write each route as [[route]]")
    for route in routes:
        # A misspelt key must not quietly change what a route does.
        if (not isinstance(route, dict)
                or set(route) not in ({"from", "model"}, {"from", "script"})
                or not all(isinstance(v, str) and v for v in route.values())):
            raise AideError(
                f"{path}: a route needs from, and model or script: {route}")
        if "script" in route:
            route["script"] = str(path.resolve().parent / route["script"])
    return routes


def match(routes, sender):
    """Return the first route for a From header, or None."""
    address = email.utils.parseaddr(sender or "")[1].lower()
    for route in routes:
        wanted = route["from"].lower()
        if address == wanted or (
                wanted.startswith("@") and address.endswith(wanted)):
            return route
    return None


def run_script(script, folder):
    """Run script on an unpacked mail; return the JSON it prints."""
    try:
        result = subprocess.run(
            [script, str(folder.resolve())], capture_output=True,
            timeout=SCRIPT_TIMEOUT)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise AideError(f"cannot run {script}: {e}")
    if result.returncode:
        raise AideError(
            f"{script} failed ({result.returncode}): "
            + result.stderr.decode(errors="replace").strip())
    try:
        return json.loads(result.stdout)
    except ValueError as e:
        raise AideError(f"{script} printed no JSON: {e}")
