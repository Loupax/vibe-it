import base64
import json
import stat
import tempfile
import threading
import unittest
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

import fetch
import gauth
from files import AideError


class Temp(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)


class FakeGmail:
    """Answers in the shapes the Gmail API returns, one mail per page."""

    def __init__(self, mails):
        self.mails = mails  # id -> content
        self.downloads = 0

    def __call__(self, path, **parameters):
        if path == "labels":
            return {"labels": [{"id": "Label_1", "name": "Note to self"}]}
        if path == "messages":
            assert parameters["labelIds"] == "Label_1"
            ids = list(self.mails)
            at = int(parameters.get("pageToken", 0))
            answer = {"messages": [{"id": i} for i in ids[at:at + 1]]}
            if at + 1 < len(ids):
                answer["nextPageToken"] = str(at + 1)
            return answer if ids else {}
        assert parameters == {"format": "raw"}
        self.downloads += 1
        content = self.mails[path.removeprefix("messages/")]
        return {"raw": base64.urlsafe_b64encode(content).decode().rstrip("=")}


class FetchTest(Temp):
    def setUp(self):
        super().setUp()
        self.dir = self.tmp / "raw"
        self.raw = b"Subject: x\r\n\r\n\xff\x00 bytes\r\n"
        self.api = FakeGmail({"1a": self.raw, "2b": b"second"})

    def test_stores_exact_bytes_privately_across_pages(self):
        self.assertEqual(fetch.fetch(self.api, "note to self", self.dir), (2, 0))
        path = self.dir / "1a.eml"
        self.assertEqual(path.read_bytes(), self.raw)
        self.assertEqual((self.dir / "2b.eml").read_bytes(), b"second")
        self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)

    def test_second_run_downloads_nothing(self):
        fetch.fetch(self.api, "Note to self", self.dir)
        self.assertEqual(fetch.fetch(self.api, "Note to self", self.dir), (0, 2))
        self.assertEqual(self.api.downloads, 2)

    def test_empty_label(self):
        api = FakeGmail({})
        self.assertEqual(fetch.fetch(api, "Note to self", self.dir), (0, 0))

    def test_unknown_label(self):
        with self.assertRaises(AideError):
            fetch.fetch(self.api, "nope", self.dir)


CLIENT = {"client_id": "id", "client_secret": "secret"}


def browser(**reply):
    """Play Google: redirect back to the local server with this reply."""
    def open_url(url):
        query = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(url).query))

        def visit():
            base = query["redirect_uri"] + "/?"
            try:  # a stray request must be ignored
                urllib.request.urlopen(base + "state=wrong&code=evil", timeout=5)
            except urllib.error.HTTPError as e:
                e.close()
            urllib.request.urlopen(base + urllib.parse.urlencode(
                {"state": query["state"], **reply}), timeout=5).close()
        threading.Thread(target=visit, daemon=True).start()
    return open_url


class AuthTest(Temp):
    def setUp(self):
        super().setUp()
        (self.tmp / "client.json").write_text(json.dumps({"installed": CLIENT}))

    def test_authorize_uses_only_the_matching_redirect(self):
        sent = {}
        gauth.authorize(CLIENT, browser(code="good"),
                        lambda fields: sent.update(fields) or {})
        self.assertEqual(sent["code"], "good")
        self.assertTrue(sent["code_verifier"])

    def test_authorize_refused(self):
        with self.assertRaises(AideError):
            gauth.authorize(CLIENT, browser(error="access_denied"), dict)

    def test_first_run_stores_token_then_refreshes(self):
        token = gauth.access_token(
            self.tmp, True,
            approve=lambda c: {"access_token": "a1", "refresh_token": "r"})
        self.assertEqual(token, "a1")
        mode = (self.tmp / "token.json").stat().st_mode
        self.assertEqual(stat.S_IMODE(mode), 0o600)
        token = gauth.access_token(
            self.tmp, False,
            post=lambda f: {"access_token": "a2-" + f["refresh_token"]})
        self.assertEqual(token, "a2-r")

    def test_no_approval_without_a_terminal(self):
        with self.assertRaises(AideError):
            gauth.access_token(self.tmp, False, approve=self.fail)

    def test_revoked_token_asks_again_only_with_a_terminal(self):
        (self.tmp / "token.json").write_text('{"refresh_token": "old"}')

        def revoked(fields):
            raise gauth.Rejected("invalid_grant")
        with self.assertRaises(gauth.Rejected):
            gauth.access_token(self.tmp, False, revoked, self.fail)
        token = gauth.access_token(
            self.tmp, True, revoked,
            lambda c: {"access_token": "new", "refresh_token": "r2"})
        self.assertEqual(token, "new")


if __name__ == "__main__":
    unittest.main()
