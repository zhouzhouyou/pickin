"""Ephemeral, shuffled icon families. Only aggregate metrics survive this run."""
import argparse
import json
from itertools import combinations
import random
import struct
import subprocess
import tempfile
import time
import zipfile
import zlib
from pathlib import Path

from icons import chunk


def render(grid, color, scale, badge):
    # Each 8x8 cell grows to 4x4 or 8x8 pixels. Independent shapes and tints.
    size = 8 * scale
    transparent = bytes(4)
    rows = []
    for line in grid:
        row = b"".join((color if on else transparent) * scale for on in line)
        rows.extend([row] * scale)
    if badge:
        for y in range(2 * scale):
            rows[y] = rows[y][:-8 * scale] + b"\xff\x30\x20\xff" * (2 * scale)
    data = b"".join(b"\0" + row for row in rows)
    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(data, 1)) + chunk(b"IEND", b""))


def generate(path, families, seed):
    rng = random.Random(seed)
    entries = []
    for family in range(families):
        grid = [[rng.random() < .46 for _ in range(8)] for _ in range(8)]
        for row in grid[:2]:
            row[-2:] = [False, False]
        color = bytes((rng.randrange(32, 224), rng.randrange(32, 224), 235, 255))
        tint = bytes((235, color[1], 18, 255))
        for name, scale, rgb in (("base", 4, color), ("density", 8, color),
                                 ("tint", 4, tint), ("badge", 4, color)):
            entries.append((f"r/{family}/{name}.png", render(grid, rgb, scale, name == "badge")))
    rng.shuffle(entries)
    with zipfile.ZipFile(path, "w") as archive:
        for name, png in entries:
            archive.writestr(zipfile.ZipInfo(name), png)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--families", type=int, default=2500)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--candidates", type=int, default=64)
    parser.add_argument("--binary", default="target/release/pickin")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "icons.apk"
        output = Path(tmp) / "report.json"
        generate(path, args.families, args.seed)
        for level in ("visual", "similar"):
            start = time.perf_counter()
            subprocess.run([args.binary, "scan", path, "-o", output, "-l", level,
                            "-j", str(args.jobs), "--candidates", str(args.candidates)], check=True)
            elapsed = time.perf_counter() - start
            report = json.loads(output.read_bytes())
            stats = report["stats"]
            n = 4 * args.families
            if stats["representatives"] != n or stats["candidates"] > n * args.candidates:
                raise RuntimeError(stats)
            ids = [g["files"][0].split("/")[-2:] for g in report["groups"]]
            variants = ("base", "density", "badge", "tint")
            counts = {"+".join(sorted(pair)): 0 for pair in combinations(variants, 2)}
            seen = set()
            unrelated = 0
            for pair in report["visual"]:
                key = tuple(sorted((pair["left"], pair["right"])))
                if key in seen or key[0] == key[1]:
                    raise RuntimeError(f"duplicate or self pair {key}")
                seen.add(key)
                (a, x), (b, y) = ids[key[0]], ids[key[1]]
                if a != b:
                    unrelated += 1
                else:
                    counts["+".join(sorted((Path(x).stem, Path(y).stem)))] += 1
            print(json.dumps(dict(level=level, elapsed_s=elapsed, stats=stats, seed=args.seed,
                                  jobs=args.jobs, families=args.families, matched=counts,
                                  unrelated=unrelated, pairs=len(report["visual"]))))
            if unrelated:
                raise RuntimeError("cross-family false positives")
            required = ["base+density"] if level == "visual" else counts
            if (args.families, args.seed, args.candidates) == (2500, 42, 64):
                for name in required:
                    minimum = 2499 if name == "badge+tint" else 2500
                    if counts[name] < minimum:
                        raise RuntimeError(f"recall regression for {name}: {counts[name]} < {minimum}")
            if any(counts[name] < args.families * .9 for name in required):
                raise RuntimeError("known pair recall below 90%")


if __name__ == "__main__":
    main()
