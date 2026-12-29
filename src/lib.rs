//! Batch duplicate detection for trusted build artifacts.
mod aspect;
pub use aspect::Aspect;
mod cache;
mod decode;
mod drawable;
pub use cache::{FeatureCache, JsonLinesCache};
mod diff;
pub use diff::Diff;
mod external;
pub mod html;
mod input;
mod resize;
mod scoring;
pub use scoring::Scoring;
mod source;
pub use source::{MergeKey, MergeRule, Preset};
mod structure;
mod visual;
use anyhow::{Context, Result};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, hash_map::Entry},
    path::PathBuf,
};
pub use visual::{Strategy, compare, extract, search};
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Algorithm {
    #[default]
    Indexed,
    Pruned,
    Exhaustive,
}

#[derive(Serialize)]
pub struct Sample<'a> {
    pub id: usize,
    pub feature: &'a Feature,
    pub source: Option<usize>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Stats {
    pub representatives: usize,
    pub possible_pairs: usize,
    pub candidates: Option<usize>,
    pub approximate: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Existing output destinations to check against the files opened during scanning.
    #[serde(skip)]
    pub output_paths: Vec<PathBuf>,
    pub preset: Option<Preset>,
    pub scope: Vec<PathBuf>,
    pub no_gitignore: bool,
    pub drawable_xml: Option<bool>,
    pub merge: Option<Vec<MergeRule>>,
    pub prune: Option<Vec<String>>,
    pub relative_paths: bool,
    pub scoring: Scoring,
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub cache_command: Option<PathBuf>,
    pub algorithm: Algorithm,
    pub aspect_tolerance: Aspect,
    pub candidates: Option<usize>,
    pub cross_only: bool,
    pub matcher: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Feature {
    pub width: u32,
    pub height: u32,
    pub pixel_hash: String,
    #[serde(with = "encoded")]
    pub thumbnail: Box<[u8]>,
    #[serde(with = "encoded")]
    pub edges: Box<[u8]>,
}

// Keep the JSONL cache and external matcher protocol unchanged.
mod encoded {
    use base64::{Engine, prelude::BASE64_STANDARD};
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&BASE64_STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Box<[u8]>, D::Error> {
        let text = String::deserialize(deserializer)?;
        BASE64_STANDARD
            .decode(text)
            .map(Vec::into_boxed_slice)
            .map_err(D::Error::custom)
    }
}

// Byte offsets into the original display path. A literal "!/" can occur
// inside both filesystem paths and ZIP member names.
#[derive(Clone, Copy, Default)]
pub(crate) struct Location {
    pub archive: Option<(usize, usize)>, // path length, central directory index
    pub catalog_end: usize,              // zero for ordinary images
}

#[derive(Serialize, Deserialize)]
pub struct Group {
    // The HTML writer reopens only the first file of each group.
    #[serde(skip)]
    pub(crate) preview_path: Option<String>,
    #[serde(skip)]
    pub(crate) location: Option<Location>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pixel_hash: Option<String>,
    pub sha256: String,
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logical_count: Option<usize>,
    pub sources: Vec<usize>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bytes: usize,
    #[serde(skip)]
    pub feature: Option<Feature>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
impl Group {
    pub fn copies(&self) -> usize {
        self.logical_count.unwrap_or(self.files.len())
    }
}
#[derive(Serialize, Deserialize)]
pub struct Pair {
    pub left: usize,
    pub right: usize,
    pub score: f64,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub rgba_score: Option<f64>,
    #[serde(default)]
    pub shape_score: Option<f64>,
    #[serde(default)]
    pub structure_score: Option<f64>,
}
#[derive(Serialize, Deserialize)]
pub struct Report {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub relative_paths: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scoring: Option<Scoring>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diff: Option<Diff>,
    pub groups: Vec<Group>,
    pub exact: Vec<usize>,
    pub pixels: Vec<Vec<usize>>,
    pub visual: Vec<Pair>,
    pub cache_hits: usize,
    pub extractions: usize,
    pub warnings: Vec<String>,
    pub stats: Stats,
    pub inputs: Vec<PathBuf>,
    pub algorithm: String,
    pub aspect_tolerance: Option<f64>,
    pub threshold: Option<f64>,
    pub cross_only: bool,
}

fn digest(parts: &[&[u8]]) -> String {
    let mut hash = Sha256::new();
    for p in parts {
        hash.update(p);
    }
    format!("{:x}", hash.finalize())
}

struct Item {
    location: Location,
    source: usize,
    name: String,
    data: Vec<u8>,
    bytes: usize,
    hash: String,
}
impl Item {
    fn hash_only(source: usize, name: String, mut reader: impl std::io::Read) -> Result<Self> {
        let mut sha = Sha256::new();
        let bytes = std::io::copy(&mut reader, &mut sha).with_context(|| name.clone())? as usize;
        Ok(Self {
            location: Location::default(),
            source,
            name,
            hash: format!("{:x}", sha.finalize()),
            data: vec![],
            bytes,
        })
    }
    fn new(source: usize, name: String, data: Vec<u8>) -> Self {
        Self {
            location: Location::default(),
            source,
            name,
            hash: digest(&[&data]),
            bytes: data.len(),
            data,
        }
    }
}
struct Scanner<'a> {
    inputs: &'a [PathBuf],
    config: &'a Config,
    cache: Option<&'a mut dyn FeatureCache>,
    decode: bool,
    seen: HashMap<String, usize>,
    groups: Vec<Group>,
    hits: usize,
    warnings: Vec<String>,
}

pub const VERSION: &str = "rgba16-edges-v2";
#[derive(Serialize, Deserialize)]
pub struct Record {
    pub version: String,
    pub sha256: String,
    pub feature: Feature,
}

impl Scanner<'_> {
    fn process(&mut self, batch: Vec<Item>) -> Result<()> {
        let mut pending = vec![];
        for Item {
            location,
            source,
            name,
            data,
            hash,
            bytes,
        } in batch
        {
            let (name, preview_path) = if self.config.relative_paths {
                (
                    input::relative_name(&self.inputs[source], &name),
                    Some(name),
                )
            } else {
                (name, None)
            };
            match self.seen.entry(hash.clone()) {
                Entry::Occupied(e) => {
                    let group = &mut self.groups[*e.get()];
                    group.files.push(name);
                    group.sources.push(source);
                }
                Entry::Vacant(e) => {
                    let id = self.groups.len();
                    e.insert(id);
                    self.groups.push(Group {
                        preview_path,
                        location: Some(location),
                        sha256: hash,
                        pixel_hash: None,
                        bytes,
                        files: vec![name],
                        logical_count: None,
                        sources: vec![source],
                        width: None,
                        height: None,
                        feature: None,
                        error: None,
                    });
                    if self.decode {
                        pending.push((id, data));
                    }
                }
            }
        }
        if pending.is_empty() {
            return Ok(());
        }
        if let Some(cache) = &mut self.cache {
            let hashes: Vec<_> = pending
                .iter()
                .map(|(id, _)| self.groups[*id].sha256.as_str())
                .collect();
            let mut hits = cache.get_many(VERSION, &hashes)?;
            pending.retain(|(id, _)| {
                let group = &mut self.groups[*id];
                group.feature = hits.remove(&group.sha256);
                self.hits += usize::from(group.feature.is_some());
                group.feature.is_none()
            });
        }
        let results: Vec<_> = pending
            .into_par_iter()
            .map(|(id, data)| (id, extract(&data)))
            .collect();
        let mut fresh = vec![];
        for (id, result) in results {
            match result {
                Ok(f) => {
                    self.groups[id].feature = Some(f);
                    if self.cache.is_some() {
                        fresh.push(id);
                    }
                }
                Err(e) => self.groups[id].error = Some(e.to_string()),
            }
        }
        if let Some(cache) = &mut self.cache
            && !fresh.is_empty()
        {
            let updates = fresh
                .into_iter()
                .map(|id| {
                    let g = &self.groups[id];
                    (g.sha256.as_str(), g.feature.as_ref().unwrap())
                })
                .collect();
            cache.put_many(VERSION, &updates)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub enum Mode {
    Exact,
    Features,
    Visual(f64),
    Similar(f64),
}

pub fn scan(inputs: &[PathBuf], config: &Config, mode: Mode) -> Result<Report> {
    match &config.cache_command {
        Some(path) => scan_with_cache(inputs, config, mode, Some(&mut cache::Lookup(path))),
        None => scan_with_cache(inputs, config, mode, None),
    }
}

/// Explicit cache takes precedence over the legacy lookup command.
pub fn scan_with_cache<'a>(
    inputs: &'a [PathBuf],
    config: &'a Config,
    mode: Mode,
    cache: Option<&'a mut dyn FeatureCache>,
) -> Result<Report> {
    if let Mode::Visual(t) | Mode::Similar(t) = mode {
        anyhow::ensure!((0.0..=1.0).contains(&t), "threshold must be in [0,1]");
    }
    config.scoring.validate(mode, !config.matcher.is_empty())?;
    let rules = source::Rules::new(config, inputs)?;
    let mut scanner = Scanner {
        inputs,
        config,
        cache,
        decode: !matches!(mode, Mode::Exact),
        seen: HashMap::new(),
        groups: vec![],
        hits: 0,
        warnings: vec![],
    };
    scanner.read_inputs(inputs, &rules)?;
    let unique = scanner.seen.len();
    drop(scanner.seen);
    let mut groups = scanner.groups;
    for g in &mut groups {
        if let Some(f) = &g.feature {
            g.pixel_hash = Some(f.pixel_hash.clone());
            g.width = Some(f.width);
            g.height = Some(f.height);
        }
    }
    let mut members = rules
        .merging()
        .then(|| rules.classify(&mut groups, inputs, config));
    let across = |ids: &[usize]| {
        let first = groups[ids[0]].sources[0];
        ids.iter()
            .flat_map(|&id| &groups[id].sources)
            .any(|&source| source != first)
    };
    let exact = groups
        .iter()
        .enumerate()
        .filter_map(|(i, g)| (g.copies() > 1 && (!config.cross_only || across(&[i]))).then_some(i))
        .collect();
    let mut pixels = vec![];
    let mut visual = vec![];
    let mut stats = Stats::default();
    let mut algorithm = String::from("none");
    let mut threshold = None;
    if let Mode::Visual(t) | Mode::Similar(t) = mode {
        threshold = Some(t);
        let similar = matches!(mode, Mode::Similar(_));
        let mut buckets: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, g) in groups.iter().enumerate() {
            if let Some(f) = &g.feature {
                buckets.entry(&f.pixel_hash).or_default().push(i);
            }
        }
        let mut samples: Vec<_> = buckets
            .values()
            .map(|v| {
                let id = v[0];
                Sample {
                    id,
                    feature: groups[id].feature.as_ref().unwrap(),
                    source: (config.cross_only && !across(v)).then_some(groups[id].sources[0]),
                }
            })
            .collect();
        samples.sort_unstable_by_key(|s| s.id);
        pixels = buckets
            .into_values()
            .filter(|v| {
                v.len() > 1
                    && match &mut members {
                        Some(all) => source::Members::combine(v, all),
                        None => !config.cross_only || across(v),
                    }
            })
            .collect();
        pixels.sort_unstable_by_key(|v| v[0]);
        let budget = config.candidates.unwrap_or(64);
        if config.matcher.is_empty() {
            algorithm = match config.algorithm {
                Algorithm::Indexed => "indexed",
                Algorithm::Pruned => "pruned",
                Algorithm::Exhaustive => "exhaustive",
            }
            .into();
            (visual, stats) = config.scoring.search(
                visual::Candidates {
                    samples: &samples,
                    members: members.as_deref(),
                },
                t,
                similar,
                config.algorithm,
                budget,
                config.aspect_tolerance,
            )?;
        } else {
            algorithm = "external".into();
            visual = external::run(
                &config.matcher,
                &samples,
                t,
                similar,
                budget,
                config.aspect_tolerance,
                &config.scoring,
            )?;
            let n = samples.len();
            stats = Stats {
                representatives: n,
                possible_pairs: n * n.saturating_sub(1) / 2,
                candidates: None,
                approximate: true,
            };
        }
    }
    if let Some(all) = members {
        source::select_encodings(&all, &mut visual);
    } else if config.cross_only && !pixels.is_empty() {
        select_cross_input_encodings(&groups, &pixels, &mut visual);
    }
    Ok(Report {
        scoring: (config.scoring != Scoring::default()).then_some(config.scoring),
        diff: None,
        groups,
        exact,
        pixels,
        visual,
        cache_hits: scanner.hits,
        extractions: if scanner.decode {
            unique - scanner.hits
        } else {
            0
        },
        warnings: scanner.warnings,
        stats,
        relative_paths: config.relative_paths,
        inputs: if config.relative_paths {
            (1..=inputs.len())
                .map(|i| PathBuf::from(format!("input-{i}")))
                .collect()
        } else {
            inputs.to_vec()
        },
        algorithm,
        threshold,
        cross_only: config.cross_only,
        aspect_tolerance: config.aspect_tolerance.0,
    })
}

// Scoring uses one representative per pixel hash. Two representatives can
// belong to the same input even though another encoding spans the inputs.
fn select_cross_input_encodings(groups: &[Group], pixels: &[Vec<usize>], pairs: &mut [Pair]) {
    // Cache one alternate per representative so a popular image with many
    // encodings does not require a linear search for every match.
    let mut alternatives = HashMap::new();
    for ids in pixels {
        let first = ids[0];
        let source = groups[first].sources[0];
        if let Some(&other) = ids
            .iter()
            .find(|&&id| groups[id].sources.iter().any(|&s| s != source))
        {
            alternatives.insert(first, other);
        }
    }
    let mut changed = false;
    for pair in pairs.iter_mut() {
        if groups[pair.left].sources[0] != groups[pair.right].sources[0] {
            continue;
        }
        let left = alternatives.get(&pair.left).copied();
        let right = alternatives.get(&pair.right).copied();
        if left == Some(pair.left) || right == Some(pair.right) {
            continue;
        }
        if let Some(id) = right {
            pair.right = id;
        } else if let Some(id) = left {
            pair.left = id;
        } else {
            continue;
        }
        if pair.left > pair.right {
            std::mem::swap(&mut pair.left, &mut pair.right);
        }
        changed = true;
    }
    if changed {
        pairs.sort_unstable_by_key(|p| (p.left, p.right));
    }
}
