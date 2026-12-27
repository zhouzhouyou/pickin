//! Contrast maps for comparing details independently of background brightness.
//! One vector describes all edges, another only the interior of painted areas.
use anyhow::{Result, ensure};
use image::RgbaImage;

const LEN: usize = 16 * 16 * 2;
// Ten central cells per axis, omitting the four 2x2 badge corners.
const CORE: usize = (10 * 10 - 4 * 2 * 2) * 2;

pub fn extract(image: &RgbaImage) -> Box<[u8]> {
    let small = crate::resize::square(image, 32);
    let pixels = small.as_chunks::<4>().0;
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
    Box::new(edges)
}

fn dot(a: &[u8], b: &[u8]) -> u32 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| u32::from(x) * u32::from(y))
        .sum()
}

struct Contrast<T> {
    values: T,
    power: f64,
}
impl<T: AsRef<[u8]>> Contrast<T> {
    fn new(values: T) -> Self {
        let power = dot(values.as_ref(), values.as_ref()) as f64;
        Self { values, power }
    }
    fn cosine(&self, other: &Self) -> f64 {
        let cross = dot(self.values.as_ref(), other.values.as_ref()) as f64;
        // Stabilize near-uniform areas against rounding and codec noise.
        const NOISE: f64 = 2048.;
        ((cross + NOISE) / ((self.power + NOISE) * (other.power + NOISE)).sqrt()).min(1.)
    }
}

pub struct Structure<'a> {
    whole: Contrast<&'a [u8]>,
    paint: Contrast<&'a [u8]>,
    center: Contrast<[u8; 128]>,
}

impl<'a> Structure<'a> {
    pub fn new(edges: &'a [u8]) -> Result<Self> {
        ensure!(edges.len() == LEN + CORE, "invalid edge map in cache");
        let (whole, paint) = edges.split_at(LEN);
        // A transparent glyph may have holes instead of painted strokes.
        let mut center = [0; 128];
        for (out, row) in center
            .as_chunks_mut::<16>()
            .0
            .iter_mut()
            .zip(whole.as_chunks::<32>().0.iter().skip(4))
        {
            out.copy_from_slice(&row[8..24]);
        }
        Ok(Self {
            whole: Contrast::new(whole),
            paint: Contrast::new(paint),
            center: Contrast::new(center),
        })
    }
    pub fn similarity(&self, b: &Self, floor: f64) -> Option<f64> {
        // The minimum cannot recover once any component falls below the floor.
        let center = self.center.cosine(&b.center);
        if center < floor {
            return None;
        }
        let paint = self.paint.cosine(&b.paint).powi(2);
        if paint < floor {
            return None;
        }
        let score = self.whole.cosine(&b.whole).min(paint).min(center);
        (score >= floor).then_some(score)
    }
}
