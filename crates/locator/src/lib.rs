//! Finds the game's interface windows on screen.
//!
//! Players arrange the interface as they like, and the game redraws it at another size when
//! its own window is resized, so overlays cannot rely on fixed positions.
//!
//! A window is found by its frame, which is the same whatever language the game is played in.
//! Every window's header is closed by a thin bright line across the window's whole width: the
//! lines of the screen are looked for, and one as long as the window gives its place and size,
//! which the band just under it confirms to the pixel. The icons the window always shows at
//! the same place then tell it from the other windows of that size.
//!
//! Only shapes and edges are looked at; no text or value is read from the screen, since
//! everything the product knows about the game comes from the network.

mod buttons;
mod mask;
mod rows;
mod screen;
mod text;
mod windows;

pub use buttons::{history_button, HISTORY_BUTTON};
pub use mask::{Mask, Match};
pub use rows::{edge_shows, likeness, market_rows, normalised, Row, EDGE_COLUMN, GRID, LIST_BOTTOM, LIST_TOP, PRINT, ROW_HEIGHT, ROW_LEFT, ROW_WIDTH};
pub use screen::Screen;
pub use text::{row_text, row_writing, InkLine, RowText, RowWriting, NAME_ROWS};
pub use windows::{GameWindow, Located};

/// Score of a window's icons above which a window drawn at its reference size is found.
///
/// The icons of a window that is there score close to 1. Where another window of the same size
/// would have them, its own buttons score at most 0.33.
pub const FOUND: f32 = 0.7;

/// Score of a window's icons above which a window redrawn at another size is found. Shrunk
/// icons never match as closely as the original ones: 0.75 to 0.87 when there.
pub const FOUND_RESIZED: f32 = 0.55;

/// Client area at which the interface is drawn at its reference size, and roughly in
/// proportion elsewhere.
const REFERENCE_CLIENT: (f32, f32) = (2560.0, 1440.0);

/// How far, as a share of its size, a window looked for at a known size may be from it.
const SAME_SIZE: f32 = 0.01;

/// How far, as a share of its size, a window may be from the size expected for the game's
/// client area.
const SPREAD: f32 = 0.05;

/// Expected size of the interface for a client area, relative to its reference size.
pub fn expected_scale(client_width: u32, client_height: u32) -> f32 {
    (client_width as f32 / REFERENCE_CLIENT.0).min(client_height as f32 / REFERENCE_CLIENT.1).min(1.0)
}

fn least_score(scale: f32) -> f32 {
    if (scale - 1.0).abs() < 0.005 {
        FOUND
    } else {
        FOUND_RESIZED
    }
}

/// Looks for a window drawn at a known size: the `title_scale` of an earlier [`Located`].
pub fn find(screen: &Screen, window: GameWindow, scale: f32) -> Option<Located> {
    windows::locate(screen, window, scale * (1.0 - SAME_SIZE), scale * (1.0 + SAME_SIZE), least_score(scale))
}

/// Looks for a window when the size of the interface is only roughly known.
///
/// The `title_scale` of the returned window can be passed to [`find`] afterwards, for as long
/// as the game's window keeps its size.
pub fn find_near(screen: &Screen, window: GameWindow, expected: f32) -> Option<Located> {
    let (smallest, largest) = ((expected * (1.0 - SPREAD)).max(0.3), (expected * (1.0 + SPREAD)).min(1.0 + SAME_SIZE));
    let located = windows::locate(screen, window, smallest, largest, FOUND_RESIZED)?;
    (located.score >= least_score(located.scale)).then_some(located)
}
