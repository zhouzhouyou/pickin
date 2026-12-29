//! Directory filters and logical resource names. Each merge rule defines
//! its own namespace, so unrelated bundles can use the same file names.
use crate::{Config, Group, input};
use anyhow::{Result, ensure};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use serde::Deserialize;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, Copy, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    Android,
    Ios,
    Harmony,
    Kmp,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MergeKey {
    Android,
    Filename,
    Stem,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeRule {
    pub paths: Vec<String>,
    pub key: MergeKey,
}

// Prefix nodes are shared across walks. A terminal matches its entire
// subtree, while ancestors must still be visited to reach a selected path.
#[derive(Default)]
struct Prefixes {
    children: std::collections::HashMap<std::ffi::OsString, Prefixes>,
    terminal: bool,
}
impl Prefixes {
    fn insert(&mut self, path: &Path) {
        let mut node = self;
        for part in path {
            if node.terminal {
                return;
            }
            node = node.children.entry(part.to_owned()).or_default();
        }
        node.terminal = true;
        node.children.clear();
    }

    fn matches(&self, path: &Path, ancestor: bool) -> bool {
        let mut node = self;
        for part in path {
            if node.terminal {
                return true;
            }
            let Some(next) = node.children.get(part) else {
                return false;
            };
            node = next;
        }
        node.terminal || (ancestor && !node.children.is_empty())
    }
}

// Android lookup may need components above the scan root. User globs and
// report paths continue to use the original relative path.
fn android_prefix(path: &Path) -> Result<String> {
    let full = path.canonicalize()?;
    if full.ends_with("res") {
        return Ok("res/".into());
    }
    if full.parent().is_some_and(|dir| dir.ends_with("res"))
        && let Some(kind) = full.file_name().and_then(|s| s.to_str())
        && matches!(kind.split('-').next(), Some("drawable" | "mipmap"))
    {
        return Ok(format!("res/{kind}/"));
    }
    Ok(String::new())
}

pub(crate) struct Rules {
    pub drawable_xml: bool,
    scopes: GlobSet,
    literals: Prefixes,
    scope_prefixes: Arc<Prefixes>,
    android_roots: Vec<String>,
    prune: GlobSet,
    merge: Vec<(GlobSet, MergeKey)>,
}

fn paths(patterns: &[String]) -> Result<GlobSet> {
    let mut set = GlobSetBuilder::new();
    for pattern in patterns {
        set.add(GlobBuilder::new(pattern).literal_separator(true).build()?);
    }
    Ok(set.build()?)
}

impl Rules {
    pub fn new(config: &Config, inputs: &[PathBuf]) -> Result<Self> {
        let defaults: Config = match config.preset {
            None => Config::default(),
            Some(preset) => toml::from_str(match preset {
                Preset::Android => include_str!("../presets/android.toml"),
                Preset::Ios => include_str!("../presets/ios.toml"),
                Preset::Harmony => include_str!("../presets/harmony.toml"),
                Preset::Kmp => include_str!("../presets/kmp.toml"),
            })?,
        };
        let mut merge = vec![];
        for rule in config
            .merge
            .as_ref()
            .or(defaults.merge.as_ref())
            .into_iter()
            .flatten()
        {
            ensure!(
                !rule.paths.is_empty(),
                "merge requires at least one path pattern"
            );
            merge.push((paths(&rule.paths)?, rule.key));
        }
        let mut patterns = vec![];
        let mut scope_prefixes = Prefixes::default();
        let mut literals = Prefixes::default();
        if config.scope.is_empty() {
            literals.terminal = true;
            scope_prefixes.terminal = true;
        }
        for path in &config.scope {
            ensure!(
                path.components()
                    .all(|c| matches!(c, Component::CurDir | Component::Normal(_))),
                "scope must be relative to the input: {}",
                path.display()
            );
            let normalized: PathBuf = path
                .components()
                .filter(|c| *c != Component::CurDir)
                .collect();
            // Before the first wildcard we can still prune unrelated subtrees.
            // An unanchored glob like **/src/commonMain must visit every branch.
            let prefix: PathBuf = normalized
                .iter()
                .take_while(|part| !part.to_string_lossy().contains(['*', '?', '[', '{', '\\']))
                .collect();
            scope_prefixes.insert(&prefix);
            if prefix == normalized {
                literals.insert(&normalized);
                continue;
            }
            let pattern = normalized.to_string_lossy().replace('\\', "/");
            if pattern != "**" && !pattern.ends_with("/**") {
                patterns.push(format!("{pattern}/**"));
            }
            patterns.push(pattern);
        }
        let drawable_xml = config
            .drawable_xml
            .or(defaults.drawable_xml)
            .unwrap_or(false);
        let android_roots = if drawable_xml
            || merge
                .iter()
                .any(|(_, key)| matches!(key, MergeKey::Android))
        {
            inputs
                .iter()
                .map(|path| android_prefix(path))
                .collect::<Result<_>>()?
        } else {
            vec![]
        };
        let prune = config
            .prune
            .as_deref()
            .or(defaults.prune.as_deref())
            .unwrap_or_default();
        Ok(Self {
            merge,
            scopes: paths(&patterns)?,
            scope_prefixes: Arc::new(scope_prefixes),
            literals,
            android_roots,
            prune: paths(prune)?,
            drawable_xml,
        })
    }

    pub fn merging(&self) -> bool {
        !self.merge.is_empty()
    }

    pub fn walk(&self, root: &Path, no_gitignore: bool) -> ignore::Walk {
        let prune = self.prune.clone();
        let prefixes = self.scope_prefixes.clone();
        let base = root.to_owned();
        ignore::WalkBuilder::new(root)
            .hidden(false)
            .ignore(false)
            .git_global(false)
            .git_exclude(false)
            .git_ignore(!no_gitignore)
            .require_git(true)
            .filter_entry(move |entry| {
                if entry.depth() == 0 {
                    return true;
                }
                if entry.file_name() == ".git" {
                    return false;
                }
                if !entry.file_type().is_some_and(|t| t.is_dir()) {
                    return true;
                }
                let dir = entry.path().strip_prefix(&base).unwrap();
                !prune.is_match(dir) && prefixes.matches(dir, true)
            })
            .build()
    }

    pub fn in_scope(&self, path: &str) -> bool {
        self.literals.terminal
            || self.literals.matches(Path::new(path), false)
            || self.scopes.is_match(path)
    }

    fn android_path<'a>(&self, source: usize, path: &'a str) -> std::borrow::Cow<'a, str> {
        match self.android_roots.get(source) {
            Some(prefix) if !prefix.is_empty() => format!("{prefix}{path}").into(),
            _ => path.into(),
        }
    }

    pub fn drawable_xml(&self, source: usize, path: &str) -> bool {
        self.drawable_xml
            && path.ends_with(".xml")
            && resource(&self.android_path(source, path)).is_some()
    }

    fn name(&self, path: &str, source: usize) -> Option<(usize, String)> {
        let android = self.android_path(source, path);
        let (index, (_, key)) = self.merge.iter().enumerate().find(|(_, (set, key))| {
            set.is_match(path)
                || (matches!(key, MergeKey::Android)
                    && android != path
                    && set.is_match(android.as_ref()))
        })?;
        let name = match key {
            MergeKey::Android => {
                let (kind, stem) = resource(&android)?;
                format!("{kind}/{stem}")
            }
            MergeKey::Filename => path.rsplit('/').next()?.to_owned(),
            MergeKey::Stem => Path::new(path).file_stem()?.to_str()?.to_owned(),
        };
        Some((index, name))
    }

    pub fn classify(
        &self,
        groups: &mut [Group],
        inputs: &[PathBuf],
        config: &Config,
    ) -> Vec<Members> {
        let mut names = std::collections::HashMap::new();
        let mut next = 0;
        groups
            .iter_mut()
            .enumerate()
            .map(|(id, group)| {
                let mut members = Members::default();
                let mut count = 0;
                for (file, &source) in group.files.iter().zip(&group.sources) {
                    let normalized;
                    let path = if config.relative_paths {
                        file
                    } else {
                        normalized = input::relative_name(&inputs[source], file);
                        &normalized
                    };
                    let resource = if let Some(key) = self.name(path, source) {
                        // Groups are visited in order. Track the last group to
                        // count a name once without a separate set per digest.
                        let (index, last) = names.entry(key).or_insert_with(|| {
                            next += 1;
                            (next, usize::MAX)
                        });
                        if *last != id {
                            count += 1;
                            *last = id;
                        }
                        *index
                    } else {
                        count += 1;
                        next += 1;
                        next
                    };
                    members.add(Occurrence {
                        id,
                        resource,
                        input: config.cross_only.then_some(source),
                    });
                }
                group.logical_count = (count != group.files.len()).then_some(count);
                members
            })
            .collect()
    }
}
fn resource(path: &str) -> Option<(&str, &str)> {
    let mut parts = path.rsplit('/');
    let file = parts.next()?;
    let kind = parts.next()?.split('-').next()?;
    if parts.next()? != "res" || !matches!(kind, "drawable" | "mipmap") {
        return None;
    }
    let (stem, _) = file.rsplit_once('.')?;
    Some((kind, stem.strip_suffix(".9").unwrap_or(stem)))
}

