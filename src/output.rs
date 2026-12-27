//! Stage each report beside its destination so publication is an atomic rename.
use anyhow::{Context, Result, ensure};
use pickin::Config;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

pub struct Output {
    destination: PathBuf,
    temp: NamedTempFile,
}

impl Output {
    pub fn path(&self) -> &Path {
        self.temp.path()
    }

    pub fn publish(self) -> Result<()> {
        self.temp
            .persist(&self.destination)
            .with_context(|| self.destination.display().to_string())?;
        Ok(())
    }
}

fn same_destination(path: &Path, exists: bool, other: &Path) -> Result<bool> {
    if path == other {
        return Ok(true);
    }
    if exists {
        return Ok(other.try_exists()? && same_file::is_same_file(path, other)?);
    }
    let parent = path.parent().context("missing output directory")?;
    if other.try_exists()?
        || !same_file::is_same_file(parent, other.parent().context("missing output directory")?)?
    {
        return Ok(false);
    }
    // New destinations have no file IDs. Probe their names in an isolated
    // sibling directory so case folding and Unicode normalization follow the
    // destination filesystem without touching either real output.
    let probe = tempfile::tempdir_in(parent)?;
    std::fs::File::create_new(
        probe
            .path()
            .join(path.file_name().context("missing output name")?),
    )?;
    Ok(probe
        .path()
        .join(other.file_name().context("missing output name")?)
        .try_exists()?)
}

pub fn stage(
    paths: [Option<PathBuf>; 3],
    inputs: &[PathBuf],
    baseline: Option<&Path>,
    config: &Config,
) -> Result<[Option<Output>; 3]> {
    let mut result = [None, None, None];
    let mut destinations: Vec<PathBuf> = vec![];
    for (slot, path) in result.iter_mut().zip(paths) {
        let Some(path) = path else { continue };
        let exists = path.try_exists()?;
        let destination = if exists {
            ensure!(path.is_file(), "expected output file: {}", path.display());
            let canonical = path.canonicalize()?;
            if let Some(old) = baseline {
                ensure!(
                    !same_file::is_same_file(old, &canonical)?,
                    "use a separate path for the baseline"
                );
            }
            config.check_output(inputs, &canonical)?;
            canonical
        } else {
            let absolute = std::path::absolute(&path)?;
            let parent = absolute.parent().context("missing output directory")?;
            parent
                .canonicalize()
                .with_context(|| parent.display().to_string())?
                .join(absolute.file_name().context("missing output name")?)
        };
        for other in &destinations {
            ensure!(
                !same_destination(&destination, exists, other)?,
                "use separate output paths: {}",
                path.display()
            );
        }
        let parent = destination.parent().context("missing output directory")?;
        let temp = NamedTempFile::new_in(parent).with_context(|| parent.display().to_string())?;
        destinations.push(destination.clone());
        *slot = Some(Output { destination, temp });
    }
    Ok(result)
}
