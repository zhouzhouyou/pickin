"""Standard-library CI driver. Set PICKIN_BIN or put the CLI on PATH."""
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path


def _reply(request, cache, matcher):
    op = request["op"]
    if op == "match":
        return list(matcher(request))
    version = request["version"]
    if op == "get":
        return cache.get_many(version, request["hashes"])
    if op == "put":
        if hasattr(cache, "put_many"):
            cache.put_many(version, request["features"])
        return {}
    raise ValueError(f"Unknown operation {op}")


def serve(cache):
    """Use a cache object as a standalone persistent cache_worker."""
    for line in sys.stdin:
        print(json.dumps(_reply(json.loads(line), cache, None)), flush=True)


def _run(action, inputs, *, config=None, binary=None, cache=None, matcher=None,
         baseline=None, snapshot=None, output=None, html=None, level=None, algorithm=None, candidates=None, threshold=None,
         min_rgba=None, min_shape=None, min_structure=None, weights=None,
         aspect_tolerance=None, jobs=None, include=(), exclude=(), cross_only=False, relative_paths=False,
         preset=None, scope=(), no_gitignore=False, prune=()):
    cmd = [binary or os.environ.get("PICKIN_BIN", "pickin"), action, *inputs]
    if weights is not None:
        cmd.extend(["--weights", ",".join(map(str, weights))])
    for name, value in (("min-rgba", min_rgba), ("min-shape", min_shape),
                        ("min-structure", min_structure), ("baseline", baseline), ("snapshot", snapshot),
                        ("config", config), ("html", html), ("level", level), ("algorithm", algorithm),
                        ("aspect-tolerance", aspect_tolerance), ("candidates", candidates),
                        ("threshold", threshold), ("jobs", jobs), ("preset", preset)):
        if value is not None:
            cmd.extend(["--" + name, str(value)])
    for name, patterns in (("include", include), ("exclude", exclude), ("prune", prune), ("scope", scope)):
        if isinstance(patterns, (str, os.PathLike)):
            patterns = (patterns,)
        for pattern in patterns:
            cmd.extend(["--" + name, pattern])
    if no_gitignore:
        cmd.append("--no-gitignore")
    if relative_paths:
        cmd.append("--relative-paths")
    if cross_only:
        cmd.append("--cross-only")
    if cache is not None:
        cmd.append("--cache-stdio")
    if matcher is not None:
        cmd.append("--matcher=-")
    if output and Path(output).suffix.lower() == ".html":
        cmd.extend(["--html", output])
        output = None
    with tempfile.TemporaryDirectory() as tmp:
        report = Path(output) if output else Path(tmp) / "result"
        cmd.extend(["-o", report])
        with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              text=True, encoding="utf-8") as proc:
            try:
                for line in proc.stdout:
                    response = _reply(json.loads(line), cache, matcher)
                    proc.stdin.write(json.dumps(response, separators=(",", ":")) + "\n")
                    proc.stdin.flush()
            except BaseException:
                proc.kill()
                raise
            if proc.wait():
                raise subprocess.CalledProcessError(proc.returncode, cmd)
        if action != "features":
            return json.loads(report.read_bytes())
        with report.open(encoding="utf-8") as f:
            return [json.loads(line) for line in f]


def scan(*inputs, **options):
    """Return a scan report, optionally using a cache object and matcher callable."""
    return _run("scan", inputs, **options)


def diff(*inputs, **options):
    """Return only new findings against a full JSON baseline."""
    return _run("diff", inputs, **options)


def features(*inputs, **options):
    """Return each unique decoded file's versioned record without matching."""
    return _run("features", inputs, **options)
