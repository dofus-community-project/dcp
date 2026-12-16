//! Binary masks and shape search.

/// Channel value above which a pixel counts as white.
const WHITE: u8 = 195;
/// Reduction factor of the coarse pass.
const COARSE: usize = 4;
/// Half-width, in pixels, of the fine pass around the coarse result.
const REFINE: usize = 6;
/// Number of coarse places examined by the fine pass.
const REFINED_PLACES: usize = 8;

/// A rectangle of on/off pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mask {
    width: usize,
    height: usize,
    bits: Vec<u8>,
}

/// Result of a search: similarity between 0 and 1, and the top-left corner of the best place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Match {
    pub score: f32,
    pub x: usize,
    pub y: usize,
}

impl Mask {
    pub fn new(width: usize, height: usize) -> Self {
        Self { width, height, bits: vec![0; width * height] }
    }

    /// Mask of the white pixels of an image; `channels` is 3 (RGB) or 4 (RGBA, BGRA).
    pub fn from_pixels(pixels: &[u8], width: usize, height: usize, channels: usize) -> Self {
        assert!(channels >= 3 && pixels.len() >= width * height * channels);
        let bits = pixels
            .chunks_exact(channels)
            .take(width * height)
            .map(|p| u8::from(p[0] > WHITE && p[1] > WHITE && p[2] > WHITE))
            .collect();
        Self { width, height, bits }
    }

