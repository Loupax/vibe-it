import json
import struct
import subprocess
import unittest

import images
import process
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
