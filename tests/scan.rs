use image::{ImageFormat, Rgba, RgbaImage};
use pickin::{Config, Mode, Strategy, compare, extract, scan};
use std::{
    fs,
    io::{Cursor, Write},
    process::Command,
};
use tempfile::tempdir;
use zip::{ZipWriter, write::SimpleFileOptions};

fn icon(size: u32, color: [u8; 4], badge: bool, format: ImageFormat) -> Vec<u8> {
    let img = RgbaImage::from_fn(size, size, |x, y| {
        let center = |v| (size * 3 / 8..size * 5 / 8).contains(&v);
        if badge && x >= size * 3 / 4 && y < size / 4 {
            Rgba([255, 0, 0, 255])
        } else if center(x) || center(y) {
            Rgba(color)
        } else {
            Rgba([0; 4])
        }
    });
    let mut out = Cursor::new(vec![]);
    img.write_to(&mut out, format).unwrap();
    out.into_inner()
}
fn png(size: u32) -> Vec<u8> {
    icon(size, [0, 0, 255, 255], false, ImageFormat::Png)
}

#[test]
fn archive_filters_and_exact_without_decode() {
    let d = tempdir().unwrap();
    let path = d.path().join("a.apk");
    let mut zip = ZipWriter::new(fs::File::create(&path).unwrap());
    for name in [
        "r/x.png",
        "res/y.png",
        "assets/z.png",
        "classes.dex",
        "other/a.png",
        "custom/no_ext",
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(b"opaque").unwrap();
    }
    zip.finish().unwrap();
    let report = scan(std::slice::from_ref(&path), &Config::default(), Mode::Exact).unwrap();
    assert_eq!(report.exact, [0]);
    assert_eq!(report.groups[0].files.len(), 3);
    assert!(report.groups[0].error.is_none());
    let cfg = Config {
        include: vec!["custom/**".into(), "r/**".into()],
        exclude: vec!["r/**".into()],
        ..Default::default()
    };
    let report = scan(std::slice::from_ref(&path), &cfg, Mode::Visual(0.94)).unwrap();
    assert_eq!(report.groups.len(), 1);
    assert!(report.groups[0].files[0].ends_with("custom/no_ext"));
    assert!(report.groups[0].error.is_some());
    for ext in ["ipa", "zip", "aab"] {
        let other = path.with_extension(ext);
        fs::copy(&path, &other).unwrap();
        assert_eq!(
            scan(&[other], &Config::default(), Mode::Exact)
                .unwrap()
                .groups[0]
                .files
                .len(),
            4
        );
    }
}

#[test]
fn icon_layers() {
    let d = tempdir().unwrap();
    let files = [
        ("a.png", png(32)),
        ("b.png", png(32)),
        (
            "c.webp",
            icon(32, [0, 0, 255, 255], false, ImageFormat::WebP),
        ),
        ("d.png", png(64)),
        ("e.png", icon(32, [0, 0, 255, 255], true, ImageFormat::Png)),
        ("f.png", icon(32, [255, 0, 0, 255], false, ImageFormat::Png)),
    ];
    for (name, data) in files {
        fs::write(d.path().join(name), data).unwrap();
    }
    let run = |t| scan(&[d.path().into()], &Config::default(), Mode::Visual(t)).unwrap();
    let r = run(0.94);
    assert_eq!(r.exact, [0]);
    assert_eq!(r.pixels, [vec![0, 1]]);
    assert_eq!(r.visual.len(), 1);
    assert_eq!((r.visual[0].left, r.visual[0].right), (0, 2));
    let similar = run(0.80);
    assert_eq!(similar.visual.len(), 3);
    assert!(similar.visual.iter().all(|p| p.left != 4 && p.right != 4));
}

