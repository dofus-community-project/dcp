//! The game windows overlays attach to, and how each is recognised.
//!
//! Every window of the interface wears the same frame: a header that holds its title, closed
//! at the bottom by a thin bright line across the whole width of the window. Such lines are
//! looked for first; one of the right length gives a window of the right size. The icons the
//! window always shows at the same place (its buttons, those of its search and filter fields)
//! then tell which window it is. Neither the frame nor these icons depend on the language the
//! game is played in, nor on the job of a rune workshop's owner, unlike the titles.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::mask::Mask;
use crate::screen::{Line, Screen};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GameWindow {
    /// Marketplace.
    Market,
    /// Rune workshop.
    Forge,
    /// Item crusher.
    Crusher,
    /// Crafting recipes.
    Recipes,
}

/// A window found on screen, in pixels of the game's client area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Located {
    pub window: GameWindow,
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    pub width: u32,
    /// Size of the window relative to its reference size: multiply reference offsets by it.
    pub scale: f32,
    /// Size the window was found at, to give [`crate::find`] to find it again.
    pub title_scale: f32,
    /// How closely the window's icons matched, between 0 and 1.
    pub score: f32,
}

/// Rows under the line that closes the header, at reference size, on which the window spans
/// its full width.
const EDGE_ROWS: [f32; 4] = [2.0, 6.0, 10.0, 14.0];

/// Share of a window's width the line under its header must be seen along: something may be
/// drawn over the rest.
const ALONG: f32 = 0.6;

/// Pixels, at reference size, by which an icon may sit away from its expected place.
const ICON_SLACK: f32 = 3.0;

/// An icon a window always shows at the same place.
struct Mark {
    shape: &'static str,
    /// Top-left corner of the shape, from the window's top-left corner, at reference size.
    at: (f32, f32),
}

const MARKET: &[Mark] = &[
    // Settings and close buttons, at the right of the header.
    Mark { shape: include_str!("../assets/marks/market-buttons.pbm"), at: (966.0, 11.0) },
];
const FORGE: &[Mark] = &[
    // Help button, at the right of the header.
    Mark { shape: include_str!("../assets/marks/forge-help.pbm"), at: (1199.0, 8.0) },
];
const CRUSHER: &[Mark] = &[
    // The focus field: its filter icon, its arrow and the information button beside it.
    Mark { shape: include_str!("../assets/marks/crusher-filter.pbm"), at: (25.0, 69.0) },
    Mark { shape: include_str!("../assets/marks/crusher-info.pbm"), at: (342.0, 64.0) },
];
const RECIPES: &[Mark] = &[
    // Search field, category filter and sorting order.
    Mark { shape: include_str!("../assets/marks/recipes-search.pbm"), at: (23.0, 75.0) },
    Mark { shape: include_str!("../assets/marks/recipes-filter.pbm"), at: (25.0, 128.0) },
    Mark { shape: include_str!("../assets/marks/recipes-sort.pbm"), at: (343.0, 127.0) },
];

impl GameWindow {
    pub const ALL: [GameWindow; 4] = [Self::Market, Self::Forge, Self::Crusher, Self::Recipes];

    fn marks(self) -> &'static [Mark] {
        match self {
            Self::Market => MARKET,
            Self::Forge => FORGE,
            Self::Crusher => CRUSHER,
            Self::Recipes => RECIPES,
        }
    }

    /// Distance from the window's top edge to the line that closes its header, at reference size.
    fn header(self) -> f32 {
        match self {
            Self::Market | Self::Recipes => 50.0,
            Self::Forge | Self::Crusher => 48.0,
        }
    }

    /// Width of the window at reference size.
    pub fn reference_width(self) -> u32 {
        match self {
            Self::Market => 1045,
            Self::Forge => 1239,
            Self::Crusher => 527,
            Self::Recipes => 650,
        }
    }
}

