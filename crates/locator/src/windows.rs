//! The game windows overlays attach to, and how each is measured once its title is found.

use crate::mask::{Mask, Match};
use crate::screen::Screen;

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
    /// Size of the title's shape relative to the reference shape.
    pub title_scale: f32,
    /// How closely the title matched, between 0 and 1.
    pub score: f32,
}

/// Rows under the title's top edge, at reference size, on which the window spans its full width.
const EDGE_ROWS: [f32; 4] = [34.0, 38.0, 42.0, 46.0];

impl GameWindow {
    pub const ALL: [GameWindow; 4] = [Self::Market, Self::Forge, Self::Crusher, Self::Recipes];

    /// Shape of the window's title.
    pub fn title(self) -> Mask {
        let text = match self {
            Self::Market => include_str!("../assets/titles/market.pbm"),
            Self::Forge => include_str!("../assets/titles/forge.pbm"),
            Self::Crusher => include_str!("../assets/titles/crusher.pbm"),
            Self::Recipes => include_str!("../assets/titles/recipes.pbm"),
        };
        Mask::from_pbm(text).expect("bundled title shapes are valid")
    }

    /// Distance from the window's top edge to the top of its title, at reference size.
    fn title_top(self) -> f32 {
        match self {
            Self::Market | Self::Recipes => 18.0,
            Self::Forge | Self::Crusher => 16.0,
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

/// Measures the window whose title was found at `title`.
pub(crate) fn measure(screen: &Screen, window: GameWindow, title: Match, title_scale: f32) -> Option<Located> {
    let shape = window.title();
    let center = title.x + (shape.width() as f32 * title_scale / 2.0) as usize;
    let mut lefts = Vec::new();
    let mut rights = Vec::new();
    for row in EDGE_ROWS {
        if let Some((left, right)) = screen.span(center, title.y + (row * title_scale).round() as usize) {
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
    let (left, right) = (lefts[lefts.len() / 2], rights[(rights.len() - 1) / 2]);
    let width = (right - left + 1) as u32;
    let scale = width as f32 / window.reference_width() as f32;
    if !(0.3..=1.2).contains(&scale) || (scale / title_scale - 1.0).abs() > 0.15 {
        return None; // the band under the title is not this window's
    }
    Some(Located {
        window,
        x: left as i32,
        y: title.y as i32 - (window.title_top() * scale).round() as i32,
        width,
        scale,
        title_scale,
        score: title.score,
    })
}
