import json
import struct
import subprocess
import unittest

import images
import process
import routes
from files import AideError
from test_fetch import Temp


def answer(**fields):
    reply = {"labels": ["food"], "event_date": None, "text": "Croissant"}
    reply.update(fields)
    return {"stop_reason": "end_turn", "usage": {"input_tokens": 1},
            "content": [{"type": "thinking", "thinking": ""},
                        {"type": "text", "text": json.dumps(reply)}]}


class ProcessTest(Temp):
    def setUp(self):
        super().setUp()
        self.folder = self.tmp / "1a"
        self.folder.mkdir()
        (self.folder / "message.txt").write_text("lunch\n")
        (self.folder / "01-a.pdf").write_bytes(b"%PDF")
        (self.folder / "02-b.zip").write_bytes(b"PK")
        (self.folder / "metadata.json").write_text(json.dumps({
            "id": "1a", "date": "2026-11-29T17:22:46+01:00",
            "from": "Shop <Orders@shop.example>",
            "subject": "two\nlines", "attachments": [
                {"file": "01-a.pdf", "type": "application/pdf"},
                {"file": "02-b.zip", "type": "application/zip"}]}))
        self.target = self.tmp / "records" / "1a.txt"

    def test_writes_record_and_names_what_it_left_out(self):
        sent = {}

        def send(body):
            sent.update(body)
            return answer(labels=["receipt", "food"])
        process.process(self.folder, self.target, "m", send)
        kinds = [b["type"] for b in sent["messages"][0]["content"]]
        self.assertEqual(kinds, ["document", "text"])
        self.assertIn("lunch", sent["messages"][0]["content"][1]["text"])
        self.assertEqual(self.target.read_text(), (
            "source: 1a\ndate: 2026-11-29T17:22:46+01:00 (when it was sent)\n"
            "sent: 2026-11-29T17:22:46+01:00\nlabels: food, receipt\n"
            "model: m\nsubject: two lines\nnot processed: 02-b.zip\n\n"
            "Croissant\n"))

    def test_stated_date_wins(self):
        process.process(self.folder, self.target, "m",
                        lambda b: answer(event_date="2026-11-01"))
        self.assertIn("date: 2026-11-01 (stated", self.target.read_text())

    def test_cut_off_answer_leaves_no_record(self):
        cut = {**answer(), "stop_reason": "max_tokens"}
        with self.assertRaises(AideError):
            process.process(self.folder, self.target, "m", lambda b: cut)
        self.assertFalse(self.target.exists())

    def routed(self, route, send=lambda body: answer()):
        models = []

        def tracking(body):
            models.append(body["model"])
            return send(body)
        process.process(self.folder, self.target, send=tracking, table=[
            {"from": "orders@shop.example", **route}])
        return models, self.target.read_text()

    def script(self, code):
        path = self.tmp / "shop.sh"
        path.write_text(f"#!/bin/sh\n{code}\n")
        path.chmod(0o700)
        return {"script": str(path)}

    def test_route_picks_the_model(self):
        models, _ = self.routed({"model": "cheap"})
        self.assertEqual(models, ["cheap"])

    def test_given_model_ignores_routes(self):
        models = []
        process.process(
            self.folder, self.target, "mine",
            lambda b: models.append(b["model"]) or answer(),
            [{"from": "@shop.example", "model": "cheap"}])
        self.assertEqual(models, ["mine"])

    def test_failed_route_falls_back_to_the_default(self):
        def send(body):
            if body["model"] == "cheap":
                return answer(text=" ")
            return answer()
        models, _ = self.routed({"model": "cheap"}, send)
        self.assertEqual(models, ["cheap", process.MODEL])

    def test_script_writes_the_record_without_a_model(self):
        reply = '{"labels": ["receipt"], "event_date": null, "text": "5 EUR"}'
        models, text = self.routed(self.script(f"echo '{reply}'"))
        self.assertEqual(models, [])
        self.assertIn("model: script shop.sh\n", text)
        self.assertTrue(text.endswith("\n5 EUR\n"))

    def test_failed_script_falls_back_to_the_default(self):
        for code in ("exit 1", "echo nonsense", "echo '{}'"):
            models, _ = self.routed(self.script(code))
            self.assertEqual(models, [process.MODEL], code)
        models, _ = self.routed({"script": str(self.tmp / "missing")})
        self.assertEqual(models, [process.MODEL])


class RoutesTest(Temp):
    def load(self, text):
        path = self.tmp / "routes.toml"
        path.write_text(text)
        return routes.load(path)

    def test_shipped_file_loads(self):
        self.assertTrue(routes.load(routes.DEFAULT))

    def test_matches_address_or_domain_only(self):
        table = self.load('[[route]]\nfrom = "a@shop.example"\nmodel = "m"\n'
                          '[[route]]\nfrom = "@other.example"\n'
                          'script = "s"\n')
        self.assertEqual(
            routes.match(table, '"A" <A@Shop.example>'), table[0])
        self.assertEqual(table[1]["script"], str(self.tmp.resolve() / "s"))
        self.assertEqual(routes.match(table, "b@other.example"), table[1])
        for sender in ("xa@shop.example", "b@notother.example",
                       '"a@shop.example" <b@evil.example>', None):
            self.assertIsNone(routes.match(table, sender), sender)

    def test_rejects_mistakes(self):
        for text in ('[[route]]\nfrom = "a"\n',
                     '[[route]]\nfrom = "a"\nmodle = "m"\n',
                     '[route]\nfrom = "a"\n', "nonsense"):
            with self.assertRaises(AideError, msg=text):
                self.load(text)


def jpeg_size(data):
    at = data.index(b"\xff\xc0")
    height, width = struct.unpack_from(">HH", data, at + 5)
    return width, height


class ImageTest(Temp):
    def photo(self, turned):
        path = self.tmp / "p.jpg"
        subprocess.run(
            ["ffmpeg", "-v", "error", "-f", "lavfi", "-i",
             "color=red:size=4000x2000", "-frames:v", "1", str(path)],
            check=True)
        data = path.read_bytes()
        tiff = b"II*\0" + struct.pack("<IHHHIHHI", 8, 1, 0x112, 3, 1,
                                      turned, 0, 0)
        exif = b"Exif\0\0" + tiff
        path.write_bytes(data[:2] + b"\xff\xe1"
                         + struct.pack(">H", len(exif) + 2) + exif + data[2:])
        return path

    def test_downscales(self):
        self.assertEqual(jpeg_size(images.prepare(self.photo(1))), (2000, 1000))

    def test_turns_upright_exactly_once(self):
        path = self.photo(6)
        self.assertEqual(images.orientation(path.read_bytes()), 6)
        result = images.prepare(path)
        self.assertEqual(jpeg_size(result), (1000, 2000))
        self.assertEqual(images.orientation(result), 1)

    def test_unreadable_picture(self):
        path = self.tmp / "bad.jpg"
        path.write_bytes(b"nonsense")
        with self.assertRaises(AideError):
            images.prepare(path)


if __name__ == "__main__":
    unittest.main()
