//! Benchmark adapter. Parse the corpus before starting the algorithm timer.
use anyhow::{Result, bail, ensure};
use pickin::{Algorithm, Record, Sample, VERSION, search};
use std::{env, fs, io, time::Instant};
fn main() -> Result<()> {
    let args: Vec<_> = env::args().collect();
    ensure!(
        args.len() == 4,
        "compare indexed|pruned|exhaustive INPUT THRESHOLD"
    );
    let strategy = match args[1].as_str() {
        "indexed" => Algorithm::Indexed,
        "pruned" => Algorithm::Pruned,
        "exhaustive" => Algorithm::Exhaustive,
        _ => bail!("unknown strategy"),
    };
    let threshold = args[3].parse()?;
    let rows = fs::read_to_string(&args[2])?
        .lines()
        .map(serde_json::from_str)
        .collect::<Result<Vec<Record>, _>>()?;
    ensure!(rows.iter().all(|r| r.version == VERSION), "wrong version");
    rayon::ThreadPoolBuilder::new().build_global()?;
    let t = Instant::now();
    let samples: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(id, r)| Sample {
            id,
            feature: &r.feature,
            source: None,
        })
        .collect();
    let (pairs, _) = search(&samples, threshold, false, strategy, 64, Default::default())?;
    let ns = t.elapsed().as_nanos() as u64;
    let ids: Vec<_> = pairs.iter().map(|p| [p.left, p.right]).collect();
    serde_json::to_writer(io::stdout(), &serde_json::json!({"ns":ns,"pairs":ids}))?;
    Ok(())
}
