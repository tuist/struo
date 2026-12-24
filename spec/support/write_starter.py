"""Writes the files `struo --format json query example` prints on stdin to a directory."""

import base64
import json
import pathlib
import sys

root = pathlib.Path(sys.argv[1])
for file in json.load(sys.stdin)["files"]:
    path = root / file["path"]
    path.parent.mkdir(parents=True, exist_ok=True)
    encoded = file.get("contents_base64")
    path.write_bytes(base64.b64decode(encoded) if encoded else file["contents"].encode())
