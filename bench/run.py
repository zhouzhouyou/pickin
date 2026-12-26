"""Run on a shared feature corpus, with a balanced order and result checks."""
import argparse
import hashlib
import json
import math
import os
import platform
import random
import statistics
import subprocess
import sys
import tempfile
import time
import tomllib
from pathlib import Path


def summarize(values):
    return {"median_ms": statistics.median(values) / 1e6,
            "p95_ms": sorted(values)[math.ceil(.95 * len(values)) - 1] / 1e6,
            "samples_ns": values}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("-c", "--config", type=Path, default=Path("bench/config.toml"))
    parser.add_argument("input", nargs="?", type=Path)
    args = parser.parse_args()
    cfg = tomllib.loads(args.config.read_text())
    source = args.input or Path(cfg["input"])
    commands = cfg["commands"]
    for command in commands.values():
        if command[0] == "python":
            command[0] = sys.executable
    names = list(commands)
    jobs, rounds, warmup = cfg["jobs"], cfg["rounds"], cfg["warmup"]
    threshold = cfg["threshold"]
    if min(jobs, rounds, len(names)) < 1 or warmup < 0 or not 0 <= threshold <= 1:
        parser.error("invalid jobs, rounds, commands, warmup or threshold")
    env = dict(os.environ, PYTHONHASHSEED="0")
    for key in ("RAYON_NUM_THREADS", "OMP_NUM_THREADS", "OPENBLAS_NUM_THREADS",
                "MKL_NUM_THREADS", "VECLIB_MAXIMUM_THREADS"):
        env[key] = str(jobs)
    unique = {}
    for line in source.read_bytes().splitlines():
        unique.setdefault(json.loads(line)["feature"]["pixel_hash"], line)
    if len(unique) < 2:
        parser.error("need at least two distinct pixel hashes")
    corpus = b"\n".join(unique.values()) + b"\n"
    results = {name: {"algorithm": [], "process": []} for name in names}
    rng = random.Random(cfg["seed"])
    expected = {}
    baseline_name = names[0]
    orders = []
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "input.jsonl"
        path.write_bytes(corpus)
        path.chmod(0o444)
        for r in range(-warmup, rounds):
            if r < 0 or r % len(names) == 0:
                rng.shuffle(names)
            order = names[:]
            names.append(names.pop(0))
            if r >= 0:
                orders.append(order)
            for name in order:
                cmd = [*commands[name], str(path), str(threshold)]
                start = time.perf_counter_ns()
                raw = subprocess.check_output(cmd, env=env)
                elapsed = time.perf_counter_ns() - start
                output = json.loads(raw)
                pairs = {tuple(sorted(p)) for p in output["pairs"]}
                if len(pairs) != len(output["pairs"]) or any(
                        not 0 <= i < j < len(unique) for i, j in pairs):
                    raise ValueError(f"{name}: invalid or duplicate pairs")
                if expected.setdefault(name, pairs) != pairs:
                    raise ValueError(f"{name}: inconsistent results across runs")
                if r >= 0:
                    results[name]["algorithm"].append(output["ns"])
                    results[name]["process"].append(elapsed)
    differences = {name: len(pairs ^ expected[baseline_name])
                   for name, pairs in expected.items()}
    if cfg.get("require_equal", True) and any(differences.values()):
        raise ValueError(f"pair set differences from {baseline_name}: {differences}")
    summary = {name: {k: summarize(v) for k, v in timings.items()}
               for name, timings in results.items()}
    print(json.dumps(dict(platform=platform.platform(), python=platform.python_version(),
                          config=cfg, source=str(source), orders=orders, images=len(unique),
                          sha256=hashlib.sha256(corpus).hexdigest(), baseline=baseline_name,
                          pairs={k: len(v) for k, v in expected.items()},
                          differing_pairs=differences,
                          results=summary), indent=2))


if __name__ == "__main__":
    main()
