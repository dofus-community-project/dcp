//! Keeps overlays still.
//!
//! The game draws things over its own windows: an item's tooltip can hide a window's title for
//! as long as the mouse stays there. A window whose title is hidden has not gone anywhere, and
//! an overlay that blinks or changes size each time is worse than no overlay. So a window that
//! was found keeps its place until it is seen somewhere else, or until its frame itself is no
//! longer on screen.

use std::collections::HashMap;

use locator::{GameWindow, Located, Screen};

/// Points of a window's frame, as (share of its width, pixels down at reference size, pixels
/// from the left at reference size): the top of the title band, and the left border.
const FRAME_POINTS: [(f32, f32, f32); 6] =
    [(0.12, 7.0, 0.0), (0.30, 7.0, 0.0), (0.70, 7.0, 0.0), (0.88, 7.0, 0.0), (0.0, 120.0, 5.0), (0.0, 240.0, 5.0)];
/// Frame points that must still look the same for a window to be considered in place.
const POINTS_NEEDED: usize = 3;
/// Largest colour difference, summed over the three channels, for a point to look the same.
const SAME_COLOR: i32 = 36;
/// Movement, in pixels, under which a window is considered not to have moved.
const STILL: i32 = 2;

struct Kept {
    located: Located,
    frame: Vec<(i32, i32, [u8; 3])>,
}

#[derive(Default)]
pub struct Steady {
    kept: HashMap<GameWindow, Kept>,
}

impl Steady {
    /// Forgets everything: the game's window changed size or the player left the game.
    pub fn reset(&mut self) {
        self.kept.clear();
    }

    /// Takes what was just seen of a window and returns where its overlay should be.
    pub fn settle(&mut self, screen: &Screen, window: GameWindow, seen: Option<Located>) -> Option<Located> {
        match seen {
            Some(seen) => {
                let moved = self.kept.get(&window).map_or(true, |kept| {
                    (kept.located.x - seen.x).abs() > STILL || (kept.located.y - seen.y).abs() > STILL
                });
                // Same place: keep the first measurement, so the overlay does not twitch by a pixel.
                let located = if moved { seen } else { self.kept[&window].located };
                self.kept.insert(window, Kept { located, frame: frame(screen, &located) });
                Some(located)
            }
            None => {
                let kept = self.kept.get(&window)?;
                let same = kept
                    .frame
                    .iter()
                    .filter(|(x, y, color)| {
                        screen.color(*x, *y).is_some_and(|now| {
                            (0..3).map(|i| (i32::from(now[i]) - i32::from(color[i])).abs()).sum::<i32>() < SAME_COLOR
                        })
                    })
                    .count();
                if same >= POINTS_NEEDED {
                    Some(kept.located)
                } else {
                    self.kept.remove(&window);
                    None
                }
            }
        }
    }
}

fn frame(screen: &Screen, located: &Located) -> Vec<(i32, i32, [u8; 3])> {
    FRAME_POINTS
        .iter()
        .filter_map(|(share, down, right)| {
            let x = located.x + (share * located.width as f32 + right * located.scale) as i32;
            let y = located.y + (down * located.scale) as i32;
            Some((x, y, screen.color(x, y)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn located(x: i32) -> Located {
        Located { window: GameWindow::Market, x, y: 100, width: 400, scale: 1.0, title_scale: 1.0, score: 1.0, shown: None }
    }

    fn picture(panel_at: i32, cover: Option<(i32, i32)>) -> Vec<u8> {
        // 800 x 400, grey background, a blue panel 400 wide, optionally a white tooltip over part of it.
        let mut pixels = vec![90u8; 800 * 400 * 3];
        for y in 100..400 {
            for x in panel_at..panel_at + 400 {
                let covered = cover.is_some_and(|(from, to)| x >= from && x < to && y < 160);
                let at = ((y * 800 + x) * 3) as usize;
                pixels[at..at + 3].copy_from_slice(if covered { &[250, 250, 250] } else { &[40, 42, 74] });
            }
        }
        pixels
    }

    #[test]
    fn a_window_whose_title_is_hidden_keeps_its_overlay_in_place() {
        let mut steady = Steady::default();
        let clear = picture(200, None);
        let first = steady.settle(&Screen::new(&clear, 800, 400, 3), GameWindow::Market, Some(located(200)));
        assert_eq!(first, Some(located(200)));
        // A tooltip hides the middle of the title band: the title is not found, the frame still is.
        let hovered = picture(200, Some((280, 520)));
        assert_eq!(steady.settle(&Screen::new(&hovered, 800, 400, 3), GameWindow::Market, None), Some(located(200)));
    }

    #[test]
    fn a_window_seen_at_the_same_place_does_not_twitch_and_a_closed_one_goes() {
        let mut steady = Steady::default();
        let clear = picture(200, None);
        let screen = Screen::new(&clear, 800, 400, 3);
        steady.settle(&screen, GameWindow::Market, Some(located(200)));
        let wider = Located { width: 406, ..located(201) };
        assert_eq!(steady.settle(&screen, GameWindow::Market, Some(wider)), Some(located(200)));
        assert_eq!(steady.settle(&screen, GameWindow::Market, Some(located(300))), Some(located(300)));
        let closed = vec![90u8; 800 * 400 * 3];
        assert_eq!(steady.settle(&Screen::new(&closed, 800, 400, 3), GameWindow::Market, None), None);
    }
}
