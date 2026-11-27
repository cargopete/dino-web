#!/usr/bin/env python3
"""Decode brand/*.b64 into the real PNG/ICO files beside them."""
from __future__ import annotations

import base64
import sys
from pathlib import Path

root = Path(__file__).resolve().parent
files = sorted(root.glob("*.b64"))
if not files:
    print("no .b64 files in", root, file=sys.stderr)
    sys.exit(1)
for src in files:
    dest = src.with_name(src.name[: -len(".b64")])
    data = base64.b64decode(src.read_text())
    dest.write_bytes(data)
    print(f"wrote {dest.name:24} {len(data):8d} bytes")
