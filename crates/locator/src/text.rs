//! What a row of the marketplace's list writes beside its icon: the item's name, its level
//! and its average price. Not read as words: measured. Two items that share an icon are told
//! apart by what shows on their own row (see the application's `marks`), never by where the
//! row sits in the list.

use crate::screen::Screen;

/// Where each column's writing is, from a row's left edge and top, at reference size: from
/// left to right, from top to bottom.
const NAME: ((f32, f32), (f32, f32)) = ((70.0, 360.0), (8.0, 60.0));
const LEVEL: ((f32, f32), (f32, f32)) = ((345.0, 430.0), (18.0, 52.0));
const PRICE: ((f32, f32), (f32, f32)) = ((480.0, 640.0), (18.0, 52.0));
/// The name is written in white; the level and the price a little less bright.
const NAME_WHITE: u8 = 200;
const FIGURES: u8 = 160;
/// Pixels, at reference size, between two lines of one name.
const LINE_GAP: f32 = 3.0;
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
    let mut lines: Vec<(i32, i32)> = Vec::new();
    let mut ys: Vec<i32> = name.iter().map(|(_, y)| *y).collect();
    ys.sort_unstable();
    ys.dedup();
    for y in ys {
        match lines.last_mut() {
            Some(line) if y - line.1 <= at(LINE_GAP).max(1) => line.1 = y,
            _ => lines.push((y, y)),
        }
    }
    let first = *lines.first()?;
    let (from, to) = name.iter().filter(|(_, y)| (first.0..=first.1).contains(y)).fold((i32::MAX, i32::MIN), |(from, to), (x, _)| (from.min(*x), to.max(*x)));
    let width = |points: &[(i32, i32)]| points.iter().map(|(x, _)| *x).max().zip(points.iter().map(|(x, _)| *x).min()).map_or(0, |(right, left)| right - left + 1);
    let level = zone(LEVEL, FIGURES);
    let price = zone(PRICE, FIGURES);
    let tall = price.iter().map(|(_, y)| *y).max().zip(price.iter().map(|(_, y)| *y).min()).map_or(0, |(bottom, top)| bottom - top + 1);
    Some(RowText {
        name_width: (to - from + 1) as f32 / scale,
        name_lines: lines.len().min(3) as u8,
        level_width: width(&level) as f32 / scale,
        dashes: !price.is_empty() && (tall as f32) < DASHES * scale,
    })
}
