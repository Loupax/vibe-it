"""
Shared lightweight encryption for Regle Jam daily puzzle secrets.

Uses a pure-stdlib synchronous keystream cipher (FNV/Mulberry32 keyed with
puzzle ID + random 8-byte nonce) so decryption works identically in Python
and in browser JS over file://, http://, and https:// without WebCrypto.

Note: because evaluation happens client-side with no backend, this prevents
accidental spoilers and casual View-Source / JSON inspection (not a determined
debugger stepping through JS).
"""

from __future__ import annotations

import base64
import json
import os
from typing import Any, Dict

APP_PEPPER = "regle-jam-v1::secret-keystream"


def _fnv1a_32(data: bytes) -> int:
    h = 0x811C9DC5
    for b in data:
        h ^= b
        h = (h * 0x01000193) & 0xFFFFFFFF
    return h


def _keystream(puzzle_id: str, nonce: bytes, length: int) -> bytes:
    seed_material = f"{APP_PEPPER}|{puzzle_id}|".encode("utf-8") + nonce
    a = _fnv1a_32(seed_material)
    out = bytearray(length)
    for i in range(length):
        a = (a + 0x6D2B79F5) & 0xFFFFFFFF
        t = ((a ^ (a >> 15)) * (1 | a)) & 0xFFFFFFFF
        t = (t + (((t ^ (t >> 7)) * (61 | t)) & 0xFFFFFFFF)) ^ t
        t &= 0xFFFFFFFF
        val = (t ^ (t >> 14)) & 0xFFFFFFFF
        out[i] = (val >> ((i & 3) * 8)) & 0xFF
    return bytes(out)


def encrypt_secret(puzzle_id: str, target: str, jammers: list[str], nonce: bytes | None = None) -> str:
    if nonce is None:
        nonce = os.urandom(8)
    if len(nonce) != 8:
        raise ValueError("nonce must be 8 bytes")
    payload = json.dumps({"target": target, "jammers": jammers}, separators=(",", ":")).encode("utf-8")
    ks = _keystream(puzzle_id, nonce, len(payload))
    ct = bytes(p ^ k for p, k in zip(payload, ks))
    return base64.b64encode(nonce + ct).decode("ascii")


def decrypt_secret(puzzle_id: str, secret_b64: str) -> Dict[str, Any]:
    raw = base64.b64decode(secret_b64.encode("ascii"))
    if len(raw) < 9:
        raise ValueError("invalid secret payload")
    nonce, ct = raw[:8], raw[8:]
    ks = _keystream(puzzle_id, nonce, len(ct))
    pt = bytes(c ^ k for c, k in zip(ct, ks))
    return json.loads(pt.decode("utf-8"))
