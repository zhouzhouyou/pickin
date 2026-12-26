"""Package the native CLI and its optional configuration and CI helpers."""
import os
import platform
import subprocess
import sys
import tarfile
import zipfile
from pathlib import Path


def main():
    system = {"Darwin": "macos", "Linux": "linux", "Windows": "windows"}[platform.system()]
    arch = {"arm64": "arm64", "aarch64": "arm64", "x86_64": "x64", "amd64": "x64"}[
        platform.machine().lower()]
    target = f"{system}-{arch}"
    if target != sys.argv[1]:
        raise SystemExit(f"Expected {sys.argv[1]}, running on {target}")
    exe = Path("target/release") / ("pickin.exe" if system == "windows" else "pickin")
    version = subprocess.check_output([exe, "--version"], text=True).strip().split()[1]
    tag = f"v{version}"
    if os.environ.get("GITHUB_REF_TYPE") == "tag" and os.environ["GITHUB_REF_NAME"] != tag:
        raise SystemExit(f"Release tag must match {tag}")
    files = [(exe, exe.name)]
    for path in [Path("LICENSE"), Path("scan.toml"), Path("python/pickin.py"),
                 *sorted(Path("presets").glob("*.toml"))]:
        files.append((path, path.as_posix()))
    Path("dist").mkdir(exist_ok=True)
    stem = f"dist/pickin-{tag}-{target}"
    if system == "windows":
        with zipfile.ZipFile(stem + ".zip", "w", zipfile.ZIP_DEFLATED) as archive:
            for path, name in files:
                archive.write(path, name)
    else:
        with tarfile.open(stem + ".tar.gz", "w:gz") as archive:
            for path, name in files:
                archive.add(path, name)


if __name__ == "__main__":
    main()
