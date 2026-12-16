//! What a row of the marketplace's list writes beside its icon: the item's name, its level
//! and its average price. Not read as words: measured. Two items that share an icon are told
//! apart by what shows on their own row (see the application's `marks`), never by where the
//! row sits in the list.

use crate::screen::Screen;

/// Where each column's writing is, from a row's left edge and top, at reference size: from
/// left to right, from top to bottom.
const NAME: ((f32, f32), (f32, f32)) = ((70.0, 360.0), (8.0, 60.0));
/// The rows of a row's height where its name may be written, at reference size: what is
/// read of the name only holds when these are all in sight.
pub const NAME_ROWS: (f32, f32) = (NAME.1 .0, NAME.1 .1);
const LEVEL: ((f32, f32), (f32, f32)) = ((345.0, 430.0), (18.0, 52.0));
const PRICE: ((f32, f32), (f32, f32)) = ((480.0, 640.0), (18.0, 52.0));
/// The name is written in white; the level and the price a little less bright.
const NAME_WHITE: u8 = 200;
const FIGURES: u8 = 160;
/// Pixels, at reference size, between two lines of one name.
const LINE_GAP: f32 = 3.0;
/// Rows, at reference size, under which a run of rows with writing is no line of its own: what
/// is left of a letter's tail or accent when the interface is drawn smaller (a line of letters
/// is some ten rows high).
const LINE_LEAST: f32 = 3.0;

/// The lines of a name: runs of the rows `ys` (in order) with writing, `gap` rows apart at most.
/// A run shorter than `least` rows joins the line before it, or the one after it when it is the
/// first.
fn line_runs(ys: impl IntoIterator<Item = i32>, gap: i32, least: i32) -> Vec<(i32, i32)> {
    let mut runs: Vec<(i32, i32)> = Vec::new();
    for y in ys {
        match runs.last_mut() {
            Some(run) if y - run.1 <= gap => run.1 = y,
            _ => runs.push((y, y)),
        }
    }
    let short = |run: &(i32, i32)| run.1 - run.0 + 1 < least;
    let mut lines: Vec<(i32, i32)> = Vec::new();
    let mut above: Option<(i32, i32)> = None;
    for run in runs {
        if !short(&run) {
            lines.push((above.take().map_or(run.0, |above| above.0), run.1));
        } else if let Some(line) = lines.last_mut() {
            line.1 = run.1;
        } else {
            above = Some((above.map_or(run.0, |above| above.0), run.1));
        }
    }
    // Nothing but short runs: together they are the line.
    lines.extend(above);
    lines
}
/// Height, at reference size, under which the price column holds a row of dashes ("-----",
/// no average price) rather than figures and the kama sign.
const DASHES: f32 = 5.0;

/// What a row writes, measured in pixels at reference size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowText {
    /// Width of the name's first line.
    pub name_width: f32,
    /// Lines the name takes.
    pub name_lines: u8,
    /// Width of the name's second line, when it has one; 0 otherwise.
    pub name_rest: f32,
    /// Width of the level's figures.
    pub level_width: f32,
    /// The average price is "-----": the game has none for the item.
    pub dashes: bool,
}