#[test]
fn config_only_cli_overrides_and_cache() {
    let d = tempdir().unwrap();
    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_pickin"));
        cmd.current_dir(d.path()).args(["-c", "scan.toml"]);
        cmd
    };
    fs::write(
        d.path().join("scan.toml"),
        "inputs=['a.png','b.png']\njson=true\nlevel='exact'",
    )
    .unwrap();
    fs::write(d.path().join("a.png"), png(32)).unwrap();
    fs::write(d.path().join("b.png"), png(64)).unwrap();
    let output = cli().output().unwrap();
    assert!(output.status.success());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["visual"], serde_json::json!([]));
    let output = cli().arg("features").output().unwrap();
    assert!(output.status.success());
    let rows = String::from_utf8(output.stdout).unwrap();
    assert_eq!(rows.lines().count(), 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut stale: serde_json::Value =
            serde_json::from_str(rows.lines().nth(1).unwrap()).unwrap();
        stale["version"] = "rgba16-edges-v1".into();
        stale["feature"].as_object_mut().unwrap().remove("edges");
        fs::write(
            d.path().join("hit"),
            format!("{}\n{stale}", rows.lines().next().unwrap()),
        )
        .unwrap();
        let script = d.path().join("lookup");
        fs::write(
            &script,
            "#!/bin/sh\n[ \"$1\" = rgba16-edges-v2 ] && [ $# = 3 ] && cat hit\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        let out = cli()
            .args(["-l", "visual", "--cache-command", "./lookup"])
            .output()
            .unwrap();
        assert!(out.status.success());
        let r: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(r["cache_hits"], 1);
        assert_eq!(r["visual"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn pruning_matches_exhaustive() {
    let features: Vec<_> = (0..24u8)
        .map(|i| {
            extract(&icon(
                32,
                [i * 10, 100, 20, 255],
                i % 2 == 0,
                ImageFormat::Png,
            ))
            .unwrap()
        })
        .collect();
    for t in [0., 0.8, 0.94, 1.] {
        let run = |strategy| {
            let mut pairs: Vec<_> = compare(features.iter().enumerate(), t, strategy)
                .unwrap()
                .into_iter()
                .map(|p| (p.left.min(p.right), p.left.max(p.right), p.score.to_bits()))
                .collect();
            pairs.sort_unstable();
            pairs
        };
        assert_eq!(run(Strategy::Pruned), run(Strategy::Exhaustive));
    }
}

#[test]
fn jpeg_reencoding_and_streaming_hash() {
    let dir = tempdir().unwrap();
    let img = image::RgbImage::from_fn(64, 64, |x, y| {
        if (17..47).contains(&x) && (17..47).contains(&y) {
            image::Rgb([30, 60, 150])
        } else {
            image::Rgb([255; 3])
        }
    });
    img.save(dir.path().join("a.png")).unwrap();
    img.save(dir.path().join("b.jpg")).unwrap();
    let paths = [dir.path().into()];
    let exact = scan(&paths, &Config::default(), Mode::Exact).unwrap();
    let report = scan(&paths, &Config::default(), Mode::Visual(0.94)).unwrap();
    assert_eq!(report.visual.len(), 1);
    for (a, b) in exact.groups.iter().zip(&report.groups) {
        assert_eq!(a.sha256, b.sha256);
        assert_eq!(a.bytes, b.bytes);
    }
}

#[test]
fn same_hash_across_batches_gets_one_extraction_and_no_pairs() {
    let d = tempdir().unwrap();
    let data = png(32);
    let path = d.path().join("copies.zip");
    let mut zip = ZipWriter::new(fs::File::create(&path).unwrap());
    for i in 0..130 {
        zip.start_file(format!("{i}.png"), SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap();
    let report = scan(&[path], &Config::default(), Mode::Similar(0.8)).unwrap();
    assert_eq!(report.extractions, 1);
    assert_eq!(report.groups[0].files.len(), 130);
    assert_eq!(report.stats.candidates, Some(0));
    assert!(report.visual.is_empty());
}

#[test]
fn p2_finds_tints_and_badges_but_excludes_other_shapes() {
    let d = tempdir().unwrap();
    for (i, (color, badge)) in [
        ([0, 0, 255, 255], false),
        ([255, 0, 0, 255], false),
        ([0, 0, 255, 255], true),
    ]
    .into_iter()
    .enumerate()
    {
        fs::write(
            d.path().join(format!("{i}.png")),
            icon(32, color, badge, ImageFormat::Png),
        )
        .unwrap();
    }
    fs::write(d.path().join("z.svg"),r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="5" fill="blue"/></svg>"#).unwrap();
    let r = scan(&[d.path().into()], &Config::default(), Mode::Similar(0.8)).unwrap();
    assert_eq!(r.groups.len(), 4);
    assert!(r.groups.iter().all(|g| g.error.is_none()));
    assert_eq!(r.visual.len(), 3);
    assert!(r.visual.iter().all(|p| p.right < 3));
    assert_eq!(r.visual[0].reason, "shape");
    assert!(r.visual[0].rgba_score.unwrap() < 0.8);
}

#[test]
fn bounded_even_when_every_signature_collides() {
    use pickin::{Algorithm, Sample, search};
    let f = extract(&png(32)).unwrap();
    let samples: Vec<_> = (0..300)
        .map(|id| Sample {
            id,
            feature: &f,
            source: None,
        })
        .collect();
    let (pairs, stats) = search(
        &samples,
        0.9,
        true,
        Algorithm::Indexed,
        16,
        Default::default(),
    )
    .unwrap();
    assert!(stats.approximate);
    assert_eq!(stats.candidates, Some(pairs.len()));
    assert!(pairs.len() <= 300 * 16);
    assert!(pairs.len() >= 299);
    assert!(
        pairs
            .windows(2)
            .all(|p| (p[0].left, p[0].right) < (p[1].left, p[1].right))
    );
}

#[test]
fn a_shared_button_rim_cannot_hide_different_glyphs() {
    let d = tempdir().unwrap();
    for (name, vertical, fill) in [
        ("a", true, "blue"),
        ("b", false, "blue"),
        ("c", true, "red"),
    ] {
        let vertical_stroke = if vertical {
            r#"<rect x="29" y="17" width="6" height="30" fill="white"/>"#
        } else {
            ""
        };
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64">
          <circle cx="32" cy="32" r="30" fill="{fill}"/>
          <rect x="17" y="29" width="30" height="6" fill="white"/>{vertical_stroke}</svg>"#
        );
        fs::write(d.path().join(format!("{name}.svg")), svg).unwrap();
    }
    let paths = [d.path().to_owned()];
    let all = scan(&paths, &Config::default(), Mode::Similar(0.)).unwrap();
    assert_eq!(all.visual.len(), 3);
    let mismatch = &all.visual[0];
    assert_eq!((mismatch.left, mismatch.right), (0, 1));
    assert_eq!(mismatch.shape_score, Some(1.));
    assert!(mismatch.structure_score.unwrap() < 0.8);
    assert!(mismatch.score < 0.8);
    let r = scan(&paths, &Config::default(), Mode::Similar(0.8)).unwrap();
    assert_eq!(r.visual.len(), 1);
    assert_eq!((r.visual[0].left, r.visual[0].right), (0, 2));
}

#[test]
fn weighted_and_masked_pruning_matches_exhaustive() {
    use pickin::{Algorithm, Scoring};
    let dir = tempdir().unwrap();
    for i in 0..8 {
        let color = [30 * i, 70, 220, 255];
        let path = dir.path().join(format!("{i}.png"));
        if i < 6 {
            fs::write(
                path,
                icon(32 << (i % 2), color, i % 3 == 0, ImageFormat::Png),
            )
            .unwrap();
        } else {
            RgbaImage::from_pixel(32, 32, Rgba(color))
                .save(path)
                .unwrap();
        }
    }
    let inputs = [dir.path().to_owned()];
    for scoring in [
        Scoring::default(),
        Scoring {
            weights: Some([1., 8., 1.]),
            ..Default::default()
        },
        Scoring {
            weights: Some([3., 0., 7.]),
            min_rgba: Some(0.7),
            min_structure: Some(0.65),
            ..Default::default()
        },
        Scoring {
            min_shape: Some(0.8),
            ..Default::default()
        },
    ] {
        for threshold in [0., 0.8, 1.] {
            let run = |algorithm| {
                let config = Config {
                    scoring,
                    algorithm,
                    ..Default::default()
                };
                let result = scan(&inputs, &config, Mode::Similar(threshold)).unwrap();
                serde_json::to_value(result.visual).unwrap()
            };
            let expected = run(Algorithm::Exhaustive);
            assert_eq!(run(Algorithm::Indexed), expected);
            assert_eq!(run(Algorithm::Pruned), expected);
        }
    }
}

fn put(root: &std::path::Path, name: &str, data: &[u8]) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

#[test]
fn directory_gitignore_requires_git_and_can_be_disabled() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    put(root, ".gitignore", b"generated/\n");
    put(root, "app/.gitignore", b"*.png\n!keep.png\n");
    for name in [
        "generated/out.png",
        "app/drop.png",
        "app/keep.png",
        "plain.png",
    ] {
        put(root, name, b"x");
    }
    let count = |cfg: &Config| {
        scan(&[root.to_owned()], cfg, Mode::Exact).unwrap().groups[0]
            .files
            .len()
    };
    assert_eq!(count(&Config::default()), 4);
    fs::create_dir(root.join(".git")).unwrap();
    put(root, ".git/config.png", b"x");
    assert_eq!(count(&Config::default()), 2);
    assert_eq!(
        count(&Config {
            no_gitignore: true,
            ..Default::default()
        }),
        4
    );
}

#[test]
fn platform_presets_allow_custom_layouts() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    for name in [
        "brand/art/x.png",
        "brand/src/unusual/res/drawable/icon.png",
        "brand/src/test/resources/test.png",
        "brand/src/unusual/java/code.png",
        "brand/build/generated.png",
        "branding/img.png",
        "theme/paint.png",
        "brand/style.css",
    ] {
        put(root, name, b"x");
    }
    let inputs = [root.to_owned()];
    for preset in [
        pickin::Preset::Android,
        pickin::Preset::Ios,
        pickin::Preset::Harmony,
        pickin::Preset::Kmp,
    ] {
        let cfg = Config {
            preset: Some(preset),
            scope: vec!["theme".into(), "./brand/art".into()],
            ..Default::default()
        };
        let report = scan(&inputs, &cfg, Mode::Exact).unwrap();
        assert_eq!(report.groups[0].files.len(), 2);
    }
    let cfg: Config = toml::from_str(
        r#"
preset = "android"
scope = ["brand","theme","brand/art"]
relative_paths = true
"#,
    )
    .unwrap();
    let report = scan(&inputs, &cfg, Mode::Exact).unwrap();
    assert_eq!(
        report.groups[0].files,
        [
            "brand/art/x.png",
            "brand/src/unusual/res/drawable/icon.png",
            "theme/paint.png"
        ]
    );
}

#[test]
fn custom_merge_namespaces_and_keys() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let inputs = [root.to_owned()];
    put(root, "one/dark/icon.png", b"x");
    put(root, "one/light/icon.webp", b"x");
    let run = |key: &str| {
        let cfg: Config = toml::from_str(&format!(
            r#"
[[merge]]
paths=["one/**"]
key="{key}"
[[merge]]
paths=["two/**"]
key="{key}"
"#
        ))
        .unwrap();
        scan(&inputs, &cfg, Mode::Exact).unwrap().exact
    };
    assert!(run("stem").is_empty());
    assert_eq!(run("filename"), [0]);
    put(root, "two/icon.png", b"x");
    assert_eq!(run("stem"), [0]);
}

#[test]
fn source_android_resource_identity() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let inputs = [root.to_owned()];
    let cfg = Config {
        preset: Some(pickin::Preset::Android),
        ..Default::default()
    };
    put(root, "app/src/main/res/drawable/a.png", &png(24));
    put(root, "lib/src/main/res/drawable-mdpi/a.png", &png(24));
    put(root, "lib/src/main/res/drawable-hdpi/a.png", &png(48));
    put(
        root,
        "lib/src/main/res/drawable-night/a.bmp",
        &icon(24, [0, 0, 255, 255], false, ImageFormat::Bmp),
    );
    let normal = scan(&inputs, &Config::default(), Mode::Visual(0.8)).unwrap();
    assert_eq!(
        (normal.exact.len(), normal.pixels.len(), normal.visual.len()),
        (1, 1, 1)
    );
    let report = scan(&inputs, &cfg, Mode::Visual(0.8)).unwrap();
    assert_eq!(report.extractions, 3);
    assert!(report.exact.is_empty() && report.pixels.is_empty() && report.visual.is_empty());
    put(
        root,
        "z/res/mipmap/a.bmp",
        &icon(24, [0, 0, 255, 255], false, ImageFormat::Bmp),
    );
    let report = scan(&inputs, &cfg, Mode::Visual(0.8)).unwrap();
    assert_eq!(
        (report.exact.len(), report.pixels.len(), report.visual.len()),
        (1, 1, 1)
    );
}

#[test]
fn source_vector_rendering() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let vector = r##"<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="24dp" android:height="24dp" android:viewportWidth="24" android:viewportHeight="24"><path android:fillColor="#FF0000FF" android:pathData="M0,0H12V12H0Z"/></vector>"##;
    put(root, "res/drawable/a.xml", vector.as_bytes());
    put(
        root,
        "res/drawable/b.xml",
        vector
            .replace("#FF0000FF", "#00f")
            .replace("><", ">\n<")
            .as_bytes(),
    );
    put(
        root,
        "res/drawable/c.xml",
        vector.replace("#FF0000FF", "@color/blue").as_bytes(),
    );
    put(root, "res/layout/view.xml", b"ignored");
    let inputs = [root.to_owned()];
    assert!(
        scan(&inputs, &Config::default(), Mode::Exact)
            .unwrap()
            .groups
            .is_empty()
    );
    let cfg = Config {
        preset: Some(pickin::Preset::Android),
        relative_paths: true,
        ..Default::default()
    };
    let report = scan(&inputs, &cfg, Mode::Visual(0.9)).unwrap();
    assert_eq!(report.groups.len(), 3);
    assert_eq!(report.groups[0].width, Some(24));
    assert_eq!(report.pixels, [vec![0, 1]]);
    assert!(report.groups[2].error.is_some());
}

#[test]
fn scope_globs_select_nested_modules_once_before_decoding() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    for name in [
        "Android/app/res/icon.png",
        "Android/shared/src/commonMain/banner.png",
        "KMP/a/src/androidMain/res/logo.png",
        "KMP/b/deep/src/commonMain/art/card.png",
        "src/commonMain/top.png",
        "KMP/a/src/iosMain/res/apple.png",
        "KMP/build/src/commonMain/generated.png",
        "src/commonMain/old.png",
        "src/commonMain/style.css",
        "AndroidOther/icon.png",
    ] {
        put(root, name, b"x");
    }
    let inputs = [root.to_owned()];
    let mut cfg: Config = toml::from_str(
        r#"
preset = "android"
relative_paths = true
scope = ["Android/**", "**/src/{commonMain,androidMain}/**"]
exclude = ["**/old.png"]
"#,
    )
    .unwrap();
    let files = |cfg: &Config| {
        scan(&inputs, cfg, Mode::Exact)
            .unwrap()
            .groups
            .remove(0)
            .files
    };
    assert_eq!(
        files(&cfg),
        [
            "Android/app/res/icon.png",
            "Android/shared/src/commonMain/banner.png",
            "KMP/a/src/androidMain/res/logo.png",
            "KMP/b/deep/src/commonMain/art/card.png",
            "src/commonMain/top.png",
        ]
    );
    cfg.scope = vec![
        "./KMP/*/src/androidMain".into(),
        "KMP/*/src/commonMain".into(),
    ];
    assert_eq!(files(&cfg), ["KMP/a/src/androidMain/res/logo.png"]);
    cfg.scope = vec!["KMP/**/car?.png".into()];
    assert_eq!(files(&cfg), ["KMP/b/deep/src/commonMain/art/card.png"]);
    cfg.scope = vec![".".into()];
    assert_eq!(files(&cfg).len(), 7);
    for invalid in ["KMP/[", "../**"] {
        cfg.scope = vec![invalid.into()];
        assert!(scan(&inputs, &cfg, Mode::Exact).is_err());
    }
}