// Each occurrence binds the two constraints to the SAME physical file.
// The id identifies its encoding, or its rank in a sorted index view.
#[derive(Clone, Copy, Debug)]
struct Occurrence {
    id: usize,
    resource: usize,
    input: Option<usize>,
}

#[derive(Default, Clone)]
pub(crate) struct Members(Vec<Occurrence>);

impl Members {
    // Keep the earliest possible match for any opposite occurrence. If the
    // first item is excluded by resource, only two distinct inputs outside
    // that resource can matter (the query excludes at most one input).
    // The same argument applies with input and resource exchanged. Thus a
    // digest, pixel bucket or index suffix needs at most 1 + 2 + 2 entries.
    fn add(&mut self, item: Occurrence) {
        if let Some(first) = self.0.first() {
            let mut by_input = self.0.iter().filter(|x| x.resource != first.resource);
            let mut by_resource = self.0.iter().filter(|x| x.input != first.input);
            let need_input = item.resource != first.resource
                && match by_input.next() {
                    None => true,
                    Some(a) => a.input != item.input && by_input.all(|x| x.input == a.input),
                };
            let need_resource = item.input != first.input
                && match by_resource.next() {
                    None => true,
                    Some(a) => {
                        a.resource != item.resource && by_resource.all(|x| x.resource == a.resource)
                    }
                };
            if !need_input && !need_resource {
                return;
            }
        }
        self.0.push(item);
    }

