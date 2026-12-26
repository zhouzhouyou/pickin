use crate::Report;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Serialize, Deserialize)]
pub struct Diff {
    pub excluded_exact: usize,
    pub excluded_pixels: usize,
    pub excluded_visual: usize,
}

fn ordered<'a>(a: &'a str, b: &'a str) -> (&'a str, &'a str) {
    if a <= b { (a, b) } else { (b, a) }
}

impl Report {
    /// Check the baseline before starting an expensive scan.
    pub fn validate_baseline(&self) -> Result<()> {
        ensure!(
            self.diff.is_none(),
            "diff requires full reports, use --snapshot for the next baseline"
        );
        ensure!(
            self.exact
                .iter()
                .chain(self.pixels.iter().flatten())
                .all(|&i| i < self.groups.len())
                && self
                    .visual
                    .iter()
                    .all(|p| p.left < self.groups.len() && p.right < self.groups.len()),
            "invalid baseline group index"
        );
        Ok(())
    }

    /// Keep the complete file index, filtering only findings. Save the full
    /// report before calling this method if it will be the next CI baseline.
    pub fn retain_new(&mut self, old: &Report) -> Result<()> {
        ensure!(self.diff.is_none(), "diff requires a full current report");
        old.validate_baseline()?;
        let counts: HashMap<_, _> = old
            .exact
            .iter()
            .map(|&i| {
                let g = &old.groups[i];
                (&g.sha256, g.files.len())
            })
            .collect();
        let mut variants = HashMap::new();
        // Legacy reports have no pixel hash. Recover it via any surviving
        // encoding of the same pixels, even when the representative changed.
        let current: HashMap<_, _> = self
            .groups
            .iter()
            .filter_map(|g| Some((&g.sha256, g.pixel_hash.as_deref()?)))
            .collect();
        let mut keys: Vec<_> = old
            .groups
            .iter()
            .map(|g| {
                g.pixel_hash
                    .as_deref()
                    .or_else(|| current.get(&g.sha256).copied())
            })
            .collect();
        for ids in &old.pixels {
            let key = ids.iter().find_map(|&i| keys[i]);
            for &id in ids {
                keys[id] = key;
                variants.insert(&old.groups[id].sha256, key);
            }
        }
        let pairs: HashSet<_> = old
            .visual
            .iter()
            .filter_map(|p| Some(ordered(keys[p.left]?, keys[p.right]?)))
            .collect();
        let before = (self.exact.len(), self.pixels.len(), self.visual.len());
        self.exact.retain(|&i| {
            let g = &self.groups[i];
            g.files.len() > counts.get(&g.sha256).copied().unwrap_or(0)
        });
        self.pixels.retain(|ids| {
            ids.iter().any(|&i| {
                let g = &self.groups[i];
                variants.get(&g.sha256) != Some(&g.pixel_hash.as_deref())
            })
        });
        self.visual.retain(|p| {
            let a = self.groups[p.left].pixel_hash.as_deref();
            let b = self.groups[p.right].pixel_hash.as_deref();
            !a.zip(b)
                .is_some_and(|(a, b)| pairs.contains(&ordered(a, b)))
        });
        self.diff = Some(Diff {
            excluded_exact: before.0 - self.exact.len(),
            excluded_pixels: before.1 - self.pixels.len(),
            excluded_visual: before.2 - self.visual.len(),
        });
        Ok(())
    }
}