    /// Reads a plain PBM image ("P1"), the format the bundled shapes are stored in.
    pub fn from_pbm(text: &str) -> Option<Self> {
        let mut tokens = text.split_whitespace();
        if tokens.next()? != "P1" {
            return None;
        }
        let width: usize = tokens.next()?.parse().ok()?;
        let height: usize = tokens.next()?.parse().ok()?;
        let bits: Vec<u8> = tokens.flat_map(str::bytes).filter(|b| matches!(b, b'0' | b'1')).map(|b| b - b'0').collect();
        (bits.len() == width * height).then_some(Self { width, height, bits })
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn get(&self, x: usize, y: usize) -> bool {
        self.bits[y * self.width + x] != 0
    }

    pub fn set(&mut self, x: usize, y: usize, on: bool) {
        self.bits[y * self.width + x] = u8::from(on);
    }

    /// Copies `other` into this mask with its top-left corner at (x, y).
    pub fn paste(&mut self, other: &Mask, x: usize, y: usize) {
        for row in 0..other.height {
            let from = row * other.width;
            let to = (y + row) * self.width + x;
            self.bits[to..to + other.width].copy_from_slice(&other.bits[from..from + other.width]);
        }
    }

    /// The same shape drawn `factor` times larger or smaller.
    ///
    /// A target pixel is on when at least half of the source area it covers is on.
    pub fn scaled(&self, factor: f32) -> Mask {
        let width = ((self.width as f32 * factor).round() as usize).max(1);
        let height = ((self.height as f32 * factor).round() as usize).max(1);
        let mut out = Mask::new(width, height);
        for y in 0..height {
            let (top, bottom) = (y as f32 / factor, (y + 1) as f32 / factor);
            for x in 0..width {
                let (left, right) = (x as f32 / factor, (x + 1) as f32 / factor);
                let (mut covered, mut on) = (0f32, 0f32);
                for sy in top.floor() as usize..(bottom.ceil() as usize).min(self.height) {
                    let rows = (bottom.min((sy + 1) as f32) - top.max(sy as f32)).max(0.0);
                    for sx in left.floor() as usize..(right.ceil() as usize).min(self.width) {
                        let area = rows * (right.min((sx + 1) as f32) - left.max(sx as f32)).max(0.0);
                        covered += area;
                        on += area * f32::from(self.bits[sy * self.width + sx]);
                    }
                }
                out.bits[y * width + x] = u8::from(covered > 0.0 && on >= 0.5 * covered);
            }
        }
        out
    }

    fn count(&self) -> u32 {
        self.bits.iter().map(|&b| u32::from(b)).sum()
    }

    /// Density of on-pixels per block of `COARSE` × `COARSE`.
    fn coarse(&self) -> (usize, usize, Vec<f32>) {
        let (width, height) = (self.width / COARSE, self.height / COARSE);
        let mut out = vec![0f32; width * height];
        for y in 0..height * COARSE {
            let row = &self.bits[y * self.width..y * self.width + width * COARSE];
            let line = &mut out[(y / COARSE) * width..(y / COARSE + 1) * width];
            for (x, &bit) in row.iter().enumerate() {
                line[x / COARSE] += f32::from(bit);
            }
        }
        let area = (COARSE * COARSE) as f32;
        out.iter_mut().for_each(|v| *v /= area);
        (width, height, out)
    }

    /// Overlap between `shape` placed at (x, y) and this mask, as intersection over union.
    fn overlap(&self, shape: &Mask, shape_count: u32, x: usize, y: usize) -> f32 {
        let (mut both, mut here) = (0u32, 0u32);
        for row in 0..shape.height {
            let mine = &self.bits[(y + row) * self.width + x..(y + row) * self.width + x + shape.width];
            let theirs = &shape.bits[row * shape.width..(row + 1) * shape.width];
            for (&a, &b) in mine.iter().zip(theirs) {
                here += u32::from(a);
                both += u32::from(a & b);
            }
        }
        both as f32 / (shape_count + here - both).max(1) as f32
    }

    /// Finds where `shape` fits best.
    /// Looks for a small shape at every place, to the pixel. Places that do not hold about as
    /// many white pixels as the shape are skipped, which leaves few to compare: `least` is the
    /// lowest score of interest.
    pub fn locate_small(&self, shape: &Mask, least: f32) -> Match {
        let mut found = Match { score: 0.0, x: 0, y: 0 };
        if shape.width > self.width || shape.height > self.height {
            return found;
        }
        let stride = self.width + 1;
        let mut table = vec![0u32; stride * (self.height + 1)];
        for y in 0..self.height {
            let mut run = 0u32;
            for x in 0..self.width {
                run += u32::from(self.bits[y * self.width + x]);
                table[(y + 1) * stride + x + 1] = table[y * stride + x + 1] + run;
            }
        }
        let shape_count = shape.count();
        // A score of `least` needs at least that share of the shape's pixels, and no more than
        // the inverse.
        let (fewest, most) = ((shape_count as f32 * least) as u32, (shape_count as f32 / least.max(0.01)) as u32);
        for y in 0..=self.height - shape.height {
            for x in 0..=self.width - shape.width {
                let here = table[(y + shape.height) * stride + x + shape.width] + table[y * stride + x]
                    - table[y * stride + x + shape.width]
                    - table[(y + shape.height) * stride + x];
                if here < fewest || here > most {
                    continue;
                }
                let score = self.overlap(shape, shape_count, x, y);
                if score > found.score {
                    found = Match { score, x, y };
                }
            }
        }
        found
    }

    pub fn locate(&self, shape: &Mask) -> Match {
        let none = Match { score: 0.0, x: 0, y: 0 };
        if shape.width > self.width || shape.height > self.height {
            return none;
        }
        // Coarse pass on block densities, with a summed-area table for the local totals.
        let (width, height, density) = self.coarse();
        let (shape_width, shape_height, shape_density) = shape.coarse();
        if shape_width == 0 || shape_height == 0 || shape_width > width || shape_height > height {
            return none;
        }
        let shape_total: f32 = shape_density.iter().sum();
        let mut table = vec![0f64; (width + 1) * (height + 1)];
        for y in 0..height {
            let mut run = 0f64;
            for x in 0..width {
                run += f64::from(density[y * width + x]);
                table[(y + 1) * (width + 1) + x + 1] = table[y * (width + 1) + x + 1] + run;
            }
        }
        let area = |x: usize, y: usize| -> f32 {
            let at = |x: usize, y: usize| table[y * (width + 1) + x];
            (at(x + shape_width, y + shape_height) - at(x, y + shape_height) - at(x + shape_width, y) + at(x, y)) as f32
        };
        let mut candidates: Vec<(f32, usize, usize)> = Vec::new();
        for y in 0..=height - shape_height {
            for x in 0..=width - shape_width {
                let total = area(x, y);
                if total < 0.5 * shape_total {
                    continue; // too few white pixels here to hold the shape
                }
                let mut both = 0f32;
                for row in 0..shape_height {
                    let mine = &density[(y + row) * width + x..(y + row) * width + x + shape_width];
                    let theirs = &shape_density[row * shape_width..(row + 1) * shape_width];
                    both += mine.iter().zip(theirs).map(|(a, b)| a * b).sum::<f32>();
                }
                candidates.push((both / (shape_total + total - both + 1e-6), x, y));
            }
        }
        // Fine pass, to the pixel, around the best few coarse places: the coarse pass blurs
        // thin strokes and does not always rank the right place first.
        candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut kept: Vec<(usize, usize)> = Vec::new();
        for &(_, x, y) in &candidates {
            if kept.iter().all(|&(kx, ky)| kx.abs_diff(x) > 2 || ky.abs_diff(y) > 2) {
                kept.push((x, y));
                if kept.len() == REFINED_PLACES {
                    break;
                }
            }
        }
        let shape_count = shape.count();
        let mut found = none;
        for (coarse_x, coarse_y) in kept {
            let x_range = (coarse_x * COARSE).saturating_sub(REFINE)..=(coarse_x * COARSE + REFINE).min(self.width - shape.width);
            for y in (coarse_y * COARSE).saturating_sub(REFINE)..=(coarse_y * COARSE + REFINE).min(self.height - shape.height) {
                for x in x_range.clone() {
                    let score = self.overlap(shape, shape_count, x, y);
                    if score > found.score {
                        found = Match { score, x, y };
                    }
                }
            }
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn glyphs() -> Mask {
        // An irregular shape, so that a shifted copy overlaps poorly with itself.
        let mut shape = Mask::new(57, 18);
        for y in 0..18 {
            for x in 0..57 {
                shape.set(x, y, (x * 7 + y * 13) % 11 < 4 || (x / 5 + y / 3) % 4 == 0);
            }
        }
        shape
    }

    fn noisy_screen() -> Mask {
        let mut screen = Mask::new(640, 400);
        let mut state = 12345u32;
        for y in 0..400 {
            for x in 0..640 {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                screen.set(x, y, state >> 16 & 31 == 0);
            }
        }
        screen
    }

    #[test]
    fn finds_a_shape_to_the_pixel_wherever_it_is() {
        let shape = glyphs();
        for (x, y) in [(0, 0), (301, 77), (583, 382), (42, 199)] {
            let mut screen = Mask::new(640, 400);
            screen.paste(&shape, x, y);
            let found = screen.locate(&shape);
            assert_eq!((found.x, found.y), (x, y));
            assert!(found.score > 0.99);
        }
    }

    #[test]
    fn finds_a_shape_among_noise_and_reports_absence() {
        let shape = glyphs();
        let mut screen = noisy_screen();
        assert!(screen.locate(&shape).score < 0.5);
        screen.paste(&shape, 123, 250);
        let found = screen.locate(&shape);
        assert_eq!((found.x, found.y), (123, 250));
        assert!(found.score > 0.99);
    }

    #[test]
    fn finds_a_shape_drawn_at_another_size() {
        let shape = glyphs().scaled(3.0); // thick strokes, like a title
        let mut screen = Mask::new(640, 400);
        let smaller = shape.scaled(0.74);
        screen.paste(&smaller, 200, 120);
        let found = screen.locate(&shape.scaled(0.74));
        assert_eq!((found.x, found.y), (200, 120));
        assert!(screen.locate(&shape).score < 0.5);
        assert_eq!(shape.scaled(1.0), shape);
    }

    #[test]
    fn reads_pbm_and_builds_masks_from_pixels() {
        let shape = Mask::from_pbm("P1\n3 2\n101\n010\n").expect("valid pbm");
        assert_eq!((shape.width(), shape.height(), shape.count()), (3, 2, 3));
        assert!(Mask::from_pbm("P1\n3 2\n10\n").is_none());
        let pixels = [255, 255, 255, 255, 10, 255, 255, 255, 250, 250, 250, 255];
        assert_eq!(Mask::from_pixels(&pixels, 3, 1, 4).bits, vec![1, 0, 1]);
    }
}
