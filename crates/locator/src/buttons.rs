//! Buttons of the game's interface that an overlay points at.

use crate::mask::{Mask, Match};
use crate::screen::Screen;

/// Score above which the price history button is taken to be there, at its reference size
/// and at another one. Its chart scores close to 1 where it is; text and other icons stay
/// under 0.6.
const FOUND: f32 = 0.72;
const FOUND_RESIZED: f32 = 0.64;

/// Side of the button around its chart, and where the chart sits in it, at reference size.
pub const HISTORY_BUTTON: f32 = 38.0;
const CHART_IN_BUTTON: (f32, f32) = (10.0, 9.0);

fn chart() -> Mask {
    Mask::from_pbm(include_str!("../assets/buttons/history.pbm")).expect("bundled shape is valid")
}

/// Looks for the button that opens an item's price history: the top-left corner of the
/// button, in pixels of the picture. `scale` is the size the interface is drawn at.
pub fn history_button(screen: &Screen, scale: f32) -> Option<(i32, i32)> {
    let exact = (scale - 1.0).abs() < 0.001;
    let shape = if exact { chart() } else { chart().scaled(scale) };
    let least = if exact { FOUND } else { FOUND_RESIZED };
    let Match { score, x, y } = screen.mask().locate_small(&shape, least);
    if score < least {
        return None;
    }
    Some((x as i32 - (CHART_IN_BUTTON.0 * scale).round() as i32, y as i32 - (CHART_IN_BUTTON.1 * scale).round() as i32))
}
