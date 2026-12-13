//! Finds the game's interface windows on screen.
//!
//! Players arrange the interface as they like, and the game redraws it at another size when
//! its own window is resized, so overlays cannot rely on fixed positions.
//!
//! A window is found in two steps. Its title is drawn in white: the screen is reduced to a
//! mask of white pixels and the title's shape is searched in it, coarsely first and then to
//! the pixel. The row just under the title band then gives the window's left and right edges,
//! hence its exact place and size.
//!
//! Only shapes and edges are looked at; no text or value is read from the screen, since
//! everything the product knows about the game comes from the network.

mod buttons;
mod mask;
mod rows;
mod screen;
mod windows;

pub use buttons::{history_button, HISTORY_BUTTON};
pub use mask::{Mask, Match};
pub use rows::{likeness, market_rows, normalised, Row, GRID, LIST_BOTTOM, LIST_TOP, PRINT, ROW_HEIGHT, ROW_LEFT, ROW_WIDTH};
pub use screen::Screen;
pub use windows::{GameWindow, Located};

/// Score above which a title drawn at its reference size is considered found.
///
/// A present title scores close to 1; an absent one stays under 0.6 and a different title
/// sharing a word with it reaches about 0.7.
pub const FOUND: f32 = 0.85;

/// Score above which a title redrawn at another size is considered found.
///
/// A rescaled shape never matches as closely as the original one: about 0.88 when present,
/// under 0.6 when absent.
pub const FOUND_RESIZED: f32 = 0.72;

/// Client area at which the title shapes were measured. The interface is drawn at the
/// reference size there, and roughly in proportion elsewhere.
const REFERENCE_CLIENT: (f32, f32) = (2560.0, 1440.0);

/// Title sizes tried around the expected one, in hundredths.
const SPREAD: i32 = 4;

/// Expected size of the titles for a client area, relative to the reference shapes.
pub fn expected_scale(client_width: u32, client_height: u32) -> f32 {
    (client_width as f32 / REFERENCE_CLIENT.0).min(client_height as f32 / REFERENCE_CLIENT.1).min(1.0)
}

/// The shape of a window's title at a given size. Worked out once: the same few are asked for
/// many times a second.
fn title_shape(window: GameWindow, scale: f32) -> std::sync::Arc<Mask> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static SHAPES: OnceLock<Mutex<HashMap<(GameWindow, u32), Arc<Mask>>>> = OnceLock::new();
    let mut shapes = SHAPES.get_or_init(Default::default).lock().expect("title shapes");
    shapes
        .entry((window, (scale * 1000.0).round() as u32))
        .or_insert_with(|| Arc::new(if (scale - 1.0).abs() < 0.001 { window.title() } else { window.title().scaled(scale) }))
        .clone()
}

/// Looks for a window with its title drawn at a known size.
pub fn find(screen: &Screen, window: GameWindow, title_scale: f32) -> Option<Located> {
    let exact = (title_scale - 1.0).abs() < 0.001;
    let title = title_shape(window, title_scale);
    let found = screen.mask().locate(&title);
    if found.score < if exact { FOUND } else { FOUND_RESIZED } {
        return None;
    }
    windows::measure(screen, window, found, title_scale)
}

/// Looks for a window when the size of its title is only roughly known.
///
/// Tries a few sizes around the expected one; the size of the returned window's title can be
/// passed to [`find`] afterwards, for as long as the game's window keeps its size.
pub fn find_near(screen: &Screen, window: GameWindow, expected: f32) -> Option<Located> {
    if let Some(located) = find(screen, window, 1.0).filter(|_| expected > 0.97) {
        return Some(located);
    }
    let center = (expected * 100.0).round() as i32;
    let mut best: Option<(Match, f32)> = None;
    for percent in (center - SPREAD).max(30)..=(center + SPREAD).min(100) {
        let scale = percent as f32 / 100.0;
        let found = screen.mask().locate(&title_shape(window, scale));
        if best.map_or(true, |(current, _)| found.score > current.score) {
            best = Some((found, scale));
        }
    }
    let (found, scale) = best.filter(|(found, _)| found.score >= FOUND_RESIZED)?;
    windows::measure(screen, window, found, scale)
}
