#!/usr/bin/env python3
"""Adapt the batch lookup protocol to a JSON POST returning JSONL."""
import json
import os
import shutil
import sys
import urllib.request

request = urllib.request.Request(
    os.environ["IMAGE_CACHE_URL"],
    data=json.dumps({"version": sys.argv[1], "sha256": sys.argv[2:]}).encode(),
    headers={"Content-Type": "application/json"},
)
with urllib.request.urlopen(request, timeout=10) as response:
    shutil.copyfileobj(response, sys.stdout.buffer)