    pub fn pair(&self, other: &Self) -> Option<(usize, usize)> {
        for a in &self.0 {
            for b in &other.0 {
                if a.resource != b.resource && (a.input.is_none() || a.input != b.input) {
                    return Some((a.id, b.id));
                }
            }
        }
        None
    }

    // Check different encodings before adding them to the representative.
    pub fn combine(ids: &[usize], all: &mut [Self]) -> bool {
        let first = ids[0];
        let mut eligible = false;
        for &id in &ids[1..] {
            let next = std::mem::take(&mut all[id]);
            eligible |= all[first].pair(&next).is_some();
            for item in next.0 {
                all[first].add(item);
            }
        }
        eligible
    }

    pub fn prepend(&mut self, rank: usize, head: &Self, tail: &Self) {
        self.0.clear();
        for &item in &head.0 {
            self.add(Occurrence { id: rank, ..item });
        }
        for &item in &tail.0 {
            self.add(item);
        }
    }
}

pub(crate) fn select_encodings(members: &[Members], visual: &mut Vec<crate::Pair>) {
    visual.retain_mut(|pair| {
        let Some((a, b)) = members[pair.left].pair(&members[pair.right]) else {
            return false;
        };
        pair.left = a.min(b);
        pair.right = a.max(b);
        true
    });
    visual.sort_unstable_by_key(|p| (p.left, p.right));
}

#[cfg(test)]
mod tests {
    use super::{Members, Occurrence};

    #[test]
    fn compressed_successors_match_linear_search() {
        // Exercise runs of identical names, alternating exclusions and
        // representatives that span both multiple inputs and resource keys.
        let mut seed = 7u32;
        for cross in [false, true] {
            let mut suffix = Members::default();
            let mut entries = vec![];
            for rank in (0..256).rev() {
                let mut bucket = Members::default();
                for _ in 0..=rank % 4 {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    let item = Occurrence {
                        id: rank,
                        resource: (seed >> 12) as usize % 4,
                        input: cross.then_some((seed >> 16) as usize % 3),
                    };
                    bucket.add(item);
                    entries.push(item);
                }
                let mut next = Members::default();
                next.prepend(rank, &bucket, &suffix);
                suffix = next;
                assert!(suffix.0.len() <= 5);
                for resource in 0..4 {
                    for input in 0..3 {
                        let query = Members(vec![Occurrence {
                            id: 0,
                            resource,
                            input: cross.then_some(input),
                        }]);
                        let expected = entries
                            .iter()
                            .rev()
                            .find(|e| e.resource != resource && e.input != Some(input))
                            .map(|e| e.id);
                        assert_eq!(suffix.pair(&query).map(|p| p.0), expected);
                    }
                }
            }
        }
    }
}
