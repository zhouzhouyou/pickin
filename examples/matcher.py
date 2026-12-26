"""Example external algorithm. Compare a bounded window of alpha-hash neighbors."""
import base64
import json
import sys


def match(query):
    def signature(sample):
        pixels = base64.b64decode(sample["feature"]["thumbnail"])
        return int.from_bytes(bytes(int(a >= 128) for a in pixels[3::4]), "big")

    rows = sorted((signature(s), s["id"]) for s in query["samples"])
    for i, (a, left) in enumerate(rows):
        for b, right in rows[i+1:i+1+query["candidates"]]:
            score = 1 - (a ^ b).bit_count() / 256
            if score >= query["threshold"]:
                yield dict(left=left, right=right, score=score, reason="alpha_hash")


if __name__ == "__main__":
    print(json.dumps(list(match(json.load(sys.stdin)))))
