"""Verify the default synthetic fixture against known density pairs."""
import json
import sys

with open(sys.argv[1]) as f:
    report = json.load(f)
paths = [g["files"][0].split("!/", 1)[1] for g in report["groups"]]
expected = {(f"r/32/{i}.png", f"r/64/{i}.png") for i in range(48)}
actual = {tuple(sorted((paths[p["left"]], paths[p["right"]])))
          for p in report["visual"]}
if actual != expected or len(paths) != 144 or any("error" in g for g in report["groups"]):
    raise SystemExit(f"Missing {expected - actual}, extra {actual - expected}")
print("All 48 density pairs matched without extra pairs.")
