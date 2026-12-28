use crate::source::Members;
use crate::{Algorithm, Aspect, Feature, Pair, Sample, Scoring, Stats, digest};
use anyhow::{Result, ensure};
use rayon::prelude::*;

pub fn extract(data: &[u8]) -> Result<Feature> {
    let mut pixels = crate::decode::rgba(data)?;
    let (width, height) = pixels.dimensions();
    let pixel_hash = digest(&[&width.to_le_bytes(), &height.to_le_bytes(), &pixels]);
    for p in pixels.pixels_mut() {
        let a = p[3] as u16;
        for c in &mut p.0[..3] {
            *c = ((*c as u16 * a + 127) / 255) as u8;
        }
    }
    let thumb = crate::resize::square(&pixels, 16);
    Ok(Feature {
        width,
        height,
        pixel_hash,
        thumbnail: thumb.into_boxed_slice(),
        edges: crate::structure::extract(&pixels),
    })
}

// A foreground mask removes tint and suppresses common flat icon backgrounds.
fn foreground(pixels: &[u8]) -> Option<Vec<u8>> {
    let transparent = pixels.as_chunks::<4>().0.iter().any(|p| p[3] < 32);
    let mut mask: Vec<u8> = if transparent {
        pixels.as_chunks::<4>().0.iter().map(|p| p[3]).collect()
    } else {
        let corners = [0, 15, 240, 255].map(|i| &pixels[4 * i..4 * i + 3]);
        let bg = corners.iter().find(|c| {
            corners
                .iter()
                .filter(|p| p.iter().zip(c.iter()).all(|(x, y)| x.abs_diff(*y) < 16))
                .count()
                >= 3
        })?;
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                p.iter()
                    .zip(bg.iter())
                    .map(|(x, y)| x.abs_diff(*y))
                    .max()
                    .unwrap()
            })
            .collect()
    };
    let peak = *mask.iter().max()?;
    if peak < 24 {
        return None;
    }
    for x in &mut mask {
        *x = ((*x as u16 * 255) / peak as u16) as u8;
    }
    (mask.iter().filter(|&&x| x < 32).count() >= 12).then_some(mask)
}

