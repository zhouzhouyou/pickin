"""Compare two release CLIs on identical temporary inputs and verify every output byte."""
import argparse
import hashlib
import json
import re
import statistics
import subprocess
import sys
import tempfile
import time
import zipfile
from pathlib import Path

from scale import generate, render


def run(binary, args, output):
    output.unlink(missing_ok=True)  # A missing write must not reuse the previous result.
    cmd = [binary, *args, "-o", output]
    if sys.platform == "darwin":
        cmd = ["/usr/bin/time", "-l", *cmd]
    elif sys.platform.startswith("linux") and Path("/usr/bin/time").exists():
        cmd = ["/usr/bin/time", "-f", "peak_kib=%M", *cmd]
    start = time.perf_counter()
    proc = subprocess.run(cmd, stderr=subprocess.PIPE, text=True)
    elapsed = time.perf_counter() - start
    if proc.returncode:
        raise RuntimeError(proc.stderr)
    match = re.search(r"(\d+)\s+maximum resident set size", proc.stderr)
    kib = re.search(r"peak_kib=(\d+)", proc.stderr)
    rss = int(match[1]) / 2**20 if match else int(kib[1]) / 1024 if kib else None
    digest = hashlib.sha256()
    with output.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return elapsed, rss, digest.digest()


def compare(opts, root, name, args, suffix=".json"):
    samples = {"before": [], "after": []}
    expected = None
    for trial in range(opts.runs + 1):  # warm both binaries once
        for label in reversed(samples) if trial % 2 else samples:
            elapsed, rss, digest = run(getattr(opts, label), [*args, "-j", str(opts.jobs)],
                                       root / ("output" + suffix))
            if expected is not None and digest != expected:
                raise RuntimeError(f"{name} output differs on {label}, trial {trial}")
            expected = digest
            if trial:
                samples[label].append((elapsed, rss))
    result = {"case": name, "runs": opts.runs, "jobs": opts.jobs, "identical": True}
    for label, rows in samples.items():
        times, peaks = zip(*rows)
        result[label] = {"ms": round(statistics.median(times) * 1000, 1),
                         "peak_mib": round(statistics.median(peaks), 1) if peaks[0] else None}
    print(json.dumps(result), flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("before")
    parser.add_argument("after", nargs="?", default="target/release/pickin")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--families", type=int, default=2500)
    parser.add_argument("--catalog", type=Path)
    opts = parser.parse_args()
    if min(opts.runs, opts.jobs, opts.families) < 1:
        parser.error("runs, jobs and families must be positive")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        icons = root / "icons.apk"
        generate(icons, opts.families, 42)
        for level in ("visual", "similar"):
            compare(opts, root, f"{opts.families * 4}-{level}", ["scan", icons, "-l", level])
        compare(opts, root, "features-icons", ["features", icons], ".jsonl")
        large = root / "large.zip"
        with zipfile.ZipFile(large, "w") as archive:
            for i in range(48):
                grid = [[(x * y + i) % 5 < 3 for x in range(8)] for y in range(8)]
                archive.writestr(f"{i}.png", render(grid, bytes((i, 120, 80, 190)), 128, False))
        compare(opts, root, "features-48x1024", ["features", large], ".jsonl")
        if opts.catalog:
            compare(opts, root, "catalog-exact", ["scan", opts.catalog, "-l", "exact"], ".html")


if __name__ == "__main__":
    main()
