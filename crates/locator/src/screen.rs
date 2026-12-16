//! A picture of the game's client area.

use std::cell::OnceCell;
use std::collections::VecDeque;

use crate::mask::Mask;

/// Largest colour difference, summed over the three channels, between two pixels of one panel.
const SAME_PANEL: i32 = 40;

/// Channel value above which every channel of a pixel must be for it to belong to one of the
/// interface's light grey icons.
const LIGHT: u8 = 105;

/// The line that closes a window's header is the last bright row above the window's darker
/// body: brighter than the row under it by at least `DROP`, and than the row under that by at
/// least `BELOW` (sums of the three channels). Measured: never under 150 and 190 along the line,
/// at the reference size as well as smaller.
const DROP: i32 = 50;
const BELOW: i32 = 100;
/// Pixels of a line that may fail the test in a row without cutting it.
const LINE_GAP: usize = 3;
/// Shortest line kept: the narrowest window at the smallest size the interface is drawn at.
const SHORTEST_LINE: usize = 100;

/// A horizontal line of the picture, at the bottom of a bright area and above a darker one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Line {
    pub x: usize,
    pub y: usize,
    pub length: usize,
}

pub struct Screen<'a> {
    pixels: &'a [u8],
    width: usize,
    height: usize,
    channels: usize,
    mask: OnceCell<Mask>,
    lines: OnceCell<Vec<Line>>,
}

impl<'a> Screen<'a> {
    /// `channels` is 3 (RGB) or 4 (RGBA or BGRA): the order of the colours does not matter.
    pub fn new(pixels: &'a [u8], width: usize, height: usize, channels: usize) -> Self {
        assert!(channels >= 3 && pixels.len() >= width * height * channels);
        Self { pixels, width, height, channels, mask: OnceCell::new(), lines: OnceCell::new() }
    }

    /// Mask of the picture's white pixels, worked out the first time it is asked for.
    pub fn mask(&self) -> &Mask {
        self.mask.get_or_init(|| Mask::from_pixels(self.pixels, self.width, self.height, self.channels))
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

    /// Whether the pixel at (x, y) is as light as the interface's icons; `false` outside.
    pub(crate) fn light(&self, x: i32, y: i32) -> bool {
        self.color(x, y).is_some_and(|c| c[0] > LIGHT && c[1] > LIGHT && c[2] > LIGHT)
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

    /// Thin bright horizontal lines, such as the one under each window's header, worked out
    /// the first time they are asked for.
    pub(crate) fn lines(&self) -> &[Line] {
        self.lines.get_or_init(|| self.find_lines())
    }

    fn find_lines(&self) -> Vec<Line> {
        let mut lines = Vec::new();
        if self.height < 3 {
            return lines;
        }
        let brightness = |y: usize| -> Vec<i32> {
            let row = &self.pixels[y * self.width * self.channels..(y + 1) * self.width * self.channels];
            row.chunks_exact(self.channels).map(|p| i32::from(p[0]) + i32::from(p[1]) + i32::from(p[2])).collect()
        };
        // Three rows at a time, the first one being examined.
        let mut rows: VecDeque<Vec<i32>> = (0..3).map(brightness).collect();
        for y in 0..self.height - 2 {
            if y > 0 {
                rows.pop_front();
                rows.push_back(brightness(y + 2));
            }
            let (here, next, below) = (&rows[0], &rows[1], &rows[2]);
            let mut keep = |(from, last): (usize, usize)| {
                if last + 1 - from >= SHORTEST_LINE {
                    lines.push(Line { x: from, y, length: last + 1 - from });
                }
            };
            // First and last pixels of the line being followed.
            let mut run: Option<(usize, usize)> = None;
            for x in 0..self.width {
                if here[x] - next[x] > DROP && here[x] - below[x] > BELOW {
                    run = match run {
                        Some((from, last)) if x - last <= LINE_GAP + 1 => Some((from, x)),
                        Some(previous) => {
                            keep(previous);
                            Some((x, x))
                        }
                        None => Some((x, x)),
                    };
                }
            }
            if let Some(run) = run {
                keep(run);
            }
        }
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_thin_bright_lines_and_nothing_else() {
        let (width, height) = (400usize, 70usize);
        let mut pixels = vec![20u8; width * height * 3];
        let mut paint = |x0: usize, x1: usize, y0: usize, y1: usize, value: u8| {
            for y in y0..y1 {
                for x in x0..x1 {
                    pixels[(y * width + x) * 3..(y * width + x) * 3 + 3].fill(value);
                }
            }
        };
        paint(50, 350, 10, 30, 70); // a header
        paint(50, 350, 30, 31, 110); // the line under it, with a gap of two pixels
        paint(200, 202, 30, 31, 70);
        paint(50, 350, 31, 50, 40); // the body
        paint(10, 70, 52, 57, 200); // a bright mark, too short to close a window's header
        for (row, value) in (52..61).zip([140u8, 125, 110, 95, 80, 65, 50, 35, 20]) {
            paint(100, 390, row, row + 1, value); // a gentle fade, with no clear edge
        }
        let screen = Screen::new(&pixels, width, height, 3);
        assert_eq!(screen.lines(), &[Line { x: 50, y: 30, length: 300 }]);
    }
}
