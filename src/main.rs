mod output;
use anyhow::{Context, Result, ensure};
use clap::{Parser, ValueEnum};
use pickin::{
    Algorithm, Aspect, Config, JsonLinesCache, Mode, Record, Scoring, VERSION, scan,
    scan_with_cache,
};
use rayon::prelude::*;
use serde::Deserialize;
use std::{
    fs,
    io::{self, BufWriter, Write},
    path::PathBuf,
    process::{Command, Stdio},
};

#[derive(ValueEnum, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Scan,
    Diff,
    Features,
}
#[derive(ValueEnum, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Level {
    Exact,
    Visual,
    Similar,
}

#[derive(Parser, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[command(
    version,
    about = "Find duplicate images in trusted build artifacts and source directories"
)]
struct Args {
    /// TOML defaults. Explicit CLI options take precedence.
    #[arg(short, long)]
    #[serde(skip)]
    config: Option<PathBuf>,
    /// Defaults to scan. Features writes versioned JSONL.
    #[arg(value_enum)]
    action: Option<Action>,
    /// ZIP/APK/AAB/IPA, directories or images
    inputs: Vec<PathBuf>,
    /// Directory defaults for a platform
    #[arg(long, value_enum)]
    preset: Option<pickin::Preset>,
    /// Select a relative directory or path glob (repeatable, quote globs in the shell)
    #[arg(long)]
    scope: Vec<PathBuf>,
    /// Read files excluded by .gitignore
    #[arg(long)]
    no_gitignore: bool,
    #[arg(skip)]
    merge: Option<Vec<pickin::MergeRule>>,
    #[arg(skip)]
    drawable_xml: Option<bool>,
    /// Replace preset directory exclusions with these globs (repeatable)
    #[arg(long)]
    prune: Option<Vec<String>>,
    /// Repeatable glob replacing default image selection
    #[arg(short, long)]
    include: Vec<String>,
    /// Repeatable exclusion glob
    #[arg(short = 'x', long)]
    exclude: Vec<String>,
    #[arg(short, long, value_enum)]
    level: Option<Level>,
    /// Minimum visual score, 0 to 1
    #[arg(short, long)]
    threshold: Option<f64>,
    /// Minimum color score, 0 to 1
    #[arg(long)]
    min_rgba: Option<f64>,
    /// Minimum foreground score, excludes missing masks (similar mode)
    #[arg(long)]
    min_shape: Option<f64>,
    /// Minimum structure score, 0 to 1
    #[arg(long)]
    min_structure: Option<f64>,
    /// Replace the built-in score with relative weights for color, shape, structure
    #[arg(long, value_delimiter = ',', value_name = "RGBA,SHAPE,STRUCTURE")]
    weights: Vec<f64>,
    /// Relative aspect ratio tolerance: 0.05 or 5% (default), 0 for equal ratios, off to disable
    #[arg(long)]
    aspect_tolerance: Option<Aspect>,
    /// Read-only cache executable, launched once per lookup batch
    #[arg(long)]
    cache_command: Option<PathBuf>,
    /// Exchange cache requests with a parent CI driver over JSON lines
    #[arg(long)]
    #[serde(skip)]
    cache_stdio: bool,
    /// One cache process per non-exact scan, reused across batches. Repeat for arguments
    #[arg(long)]
    cache_worker: Vec<String>,
    /// Visual search: indexed (bounded, default), pruned (complete), exhaustive (all eligible pairs)
    #[arg(long, value_enum)]
    algorithm: Option<Algorithm>,
    /// Indexed search budget per representative (default 64). Higher uses more memory and work to find more matches
    #[arg(long)]
    candidates: Option<usize>,
    /// Only report matches across distinct inputs, ignoring duplicates confined to one input
    #[arg(long)]
    cross_only: bool,
    /// Replace built-in visual search and scoring. Repeat for arguments, use - for parent
    #[arg(long)]
    matcher: Vec<String>,
    /// Report paths relative to each input root, omitting local paths and archive names
    #[arg(long)]
    relative_paths: bool,
    /// Full JSON report to exclude existing findings (required for diff)
    #[arg(long)]
    baseline: Option<PathBuf>,
    /// Save the full JSON report for the next baseline
    #[arg(long)]
    snapshot: Option<PathBuf>,
    /// Write a standalone offline HTML comparison alongside normal output
    #[arg(long)]
    html: Option<PathBuf>,
    /// Write JSON, .html or feature JSONL to file
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// Rayon worker count
    #[arg(short, long)]
    jobs: Option<usize>,
    /// Write scan results as JSON
    #[arg(long)]
    json: bool,
}

