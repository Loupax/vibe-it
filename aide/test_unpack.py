import json
import stat
import unittest
from email.message import EmailMessage

import unpack
from files import AideError
from test_fetch import Temp


class UnpackTest(Temp):
    def run_on(self, message):
        self.eml = self.tmp / "1a.eml"
        self.eml.write_bytes(message.as_bytes())
        self.out = self.tmp / "work" / "1a"
        return unpack.unpack(self.eml, self.out)

    def mail(self):
        message = EmailMessage()
        message["Subject"] = "Καφές"
        message["Date"] = "Sun, 29 Nov 2026 17:22:46 +0100"
        return message

    def text(self):
        return (self.out / "message.txt").read_text()

    def test_phone_mail_with_inline_photo(self):
        message = self.mail()
        message.set_content("Croissant με παστράμι\n")
        message.add_alternative("<div>Croissant</div>", subtype="html")
        message.add_attachment(b"\xff\xd8jpeg", maintype="image",
                               subtype="jpeg", filename="IMG_1.jpeg",
                               disposition="inline")
        data = self.run_on(message)
        self.assertEqual(self.text(), "Croissant με παστράμι\n")
        self.assertEqual(data["subject"], "Καφές")
        self.assertEqual(data["date"], "2026-11-29T17:22:46+01:00")
        self.assertEqual(data["attachments"][0]["file"], "01-IMG_1.jpeg")
        self.assertEqual((self.out / "01-IMG_1.jpeg").read_bytes(),
                         b"\xff\xd8jpeg")
        self.assertEqual(
            json.loads((self.out / "metadata.json").read_text()), data)
        self.assertEqual(stat.S_IMODE(self.out.stat().st_mode), 0o700)

    def test_html_only_body(self):
        message = self.mail()
        message.set_content(
            "<html><head><style>p{}</style></head><body><p>Total:\n 5 &euro;"
            "</p><table><tr><td>a</td><td>b</td></tr></table></body></html>",
            subtype="html")
        self.run_on(message)
        self.assertEqual(self.text(), "Total: 5 €\na b\n")

    def both(self, plain, html):
        message = self.mail()
        message.set_content(plain)
        message.add_alternative(html, subtype="html")
        self.run_on(message)
        return self.text()

    def test_plain_is_preferred(self):
        self.assertEqual(
            self.both("Total 5.80 EUR\n", "<p>Total \u20ac5<sup>80</sup></p>"),
            "Total 5.80 EUR\n")

    def test_html_with_the_prices_beats_plain_without(self):
        for price in ("5 &euro;", "549,--&euro;", "$ 5.00", "EUR 5"):
            text = self.both("See order 12 online.\n", f"<p>Total: {price}</p>")
            self.assertTrue(text.startswith("Total:"), price)

    def test_html_without_text_falls_back_to_plain(self):
        self.assertEqual(
            self.both("only here\n", "<div><img src='x'></div>"),
            "only here\n")

    def test_empty_plain_falls_back_to_html(self):
        message = self.mail()
        message.set_content("\n")
        message.add_alternative("<p>only here</p>", subtype="html")
        self.run_on(message)
        self.assertEqual(self.text(), "only here\n")

    def test_keeps_other_files_and_ignores_sender_paths(self):
        message = self.mail()
        message.set_content("bill")
        for name in ("../../etc/passwd", "metadata.json", "α" * 300 + ".pdf"):
            message.add_attachment(b"x", maintype="application",
                                   subtype="pdf", filename=name)
        message.add_attachment("notes", filename="n.txt")
        names = [a["file"] for a in self.run_on(message)["attachments"]]
        self.assertEqual(names[:2], ["01-passwd", "02-metadata.json"])
        self.assertTrue(names[2].endswith(".pdf"))
        self.assertEqual(self.text(), "bill\n")
        self.assertEqual({p.name for p in self.out.iterdir()},
                         {*names, "message.txt", "metadata.json"})

    def test_rerun_replaces_earlier_output(self):
        message = self.mail()
        message.set_content("a")
        self.run_on(message)
        (self.out / "stale").write_text("old")
        unpack.unpack(self.eml, self.out)
        self.assertFalse((self.out / "stale").exists())
        self.assertEqual(list(self.out.parent.iterdir()), [self.out])

    def test_never_deletes_a_foreign_directory(self):
        eml = self.tmp / "1a.eml"
        eml.write_bytes(self.mail().as_bytes())
        (self.tmp / "mine").mkdir()
        (self.tmp / "mine" / "keep").write_text("x")
        with self.assertRaises(AideError):
            unpack.unpack(eml, self.tmp / "mine")
        self.assertTrue((self.tmp / "mine" / "keep").exists())


if __name__ == "__main__":
    unittest.main()
