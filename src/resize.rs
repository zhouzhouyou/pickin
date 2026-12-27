//! Separable triangle filter for the fixed-size RGBA feature maps.
//! Match image::imageops::resize including f32 accumulation order and rounding,
//! but keep just one intermediate row and reuse horizontal weights across rows.
use image::RgbaImage;

fn weights(input: usize, output: usize, pos: usize, taps: &mut Vec<f32>) -> usize {
    let ratio = input as f32 / output as f32;
    let radius = ratio.max(1.);
    let center = (pos as f32 + 0.5) * ratio;
    let start = ((center - radius).floor() as usize).min(input - 1);
    let end = ((center + radius).ceil() as usize).min(input);
    taps.clear();
    let mut sum = 0.;
    for i in start..end {
        let weight = (1. - ((i as f32 - (center - 0.5)) / radius).abs()).max(0.);
        sum += weight;
        taps.push(weight);
    }
    for weight in taps {
        *weight /= sum;
    }
    start
}

pub fn square(image: &RgbaImage, size: usize) -> Vec<u8> {
    let (width, height) = (image.width() as usize, image.height() as usize);
    if width == 0 || height == 0 {
        return vec![0; size * size * 4];
    }
    if width == size && height == size {
        return image.as_raw().clone();
    }
    let mut taps = Vec::new();
    let mut horizontal = Vec::with_capacity(size);
    let mut coefficients = Vec::new();
    for x in 0..size {
        let start = weights(width, size, x, &mut taps);
        let offset = coefficients.len();
        coefficients.extend_from_slice(&taps);
        horizontal.push((start, offset..coefficients.len()));
    }
    let mut row = vec![0f32; width * 4];
    let mut out = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        let start = weights(height, size, y, &mut taps);
        row.fill(0.);
        let rows = image.as_raw()[start * width * 4..].chunks_exact(width * 4);
        for (&weight, src) in taps.iter().zip(rows) {
            for (value, &byte) in row.iter_mut().zip(src) {
                *value += byte as f32 * weight;
            }
        }
        for (start, range) in &horizontal {
            let mut pixel = [0f32; 4];
            for (&weight, src) in coefficients[range.clone()]
                .iter()
                .zip(row[start * 4..].as_chunks::<4>().0.iter())
            {
                for c in 0..4 {
                    pixel[c] += src[c] * weight;
                }
            }
            out.extend(pixel.map(|v| v.round() as u8));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::imageops::{FilterType, resize};

    #[test]
    fn matches_triangle_byte_for_byte() {
        for (w, h) in [
            (0, 4),
            (4, 0),
            (1, 1),
            (1, 71),
            (7, 3),
            (16, 16),
            (32, 32),
            (64, 64),
            (91, 137),
            (1024, 513),
            (1920, 1080),
        ] {
            let mut state = 13u32;
            let input = RgbaImage::from_fn(w, h, |_, _| {
                image::Rgba(std::array::from_fn(|_| {
                    state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    (state >> 24) as u8
                }))
            });
            for size in [16, 32] {
                let expected = resize(&input, size, size, FilterType::Triangle);
                assert_eq!(
                    square(&input, size as usize),
                    expected.into_raw(),
                    "{w}x{h} -> {size}"
                );
            }
        }
    }
}
