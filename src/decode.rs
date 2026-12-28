use anyhow::{Context, Result, ensure};
use image::RgbaImage;
use std::io::{Read, Write};

pub fn rgba(data: &[u8]) -> Result<RgbaImage> {
    if data.starts_with(b"PK\x03\x04") {
        anyhow::bail!("ZIP 容器，未作为位图解码");
    }
    if data.starts_with(b"{") && serde_json::from_slice::<serde::de::IgnoredAny>(data).is_ok() {
        anyhow::bail!("JSON 数据，未作为位图解码");
    }
    if data.get(4..8) == Some(b"ftyp") {
        let img = heifer::decode(data)?;
        return RgbaImage::from_raw(img.width, img.height, img.to_rgba8())
            .context("HEIF pixel layout");
    }
    if data.get(12..16) == Some(b"CgBI") {
        let mut pixels = image::load_from_memory(&apple_png(data)?)?.into_rgba8();
        for p in pixels.pixels_mut() {
            p.0.swap(0, 2);
        }
        unpremultiply(&mut pixels);
        return Ok(pixels);
    }
    if data
        .iter()
        .take(1024)
        .copied()
        .find(|c| !c.is_ascii_whitespace())
        == Some(b'<')
        || data.starts_with(b"\xef\xbb\xbf<")
    {
        use resvg::{tiny_skia, usvg};
        let vector = crate::drawable::svg(data)?;
        let xml = vector.as_deref().map(str::as_bytes).unwrap_or(data);
        let tree = usvg::Tree::from_data(xml, &usvg::Options::default())?;
        if vector.is_some() {
            ensure!(
                !tree.root().children().is_empty(),
                "empty or invalid vector"
            );
        }
        let size = tree.size().to_int_size();
        let mut pixmap = tiny_skia::Pixmap::new(size.width(), size.height()).context("SVG size")?;
        resvg::render(
            &tree,
            tiny_skia::Transform::identity(),
            &mut pixmap.as_mut(),
        );
        let mut pixels = RgbaImage::from_raw(size.width(), size.height(), pixmap.take()).unwrap();
        unpremultiply(&mut pixels);
        return Ok(pixels);
    }
    Ok(image::load_from_memory(data)?.into_rgba8())
}

fn unpremultiply(pixels: &mut RgbaImage) {
    for p in pixels.pixels_mut() {
        let alpha = p[3] as u16;
        if alpha != 0 && alpha != 255 {
            for c in &mut p.0[..3] {
                *c = (((*c as u16 * 255 + alpha / 2) / alpha).min(255)) as u8;
            }
        }
    }
}

// Apple stores raw DEFLATE and premultiplied BGRA. Rewrap the filtered
// scanlines as a standard PNG so the PNG decoder can undo row filters.
fn apple_png(data: &[u8]) -> Result<Vec<u8>> {
    use flate2::{Compression, read::DeflateDecoder, write::ZlibEncoder};
    let mut png = data[..8].to_vec();
    let mut chunks = &data[8..];
    let mut idat = vec![];
    while chunks.len() >= 12 {
        let n = u32::from_be_bytes(chunks[..4].try_into()?) as usize;
        ensure!(chunks.len() >= n + 12, "incomplete PNG chunk");
        match &chunks[4..8] {
            b"IDAT" => idat.extend_from_slice(&chunks[8..8 + n]),
            b"IHDR" => png.extend_from_slice(&chunks[..n + 12]),
            _ => {}
        }
        chunks = &chunks[n + 12..];
    }
    let mut raw = vec![];
    DeflateDecoder::new(&idat[..]).read_to_end(&mut raw)?;
    let mut z = ZlibEncoder::new(vec![], Compression::none());
    z.write_all(&raw)?;
    for (kind, payload) in [(b"IDAT", z.finish()?), (b"IEND", vec![])] {
        png.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        let start = png.len();
        png.extend_from_slice(kind);
        png.extend_from_slice(&payload);
        png.extend_from_slice(&crc32fast::hash(&png[start..]).to_be_bytes());
    }
    Ok(png)
}