fn main() -> Result<()> {
    let args = Args::parse();
    let cfg: Args = match args.config {
        Some(path) => {
            toml::from_str(&fs::read_to_string(&path).with_context(|| path.display().to_string())?)?
        }
        None => Args::default(),
    };
    let inputs = if args.inputs.is_empty() {
        cfg.inputs
    } else {
        args.inputs
    };
    ensure!(
        !inputs.is_empty(),
        "provide inputs via scan <INPUTS>... or -c <FILE>"
    );
    let weights = if args.weights.is_empty() {
        cfg.weights
    } else {
        args.weights
    };
    let scoring = Scoring {
        min_rgba: args.min_rgba.or(cfg.min_rgba),
        min_shape: args.min_shape.or(cfg.min_shape),
        min_structure: args.min_structure.or(cfg.min_structure),
        weights: if weights.is_empty() {
            None
        } else {
            Some(
                weights
                    .try_into()
                    .map_err(|_| anyhow::anyhow!("expected three weights: rgba,shape,structure"))?,
            )
        },
    };
    let mut config = Config {
        output_paths: vec![],
        preset: args.preset.or(cfg.preset),
        scope: if args.scope.is_empty() {
            cfg.scope
        } else {
            args.scope
        },
        no_gitignore: args.no_gitignore || cfg.no_gitignore,
        merge: cfg.merge,
        drawable_xml: cfg.drawable_xml,
        prune: args.prune.or(cfg.prune),
        relative_paths: args.relative_paths || cfg.relative_paths,
        scoring,
        include: if args.include.is_empty() {
            cfg.include
        } else {
            args.include
        },
        exclude: if args.exclude.is_empty() {
            cfg.exclude
        } else {
            args.exclude
        },
        cache_command: args.cache_command.clone().or(cfg.cache_command),
        aspect_tolerance: args
            .aspect_tolerance
            .or(cfg.aspect_tolerance)
            .unwrap_or_default(),
        algorithm: args.algorithm.or(cfg.algorithm).unwrap_or_default(),
        candidates: args.candidates.or(cfg.candidates),
        cross_only: args.cross_only || cfg.cross_only,
        matcher: if !args.matcher.is_empty() {
            args.matcher
        } else if args.algorithm.is_some() {
            vec![]
        } else {
            cfg.matcher
        },
    };
    let threshold = args.threshold.or(cfg.threshold);
    let action = args.action.or(cfg.action).unwrap_or(Action::Scan);
    let baseline = args.baseline.or(cfg.baseline);
    let snapshot = args.snapshot.or(cfg.snapshot);
    ensure!(
        !matches!(action, Action::Diff) || baseline.is_some(),
        "diff requires --baseline <FULL.json>"
    );
    ensure!(
        !matches!(action, Action::Features) || (baseline.is_none() && snapshot.is_none()),
        "features does not support baseline or snapshot"
    );
    let mode = match action {
        Action::Features => Mode::Features,
        Action::Scan | Action::Diff => {
            match args.level.or(cfg.level).unwrap_or(if scoring.uses_shape() {
                Level::Similar
            } else {
                Level::Visual
            }) {
                Level::Exact => Mode::Exact,
                Level::Visual => Mode::Visual(threshold.unwrap_or(0.94)),
                Level::Similar => Mode::Similar(threshold.unwrap_or(0.80)),
            }
        }
    };
    if let Some(n) = args.jobs.or(cfg.jobs) {
        ensure!(n > 0, "jobs must be positive");
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build_global()?;
    }
    let mut output = args.output.or(cfg.output);
    let html_only = output.as_ref().is_some_and(|p| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("html"))
    });
    let html = if html_only {
        output.take()
    } else {
        args.html.or(cfg.html)
    };
    ensure!(
        html.is_none() || !matches!(mode, Mode::Features),
        "HTML requires scan or diff"
    );
    config.output_paths = [&output, &html, &snapshot]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    let old: Option<pickin::Report> = baseline
        .as_ref()
        .map(|path| -> Result<_> {
            let data = fs::read(path).with_context(|| path.display().to_string())?;
            serde_json::from_slice(&data).context("expected a full JSON baseline")
        })
        .transpose()?;
    if let Some(old) = &old {
        old.validate_baseline()?;
    }
    let worker = if !args.cache_worker.is_empty() {
        args.cache_worker
    } else if args.cache_command.is_some() {
        vec![]
    } else {
        cfg.cache_worker
    };
    let mut report = if args.cache_stdio {
        let mut cache = JsonLinesCache(
            io::BufReader::new(io::stdin()),
            BufWriter::new(io::stdout()),
        );
        scan_with_cache(&inputs, &config, mode, Some(&mut cache))?
    } else if !worker.is_empty() && !matches!(mode, Mode::Exact) {
        let mut child = Command::new(&worker[0])
            .args(&worker[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("cache worker")?;
        let result = {
            let mut cache = JsonLinesCache(
                io::BufReader::new(child.stdout.take().unwrap()),
                BufWriter::new(child.stdin.take().unwrap()),
            );
            scan_with_cache(&inputs, &config, mode, Some(&mut cache))
        };
        let status = child.wait()?;
        ensure!(status.success(), "cache worker exited with {status}");
        result?
    } else {
        scan(&inputs, &config, mode)?
    };
    let [output, html, snapshot] = output::stage([output, html, snapshot], baseline.as_deref())?;
    if let Some(file) = &snapshot {
        let path = file.path();
        let mut writer = BufWriter::new(fs::File::create(path)?);
        serde_json::to_writer(&mut writer, &report)?;
        writer.flush()?;
    }
    if let Some(old) = old {
        report.retain_new(&old)?;
    }
    if let Some(file) = &html {
        pickin::html::write(&report, file.path())?;
    }
    let json =
        args.json || cfg.json || output.is_some() || args.cache_stdio || config.matcher == ["-"];
    for warning in &report.warnings {
        eprintln!("{warning}");
    }
    for group in &report.groups {
        if let Some(e) = &group.error {
            eprintln!("{}: {e}", group.files[0]);
        }
    }
    if !html_only && (html.is_none() || json) {
        let writer: Box<dyn Write> = match &output {
            Some(file) => Box::new(fs::File::create(file.path())?),
            None => Box::new(io::stdout().lock()),
        };
        write_report(report, mode, json, BufWriter::new(writer))?;
    }
    for file in [output, html, snapshot].into_iter().flatten() {
        file.publish()?;
    }
    Ok(())
}

fn write_report(report: pickin::Report, mode: Mode, json: bool, mut out: impl Write) -> Result<()> {
    if matches!(mode, Mode::Features) {
        // Encode Base64 and JSON in parallel, retaining input order and bounding
        // the temporary output to one batch even for very large feature dumps.
        let mut records = report.groups.into_iter().filter_map(|g| {
            Some(Record {
                version: VERSION.into(),
                sha256: g.sha256,
                feature: g.feature?,
            })
        });
        loop {
            let batch: Vec<_> = records.by_ref().take(512).collect();
            if batch.is_empty() {
                break;
            }
            let blocks = batch
                .par_chunks(32)
                .map(|chunk| {
                    let mut bytes = Vec::with_capacity(chunk.len() * 2560);
                    for record in chunk {
                        serde_json::to_writer(&mut bytes, record)?;
                        bytes.push(b'\n');
                    }
                    Ok(bytes)
                })
                .collect::<serde_json::Result<Vec<_>>>()?;
            for block in blocks {
                out.write_all(&block)?;
            }
        }
    } else if json {
        serde_json::to_writer(&mut out, &report)?;
        writeln!(out)?;
    } else {
        let files = |i: usize| report.groups[i].files.join(" | ");
        for &i in &report.exact {
            writeln!(out, "exact  {}  {}", report.groups[i].sha256, files(i))?;
        }
        for ids in &report.pixels {
            writeln!(
                out,
                "pixels  {}",
                ids.iter()
                    .copied()
                    .map(files)
                    .collect::<Vec<_>>()
                    .join(" | ")
            )?;
        }
        for p in &report.visual {
            writeln!(
                out,
                "{} {:.4}  {} <> {}",
                p.reason,
                p.score,
                files(p.left),
                files(p.right)
            )?;
        }
        writeln!(
            out,
            "{} files, {} unique, {} cache hits, {} exact groups, {} pixel groups, {} visual pairs",
            report.groups.iter().map(|g| g.files.len()).sum::<usize>(),
            report.groups.len(),
            report.cache_hits,
            report.exact.len(),
            report.pixels.len(),
            report.visual.len()
        )?;
    }
    out.flush()?;
    Ok(())
}
