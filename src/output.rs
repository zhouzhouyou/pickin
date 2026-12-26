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
                destination != *other
                    && !(exists
                        && other.try_exists()?
                        && same_file::is_same_file(other, &destination)?),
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
