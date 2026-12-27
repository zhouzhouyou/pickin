//! Offline review. Only reopen files referenced by visual or exact matches, once per
//! representative. In particular, a normal scan retains no full-size images.
use crate::{Report, decode, input};
use anyhow::{Context, Result};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::{self, File},
    io::{BufWriter, Cursor, Read, Write},
    path::Path,
};
use zip::{read::OwnedZipFileEntry, unstable::read::ZipIterable};

fn preview(data: &[u8]) -> Result<String> {
    use image::ImageFormat::*;
    let mut png = Cursor::new(Vec::new());
    let (mime, bytes) = match image::guess_format(data)
        .ok()
        .filter(|_| data.len() <= 512 * 1024)
    {
        Some(Png)
            if data.get(12..16) != Some(b"CgBI") && !data.windows(4).any(|w| w == b"acTL") =>
        {
            ("png", data)
        }
        Some(Jpeg) => ("jpeg", data),
        Some(WebP) if data.get(12..16) != Some(b"VP8X") => ("webp", data),
        Some(WebP) if data.get(20).is_some_and(|b| b & 2 == 0) => ("webp", data),
        _ => {
            let mut image = image::DynamicImage::ImageRgba8(decode::rgba(data)?);
            if image.width().max(image.height()) > 512 {
                image = image.thumbnail(512, 512);
            }
            image.write_to(&mut png, Png)?;
            ("png", png.get_ref().as_slice())
        }
    };
    Ok(format!(
        "data:image/{mime};base64,{}",
        BASE64_STANDARD.encode(bytes)
    ))
}

#[derive(Default)]
struct Sources {
    archives: HashMap<String, (File, Vec<OwnedZipFileEntry>)>,
    wanted: HashMap<(String, Option<usize>), HashSet<String>>,
    previews: HashMap<(String, Option<usize>), HashMap<String, Vec<u8>>>,
}

impl Sources {
    fn read(&mut self, path: &str, index: Option<usize>) -> Result<Vec<u8>> {
        let Some((container, entry)) = path.rsplit_once("!/") else {
            return Ok(fs::read(path)?);
        };
        if container.to_ascii_lowercase().ends_with(".car") {
            let key = (container.to_owned(), index);
            if let Some(mut wanted) = self.wanted.remove(&key) {
                let archive = car::Car::from_bytes(self.read(container, index)?)?;
                let mut assets = HashMap::new();
                for job in car::export::plan_export(&archive, "").jobs {
                    let name = job.path.to_string_lossy().replace('\\', "/");
                    if wanted.remove(&name) {
                        let bytes = input::rendition(&archive, &job)
                            .context("unsupported catalog preview")??;
                        assets.insert(name, bytes);
                        if wanted.is_empty() {
                            break;
                        }
                    }
                }
                self.previews.insert(key.clone(), assets);
            }
            return self
                .previews
                .get_mut(&key)
                .and_then(|assets| assets.remove(entry))
                .context("missing catalog preview");
        }
        if !self.archives.contains_key(container) {
            let mut file = File::open(container)?;
            let mut archive =
                ZipIterable::try_new(std::io::BufReader::new(&mut file), Default::default())?;
            let entries = archive
                .files()?
                .map(|e| e.map(OwnedZipFileEntry::from))
                .collect::<zip::result::ZipResult<Vec<_>>>()?;
            self.archives.insert(container.into(), (file, entries));
        }
        let (file, entries) = self.archives.get_mut(container).unwrap();
        let meta = match index {
            Some(i) => entries.get(i),
            None => entries.iter().find(|e| e.name().is_ok_and(|n| n == entry)),
        }
        .context("missing archive preview")?;
        let mut entry = meta.as_ref().with_reader(file, Default::default())?;
        let mut data = Vec::with_capacity(entry.size() as usize);
        entry.read_to_end(&mut data)?;
        Ok(data)
    }
}