/// Measures what the row whose left edge and top are at `(left, top)` of `screen` writes;
/// `scale` is the size the marketplace is drawn at. `None` when the row is not wholly there
/// or writes no name.
pub fn row_text(screen: &Screen, left: i32, top: i32, scale: f32) -> Option<RowText> {
    let at = |offset: f32| (offset * scale).round() as i32;
    if left < 0 || top < 0 || left + at(PRICE.0 .1) > screen.width() as i32 || top + at(NAME.1 .1) > screen.height() as i32 {
        return None;
    }
    let lit = |x: i32, y: i32, least: u8| screen.color(x, y).is_some_and(|c| c[0] > least && c[1] > least && c[2] > least);
    let zone = |((x0, x1), (y0, y1)): ((f32, f32), (f32, f32)), least: u8| -> Vec<(i32, i32)> {
        let mut points = Vec::new();
        for y in top + at(y0)..top + at(y1) {
            for x in left + at(x0)..left + at(x1) {
                if lit(x, y, least) {
                    points.push((x - left, y - top));
                }
            }
        }
        points
    };
    let name = zone(NAME, NAME_WHITE);
    // The name's lines: runs of rows with writing, a few pixels apart at most.
    let mut ys: Vec<i32> = name.iter().map(|(_, y)| *y).collect();
    ys.sort_unstable();
    ys.dedup();
    let lines = line_runs(ys, at(LINE_GAP).max(1), at(LINE_LEAST).max(2));
    let first = *lines.first()?;
    let (from, to) = name.iter().filter(|(_, y)| (first.0..=first.1).contains(y)).fold((i32::MAX, i32::MIN), |(from, to), (x, _)| (from.min(*x), to.max(*x)));
    let rest = lines.get(1).map_or(0.0, |second| {
        let (from, to) = name.iter().filter(|(_, y)| (second.0..=second.1).contains(y)).fold((i32::MAX, i32::MIN), |(from, to), (x, _)| (from.min(*x), to.max(*x)));
        (to - from + 1) as f32 / scale
    });
    let width = |points: &[(i32, i32)]| points.iter().map(|(x, _)| *x).max().zip(points.iter().map(|(x, _)| *x).min()).map_or(0, |(right, left)| right - left + 1);
    let level = zone(LEVEL, FIGURES);
    let price = zone(PRICE, FIGURES);
    let tall = price.iter().map(|(_, y)| *y).max().zip(price.iter().map(|(_, y)| *y).min()).map_or(0, |(bottom, top)| bottom - top + 1);
    Some(RowText {
        name_width: (to - from + 1) as f32 / scale,
        name_lines: lines.len().min(3) as u8,
        name_rest: rest,
        level_width: width(&level) as f32 / scale,
        dashes: !price.is_empty() && (tall as f32) < DASHES * scale,
    })
}

/// Columns of background kept on each side of a line of the name, and rows above it, at
/// reference size; and the height kept, enough for the letters that go below the line.
const INK_PAD: f32 = 2.0;
const INK_HEIGHT: f32 = 22.0;

/// One line of a name as the game draws it: how bright each pixel is (the least of its three
/// channels: the name is written in white), from two pixels left of its first lit column,
/// two rows above its top, row after row.
#[derive(Debug, Clone, PartialEq)]
pub struct InkLine {
    pub width: usize,
    pub height: usize,
    pub ink: Vec<u8>,
}

/// What a row writes, measured (`RowText`) and the pixels of its name's lines, to read the
/// name's letters.
#[derive(Debug, Clone, PartialEq)]
pub struct RowWriting {
    pub text: RowText,
    pub lines: Vec<InkLine>,
    /// The size the marketplace is drawn at: letters learnt at one size are only compared
    /// with letters drawn at the same.
    pub scale: f32,
}

/// What the row whose left edge and top are at `(left, top)` of `screen` writes, measured and
/// as pixels (see `row_text`).
pub fn row_writing(screen: &Screen, left: i32, top: i32, scale: f32) -> Option<RowWriting> {
    let text = row_text(screen, left, top, scale)?;
    let at = |offset: f32| (offset * scale).round() as i32;
    let white = |x: i32, y: i32| screen.color(x, y).is_some_and(|c| c[0] > NAME_WHITE && c[1] > NAME_WHITE && c[2] > NAME_WHITE);
    let ((x0, x1), (y0, y1)) = NAME;
    // The lines, as `row_text` finds them: runs of rows with writing.
    let runs = line_runs((top + at(y0)..top + at(y1)).filter(|y| (left + at(x0)..left + at(x1)).any(|x| white(x, *y))), at(LINE_GAP).max(1), at(LINE_LEAST).max(2));
    let (pad, height) = (at(INK_PAD), at(INK_HEIGHT).max(1));
    let lines = runs
        .iter()
        .take(2)
        .filter_map(|(from, to)| {
            let columns: Vec<i32> = (left + at(x0)..left + at(x1)).filter(|x| (*from..=*to).any(|y| white(*x, y))).collect();
            let (first, last) = (*columns.first()?, *columns.last()?);
            let (origin_x, origin_y) = (first - pad, from - pad);
            let width = (last - first + 1 + 2 * pad) as usize;
            let mut ink = Vec::with_capacity(width * height as usize);
            for y in origin_y..origin_y + height {
                for x in origin_x..origin_x + width as i32 {
                    ink.push(screen.color(x, y).map_or(0, |c| c[0].min(c[1]).min(c[2])));
                }
            }
            Some(InkLine { width, height: height as usize, ink })
        })
        .collect();
    Some(RowWriting { text, lines, scale })
}

