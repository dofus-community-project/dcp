//! The rows of the marketplace's list, and what item each one shows.
//!
//! Where an item sits in the list depends on the game's sorting, on the player's filters and
//! on how far the list is scrolled, none of which can be trusted from outside. So each visible
//! row is recognised for what it shows: the item's icon. An icon is reduced to a small grid of
//! colours, its print, and compared with the prints of the items the list can contain.
//!
//! The list rarely stops on a row boundary: its first and last rows are usually cut by the
//! edge. Such a row is still read, on the part of its icon that shows.

use crate::screen::Screen;
use crate::windows::Located;

/// Side of the print's grid: the print holds `GRID * GRID * 3` values.
pub const GRID: usize = 12;
/// Length of a print.
pub const PRINT: usize = GRID * GRID * 3;

/// Where the list sits in the marketplace window, at reference size, from its top-left corner.
pub const LIST_TOP: f32 = 186.0;
pub const LIST_BOTTOM: f32 = 1016.0;
/// Left edge and width of a row, and a column that crosses every row left of the icons.
pub const ROW_LEFT: f32 = 365.0;
pub const ROW_WIDTH: f32 = 652.0;
const ROWS_COLUMN: f32 = 371.0;
/// Height of a row and of the gap between two rows.
pub const ROW_HEIGHT: f32 = 94.0;
const ROW_GAP: f32 = 7.0;
/// Centre of a row's icon, from the row's left edge and top, and the side of the square read.
const ICON_CENTER: (f32, f32) = (38.0, 47.0);
const ICON_BOX: f32 = 64.0;
/// Brightness (sum of the three channels) above which a pixel of the rows' column belongs to
/// a row and not to the gap between two rows.
const ROW_BRIGHTNESS: u32 = 140;
/// Lines of the print's grid that must show for a cut row to be read at all.
const READABLE: usize = 6;

/// A row of the list that is at least partly visible.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Top edge, in pixels of the game's client area. Above the list for a row cut at the top.
    pub top: i32,
    /// First and last visible lines of the row.
    pub visible: (i32, i32),
    /// Print of the row's icon. Only the lines of the grid in `read` were on screen.
    pub print: Vec<f32>,
    pub read: (usize, usize),
}

impl Row {
    /// How alike this row's icon and a reference print are, judged on what shows of the icon:
    /// 1 for the same picture, around 0 for unrelated ones.
    pub fn alike(&self, reference: &[f32]) -> f32 {
        let (from, to) = (self.read.0 * GRID * 3, self.read.1 * GRID * 3);
        likeness(&normalised(self.print[from..to].to_vec()), &normalised(reference[from..to].to_vec()))
    }
}

/// The rows of the marketplace's list that are on screen, top to bottom.
///
/// `blue_first` tells the order of the colours in the screen's pixels (true for the BGRA
/// pictures Windows gives), so that prints always come out as red, green, blue.
pub fn market_rows(screen: &Screen, window: &Located, blue_first: bool) -> Vec<Row> {
    let scale = window.scale;
    let at = |offset: f32| (offset * scale).round() as i32;
    let column = window.x + at(ROWS_COLUMN);
    let (list_top, list_bottom) = (window.y + at(LIST_TOP), window.y + at(LIST_BOTTOM));
    let (height, gap) = (at(ROW_HEIGHT), at(ROW_GAP));
    let bright = |y: i32| screen.color(column, y).is_some_and(|c| u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2]) > ROW_BRIGHTNESS);

    // Bright stretches of the column: each is a row, or the visible part of one.
    let mut stretches: Vec<(i32, i32)> = Vec::new();
    let mut start = None;
    for y in list_top..=list_bottom + 1 {
        match (y <= list_bottom && bright(y), start) {
            (true, None) => start = Some(y),
            (false, Some(from)) => {
                stretches.push((from, y - 1));
                start = None;
            }
            _ => {}
        }
    }
    let mut rows = Vec::new();
    for (mut from, to) in stretches {
        // Two rows read as one when the gap between them does not show: cut after each height.
        loop {
            let last = to.min(from + height - 1);
            let cut_above = from == list_top && last - from + 1 < height - 2;
            let top = if cut_above { last - height + 1 } else { from };
            let centre = (window.x + at(ROW_LEFT + ICON_CENTER.0), top + at(ICON_CENTER.1));
            if let Some((print, read)) = print_within(screen, centre, at(ICON_BOX), (list_top, list_bottom), blue_first) {
                if read.1 - read.0 >= READABLE {
                    rows.push(Row { top, visible: (from, last), print, read });
                }
            }
            from += height + gap;
            if from > to {
                break;
            }
        }
    }
    rows
}