struct Descriptor<'a> {
    id: usize,
    source: Option<usize>,
    aspect: f64,
    pixels: &'a [u8],
    blocks: [u16; 64],
    mass: u32,
    mask: Option<Vec<u8>>,
    keys: [u64; 8],
    structure: crate::structure::Structure<'a>,
}
impl<'a> Descriptor<'a> {
    fn new(sample: &Sample<'a>, similar: bool, algorithm: Algorithm) -> Result<Self> {
        let f = sample.feature;
        let pixels = f.thumbnail.as_ref();
        ensure!(pixels.len() == 1024, "invalid thumbnail in cache");
        let mut blocks = [0u16; 64];
        let mass = if algorithm == Algorithm::Exhaustive {
            pixels.iter().map(|&v| v as u32).sum()
        } else {
            for (i, &v) in pixels.iter().enumerate() {
                blocks[(i / 256) * 16 + (i % 64) / 16 * 4 + i % 4] += v as u16;
            }
            blocks.iter().map(|&n| n as u32).sum()
        };
        let mask = if similar { foreground(pixels) } else { None };
        let mut keys = [0; 8];
        if algorithm == Algorithm::Indexed {
            // Rotate 8x8 average hashes to vary which bits dominate ordering.
            // Separate tint and mass keys recover density variants across hash boundaries.
            let channels = [0, 1, 2, 3].map(|c| {
                blocks
                    .iter()
                    .skip(c)
                    .step_by(4)
                    .map(|&x| x as u64)
                    .sum::<u64>()
            });
            let alpha = channels[3].max(1);
            let tint = channels[..3]
                .iter()
                .fold(0u64, |h, &v| (h << 8) | ((v * 255 + alpha / 2) / alpha));
            let mut cells = [0u32; 64];
            let mut shapes = [0u32; 64];
            for (i, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
                let cell = i / 32 * 8 + i % 16 / 2;
                cells[cell] += p.iter().map(|&v| v as u32).sum::<u32>();
                shapes[cell] += mask.as_ref().map_or(p[3], |m| m[i]) as u32;
            }
            let hash = |cells: [u32; 64]| {
                let total: u32 = cells.iter().sum();
                cells
                    .iter()
                    .fold(0u64, |h, &v| (h << 1) | u64::from(v * 64 > total))
            };
            let rgba = hash(cells);
            let shape = hash(shapes);
            for (i, k) in keys.iter_mut().enumerate() {
                *k = match i {
                    6 => (tint << 40) | (rgba >> 24),
                    7 => (mass as u64) << 32 | (rgba >> 32),
                    1 | 3 | 5 => shape.rotate_left(i as u32 * 11),
                    _ => rgba.rotate_left(i as u32 * 8),
                };
            }
        }
        Ok(Self {
            id: sample.id,
            structure: crate::structure::Structure::new(&f.edges)?,
            source: sample.source,
            aspect: f.width as f64 / f.height as f64,
            pixels,
            blocks,
            mass,
            mask,
            keys,
        })
    }
    fn score(&self, b: &Self, threshold: f64, prune: bool, rules: &Scoring) -> Option<Pair> {
        let total = (self.mass + b.mass).max(1) as f64;
        // Default pruning assumes both color (without a mask) and structure
        // bound the score. Weighted averages can exceed either component.
        let bound = if rules.weights.is_some() {
            0.
        } else {
            threshold
        };

        let has_shape = self.mask.is_some() && b.mask.is_some();
        if rules.min_shape.is_some() && !has_shape {
            return None;
        }
        // Without a mask, color bounds the default score. With weights or a
        // possible recolor, only an explicit RGBA floor is safe.
        let color_floor =
            rules
                .min_rgba
                .unwrap_or_default()
                .max(if has_shape { 0. } else { bound });
        let color_limit = (1. - color_floor) * total + 1e-8;
        // Channel sums are a lower bound on L1, but cannot rule out recolors.
        if prune && color_floor > 0. {
            if self.mass.abs_diff(b.mass) as f64 > color_limit {
                return None;
            }
            let lower: u32 = self
                .blocks
                .iter()
                .zip(b.blocks)
                .map(|(x, y)| x.abs_diff(y) as u32)
                .sum();
            if lower as f64 > color_limit {
                return None;
            }
        }
        let floor = rules
            .min_structure
            .unwrap_or_default()
            .max(if prune { bound } else { 0. });
        let structure = self.structure.similarity(&b.structure, floor)?;
        let shape = match (&self.mask, &b.mask) {
            (Some(x), Some(y)) => {
                // A badge changes one corner. Distributed differences are
                // stronger evidence against the icons sharing a silhouette.
                let mut quadrants = [0u32; 4];
                let mut sum = 0u32;
                for (i, (v, w)) in x.iter().zip(y).enumerate() {
                    quadrants[i / 128 * 2 + (i % 16) / 8] += v.abs_diff(*w) as u32;
                    sum += *v as u32 + *w as u32;
                }
                let diff = quadrants.iter().sum::<u32>();
                let outside = diff - quadrants.into_iter().max().unwrap();
                Some((1. - (diff + outside) as f64 / sum.max(1) as f64).max(0.))
            }
            _ => None,
        };
        let delta: u32 = self
            .pixels
            .iter()
            .zip(b.pixels)
            .map(|(x, y)| x.abs_diff(*y) as u32)
            .sum();
        if delta as f64 > color_limit {
            return None;
        }
        let peak = self
            .pixels
            .iter()
            .zip(b.pixels)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap();
        let squared: u32 = self
            .pixels
            .iter()
            .zip(b.pixels)
            .map(|(x, y)| u32::from(x.abs_diff(*y)).pow(2))
            .sum();
        let rms = (squared as f64 / self.pixels.len() as f64).sqrt() / 255.;
        let rgba = 1.
            - (delta as f64 / total)
                .max(0.18 * peak as f64 / 255.)
                .max(rms);
        let (score, reason) = if rules.weights.is_some() {
            (rules.weighted(rgba, shape, structure)?, "weighted")
        } else {
            let (score, reason) = match shape {
                Some(mask) if mask > rgba && rgba < 0.94 => (mask, "shape"),
                // Strong edge agreement can confirm a rescaled thin stroke even
                // when its foreground coverage changed after rasterization.
                Some(mask) if mask < 0.80 && rgba < 0.94 && structure < 0.94 => {
                    (mask, "foreground")
                }
                _ => (rgba, "rgba"),
            };
            (score.min(structure), reason)
        };
        (score >= threshold)
            .then(|| Pair {
                left: self.id.min(b.id),
                right: self.id.max(b.id),
                score,
                reason: reason.into(),
                rgba_score: Some(rgba),
                shape_score: shape,
                structure_score: Some(structure),
            })
            .filter(|p| rules.accepts(p))
    }
}

#[derive(Clone, Copy)]
pub enum Strategy {
    Pruned,
    Exhaustive,
}

pub fn compare<'a>(
    features: impl IntoIterator<Item = (usize, &'a Feature)>,
    threshold: f64,
    strategy: Strategy,
) -> Result<Vec<Pair>> {
    let samples: Vec<_> = features
        .into_iter()
        .map(|(id, feature)| Sample {
            id,
            feature,
            source: None,
        })
        .collect();
    let algorithm = match strategy {
        Strategy::Pruned => Algorithm::Pruned,
        Strategy::Exhaustive => Algorithm::Exhaustive,
    };
    Ok(search(&samples, threshold, false, algorithm, 64, Aspect::default())?.0)
}

