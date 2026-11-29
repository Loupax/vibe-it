"""One request to the Claude API, with ANTHROPIC_API_KEY if set, otherwise
with the login made by `ant auth login`."""

import json
import os
import subprocess
import urllib.error
import urllib.request

from files import AideError

URL = "https://api.anthropic.com/v1/messages"
TIMEOUT = 300
FALLBACK_BETA = "server-side-fallback-2026-07-01"


def auth_headers():
    key = os.environ.get("ANTHROPIC_API_KEY")
    if key:
        return {"x-api-key": key}
    try:
        # ant renews the short-lived token itself.
        result = subprocess.run(
            ["ant", "auth", "print-credentials", "--access-token"],
            capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise AideError(f"cannot run ant: {e}")
    token = result.stdout.strip()
    if result.returncode or not token:
        raise AideError("not signed in; run `ant auth login`. "
                        + result.stderr.strip())
    return {"authorization": f"Bearer {token}",
            "anthropic-beta": "oauth-2025-04-20"}


def send(body):
    headers = {"content-type": "application/json",
               "anthropic-version": "2026-10-21", **auth_headers()}
    if "fallbacks" in body:
        betas = [headers.get("anthropic-beta"), FALLBACK_BETA]
        headers["anthropic-beta"] = ",".join(b for b in betas if b)
    request = urllib.request.Request(URL, json.dumps(body).encode(), headers)
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT) as response:
            return json.load(response)
    except urllib.error.HTTPError as e:
        detail = e.read().decode(errors="replace")
        raise AideError(f"Claude API: {e.code} {detail}")