/// The shape of one of a window's icons at a given size, to the hundredth. Worked out once:
/// the same few are asked for many times a second.
fn mark_shape(window: GameWindow, index: usize, scale: f32) -> Arc<Mask> {
    type Shapes = HashMap<(GameWindow, usize, u32), Arc<Mask>>;
    static SHAPES: OnceLock<Mutex<Shapes>> = OnceLock::new();
    let hundredths = (scale * 100.0).round() as u32;
    let mut shapes = SHAPES.get_or_init(Default::default).lock().expect("icon shapes");
    shapes
        .entry((window, index, hundredths))
        .or_insert_with(|| {
            let shape = Mask::from_pbm(window.marks()[index].shape).expect("bundled icon shapes are valid");
            Arc::new(if hundredths == 100 { shape } else { shape.scaled(hundredths as f32 / 100.0) })
        })
        .clone()
}

/// Looks for a window drawn at a size between `smallest` and `largest` times its reference size.
pub(crate) fn locate(screen: &Screen, window: GameWindow, smallest: f32, largest: f32, least: f32) -> Option<Located> {
    let lines = screen.lines();
    let mut measured: Vec<(usize, usize)> = Vec::new();
    let mut best: Option<Located> = None;
    for line in lines {
        let Some((left, right)) = band(screen, line, (smallest + largest) / 2.0) else {
            continue;
        };
        let scale = (right - left + 1) as f32 / window.reference_width() as f32;
        // Pieces of one line all lead to the same window: it is measured once.
        if scale < smallest * 0.995 || scale > largest * 1.005 || measured.contains(&(left, line.y)) {
            continue;
        }
        measured.push((left, line.y));
        // The line must run along the whole band, give or take where something is drawn over it.
        let along: usize = lines
            .iter()
            .filter(|other| other.y == line.y)
            .map(|other| (other.x + other.length).min(right + 1).saturating_sub(other.x.max(left)))
            .sum();
        if (along as f32) < ALONG * (right - left + 1) as f32 {
            continue;
        }
        let located = place(screen, window, line.y, (left, right));
        if located.score >= least && best.is_none_or(|best| located.score > best.score) {
            best = Some(located);
        }
    }
    best
}

/// Left and right edges of the band under `line`, at the rows where a window spans its full
/// width, for a window drawn at about `scale` times its reference size.
fn band(screen: &Screen, line: &Line, scale: f32) -> Option<(usize, usize)> {
    let center = line.x + line.length / 2;
    let mut lefts = Vec::new();
    let mut rights = Vec::new();
    for row in EDGE_ROWS {
        if let Some((left, right)) = screen.span(center, line.y + (row * scale).round() as usize) {
            lefts.push(left);
            rights.push(right);
        }
    }
    if lefts.len() < 3 {
        return None;
    }
    // The band sometimes runs a few pixels into a background of a similar colour: the innermost
    // of the two middle readings is the window's edge.
    lefts.sort_unstable();
    rights.sort_unstable();
    Some((lefts[lefts.len() / 2], rights[(rights.len() - 1) / 2]))
}

/// The window whose header is closed by a line at `line_y` over a band from `edges.0` to
/// `edges.1`, with how well its icons match.
fn place(screen: &Screen, window: GameWindow, line_y: usize, (left, right): (usize, usize)) -> Located {
    let width = (right - left + 1) as u32;
    let scale = width as f32 / window.reference_width() as f32;
    let (x, y) = (left as i32, line_y as i32 - (window.header() * scale).round() as i32);
    let score = window
        .marks()
        .iter()
        .enumerate()
        .map(|(index, mark)| {
            let shape = mark_shape(window, index, scale);
            let at = (x + (mark.at.0 * scale).round() as i32, y + (mark.at.1 * scale).round() as i32);
            icon_score(screen, &shape, at, (ICON_SLACK * scale).ceil() as i32)
        })
        .fold(1f32, f32::min);
    Located { window, x, y, width, scale, title_scale: scale, score }
}

