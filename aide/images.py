"""Make a photo ready for a model: upright, smaller, JPEG, no metadata."""

import struct
import subprocess

from files import AideError

LONG_EDGE = 2000
# EXIF orientation -> the ffmpeg filters that undo it.
UPRIGHT = {
    2: "hflip", 3: "hflip,vflip", 4: "vflip", 5: "transpose=0",
    6: "transpose=1", 7: "transpose=3", 8: "transpose=2",
}


def orientation(data):
    """The EXIF orientation of a JPEG; 1 (upright) if it states none."""
    if not data.startswith(b"\xff\xd8"):
        return 1
    at = 2
    try:
        while data[at] == 0xFF and data[at + 1] != 0xDA:  # until the pixels
            length = struct.unpack_from(">H", data, at + 2)[0]
            segment = data[at + 4:at + 2 + length]
            if data[at + 1] == 0xE1 and segment.startswith(b"Exif\0\0"):
                tiff = segment[6:]
                order = {b"II": "<", b"MM": ">"}[tiff[:2]]
                ifd = struct.unpack_from(order + "I", tiff, 4)[0]
                count = struct.unpack_from(order + "H", tiff, ifd)[0]
                for entry in range(ifd + 2, ifd + 2 + 12 * count, 12):
                    if struct.unpack_from(order + "H", tiff, entry)[0] == 0x112:
                        return struct.unpack_from(order + "H", tiff,
                                                  entry + 8)[0]
                return 1
            at += 2 + length
    except (IndexError, KeyError, struct.error):
        pass
    return 1


def prepare(path):
    """Return the picture in path as JPEG bytes."""
    scale = (f"scale=w='min({LONG_EDGE},iw)':h='min({LONG_EDGE},ih)'"
             ":force_original_aspect_ratio=decrease")
    turn = UPRIGHT.get(orientation(path.read_bytes()))
    command = [
        "ffmpeg", "-v", "error", "-nostdin",
        # The file came by mail: let it reach no other resource.
        "-protocol_whitelist", "file", "-noautorotate",
        "-i", f"file:{path}",
        "-vf", f"{turn},{scale}" if turn else scale,
        "-frames:v", "1", "-q:v", "3", "-map_metadata", "-1",
        "-f", "mjpeg", "pipe:1",
    ]
    try:
        result = subprocess.run(command, capture_output=True, timeout=120)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise AideError(f"cannot run ffmpeg: {e}")
    if result.returncode or not result.stdout:
        raise AideError(f"cannot read the picture {path.name}: "
                        + result.stderr.decode(errors="replace").strip())
    return result.stdout
