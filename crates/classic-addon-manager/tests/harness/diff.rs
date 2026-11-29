//! Compares a capture with its baseline. A pixel differs when its colour moved further than a person notices
//! (pixelmatch's YIQ distance), and a capture passes while few enough pixels differ to be antialiasing noise.
use image::{Rgba, RgbaImage};

/// YIQ distance above which a pixel counts as changed, as a fraction of the largest possible one (pixelmatch's 0.1).
const PIXEL_THRESHOLD: f32 = 0.1;
/// Changed pixels a capture may have and still pass: the larger of a fixed count and a share of the image.
const ALLOWED_PIXELS: usize = 24;
const ALLOWED_SHARE: f64 = 0.0005;

pub struct Comparison {
    pub differing: usize,
    pub total: usize,
    /// Changed pixels in red over a faded copy of the baseline. `None` when the sizes differ.
    pub diff: Option<RgbaImage>,
    pub size_mismatch: bool,
}

impl Comparison {
    pub fn passed(&self) -> bool {
        !self.size_mismatch && self.differing <= ALLOWED_PIXELS.max((self.total as f64 * ALLOWED_SHARE) as usize)
    }
}

pub fn compare(expected: &RgbaImage, actual: &RgbaImage) -> Comparison {
    let total = (expected.width() * expected.height()) as usize;
    if expected.dimensions() != actual.dimensions() {
        return Comparison { differing: total, total, diff: None, size_mismatch: true };
    }
    let max_delta = 35_215.0 * PIXEL_THRESHOLD * PIXEL_THRESHOLD;
    let mut diff = RgbaImage::new(expected.width(), expected.height());
    let mut differing = 0;
    for ((e, a), d) in expected.pixels().zip(actual.pixels()).zip(diff.pixels_mut()) {
        if yiq_delta(e, a) > max_delta {
            differing += 1;
            *d = Rgba([255, 0, 0, 255]);
        } else {
            // Faded grey of the baseline, so the red stands out but the layout stays readable.
            let y = (luma(blend_white(e)) * 0.1 + 255.0 * 0.9) as u8;
            *d = Rgba([y, y, y, 255]);
        }
    }
    Comparison { differing, total, diff: Some(diff), size_mismatch: false }
}

/// The pixel over white, as RGB.
fn blend_white(p: &Rgba<u8>) -> [f32; 3] {
    let a = p[3] as f32 / 255.0;
    [0, 1, 2].map(|i| 255.0 + (p[i] as f32 - 255.0) * a)
}

fn luma([r, g, b]: [f32; 3]) -> f32 {
    r * 0.298_895_3 + g * 0.586_622_5 + b * 0.114_482_2
}

fn chroma_i([r, g, b]: [f32; 3]) -> f32 {
    r * 0.595_978 - g * 0.274_176_7 - b * 0.321_801_3
}

fn chroma_q([r, g, b]: [f32; 3]) -> f32 {
    r * 0.211_470_2 - g * 0.522_617_2 + b * 0.311_147_1
}

/// pixelmatch's perceptual colour distance (squared, unsigned).
fn yiq_delta(a: &Rgba<u8>, b: &Rgba<u8>) -> f32 {
    if a == b {
        return 0.0;
    }
    let (a, b) = (blend_white(a), blend_white(b));
    let y = luma(a) - luma(b);
    let i = chroma_i(a) - chroma_i(b);
    let q = chroma_q(a) - chroma_q(b);
    0.5053 * y * y + 0.299 * i * i + 0.1957 * q * q
}
