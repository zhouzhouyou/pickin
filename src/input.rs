use crate::{Config, Scanner};
use anyhow::{Context, Result};
use globset::{Glob, GlobSet, GlobSetBuilder};
use rayon::prelude::*;
use same_file::Handle;
#[cfg(unix)]
use std::os::unix::fs::FileExt;
#[cfg(windows)]
use std::os::windows::fs::FileExt;
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
use zip::{read::OwnedZipFileEntry, unstable::read::ZipIterable};

// Keep archive paths and native directory paths comparable in CI.
pub(crate) fn relative_name(root: &Path, name: &str) -> String {
    let root = root.to_string_lossy();
    let tail = name.strip_prefix(root.as_ref()).unwrap_or(name);
    let path = if tail.is_empty() {
        Path::new(root.as_ref())
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    } else {
        tail.strip_prefix("!/")
            .unwrap_or(tail)
            .trim_start_matches(['/', '\\'])
            .to_owned()
    };
    path.replace('\\', "/")
}

fn globs(patterns: &[String]) -> Result<GlobSet> {
    let mut set = GlobSetBuilder::new();
    for pattern in patterns {
        set.add(Glob::new(pattern)?);
    }
    Ok(set.build()?)
}

struct Filter<'a> {
    include: GlobSet,
    exclude: GlobSet,
    apk: bool,
    source: usize,
    rules: &'a crate::source::Rules,
}

impl<'a> Filter<'a> {
    fn new(config: &Config, rules: &'a crate::source::Rules) -> Result<Self> {
        Ok(Self {
            include: globs(&config.include)?,
            exclude: globs(&config.exclude)?,
            apk: false,
            source: 0,
            rules,
        })
    }

    fn accepts(&self, name: &str) -> bool {
        if self.exclude.is_match(name) || !self.rules.in_scope(name) {
            return false;
        }
        if !self.include.is_empty() {
            return self.include.is_match(name);
        }
        if self.rules.drawable_xml(self.source, name) {
            return true;
        }
        (!self.apk
            || ["res/", "r/", "assets/"]
                .iter()
                .any(|p| name.starts_with(p)))
            && name.rsplit_once('.').is_some_and(|(_, ext)| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "png"
                        | "jpg"
                        | "jpeg"
                        | "webp"
                        | "gif"
                        | "bmp"
                        | "ico"
                        | "avif"
                        | "heic"
                        | "heif"
                        | "tif"
                        | "tiff"
                        | "svg"
                        | "apng"
                        | "car"
                        | "jfif"
                )
            })
    }
}

// Each worker has a private offset. File::try_clone would share the seek position.
#[derive(Clone)]
struct Reader<'a> {
    file: &'a File,
    offset: u64,
    len: u64,
}
impl Read for Reader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        #[cfg(unix)]
        let n = self.file.read_at(buf, self.offset)?;
        #[cfg(windows)]
        let n = self.file.seek_read(buf, self.offset)?;
        self.offset += n as u64;
        Ok(n)
    }
}
impl Seek for Reader<'_> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.offset = match pos {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.offset.checked_add_signed(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.offset)
    }
}

fn catalog(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("car"))
}

pub(crate) fn rendition(
    archive: &car::Car,
    job: &car::export::ExportJob<'_>,
) -> Option<Result<Vec<u8>, car::CarError>> {
    use car::export::ExportFormat::*;
    match job.format {
        Png => Some(car::image::png_bytes_with_crops(
            job.payload_item,
            &job.crops,
        )),
        Jpeg | Webp | Heif | Svg => Some(archive.resolved_source_bytes(job.payload_item)),
        _ => None,
    }
}