/// How well `shape` matches the light pixels of the screen at `at`, give or take `slack`
/// pixels each way: intersection over union, at the best place.
fn icon_score(screen: &Screen, shape: &Mask, at: (i32, i32), slack: i32) -> f32 {
    let (width, height) = (shape.width() as i32 + 2 * slack, shape.height() as i32 + 2 * slack);
    let mut around = Mask::new(width as usize, height as usize);
    for y in 0..height {
        for x in 0..width {
            around.set(x as usize, y as usize, screen.light(at.0 - slack + x, at.1 - slack + y));
        }
    }
    around.locate_small(shape, 0.0).score
}

#[cfg(test)]
mod tests {
    use super::*;

    const BACKGROUND: [u8; 3] = [20, 15, 10];
    const HEADER: [u8; 3] = [60, 61, 86];
    const LINE: [u8; 3] = [102, 101, 136];
    const BODY: [u8; 3] = [36, 38, 58];
    const ICON: [u8; 3] = [155, 155, 160];
    const TITLE: [u8; 3] = [250, 250, 250];

    /// A picture with `window` drawn at (100, 60), its icons drawn or not, and white blocks
    /// standing for a title in some language across the middle of its header.
    fn picture(window: GameWindow, with_icons: bool, title: &[(usize, usize)]) -> Vec<u8> {
        let (width, height) = (1500usize, 500usize);
        let mut pixels: Vec<u8> = BACKGROUND.repeat(width * height);
        let mut paint = |x: usize, y: usize, color: [u8; 3]| pixels[(y * width + x) * 3..(y * width + x) * 3 + 3].copy_from_slice(&color);
        let (left, top, header) = (100, 60, window.header() as usize);
        for y in top..height {
            for x in left..left + window.reference_width() as usize {
                paint(x, y, match y - top {
                    row if row < header => HEADER,
                    row if row == header => LINE,
                    _ => BODY,
                });
            }
        }
        for &(from, to) in title {
            for y in top + 18..top + 36 {
                for x in left + from..left + to {
                    paint(x, y, TITLE);
                }
            }
        }
        if with_icons {
            for mark in window.marks() {
                let shape = Mask::from_pbm(mark.shape).unwrap();
                for y in 0..shape.height() {
                    for x in 0..shape.width() {
                        if shape.get(x, y) {
                            paint(left + mark.at.0 as usize + x, top + mark.at.1 as usize + y, ICON);
                        }
                    }
                }
            }
        }
        pixels
    }

    #[test]
    fn a_window_is_found_by_its_frame_and_icons_whatever_its_title_says() {
        for window in GameWindow::ALL {
            let mut places = Vec::new();
            // No title, a short one, a long one in another language.
            for title in [&[][..], &[(400, 420), (430, 470)], &[(260, 300), (310, 380), (390, 500)]] {
                let pixels = picture(window, true, title);
                let screen = Screen::new(&pixels, 1500, 500, 3);
                let found = locate(&screen, window, 0.99, 1.01, 0.7).unwrap_or_else(|| panic!("{window:?} not found"));
                assert_eq!((found.x, found.y, found.width), (100, 60, window.reference_width()), "{window:?}");
                places.push(found);
            }
            assert!(places.iter().all(|found| found.score > 0.99), "{places:?}");
        }
    }

    #[test]
    fn a_frame_of_the_right_size_without_the_window_s_icons_is_not_taken_for_it() {
        for window in GameWindow::ALL {
            let pixels = picture(window, false, &[(400, 470)]);
            let screen = Screen::new(&pixels, 1500, 500, 3);
            assert!(locate(&screen, window, 0.99, 1.01, 0.7).is_none(), "{window:?}");
            // Nor is a window of another size, icons and all.
            let pixels = picture(window, true, &[]);
            let screen = Screen::new(&pixels, 1500, 500, 3);
            for other in GameWindow::ALL.into_iter().filter(|other| *other != window) {
                assert!(locate(&screen, other, 0.3, 1.01, 0.55).is_none(), "{other:?} found in {window:?}");
            }
        }
    }
}