/// Print of the square of side `side` centred on `centre`, read only between the lines
/// `within`. Returns the print and the lines of its grid that were entirely readable.
fn print_within(screen: &Screen, centre: (i32, i32), side: i32, within: (i32, i32), blue_first: bool) -> Option<(Vec<f32>, (usize, usize))> {
    if side < GRID as i32 {
        return None;
    }
    let (left, top) = (centre.0 - side / 2, centre.1 - side / 2);
    let mut sums = vec![0f32; PRINT];
    let mut counts = vec![0f32; GRID * GRID];
    let mut whole = [true; GRID];
    for row in 0..side {
        let line = row as usize * GRID / side as usize;
        let y = top + row;
        if y < within.0 || y > within.1 {
            whole[line] = false;
            continue;
        }
        for column in 0..side {
            let Some(color) = screen.color(left + column, y) else {
                whole[line] = false;
                continue;
            };
            let cell = line * GRID + column as usize * GRID / side as usize;
            let (red, blue) = if blue_first { (color[2], color[0]) } else { (color[0], color[2]) };
            sums[cell * 3] += f32::from(red);
            sums[cell * 3 + 1] += f32::from(color[1]);
            sums[cell * 3 + 2] += f32::from(blue);
            counts[cell] += 1.0;
        }
    }
    for (cell, count) in counts.iter().enumerate() {
        for channel in 0..3 {
            sums[cell * 3 + channel] /= count.max(1.0);
        }
    }
    let first = whole.iter().position(|line| *line)?;
    let last = whole.iter().rposition(|line| *line)?;
    whole[first..=last].iter().all(|line| *line).then_some((sums, (first, last + 1)))
}

/// Centres a print on zero and scales it to length one, so that two prints compare by a
/// simple product whatever the brightness of the row behind the icon.
pub fn normalised(mut print: Vec<f32>) -> Vec<f32> {
    let mean = print.iter().sum::<f32>() / print.len().max(1) as f32;
    print.iter_mut().for_each(|value| *value -= mean);
    let length = print.iter().map(|value| value * value).sum::<f32>().sqrt().max(1e-6);
    print.iter_mut().for_each(|value| *value /= length);
    print
}

/// Product of two normalised prints.
pub fn likeness(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::GameWindow;

    fn window() -> Located {
        Located { window: GameWindow::Market, x: 0, y: 0, width: 1045, scale: 1.0, title_scale: 1.0, score: 1.0, shown: None }
    }

    /// A screen with rows of the list at the given tops, each with its own picture as an icon.
    /// Nothing is drawn outside the list's visible area, as in the game.
    fn screen_with_rows(tops: &[i32]) -> Vec<u8> {
        let (width, height) = (1100usize, 1100usize);
        let mut pixels = vec![39u8; width * height * 3]; // gap colour: 117 in total
        for (index, &top) in tops.iter().enumerate() {
            for y in top.max(186)..(top + 94).min(1017) {
                for x in 365..1017 {
                    let (ix, iy) = (x - 375, y - (top + 19));
                    let icon = (0..56).contains(&ix) && (0..56).contains(&iy);
                    let at = (y as usize * width + x as usize) * 3;
                    // A picture that differs from icon to icon and from top to bottom.
                    let color: [u8; 3] = if icon { [(iy * 4) as u8, ((ix * 3 + index as i32 * 70) % 255) as u8, (index as u8 + 1).wrapping_mul(60)] } else { [51, 54, 89] };
                    pixels[at..at + 3].copy_from_slice(&color);
                }
            }
        }
        pixels
    }

    #[test]
    fn finds_whole_rows_and_reads_the_ones_cut_by_the_edges_of_the_list() {
        // Scrolled a little: the first row has lost its top 20 lines, the last shows 60 lines.
        let tops = [166, 267, 368, 956];
        let pixels = screen_with_rows(&tops);
        let screen = Screen::new(&pixels, 1100, 1100, 3);
        let rows = market_rows(&screen, &window(), false);
        assert_eq!(rows.iter().map(|row| row.top).collect::<Vec<_>>(), tops);
        assert_eq!(rows[0].visible, (186, 259));
        assert_eq!(rows[3].visible, (956, 1016));
        assert!(rows[0].read.0 > 0 && rows[0].read.1 == GRID, "{:?}", rows[0].read);
        assert!(rows[3].read.0 == 0 && rows[3].read.1 < GRID, "{:?}", rows[3].read);
        assert_eq!(rows[1].read, (0, GRID));
    }

    #[test]
    fn a_row_that_shows_too_little_of_its_icon_is_left_out() {
        let pixels = screen_with_rows(&[110, 211, 995]);
        let rows = market_rows(&Screen::new(&pixels, 1100, 1100, 3), &window(), false);
        assert_eq!(rows.iter().map(|row| row.top).collect::<Vec<_>>(), vec![211]);
    }

    #[test]
    fn a_cut_row_is_still_like_its_own_icon_and_unlike_another() {
        let whole = screen_with_rows(&[287, 388]);
        let reference: Vec<Vec<f32>> =
            market_rows(&Screen::new(&whole, 1100, 1100, 3), &window(), false).iter().map(|row| normalised(row.print.clone())).collect();
        // The same two icons, the first now cut at the top of the list.
        let cut = screen_with_rows(&[160, 261]);
        let rows = market_rows(&Screen::new(&cut, 1100, 1100, 3), &window(), false);
        assert!(rows[0].read.0 > 0);
        assert!(rows[0].alike(&reference[0]) > 0.99 && rows[0].alike(&reference[1]) < 0.9);
        assert!(rows[1].alike(&reference[1]) > 0.99);
        // The same picture read with its colours in the other order is put back in order.
        let swapped: Vec<u8> = whole.chunks_exact(3).flat_map(|p| [p[2], p[1], p[0]]).collect();
        let other = market_rows(&Screen::new(&swapped, 1100, 1100, 3), &window(), true);
        assert!(other[0].alike(&reference[0]) > 0.99);
    }
}
