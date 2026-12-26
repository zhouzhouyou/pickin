use crate::{Pair, Sample, VERSION};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    collections::HashMap,
    io::{self, BufWriter, Write},
    process::{Command, Stdio},
};

#[derive(Serialize)]
struct Query<'a> {
    op: &'static str,
    version: &'static str,
    samples: &'a [Sample<'a>],
    threshold: f64,
    similar: bool,
    candidates: usize,
    aspect_tolerance: Option<f64>,
}

pub fn run(
    command: &[String],
    samples: &[Sample<'_>],
    threshold: f64,
    similar: bool,
    candidates: usize,
    tolerance: crate::Aspect,
    scoring: &crate::Scoring,
) -> Result<Vec<Pair>> {
    let query = Query {
        op: "match",
        version: VERSION,
        samples,
        threshold,
        similar,
        candidates,
        aspect_tolerance: tolerance.0,
    };
    let write = |writer: &mut dyn Write| -> Result<()> {
        let mut out = BufWriter::new(writer);
        serde_json::to_writer(&mut out, &query)?;
        writeln!(out)?;
        out.flush()?;
        Ok(())
    };
    let mut pairs: Vec<Pair> = if command == ["-"] {
        write(&mut io::stdout().lock())?;
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        serde_json::from_str(&line)?
    } else {
        let mut child = Command::new(&command[0])
            .args(&command[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("matcher command")?;
        let sent = write(&mut child.stdin.take().unwrap());
        let output = child.wait_with_output()?;
        ensure!(
            output.status.success(),
            "matcher exited with {}",
            output.status
        );
        sent?;
        serde_json::from_slice(&output.stdout)?
    };
    let sources: HashMap<_, _> = samples
        .iter()
        .map(|s| {
            (
                s.id,
                (s.source, s.feature.width as f64 / s.feature.height as f64),
            )
        })
        .collect();
    for p in &mut pairs {
        ensure!(
            p.left != p.right
                && sources.contains_key(&p.left)
                && sources.contains_key(&p.right)
                && (0.0..=1.0).contains(&p.score),
            "invalid matcher pair"
        );
        if p.left > p.right {
            std::mem::swap(&mut p.left, &mut p.right);
        }
        if p.reason.is_empty() {
            p.reason = "external".into();
        }
    }
    pairs.retain(|p| {
        let (a, x) = sources[&p.left];
        let (b, y) = sources[&p.right];
        p.score >= threshold
            && scoring.accepts(p)
            && (a.is_none() || a != b)
            && tolerance.accepts(x, y)
    });
    pairs.sort_unstable_by(|a, b| {
        (a.left, a.right)
            .cmp(&(b.left, b.right))
            .then_with(|| b.score.total_cmp(&a.score))
    });
    pairs.dedup_by_key(|p| (p.left, p.right));
    Ok(pairs)
}