pub fn write(report: &Report, path: &Path) -> Result<()> {
    let mut sources = Sources::default();
    let ids: BTreeSet<_> = report
        .visual
        .iter()
        .flat_map(|p| [p.left, p.right])
        .chain(report.exact.iter().copied())
        .collect();
    for &id in &ids {
        let g = &report.groups[id];
        let path = g.preview_path.as_ref().unwrap_or(&g.files[0]);
        if let Some((container, entry)) = path.rsplit_once("!/")
            && container.to_ascii_lowercase().ends_with(".car")
        {
            sources
                .wanted
                .entry((container.to_owned(), g.archive_index))
                .or_default()
                .insert(entry.to_owned());
        }
    }
    let inputs: Vec<_> = report
        .inputs
        .iter()
        .map(|p| p.file_name().unwrap_or_default().to_string_lossy())
        .collect();
    let label = |name: &str, index: usize| {
        let relative = if report.relative_paths {
            name.to_owned()
        } else {
            input::relative_name(&report.inputs[index], name)
        };
        if inputs.len() == 1
            || (!report.relative_paths && name == report.inputs[index].to_string_lossy())
        {
            relative
        } else {
            format!("{}!/{relative}", inputs[index])
        }
    };
    let mut errors = report.warnings.clone();
    let mut assets = BTreeMap::new();
    for id in ids {
        let g = &report.groups[id];
        let src = &g.files[0];
        let bytes = sources
            .read(g.preview_path.as_ref().unwrap_or(src), g.archive_index)
            .with_context(|| src.clone())?;
        let url = match preview(&bytes) {
            Ok(url) => Some(url),
            Err(e) => {
                if g.error.is_none() {
                    errors.push(format!("{} · {e}", label(src, g.sources[0])));
                }
                None
            }
        };
        let animation = match image::guess_format(&bytes).ok() {
            Some(image::ImageFormat::WebP)
                if bytes.get(12..16) == Some(b"VP8X")
                    && bytes.get(20).is_some_and(|b| b & 2 != 0) =>
            {
                Some("webp")
            }
            Some(image::ImageFormat::Gif) => Some("gif"),
            Some(image::ImageFormat::Png) if bytes.windows(4).any(|w| w == b"acTL") => Some("png"),
            _ => None,
        }
        .map(|mime| {
            format!(
                "data:image/{mime};base64,{}",
                BASE64_STANDARD.encode(&bytes)
            )
        });
        let names: Vec<_> = g
            .files
            .iter()
            .zip(&g.sources)
            .map(|(p, &i)| label(p, i))
            .collect();
        let item = json!({
            "names":names, "w":g.width, "h":g.height,
            "bytes":g.bytes, "sha":g.sha256,
            "url":url, "animation":animation
        });
        assets.insert(id, item);
    }
    for g in &report.groups {
        if let Some(e) = &g.error {
            errors.push(format!("{} · {e}", label(&g.files[0], g.sources[0])));
        }
    }
    let summary = json!({
        "inputs":inputs, "files":report.groups.iter().map(|g|g.files.len()).sum::<usize>(),
        "exact":report.exact.len(),"exact_ids":report.exact,"diff":report.diff,"pixels":report.pixels.len(),"errors":errors,"stats":report.stats,
        "scoring":report.scoring,"threshold":report.threshold,"aspect":report.aspect_tolerance,"algorithm":report.algorithm
    });
    let (start, end) = include_str!("review.html")
        .split_once("/*REPORT_DATA*/")
        .unwrap();
    let mut writer = BufWriter::new(File::create(path)?);
    writer.write_all(start.as_bytes())?;
    // Escape html raw-text terminators even inside a JSON string.
    let data = serde_json::to_string(&(summary, assets, &report.visual))?;
    writer.write_all(data.replace('<', "\\u003c").as_bytes())?;
    writer.write_all(end.as_bytes())?;
    writer.flush()?;
    Ok(())
}