impl Scanner<'_> {
    fn dispatch(&mut self, batch: Vec<crate::Item>) -> Result<()> {
        let mut regular = vec![];
        for item in batch {
            if !catalog(&item.name) {
                regular.push(item);
                continue;
            }
            let display = if self.config.relative_paths {
                relative_name(&self.inputs[item.source], &item.name)
            } else {
                item.name.clone()
            };
            let archive = match car::Car::from_bytes(item.data) {
                Ok(a) => a,
                Err(e) => {
                    self.warnings.push(format!("{display}: {e}"));
                    continue;
                }
            };
            let plan = car::export::plan_export(&archive, "");
            if !plan.skipped.is_empty() {
                self.warnings.push(format!(
                    "{}: {} unsupported catalog entries",
                    display,
                    plan.skipped.len()
                ));
            }
            for chunk in plan.jobs.chunks(128) {
                let results: Vec<_> = chunk
                    .par_iter()
                    .filter_map(|job| {
                        let data = rendition(&archive, job)?;
                        let entry = job.path.to_string_lossy().replace('\\', "/");
                        let name = format!("{}!/{entry}", item.name);
                        Some(
                            data.map(|bytes| {
                                let mut asset = crate::Item::new(item.source, name, bytes);
                                asset.location.archive = item.location.archive;
                                asset.location.catalog_end = item.name.len();
                                asset
                            })
                            .map_err(|e| format!("{display}!/{entry}: {e}")),
                        )
                    })
                    .collect();
                let mut assets = vec![];
                for result in results {
                    match result {
                        Ok(asset) => assets.push(asset),
                        Err(e) => self.warnings.push(e),
                    }
                }
                self.process(assets)?;
            }
        }
        self.process(regular)
    }

    pub(super) fn read_inputs(
        &mut self,
        paths: &[PathBuf],
        rules: &crate::source::Rules,
    ) -> Result<()> {
        // Compare all destinations with the same file handles used to read
        // selected inputs. In particular Windows needs no extra directory walks.
        let mut outputs = vec![];
        for path in &self.config.output_paths {
            if path.try_exists()? {
                outputs.push(Handle::from_path(path)?);
            }
        }
        let mut files = vec![];
        let mut filter = Filter::new(self.config, rules)?;
        for (source, path) in paths.iter().enumerate() {
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let directory = path.is_dir();
            anyhow::ensure!(
                directory
                    || (self.config.preset.is_none()
                        && self.config.prune.is_none()
                        && self.config.scope.is_empty()
                        && self.config.merge.is_none()
                        && self.config.drawable_xml.is_none()),
                "directory rules require directory inputs"
            );
            if !directory && !outputs.is_empty() {
                anyhow::ensure!(
                    !outputs.contains(&Handle::from_path(path)?),
                    "output would overwrite input {}",
                    path.display()
                );
            }
            filter.source = source;
            filter.apk = !directory && ext == "apk";
            if !directory && matches!(ext.as_str(), "zip" | "apk" | "aab" | "ipa") {
                self.read_files(&files, &outputs)?;
                files.clear();
                self.read_archive(path, &filter, source)
                    .with_context(|| path.display().to_string())?;
            } else if directory {
                let start = files.len();
                for entry in rules.walk(path, self.config.no_gitignore) {
                    let entry = entry?;
                    if let Some(error) = entry.error() {
                        self.warnings.push(error.to_string());
                    }
                    if entry.file_type().is_some_and(|t| t.is_file())
                        && filter.accepts(
                            &entry
                                .path()
                                .strip_prefix(path)?
                                .to_string_lossy()
                                .replace('\\', "/"),
                        )
                    {
                        files.push((source, entry.into_path()));
                    }
                }
                files[start..].sort();
            } else {
                path.metadata()
                    .with_context(|| path.display().to_string())?;
                if filter.accepts(&path.file_name().unwrap_or_default().to_string_lossy()) {
                    files.push((source, path.to_owned()));
                }
            }
        }
        self.read_files(&files, &outputs)
    }

    fn read_archive(&mut self, path: &Path, filter: &Filter, source: usize) -> Result<()> {
        let file = File::open(path)?;
        let reader = Reader {
            file: &file,
            offset: 0,
            len: file.metadata()?.len(),
        };
        // A name-keyed ZipArchive would silently discard earlier entries.
        let mut archive =
            ZipIterable::try_new(io::BufReader::new(reader.clone()), Default::default())?;
        let root = path.to_string_lossy();
        let mut entries = archive.files()?.enumerate();
        let decode = self.decode;
        let mut chunk = Vec::with_capacity(128);
        loop {
            chunk.clear();
            for (index, entry) in entries.by_ref() {
                let entry = entry?;
                let name = entry.name()?;
                if !name.ends_with('/') && filter.accepts(&name) {
                    chunk.push((index, name.into_owned(), OwnedZipFileEntry::from(entry)));
                    if chunk.len() == 128 {
                        break;
                    }
                }
            }
            if chunk.is_empty() {
                break;
            }
            let batch = chunk
                .par_iter()
                .map(|(index, name, meta)| {
                    let mut body = reader.clone();
                    let mut entry = meta.as_ref().with_reader(&mut body, Default::default())?;
                    let location = format!("{root}!/{name}");
                    let mut item = if !decode && !catalog(&location) {
                        crate::Item::hash_only(source, location, entry)?
                    } else {
                        let mut data = Vec::with_capacity(entry.size() as usize);
                        entry.read_to_end(&mut data).with_context(|| name.clone())?;
                        crate::Item::new(source, location, data)
                    };
                    item.location.archive = Some((root.len(), *index));
                    Ok(item)
                })
                .collect::<Result<Vec<_>>>()?;
            self.dispatch(batch)?;
        }
        Ok(())
    }

    fn read_files(&mut self, files: &[(usize, PathBuf)], outputs: &[Handle]) -> Result<()> {
        let decode = self.decode;
        for chunk in files.chunks(128) {
            self.dispatch(
                chunk
                    .par_iter()
                    .map(|(source, p)| {
                        let name = p.display().to_string();
                        let hash_only = !decode && !catalog(&name);
                        if outputs.is_empty() && !hash_only {
                            let data = fs::read(p).with_context(|| p.display().to_string())?;
                            return Ok(crate::Item::new(*source, name, data));
                        }
                        let file = File::open(p).with_context(|| p.display().to_string())?;
                        let handle;
                        let mut reader = if outputs.is_empty() {
                            &file
                        } else {
                            handle = Handle::from_file(file)?;
                            anyhow::ensure!(
                                !outputs.contains(&handle),
                                "output would overwrite input {}",
                                name
                            );
                            handle.as_file()
                        };
                        if hash_only {
                            return crate::Item::hash_only(*source, name, reader);
                        }
                        let mut data = Vec::with_capacity(reader.metadata()?.len() as usize);
                        reader
                            .read_to_end(&mut data)
                            .with_context(|| p.display().to_string())?;
                        Ok(crate::Item::new(*source, name, data))
                    })
                    .collect::<Result<Vec<_>>>()?,
            )?;
        }
        Ok(())
    }
}

