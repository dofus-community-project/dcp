//! A picture of the game's client area.

use crate::mask::Mask;

/// Largest colour difference, summed over the three channels, between two pixels of one panel.
const SAME_PANEL: i32 = 40;

pub struct Screen<'a> {
    pixels: &'a [u8],
    width: usize,
    height: usize,
    channels: usize,
    mask: Mask,
}

impl<'a> Screen<'a> {
    /// `channels` is 3 (RGB) or 4 (RGBA or BGRA): the order of the colours does not matter.
    pub fn new(pixels: &'a [u8], width: usize, height: usize, channels: usize) -> Self {
        let mask = Mask::from_pixels(pixels, width, height, channels);
        Self { pixels, width, height, channels, mask }
    }

    pub fn mask(&self) -> &Mask {
        &self.mask
    }

    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    /// Colour at (x, y), in the order the picture was given, or `None` outside the picture.
    pub fn color(&self, x: i32, y: i32) -> Option<[u8; 3]> {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return None;
        }
        let at = (y as usize * self.width + x as usize) * self.channels;
        Some([self.pixels[at], self.pixels[at + 1], self.pixels[at + 2]])
    }

    fn pixel(&self, x: usize, y: usize) -> [i32; 3] {
        let at = (y * self.width + x) * self.channels;
        [i32::from(self.pixels[at]), i32::from(self.pixels[at + 1]), i32::from(self.pixels[at + 2])]
    }

    /// Horizontal extent of the uniformly coloured band that contains (x, y).
    pub fn span(&self, x: usize, y: usize) -> Option<(usize, usize)> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let reference = self.pixel(x, y);
        let same = |x: usize| {
            let p = self.pixel(x, y);
            (p[0] - reference[0]).abs() + (p[1] - reference[1]).abs() + (p[2] - reference[2]).abs() < SAME_PANEL
        };
        let mut left = x;
        while left > 0 && same(left - 1) {
            left -= 1;
        }
        let mut right = x;
        while right + 1 < self.width && same(right + 1) {
            right += 1;
        }
        Some((left, right))
    }
}