#[test]
fn android_rules_recognize_resource_roots() {
    let tmp = tempdir().unwrap();
    let app = tmp.path();
    let vector=br##"<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="24dp" android:height="24dp" android:viewportWidth="24" android:viewportHeight="24"><path android:fillColor="#F00" android:pathData="M0,0H12V12H0Z"/></vector>"##;
    put(app, "res/drawable/a.png", &png(24));
    put(app, "res/drawable-hdpi/a.png", &png(24));
    put(app, "res/drawable/b.xml", vector);
    for relative_paths in [false, true] {
        let cfg = Config {
            preset: Some(pickin::Preset::Android),
            relative_paths,
            ..Default::default()
        };
        for roots in [
            vec![app.to_owned()],
            vec![app.join("res")],
            vec![app.join("res/drawable"), app.join("res/drawable-hdpi")],
        ] {
            let report = scan(&roots, &cfg, Mode::Visual(0.95)).unwrap();
            assert!(report.exact.is_empty());
            assert_eq!(report.groups.len(), 2);
            let xml = report
                .groups
                .iter()
                .find(|g| g.files[0].ends_with("b.xml"))
                .unwrap();
            assert_eq!(xml.width, Some(24));
            if relative_paths && roots.len() == 2 {
                assert_eq!(xml.files, ["b.xml"]);
            }
        }
    }
}