impl Config {
    /// Reject an existing, canonical output that would replace a scan input.
    pub fn check_output(&self, inputs: &[PathBuf], output: &Path) -> Result<()> {
        let rules = crate::source::Rules::new(self, inputs)?;
        let mut filter = Filter::new(self, &rules)?;
        for (source, input) in inputs.iter().enumerate() {
            filter.source = source;
            let conflict = if input.is_dir() {
                let root = input.canonicalize()?;
                let selected = |p: &Path| filter.accepts(&p.to_string_lossy().replace('\\', "/"));
                let direct = output.strip_prefix(&root).is_ok_and(selected);
                // Only hard-linked destinations can also occur under a different name.
                #[cfg(unix)]
                let linked = std::os::unix::fs::MetadataExt::nlink(&output.metadata()?) > 1;
                #[cfg(windows)]
                let linked = true;
                if !direct && linked {
                    let target = same_file::Handle::from_path(output)?;
                    for entry in rules.walk(&root, self.no_gitignore) {
                        let entry = entry?;
                        if entry.file_type().is_some_and(|ty| ty.is_file())
                            && selected(entry.path().strip_prefix(&root)?)
                            && same_file::Handle::from_path(entry.path())? == target
                        {
                            anyhow::bail!(
                                "output would overwrite input {}",
                                entry.path().display()
                            );
                        }
                    }
                }
                direct
            } else {
                same_file::is_same_file(input, output)?
            };
            anyhow::ensure!(
                !conflict,
                "output would overwrite input {}",
                output.display()
            );
        }
        Ok(())
    }
}
