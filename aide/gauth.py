"""Google OAuth for an installed app: browser approval once, then a stored
refresh token. Loopback redirect with PKCE, read-only mail access."""

import base64
import hashlib
import json
import secrets
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import webbrowser
from http.server import BaseHTTPRequestHandler, HTTPServer

from files import AideError, config_dir, save

AUTH_URL = "https://accounts.google.com/o/oauth2/v2/auth"
TOKEN_URL = "https://oauth2.googleapis.com/token"
SCOPE = "https://www.googleapis.com/auth/gmail.readonly"
TIMEOUT = 60
APPROVAL_TIMEOUT = 300


class Rejected(AideError):
    """The stored refresh token no longer works."""


def read_client(path):
    try:
        client = json.loads(path.read_text())["installed"]
        return {k: client[k] for k in ("client_id", "client_secret")}
    except OSError as e:
        raise AideError(f"cannot read the OAuth client: {e}; see README.md")
    except (ValueError, KeyError, TypeError):
        raise AideError(f"{path} is not a 'Desktop app' OAuth client file")


def post_token(fields):
    data = urllib.parse.urlencode(fields).encode()
    try:
        with urllib.request.urlopen(TOKEN_URL, data, timeout=TIMEOUT) as r:
            return json.load(r)
    except urllib.error.HTTPError as e:
        body = e.read().decode(errors="replace")
        kind = Rejected if "invalid_grant" in body else AideError
        raise kind(f"token request failed: {e.code} {body}")


def authorize(client, open_url=webbrowser.open, post=post_token):
    """Ask for approval in the browser; return the token response."""
    state = secrets.token_urlsafe(24)
    verifier = secrets.token_urlsafe(64)
    challenge = base64.urlsafe_b64encode(
        hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
    answer = {}

    class Callback(BaseHTTPRequestHandler):
        def do_GET(self):
            query = dict(urllib.parse.parse_qsl(
                urllib.parse.urlsplit(self.path).query))
            # Anything without our state is not Google's redirect.
            ours = query.get("state") == state
            if ours:
                answer.update(query)
            self.send_response(200 if ours else 404)
            self.send_header("Content-Type", "text/plain; charset=utf-8")
            self.end_headers()
            if ours:
                self.wfile.write(b"Done. You can return to the terminal.\n")

        def log_message(self, *args):
            pass

    with HTTPServer(("127.0.0.1", 0), Callback) as server:
        redirect = f"http://127.0.0.1:{server.server_port}"
        url = AUTH_URL + "?" + urllib.parse.urlencode({
            "client_id": client["client_id"], "redirect_uri": redirect,
            "response_type": "code", "scope": SCOPE, "state": state,
            "code_challenge": challenge, "code_challenge_method": "S256",
            "access_type": "offline", "prompt": "consent",
        })
        print(f"Approve access in the browser:\n\n  {url}\n", file=sys.stderr)
        open_url(url)
        server.timeout = 1
        deadline = time.monotonic() + APPROVAL_TIMEOUT
        while not answer:
            if time.monotonic() > deadline:
                raise AideError("no approval received; run again")
            server.handle_request()
    if "code" not in answer:
        raise AideError(f"approval refused: {answer.get('error', 'no code')}")
    return post({**client, "grant_type": "authorization_code",
                 "code": answer["code"], "code_verifier": verifier,
                 "redirect_uri": redirect})


def access_token(directory=None, interactive=None, post=post_token,
                 approve=authorize):
    directory = directory or config_dir()
    if interactive is None:
        interactive = sys.stdin.isatty()
    client = read_client(directory / "client.json")
    token_file = directory / "token.json"
    if token_file.exists():
        try:
            refresh = json.loads(token_file.read_text())["refresh_token"]
            return post({**client, "grant_type": "refresh_token",
                         "refresh_token": refresh})["access_token"]
        except (ValueError, KeyError, TypeError):
            raise AideError(f"{token_file} is damaged; delete it and run again")
        except Rejected:
            if not interactive:
                raise
    # Without a terminal (cron) nobody is there to approve.
    if not interactive:
        raise AideError("not authorized yet; run once from a terminal")
    answer = approve(client)
    if "refresh_token" not in answer:
        raise AideError("Google returned no refresh token")
    save(token_file, json.dumps(
        {"refresh_token": answer["refresh_token"]}).encode())
    return answer["access_token"]
