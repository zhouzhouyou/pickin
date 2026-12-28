"""Integration tests against the built CLI using only Python's standard library."""
import base64
import json
import os
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from unittest.mock import patch
from http_worker import HttpCache
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile
import zlib
from pathlib import Path

from pickin import scan, features, diff
from sqlite_cache import SQLiteCache
from icons import chunk


def rect(w, h, apple=False):
    header = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    pixel = bytes([0, 0, 128, 128] if apple else [255, 0, 0, 128])
    data = (b"\0" + pixel * w) * h
    compressor = zlib.compressobj(wbits=-15 if apple else 15)
    return (b"\x89PNG\r\n\x1a\n" + (chunk(b"CgBI", bytes(4)) if apple else b"")
            + chunk(b"IHDR", header) + chunk(b"IDAT", compressor.compress(data)
            + compressor.flush()) + chunk(b"IEND", b""))


class Integration(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.a = self.root / "one.ipa"
        self.b = self.root / "two.apk"
        with zipfile.ZipFile(self.a, "w") as archive:
            archive.writestr("Payload/A.app/a.png", rect(24, 24))
            archive.writestr("Payload/A.app/b.png", rect(96, 96))
            archive.writestr("Payload/A.app/c.png", rect(26, 24))
            archive.writestr("Payload/A.app/d.png", rect(24, 24, True))
            archive.writestr("Payload/A.app/e.jxl", b"ignored")
        with zipfile.ZipFile(self.b, "w") as archive:
            archive.writestr("r/e.png", rect(24, 24))
            archive.writestr("r/f.png", rect(48, 48))

    def test_protect_inputs_and_output_aliases(self):
        original = self.a.read_bytes()
        for option in ("output", "html", "snapshot"):
            with self.subTest(option=option), self.assertRaises(subprocess.CalledProcessError):
                scan(self.a, **{option: self.a})
            self.assertEqual(self.a.read_bytes(), original)
        image = self.root / "icon.png"
        image.write_bytes(rect(12, 12))
        alias = self.root / "hardlink.json"
        os.link(image, alias)
        for destination in (image, alias):
            with self.assertRaises(subprocess.CalledProcessError):
                scan(self.root, output=destination, relative_paths=True)
            self.assertEqual(image.read_bytes(), rect(12, 12))
        with self.assertRaises(subprocess.CalledProcessError):
            scan(self.b, output=image, snapshot=alias)
        self.assertTrue(os.path.samefile(image, alias))

    def test_new_output_aliases_follow_filesystem_case_rules(self):
        output = self.root / "out.json"
        html = self.root / "OUT.json"
        if (self.root / "ONE.IPA").exists():
            with self.assertRaises(subprocess.CalledProcessError):
                scan(self.a, output=output, html=html)
            self.assertFalse(output.exists())
        else:
            report = scan(self.a, output=output, html=html)
            self.assertEqual(report, json.loads(output.read_bytes()))
            self.assertIn("<!doctype html>", html.read_text(encoding="utf-8"))

    def test_failed_diff_keeps_previous_files(self):
        base, added, snap = [self.root / name for name in ("base.json", "added.json", "snap.json")]
        scan(self.a, output=base)
        diff(self.a, baseline=base, output=added)
        snap.write_bytes(b"previous snapshot")
        original = base.read_bytes()
        with self.assertRaises(subprocess.CalledProcessError):
            diff(self.b, baseline=added, snapshot=snap, output=base)
        self.assertEqual(snap.read_bytes(), b"previous snapshot")
        self.assertEqual(base.read_bytes(), original)
        alias = self.root / "alias.json"
        os.link(base, alias)
        with self.assertRaises(subprocess.CalledProcessError):
            diff(self.a, baseline=base, snapshot=alias)
        self.assertTrue(os.path.samefile(base, alias))
        if os.name != "nt":
            alias.unlink()
            alias.symlink_to(base)
            with self.assertRaises(subprocess.CalledProcessError):
                diff(self.a, baseline=base, output=alias)
            self.assertTrue(alias.is_symlink())
        self.assertEqual(base.read_bytes(), original)

    def test_cross_only_uses_actual_cross_input_encodings(self):
        other = self.root / "other.zip"
        with zipfile.ZipFile(other, "w") as archive:
            archive.writestr("alternate.png", rect(24, 24, True))
        def matcher(query):
            return [dict(left=0, right=1, score=1)]
        for external in (None, matcher):
            report = scan(self.b, other, cross_only=True, matcher=external)
            self.assertEqual(report["pixels"], [[0, 2]])
            self.assertEqual([(p["left"], p["right"]) for p in report["visual"]], [(1, 2)])
        baseline = self.root / "baseline.json"
        scan(self.b, other, output=baseline)
        self.assertFalse(diff(self.b, other, cross_only=True, baseline=baseline)["visual"])

    def test_directory_named_apk_uses_directory_rules(self):
        folder = self.root / "expanded.apk"
        folder.mkdir()
        icon = folder / "icon.png"
        icon.write_bytes(rect(24, 24))
        self.assertEqual(len(scan(folder)["groups"]), 1)
        with self.assertRaises(subprocess.CalledProcessError):
            scan(folder, output=icon)
        self.assertEqual(icon.read_bytes(), rect(24, 24))

    def test_preview_with_literal_bang_in_path(self):
        directory = self.root / "icons!"
        directory.mkdir()
        archive = self.root / "icons.zip"
        html = self.root / "bang.html"
        with zipfile.ZipFile(archive, "w") as z:
            for size in (24, 48):
                data = rect(size, size)
                (directory / f"{size}.png").write_bytes(data)
                z.writestr(f"icons!/{size}.png", data)
        for source in (directory, archive):
            for relative in (False, True):
                with self.subTest(source=source, relative=relative):
                    report = scan(source, html=html, relative_paths=relative)
                    self.assertEqual(len(report["visual"]), 1)
                    page = html.read_text(encoding="utf-8")
                    for size in (24, 48):
                        self.assertIn(base64.b64encode(rect(size, size)).decode(), page)

    def test_static_png_with_animation_keyword_in_metadata(self):
        image = self.root / "static.png"
        data = rect(24, 24)
        image.write_bytes(data[:33] + chunk(b"tEXt", b"Comment\0acTL") + data[33:])
        html = self.root / "metadata.html"
        scan(image, image, html=html, level="exact")
        self.assertIn('"animation":null', html.read_text(encoding="utf-8"))

    def test_apng_control_chunk_enables_animation_preview(self):
        image = self.root / "animated.png"
        data = rect(24, 24)
        control = chunk(b"acTL", struct.pack(">II", 1, 0))
        frame = chunk(b"fcTL", struct.pack(">IIIIIHHBB", 0, 24, 24, 0, 0, 1, 10, 0, 0))
        animation = data[:33] + control + frame + data[33:]
        image.write_bytes(animation)
        html = self.root / "animation.html"
        scan(image, image, html=html, level="exact")
        url = "data:image/png;base64," + base64.b64encode(animation).decode()
        self.assertIn(f'"animation":"{url}"', html.read_text(encoding="utf-8"))

    def test_duplicate_archive_names_and_previews(self):
        archive = self.root / "duplicates.zip"
        html = self.root / "duplicates.html"
        small, large = rect(24, 24), rect(48, 48)
        with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as z:
            z.writestr("skip.txt", b"ignored")
            z.writestr("icon.png", small)
            for data in (large, small):
                with self.assertWarns(UserWarning):
                    z.writestr("icon.png", data)
        for level in ("exact", "visual"):
            r = scan(archive, level=level, html=html, relative_paths=True)
            self.assertEqual(r["exact"], [0])
            self.assertEqual([g["files"] for g in r["groups"]],
                             [["icon.png", "icon.png"], ["icon.png"]])
            payload = html.read_text(encoding="utf-8").split(
                '<script id="payload" type="application/json">')[1].split("</script>")[0]
            _, assets, _ = json.loads(payload)
            self.assertEqual(base64.b64decode(assets["0"]["url"].split(",")[1]), small)
            if level == "visual":
                self.assertEqual(base64.b64decode(assets["1"]["url"].split(",")[1]), large)

    def test_matcher_filters_before_deduplication(self):
        def matcher(request):
            self.assertEqual(request["version"], "rgba16-edges-v2")
            return [dict(left=0, right=1, score=.99, rgba_score=.2),
                    dict(left=1, right=0, score=.98, rgba_score=.95),
                    dict(left=0, right=1, score=.97, rgba_score=.96)]

        pairs = scan(self.b, matcher=matcher, min_rgba=.9)["visual"]
        self.assertEqual([(p["left"], p["right"], p["score"]) for p in pairs], [(0, 1, .98)])

    def test_aspect_and_output(self):
        cfg = self.root / "test.toml"
        cfg.write_text(f'inputs=["{self.a.as_posix()}"]\naspect_tolerance="10%"\nlevel="similar"')
        out = self.root / "test.json"
        report = scan(config=cfg, output=out)
        self.assertEqual(report, json.loads(out.read_text(encoding="utf-8")))
        self.assertEqual(len(report["groups"]), 4)
        self.assertEqual(report["pixels"], [[0, 3]])
        self.assertEqual(len(report["visual"]), 3)
        self.assertEqual(report["aspect_tolerance"], .1)
        for value in ("5%", 0, .05):
            pairs = scan(config=cfg, aspect_tolerance=value)["visual"]
            self.assertEqual([(p["left"], p["right"]) for p in pairs], [(0, 1)])
        self.assertEqual(len(scan(self.a, aspect_tolerance="off")["visual"]), 3)

    def test_standalone_html(self):
        html = self.root / "review.html"
        report = scan(self.a, self.b, level="similar", html=html, aspect_tolerance="off")
        page = html.read_text(encoding="utf-8")
        payload = page.split('<script id="payload" type="application/json">')[1].split("</script>")[0]
        summary, assets, pairs = json.loads(payload)
        self.assertEqual(summary["exact"], 1)
        self.assertEqual(summary["pixels"], 1)
        self.assertEqual(pairs, report["visual"])
        self.assertEqual(summary["exact_ids"], report["exact"])
        self.assertEqual(set(assets), set(map(str, report["exact"])) |
                         {str(p[k]) for p in pairs for k in ("left", "right")})
        self.assertTrue(all(a["url"].startswith("data:image/png;base64,") for a in assets.values()))
        self.assertNotIn(str(self.root), page)
        self.assertNotIn('<script src=', page)
        self.assertNotIn('<link rel=', page)

    def test_html_empty_and_escaped_names(self):
        item = self.root / "one.zip"
        html = self.root / "empty.html"
        with zipfile.ZipFile(item, "w") as z:
            z.writestr("only.png", rect(8, 8))
            z.writestr("</script>/test.png", b"{}")
        report = scan(item, output=html)
        self.assertEqual(report["visual"], [])
        page = html.read_text(encoding="utf-8")
        self.assertNotIn("</script>/test.png", page)
        self.assertIn(r"\u003c/script>/test.png", page)

    def test_parallel_feature_export_preserves_archive_order(self):
        path = self.root / "batches.zip"
        with zipfile.ZipFile(path, "w") as archive:
            for width in range(1, 514):
                archive.writestr(f"{width}.png", rect(width, 2))
        records = features(path, jobs=4)
        self.assertEqual([r["feature"]["width"] for r in records], list(range(1, 514)))
        for record in records:
            feature = record["feature"]
            self.assertEqual(len(base64.b64decode(feature["thumbnail"], validate=True)), 1024)
            self.assertEqual(len(base64.b64decode(feature["edges"], validate=True)), 680)

    def test_cache_and_callable(self):
        cache = SQLiteCache(":memory:")
        self.addCleanup(cache.db.close)
        records = features(self.a, cache=cache)
        self.assertEqual(len(records), 4)

        def matcher(query):
            self.assertEqual(query["aspect_tolerance"], .05)
            self.assertEqual(len(query["samples"]), 4)
            return [dict(left=1, right=0, score=.96), dict(left=0, right=1, score=.98),
                    dict(left=0, right=2, score=1), dict(left=1, right=4, score=.5)]

        r = scan(self.a, self.b, cache=cache, matcher=matcher)
        self.assertEqual(r["cache_hits"], 4)
        self.assertEqual(r["extractions"], 1)
        self.assertEqual(len(r["visual"]), 1)
        self.assertEqual(r["visual"][0]["score"], .98)
        self.assertEqual(scan(self.a, self.b, cache=cache)["extractions"], 0)
        self.assertEqual(scan(self.a, cache=cache, level="exact")["cache_hits"], 0)

    def test_relative_paths(self):
        base, snap = self.root / "old.json", self.root / "current.json"
        cfg, html = self.root / "paths.toml", self.root / "relative.html"
        cfg.write_text("relative_paths=true")
        with zipfile.ZipFile(self.b, "a") as z:
            z.writestr("r/g.png", rect(24, 24))
            z.writestr("assets/Assets.car", b"invalid catalog")
        r = scan(self.b, config=cfg, output=base, html=html)
        self.assertEqual(r["inputs"], ["input-1"])
        self.assertEqual(r["groups"][0]["files"], ["r/e.png", "r/g.png"])
        self.assertTrue(r["warnings"][0].startswith("assets/Assets.car"))
        self.assertIn("data:image/png;base64,", html.read_text(encoding="utf-8"))
        moved = self.root / "build-2" / "new-name.apk"
        moved.parent.mkdir()
        shutil.copyfile(self.b, moved)
        added = diff(moved, relative_paths=True, baseline=base, snapshot=snap)
        self.assertFalse(added["exact"] or added["visual"])
        self.assertEqual(r, json.loads(snap.read_bytes()))
        for path in (html, base, snap):
            self.assertNotIn(self.root.name, path.read_text(encoding="utf-8"))
            self.assertNotIn(self.b.name, path.read_text(encoding="utf-8"))
        default = diff(moved, baseline=base)
        self.assertFalse(default["exact"] or default["visual"])
        self.assertIn("new-name.apk!/", default["groups"][0]["files"][0])
        many = scan(self.b, moved, relative_paths=True, level="exact")
        self.assertEqual(many["inputs"], ["input-1", "input-2"])
        self.assertEqual(many["groups"][0]["sources"], [0, 0, 1, 1])
        img = moved.parent / "icons" / "test.png"
        img.parent.mkdir()
        img.write_bytes(rect(24, 24))
        dirs = scan(moved.parent, img, relative_paths=True)
        self.assertEqual(dirs["groups"][0]["files"], ["icons/test.png", "test.png"])

    def test_diff(self):
        base, snapshot = self.root / "old.json", self.root / "next.json"
        full = scan(self.a, self.b, output=base)
        changed = self.root / "renamed.zip"
        with zipfile.ZipFile(changed, "w") as z:
            z.writestr("b.png", rect(96, 96))
            z.writestr("d.png", rect(24, 24, True))
            z.writestr("a.png", rect(24, 24))
        # A different first encoding represents the same pixels.
        r = diff(changed, self.b, baseline=base)
        self.assertEqual(r["diff"], dict(excluded_exact=1, excluded_pixels=1,
                                         excluded_visual=len(full["visual"])))
        for key in ("exact", "pixels", "visual"):
            self.assertEqual(r[key], [])
        for g in full["groups"]:
            g.pop("pixel_hash")
        base.write_text(json.dumps(full))
        self.assertFalse(scan(changed, self.b, baseline=base)["visual"])
        with zipfile.ZipFile(changed, "a") as z:
            z.writestr("extra.png", rect(24, 24))
            z.writestr("another.png", rect(24, 24) + b"extra")
            z.writestr("new.png", rect(72, 72))
        cfg = self.root / "test.toml"
        cfg.write_text(f'baseline="{base.as_posix()}"\nsnapshot="{snapshot.as_posix()}"')
        r = diff(self.b, changed, config=cfg)
        self.assertEqual(len(r["exact"]), 1)
        self.assertEqual(len(r["pixels"][0]), 3)
        self.assertEqual(len(r["visual"]), 3)
        r = diff(changed, self.b, baseline=snapshot)
        for key in ("exact", "pixels", "visual"):
            self.assertFalse(r[key])

    def test_exact_html_and_diff(self):
        html, baseline = self.root / "exact.html", self.root / "base.json"
        scan(self.a, self.b, level="exact", output=baseline)
        with zipfile.ZipFile(self.b, "a") as z:
            z.writestr("r/opaque.png", b"opaque")
            z.writestr("r/copy.png", b"opaque")
        r = diff(self.a, self.b, level="exact", baseline=baseline, html=html)
        self.assertEqual(r["extractions"], 0)
        summary, assets, pairs = json.loads(html.read_text(encoding="utf-8").split(
            '<script id="payload" type="application/json">')[1].split("</script>")[0])
        self.assertEqual(summary["diff"]["excluded_exact"], 1)
        self.assertEqual(len(assets), 1)
        self.assertEqual(pairs, [])
        asset = assets[str(r["exact"][0])]
        self.assertIsNone(asset["url"])
        self.assertEqual(len(asset["names"]), 2)
        self.assertEqual(len(summary["errors"]), 1)

    def test_cross_only(self):
        r = scan(self.a, self.b, cross_only=True, aspect_tolerance="off")
        self.assertEqual(r["exact"], [0])
        self.assertEqual(r["groups"][0]["sources"], [0, 1])
        self.assertEqual(r["stats"]["candidates"], 5)
        self.assertNotIn((1, 2), [(p["left"], p["right"]) for p in r["visual"]])

    def test_worker_and_matcher_command(self):
        cfg = self.root / "worker.toml"
        cfg.write_text(f'cache_worker=["{Path(sys.executable).as_posix()}", "examples/sqlite_cache.py", '
                       f'"{self.root.as_posix()}/db.sqlite"]\nmatcher=["{Path(sys.executable).as_posix()}", "examples/matcher.py"]')
        r = scan(self.a, config=cfg)
        self.assertEqual(r["extractions"], 4)
        self.assertEqual(r["visual"][0]["reason"], "alpha_hash")
        self.assertEqual(scan(self.a, config=cfg)["cache_hits"], 4)

    def test_http_cache_reuse(self):
        events, store = [], {}

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *args):
                pass

            def do_POST(self):
                body = self.rfile.read(int(self.headers["Content-Length"]))
                req = json.loads(body)
                events.append((self.client_address, self.path, req["op"],
                               self.headers["Authorization"], len(body)))
                records = store.setdefault(req["version"], {})
                if req["op"] == "put":
                    records.update(req["features"])
                    result = {}
                else:
                    result = {h: records[h] for h in req["hashes"] if h in records}
                data = json.dumps(result).encode()
                self.send_response(200)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

        server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{server.server_port}/cache?team=icons"
        cache = HttpCache(url, headers=lambda body: {"Authorization": f"test {len(body)}"})
        self.addCleanup(cache.close)
        archive = self.root / "multi.zip"
        with zipfile.ZipFile(archive, "w") as z:
            for i in range(129):
                z.writestr(f"{i}.png", rect(i + 1, 8))
        self.assertEqual(scan(archive, cache=cache)["extractions"], 129)
        self.assertEqual(scan(archive, cache=cache)["cache_hits"], 129)
        self.assertEqual([e[2] for e in events], ["get", "put", "get", "put", "get", "get"])
        self.assertEqual(len({e[0] for e in events}), 1)
        for _, path, _, auth, size in events:
            self.assertEqual(path, "/cache?team=icons")
            self.assertEqual(auth, f"test {size}")

        events.clear()
        cfg = self.root / "http.toml"
        cfg.write_text(f'cache_worker=["{Path(sys.executable).as_posix()}", "examples/http_worker.py"]')
        with patch.dict(os.environ, IMAGE_CACHE_URL=url, IMAGE_CACHE_TOKEN="test"):
            self.assertEqual(scan(archive, config=cfg)["cache_hits"], 129)
            self.assertEqual(scan(archive, config=cfg, level="exact")["cache_hits"], 0)
        self.assertEqual(len(events), 2)
        self.assertEqual(events[0][0], events[1][0])
        self.assertEqual([e[3] for e in events], ["Bearer test"] * 2)

    def test_logical_count_diff_and_html(self):
        root = self.root / "project"
        baseline = self.root / "baseline.json"
        html = self.root / "review.html"
        def add(name):
            path = root / "res" / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(rect(24, 24))
            return path
        add("drawable/a.png")
        add("drawable/b.png")
        alternate = add("drawable-hdpi/a.png")
        old = scan(root, preset="android", output=baseline, html=html)
        self.assertEqual(old["groups"][0]["logical_count"], 2)
        _, assets, _ = json.loads(html.read_text(encoding="utf-8").split(
            '<script id="payload" type="application/json">')[1].split("</script>")[0])
        self.assertEqual(len(assets["0"]["names"]), 3)
        self.assertEqual(assets["0"]["copies"], 2)
        night = add("drawable-night/a.png")
        self.assertEqual(diff(root, preset="android", baseline=baseline)["exact"], [])
        night.unlink()
        alternate.rename(root / "res/drawable/c.png")
        self.assertEqual(diff(root, preset="android", baseline=baseline)["exact"], [0])

    def test_android_candidate_budget(self):
        root = self.root / "projects"
        for i in range(128):
            file = root / f"module{i:03d}/res/drawable/icon.png"
            file.parent.mkdir(parents=True)
            file.write_bytes(rect(24 + i, 24 + i))
        for algorithm in ("indexed", "pruned", "exhaustive"):
            report = scan(root, preset="android", algorithm=algorithm)
            self.assertEqual(report["stats"]["candidates"], 0)
            self.assertEqual(report["visual"], [])
        other = root / "z/res/drawable/other.png"
        other.parent.mkdir(parents=True)
        other.write_bytes(rect(152, 152))
        for algorithm in ("indexed", "pruned", "exhaustive"):
            report = scan(root, preset="android", algorithm=algorithm)
            self.assertEqual(report["stats"]["candidates"], 128)
            self.assertEqual(len(report["visual"]), 128)

    def test_multiple_existing_outputs_with_scopes(self):
        image = self.root / "art/res/drawable/a.png"
        image.parent.mkdir(parents=True)
        image.write_bytes(rect(24, 24))
        outputs = dict(output=self.root / "report.json", html=self.root / "out.html",
                       snapshot=self.root / "snapshot.json")
        for path in outputs.values():
            path.write_bytes(b"old")
        opts = dict(preset="android", scope=["art/**"], relative_paths=True)
        report = scan(self.root, **opts, **outputs)
        self.assertEqual(report["groups"][0]["files"], ["art/res/drawable/a.png"])
        for path in outputs.values():
            path.unlink()
            os.link(image, path)
            with self.assertRaises(subprocess.CalledProcessError):
                scan(self.root, **opts, **outputs)
            self.assertTrue(os.path.samefile(image, path))
            path.unlink()
            path.write_bytes(b"old")

    def test_single_scope_and_prune(self):
        for folder in ("art/keep", "art/debug", "a", "outside"):
            path = self.root / folder / "icon.png"
            path.parent.mkdir(parents=True)
            path.write_bytes(rect(24, 24))
        for scope in ("art", Path("art"), "art/**"):
            result = scan(self.root, scope=scope, prune="**/debug", relative_paths=True)
            self.assertEqual(result["groups"][0]["files"], ["art/keep/icon.png"])

    def test_source_diff(self):
        base = self.root / "base"
        head = self.root / "head"
        for root in (base, head):
            for name in ("art/res/drawable/logo.png", "theme/res/drawable-night/logo.png",
                         "theme/res/drawable-hdpi/logo.png", "outside/x.png"):
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                size = 48 if "hdpi" in name else 24
                path.write_bytes(rect(size, size))
        opts = dict(preset="android", scope=["art", "theme/**/drawable*"], relative_paths=True)
        baseline = self.root / "base.json"
        old = scan(base, output=baseline, **opts)
        self.assertEqual(old["exact"], [])
        self.assertEqual(old["visual"], [])
        cfg = self.root / "rules.toml"
        cfg.write_text("merge = []", encoding="utf-8")
        self.assertEqual(scan(base, config=cfg, **opts)["exact"], [0])
        logo = head / "theme/res/drawable-night/logo.png"
        logo.rename(logo.with_name("copy.png"))
        snapshot = self.root / "snapshot.json"
        added = diff(head, baseline=baseline, snapshot=snapshot, **opts)
        self.assertEqual(added["exact"], [0])
        self.assertEqual(len(added["visual"]), 1)
        again = diff(head, baseline=snapshot, **opts)
        self.assertEqual(again["exact"], [])
        self.assertEqual(again["visual"], [])

    def test_scene_presets(self):
        expected = {("lineart-small.webp", "lineart.jpg"), ("comic-small.webp", "comic.jpg"), ("lake-small.webp", "lake.jpg"),
                    ("manga-small.webp", "manga.jpg"), ("portrait-low.jpg", "portrait.jpg"),
                    ("webtoon-small.webp", "webtoon.jpg")}
        icon = ("icon-small.png", "icon.png")

        def pairs(report):
            names = [Path(g["files"][0]).name for g in report["groups"]]
            self.assertFalse(any("error" in g for g in report["groups"]))
            return {tuple(sorted((names[p["left"]], names[p["right"]])))
                    for p in report["visual"]}

        r = scan("examples/images", level="similar")
        self.assertEqual((len(r["exact"]), len(r["pixels"])), (1, 1))
        self.assertEqual(pairs(r), expected | {icon})
        self.assertEqual(pairs(scan("examples/images")), expected)
        for preset in ("icons", "icons-density", "illustrations", "landscapes",
                       "portraits", "comics"):
            with self.subTest(preset=preset):
                r = scan("examples/images", config=f"presets/{preset}.toml")
                self.assertEqual(pairs(r), expected | {icon} if preset == "icons-density" else expected)
        icons = scan("examples/icons", config="presets/icons.toml")
        self.assertEqual(len(icons["groups"]), 18)
        self.assertFalse(pairs(icons))
        control = scan("examples/icon-controls", level="similar", threshold=0)["visual"][0]
        self.assertEqual(control["shape_score"], 1.0)
        self.assertLess(control["score"], .8)

    def test_score_controls(self):
        icons = "examples/icon-controls"
        html = self.root / "weighted.html"
        r = scan(icons, weights=(0, 1, 0), min_shape=1, html=html)
        self.assertEqual(r["visual"][0]["score"], 1)
        self.assertEqual(r["visual"][0]["reason"], "weighted")
        self.assertIn('"weights":[0.0,1.0,0.0]', html.read_text(encoding="utf-8"))
        for rule in (dict(min_structure=.9), dict(min_rgba=.9)):
            self.assertFalse(scan(icons, weights=(0, 1, 0), **rule)["visual"])
        self.assertFalse(scan("examples/images", include=["lake*"], min_shape=0)["visual"])
        r = scan("examples/images", include=["lake*"], weights=[2, 5, 1])
        p = r["visual"][0]
        self.assertIsNone(p["shape_score"])
        self.assertAlmostEqual(p["score"], (2*p["rgba_score"]+p["structure_score"])/3)
        r = scan("examples/images", min_shape=.85, min_structure=.88, min_rgba=.90)
        self.assertEqual(len(r["exact"]), 1)
        self.assertEqual(len(r["pixels"]), 1)
        self.assertTrue(all(p["shape_score"] >= .85 for p in r["visual"]))
        self.assertTrue(r["visual"])
        for weights in ([1, 0, 0], [0, 0, 1], [2, 3, 5]):
            opts = dict(weights=weights, threshold=.7)
            full = scan("examples/images", algorithm="exhaustive", **opts)
            for algorithm in ("pruned", "indexed"):
                self.assertEqual(full["visual"], scan("examples/images", algorithm=algorithm,
                                                       **opts)["visual"])
        for options in (dict(weights=[0,0,0]), dict(weights=[1,2]),
                        dict(min_rgba=1.1), dict(level="visual", min_shape=.8)):
            with self.assertRaises(subprocess.CalledProcessError):
                scan(icons, **options)

    def test_case_presets(self):
        for preset, name in [("lineart", "lineart"), ("products", "product"),
                             ("screens", "chart"), ("screens", "screen")]:
            folder = "examples/images" if name == "lineart" else "examples/cases"
            r = scan(folder, config=f"presets/{preset}.toml", include=[name+"*"])
            self.assertEqual(len(r["visual"]), 3 if name=="screen" else 1)
            self.assertTrue(all("error" not in g for g in r["groups"]))
        override = scan("examples/cases", config="presets/products.toml",
                        weights=(1,0,1), min_rgba=.85)
        self.assertEqual(override["scoring"]["weights"], [1,0,1])
        self.assertEqual(override["scoring"]["min_rgba"], .85)

    def test_mobile_codecs(self):
        # Two tiny encodings of a synthetic 64x64 blue square with a white center.
        (self.root / "blue.AVIF").write_bytes(base64.b64decode(
            "AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUEAAAD5bWV0YQAAAAAAAAAvaGRscgAAAAAAAAAAcGlj"
            "dAAAAAAAAAAAAAAAAFBpY3R1cmVIYW5kbGVyAAAAAA5waXRtAAAAAAABAAAAHmlsb2MAAAAARAAAAQABAAAA"
            "AQAAASEAAAA5AAAAKGlpbmYAAAAAAAEAAAAaaW5mZQIAAAAAAQAAYXYwMUNvbG9yAAAAAGppcHJwAAAAS2lw"
            "Y28AAAAUaXNwZQAAAAAAAABAAAAAQAAAABBwaXhpAAAAAAMICAgAAAAMYXYxQ4EgAAAAAAATY29scm5jbHgA"
            "AgACAACAAAAAF2lwbWEAAAAAAAAAAQABBAECgwQAAABBbWRhdAoJOBV//bQENACAMiwYAAAAUAAAQNf/L/vE"
            "nqZp+ue8+t6IuOV9uWSKkKsYd3BD93uWIyVEF7KMgA=="
        ))
        (self.root / "blue.heic").write_bytes(base64.b64decode(
            "AAAAJGZ0eXBoZWljAAAAAG1pZjFNaVBybWlhZk1pSEJoZWljAAABhW1ldGEAAAAAAAAAIWhkbHIAAAAAAAAA"
            "AHBpY3QAAAAAAAAAAAAAAAAAAAAAJGRpbmYAAAAcZHJlZgAAAAAAAAABAAAADHVybCAAAAABAAAADnBpdG0A"
            "AAAAAAEAAAAjaWluZgAAAAAAAQAAABVpbmZlAgAAAAABAABodmMxAAAAAOVpcHJwAAAAxGlwY28AAAATY29s"
            "cm5jbHgAAgACAAaAAAAADGNsbGkAywBAAAAAFGlzcGUAAAAAAAAAQAAAAEAAAAAJaXJvdAAAAAAQcGl4aQAA"
            "AAADCAgIAAAAcGh2Y0MBA3AAAACwAAAAAAAe8AD8/fj4AAALA6AAAQAXQAEMAf//A3AAAAMAsAAAAwAAAwAe"
            "cCShAAEAIkIBAQNwAAADALAAAAMAAAMAHqAUIEHBj4h7kWVTcCAgYAiiAAEACUQBwGFyyEBTJAAAABlpcG1h"
            "AAAAAAAAAAEAAQaBAgMFhoQAAAAeaWxvYwAAAABEAAABAAEAAAABAAABuQAAAEQAAAABbWRhdAAAAAAAAABU"
            "AAAAQCgBr6NfKpBR/+rQ/X/Gz//sF36JiyE0/vNd/+TLq4OetXc/LJMTI//5uP//np8X/HIg6TVAGbzMfDuI"
            "gC2gErA="
        ))
        report = scan(self.root)
        self.assertEqual([g["width"] for g in report["groups"]], [64, 64])
        self.assertGreater(report["visual"][0]["score"], .94)


if __name__ == "__main__":
    unittest.main()