// Each sorted view contributes a fixed number of successors. Even a single
// bucket containing every image never expands into a Cartesian product.
fn neighborhoods(
    items: &[Descriptor],
    budget: usize,
    members: Option<&[Members]>,
) -> Vec<Vec<u32>> {
    let n = items.len();
    let mut neighbors: Vec<Vec<u32>> = (0..n).map(|_| Vec::with_capacity(budget.min(n))).collect();
    if n <= budget.saturating_add(1) {
        for (i, row) in neighbors.iter_mut().enumerate() {
            row.extend((i + 1) as u32..n as u32);
        }
        return neighbors;
    }
    let mut order: Vec<_> = (0..n).collect();
    let mut next = vec![n; n];
    let mut suffix = members.map(|_| (0..=n).map(|_| Members::default()).collect::<Vec<_>>());
    for axis in 0..8.min(budget) {
        let width = budget / 8 + usize::from(axis < budget % 8);
        order.sort_unstable_by_key(|&i| (items[i].keys[axis], items[i].mass, items[i].id));
        if let (Some(all), Some(index)) = (members, suffix.as_mut()) {
            // Store the earliest eligible successor for each combination of
            // exclusions, so a long run of aliases consumes no search budget.
            for rank in (0..n).rev() {
                let (before, after) = index.split_at_mut(rank + 1);
                before[rank].prepend(rank, &all[items[order[rank]].id], &after[0]);
            }
            for (rank, &i) in order.iter().enumerate() {
                let mut start = rank + 1;
                for _ in 0..width {
                    let Some((hit, _)) = index[start].pair(&all[items[i].id]) else {
                        break;
                    };
                    let b = order[hit];
                    neighbors[i.min(b)].push(i.max(b) as u32);
                    start = hit + 1;
                }
            }
            continue;
        }
        for i in (0..n).rev() {
            let src = items[order[i]].source;
            next[i] = if src.is_some() && i + 1 < n && src == items[order[i + 1]].source {
                next[i + 1]
            } else {
                i + 1
            };
        }
        for (rank, &i) in order.iter().enumerate() {
            let mut j = next[rank];
            for _ in 0..width {
                if j >= n {
                    break;
                }
                let b = order[j];
                neighbors[i.min(b)].push(i.max(b) as u32);
                j += 1;
                if j < n && items[i].source.is_some() && items[i].source == items[order[j]].source {
                    j = next[j];
                }
            }
        }
    }
    for row in &mut neighbors {
        row.sort_unstable();
        row.dedup();
    }
    neighbors
}

pub fn search(
    samples: &[Sample<'_>],
    threshold: f64,
    similar: bool,
    algorithm: Algorithm,
    budget: usize,
    tolerance: Aspect,
) -> Result<(Vec<Pair>, Stats)> {
    Scoring::default().search(
        Candidates {
            samples,
            members: None,
        },
        threshold,
        similar,
        algorithm,
        budget,
        tolerance,
    )
}

pub(crate) struct Candidates<'a> {
    pub samples: &'a [Sample<'a>],
    pub members: Option<&'a [Members]>,
}

impl Scoring {
    pub(crate) fn search(
        &self,
        candidates: Candidates<'_>,
        threshold: f64,
        similar: bool,
        algorithm: Algorithm,
        budget: usize,
        tolerance: Aspect,
    ) -> Result<(Vec<Pair>, Stats)> {
        let Candidates { samples, members } = candidates;
        ensure!(budget > 0, "candidates must be positive");
        if algorithm == Algorithm::Indexed {
            ensure!(
                u32::try_from(samples.len()).is_ok(),
                "too many indexed representatives"
            );
        }
        let mut items = samples
            .iter()
            .map(|s| Descriptor::new(s, similar, algorithm))
            .collect::<Result<Vec<_>>>()?;
        let n = items.len();
        let indexed = algorithm == Algorithm::Indexed;
        let prune = algorithm != Algorithm::Exhaustive;
        if algorithm == Algorithm::Pruned {
            items.sort_unstable_by_key(|d| (d.mass, d.id));
        }
        let rows = indexed.then(|| neighborhoods(&items, budget, members));
        let (mut pairs, checked) = items
            .par_iter()
            .enumerate()
            .map(|(i, a)| {
                let mut checked = 0;
                let mut matches = Vec::new();
                let mut visit = |b: &Descriptor| {
                    if a.source.is_some() && a.source == b.source {
                        return;
                    }
                    if members.is_some_and(|all| all[a.id].pair(&all[b.id]).is_none()) {
                        return;
                    }
                    if !tolerance.accepts(a.aspect, b.aspect) {
                        return;
                    }
                    checked += 1;
                    if let Some(pair) = a.score(b, threshold, prune, self) {
                        matches.push(pair);
                    }
                };
                if let Some(index) = &rows {
                    for &j in &index[i] {
                        visit(&items[j as usize]);
                    }
                } else {
                    for b in &items[i + 1..] {
                        if prune
                            && self.weights.is_none()
                            && !similar
                            && (b.mass - a.mass) as f64
                                > (1. - threshold) * (a.mass + b.mass) as f64 + 1e-8
                        {
                            break;
                        }
                        visit(b);
                    }
                }
                (matches, checked)
            })
            .reduce(
                || (vec![], 0),
                |(mut a, n), (mut b, m)| {
                    a.append(&mut b);
                    (a, n + m)
                },
            );
        pairs.sort_unstable_by_key(|p| (p.left, p.right));
        Ok((
            pairs,
            Stats {
                representatives: n,
                possible_pairs: n * n.saturating_sub(1) / 2,
                candidates: Some(checked),
                approximate: indexed && n > budget.saturating_add(1),
            },
        ))
    }
}
