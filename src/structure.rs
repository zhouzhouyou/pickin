//! Contrast maps for comparing details independently of background brightness.
//! One vector describes all edges, another only the interior of painted areas.
use anyhow::{Result, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use image::{
    RgbaImage,
    imageops::{FilterType, resize},
};

const LEN: usize = 16 * 16 * 2;
// Ten central cells per axis, omitting the four 2x2 badge corners.
const CORE: usize = (10 * 10 - 4 * 2 * 2) * 2;

pub fn extract(image: &RgbaImage) -> String {
    let small = resize(image, 32, 32, FilterType::Triangle);
    let pixels = small.as_raw().as_chunks::<4>().0;
    let mut edges = [0u8; LEN + CORE];
    let mut inner = LEN;
    for y in 0..16usize {
        for x in 0..16usize {
            for (axis, stride) in [1, 32].into_iter().enumerate() {
                let mut all = 0;
                let mut inside = 0;
                for offset in [0, 1, 32, 33] {
                    let i = y * 64 + x * 2 + offset;
                    let pos = i / stride % 32;
                    let a = pixels[if pos == 0 { i } else { i - stride }];
                    let b = pixels[if pos == 31 { i } else { i + stride }];
                    // For premultiplied RGB, the cross product cancels a change
                    // in coverage of the same paint, including antialiased rims.
                    let contrast = (0..3)
                        .map(|c| {
                            (u16::from(a[c]) * u16::from(b[3]))
                                .abs_diff(u16::from(b[c]) * u16::from(a[3]))
                                / 255
                        })
                        .max()
                        .unwrap();
                    all += contrast.max(u16::from(a[3].abs_diff(b[3])));
                    inside += contrast;
                }
                let index = (y * 16 + x) * 2 + axis;
                edges[index] = ((all + 2) / 4) as u8;
                // Exclude the outer band: a shared frame is not shared content.
                if (3..13).contains(&x)
                    && (3..13).contains(&y)
                    && ((5..11).contains(&x) || (5..11).contains(&y))
                {
                    edges[inner] = ((inside + 2) / 4) as u8;
                    inner += 1;
                }
            }
        }
    }
    BASE64_STANDARD.encode(edges)
}

fn dot(a: &[u8], b: &[u8]) -> u32 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| u32::from(x) * u32::from(y))
        .sum()
}

struct Contrast {
    values: Vec<u8>,
    power: f64,
}
impl Contrast {
    fn new(values: Vec<u8>) -> Self {
        let power = dot(&values, &values) as f64;
        Self { values, power }
    }
    fn cosine(&self, other: &Self) -> f64 {
        let cross = dot(&self.values, &other.values) as f64;
        // Stabilize near-uniform areas against rounding and codec noise.
        const NOISE: f64 = 2048.;
        ((cross + NOISE) / ((self.power + NOISE) * (other.power + NOISE)).sqrt()).min(1.)
    }
}

pub struct Structure {
    whole: Contrast,
    paint: Contrast,
    center: Contrast,
}

impl Structure {
    pub fn new(encoded: &str) -> Result<Self> {
        let mut edges = BASE64_STANDARD.decode(encoded)?;
        ensure!(edges.len() == LEN + CORE, "invalid edge map in cache");
        let paint = Contrast::new(edges.split_off(LEN));
        // A transparent glyph may have holes instead of painted strokes.
        // Compare the center separately, away from the shared outer rim.
        let mut center = Vec::with_capacity(128);
        for row in edges.as_chunks::<32>().0.iter().skip(4).take(8) {
            center.extend_from_slice(&row[8..24]);
        }
        Ok(Self {
            whole: Contrast::new(edges),
            paint,
            center: Contrast::new(center),
        })
    }
    pub fn similarity(&self, b: &Self) -> f64 {
        self.whole
            .cosine(&b.whole)
            .min(self.paint.cosine(&b.paint).powi(2))
            .min(self.center.cosine(&b.center))
    }
}