#[test]
fn cross_only_needs_one_pair_with_both_different_names_and_inputs() {
    let tmp = tempdir().unwrap();
    let roots = [tmp.path().join("one"), tmp.path().join("two")];
    let cfg = Config {
        preset: Some(pickin::Preset::Android),
        cross_only: true,
        ..Default::default()
    };
    for same_pixels in [false, true] {
        let x = png(24);
        let y = if same_pixels {
            icon(24, [0, 0, 255, 255], false, ImageFormat::Bmp)
        } else {
            png(48)
        };
        for (i, root) in roots.iter().enumerate() {
            put(root, "res/drawable/a.png", if i == 0 { &x } else { &y });
            put(root, "res/drawable/b.png", if i == 1 { &x } else { &y });
        }
        let r = scan(&roots, &cfg, Mode::Visual(0.8)).unwrap();
        assert_eq!(r.exact.len(), 2);
        assert!(r.visual.is_empty() && r.pixels.is_empty());
        assert_eq!(r.stats.candidates, Some(0));
        put(&roots[0], "res/drawable/c.png", &x);
        let valid = scan(&roots, &cfg, Mode::Visual(0.8)).unwrap();
        assert_eq!(
            (valid.pixels.len(), valid.visual.len()),
            if same_pixels { (1, 0) } else { (0, 1) }
        );
        fs::remove_file(roots[0].join("res/drawable/c.png")).unwrap();
    }
}
