"""Standalone Python implementation of the comparison protocol."""
import base64
import json
import math
import sys
import time


def contrast_maps(feature):
    edges = base64.b64decode(feature["edges"])
    center = b"".join(edges[i + 8:i + 24] for i in range(128, 384, 32))
    return [(v, sum(c*c for c in v) + 2048)
            for v in (edges[:512], edges[512:], center)]


def structure_score(left, right):
    def cosine(a, b):
        cross = sum(x*y for x, y in zip(a[0], b[0])) + 2048
        return cross / math.sqrt(a[1] * b[1])
    whole, paint, center = (cosine(x, y) for x, y in zip(left, right))
    return min(whole, paint*paint, center)


def compare(rows, threshold):
    items = []
    for row in rows:
        feature = row["feature"]
        pixels = base64.b64decode(feature["thumbnail"])
        items.append((feature["width"] / feature["height"], pixels, sum(pixels), contrast_maps(feature)))
    matches = []
    for i, (a, x, mx, ax) in enumerate(items):
        for j in range(i + 1, len(items)):
            b, y, my, by = items[j]
            if max(a, b) > (1.05 + 1e-12) * min(a, b):
                continue
            limit = (1 - threshold) * max(1, mx + my) + 1e-8
            if abs(mx - my) > limit:
                continue
            diff = [abs(u - v) for u, v in zip(x, y)]
            rms = math.sqrt(sum(c*c for c in diff) / len(diff)) / 255
            score = 1 - max(sum(diff) / max(1, mx + my), .18 * max(diff) / 255, rms)
            if score >= threshold and structure_score(ax, by) >= threshold:
                matches.append((i, j))
    return matches


if __name__ == "__main__":
    with open(sys.argv[1]) as f:
        data = [json.loads(line) for line in f]
    cutoff = float(sys.argv[2])
    start = time.perf_counter_ns()
    pairs = compare(data, cutoff)
    print(json.dumps({"ns": time.perf_counter_ns() - start, "pairs": pairs}))
