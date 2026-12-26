"""Known positives and hard negatives with shared backgrounds and rims.

Run exhaustively on each small set so retrieval cannot hide scoring errors.
"""
import argparse
import itertools
import json
import struct
import subprocess
import tempfile
import zipfile
import zlib
from pathlib import Path

from icons import chunk

# Each glyph has the same bounding box, canvas and surrounding button.
GLYPHS = {
    "plus": lambda x, y: min(abs(x), abs(y)) < .045,
    "minus": lambda x, y: abs(y) < .045,
    "cross": lambda x, y: abs(abs(x) - abs(y)) < .052,
    "pause": lambda x, y: abs(abs(x) - .10) < .043,
    "ring": lambda x, y: .12**2 < x*x + y*y < .205**2,
    "down": lambda x, y: abs(y - .10 + abs(x)) < .056,
    "up": lambda x, y: abs(y + .10 - abs(x)) < .056,
    "menu": lambda x, y: abs(abs(y) - .145) < .032 or abs(y) < .032,
    "play": lambda x, y: x >= -.13 and abs(y) < (.20 - x) * .66,
    "dot": lambda x, y: x*x + y*y < .075**2,
}


def button(glyph, style, variant):
    size = 96 if variant == "large" else 48
    fill = bytes((185, 50, 85, 255) if variant == "tint" else (38, 89, 200, 255))
    white = bytes((248, 248, 248, 255))
    data = bytearray()
    for row in range(size):
        y = (row + .5) / size - .5
        data.append(0)
        for col in range(size):
            x = (col + .5) / size - .5
            stroke = max(abs(x), abs(y)) < .205 and glyph(x, y)
            if style == "opaque":
                color = fill if stroke else white
            elif x*x + y*y >= .46**2:
                color = bytes(4)
            elif stroke:
                color = white if style == "disc" else bytes(4)
            else:
                color = fill
            data.extend(color)
    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(data)) + chunk(b"IEND", b""))


def scan(binary, path):
    return json.loads(subprocess.check_output(
        [binary, "scan", path, "-l", "similar", "--json", "--algorithm", "exhaustive"]))


def measure(binary, path, style):
    names = []
    with zipfile.ZipFile(path, "w") as archive:
        for key, glyph in GLYPHS.items():
            for variant in ("base", "large", "tint"):
                names.append(f"{key}/{variant}.png")
                archive.writestr(names[-1], button(glyph, style, variant))
    report = scan(binary, path)
    ids = [g["files"][0].split("!/")[-1] for g in report["groups"]]
    assert sorted(ids) == sorted(names) and report["stats"]["representatives"] == len(names)
    expected = {(a, b) for a, b in itertools.combinations(sorted(names), 2)
                if a.split("/")[0] == b.split("/")[0]}
    found = {tuple(sorted((ids[p["left"]], ids[p["right"]]))) for p in report["visual"]}
    return dict(style=style, positives=len(expected), negatives=len(names)*(len(names)-1)//2-len(expected),
                matched=len(expected & found), false_positives=len(found - expected),
                missed=sorted(expected - found))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", default="target/release/pickin")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        results = [measure(args.binary, Path(tmp) / "buttons.zip", style)
                   for style in ("opaque", "disc", "cutout")]
    for result in results:
        print(json.dumps(result))
    if any(r["matched"] != r["positives"] or r["false_positives"] for r in results):
        raise SystemExit("Shared-background regression")
