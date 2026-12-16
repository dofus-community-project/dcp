//! The font the game writes the names of the marketplace's rows in: Lexend, an open font (SIL
//! Open Font License, `fonts/OFL.txt`), as published by its authors. With it, what any name
//! looks like on a row is drawn rather than learnt: every letter, at any size, in every language,
//! for items that do not exist yet.
//!
//! What the game draws was measured on recorded rows (see `writing` and the bench): the names at
//! the weight `NAME_WEIGHT` of the font's weight axis, `NAME_SIZE` pixels to the em at reference
//! size, the font's own advances and kerning; the levels under the name a little apart. The game
//! draws its text from signed distance fields, so its pixels are not exactly these: rows are
//! set against what is drawn here a little blurred (see `writing`), never pixel for pixel.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use ab_glyph::{Font as _, VariableFont as _};

static FONT: &[u8] = include_bytes!("../fonts/Lexend[wght].ttf");

/// The weight and size of the names, in pixels to the em at reference size, and how much
/// narrower than its ink a name is measured (`locator::row_text` counts the columns brighter
/// than the name's white threshold). Measured on the rows of two recorded visits at full size:
/// drawn at this weight and size, a row's own name is at least 0.994 alike to it on 464 rows,
/// against 0.93 at best for the weights 500, 550, 650 and 700 or half a pixel more or less to
/// the em; its width is 0.35 pixel from the one measured on average, 0.93 at most (245 names on
/// one line). The game's files name Lexend Regular and Medium: it draws them bolder.
pub const NAME_WEIGHT: f32 = 600.0;
pub const NAME_SIZE: f32 = 19.0;
pub const NAME_OFFSET: f32 = -0.79;
/// The same for the level: figures drawn a little bigger, at the regular weight (within 1.5
/// pixel of the width measured on the same 464 rows).
pub const LEVEL_WEIGHT: f32 = 400.0;
pub const LEVEL_SIZE: f32 = 20.29;
pub const LEVEL_OFFSET: f32 = -2.81;
/// Where the game cuts a name onto a second line, as widths of a line at reference size: the
/// widest name seen whole on one line, and the narrowest first line that would have been, had
/// the game not cut it (on two recorded visits, 464 rows).
pub const WRAP: (f32, f32) = (219.0, 221.8);
/// Share of a pixel covered above which it counts as lit, as the name's white threshold sees it
/// (the background of a row is some 43, the name 255, the threshold 200).
const LIT: f32 = 0.74;
/// Columns and rows of background kept around a drawn line, at reference size, as
/// `locator::row_writing` keeps them around what it reads.
const INK_PAD: f32 = 2.0;
/// Names drawn kept for the next look, at most.
const DRAWN_KEPT: usize = 4096;

/// One weight of the font, for shaping and for drawing.
struct Weight {
    shaper: rustybuzz::Face<'static>,
    drawer: ab_glyph::FontRef<'static>,
    units: f32,
}

impl Weight {
    fn new(weight: f32) -> Option<Self> {
        let mut shaper = rustybuzz::Face::from_slice(FONT, 0)?;
        shaper.set_variations(&[rustybuzz::Variation { tag: rustybuzz::ttf_parser::Tag::from_bytes(b"wght"), value: weight }]);
        let mut drawer = ab_glyph::FontRef::try_from_slice(FONT).ok()?;
        drawer.set_variation(b"wght", weight);
        let units = drawer.units_per_em()?;
        Some(Self { shaper, drawer, units })
    }

    /// The glyphs of `text` and where each starts, in units of the font, with its own
    /// advances and kerning. `None` when the font lacks one of its characters.
    fn shaped(&self, text: &str) -> Option<Vec<(u16, f32)>> {
        if text.chars().any(|c| c != ' ' && self.shaper.glyph_index(c).is_none()) {
            return None;
        }
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(text);
        let shaped = rustybuzz::shape(&self.shaper, &[], buffer);
        let mut x = 0f32;
        Some(
            shaped
                .glyph_infos()
                .iter()
                .zip(shaped.glyph_positions())
                .map(|(info, position)| {
                    let at = x + position.x_offset as f32;
                    x += position.x_advance as f32;
                    (info.glyph_id as u16, at)
                })
                .collect(),
        )
    }

    /// The ink of `text` from its first lit column to its last, in units of the font.
    fn ink(&self, text: &str) -> Option<f32> {
        let glyphs = self.shaped(text)?;
        let (mut left, mut right) = (f32::MAX, f32::MIN);
        for (glyph, at) in glyphs {
            // Where its outline lies along the line, as the weight set draws it (none for a space).
            if let Some(outline) = self.drawer.outline(ab_glyph::GlyphId(glyph)) {
                left = left.min(at + outline.bounds.min.x);
                right = right.max(at + outline.bounds.max.x);
            }
        }
        (right > left).then_some(right - left)
    }
}

struct Lexend {
    names: Weight,
    levels: Weight,
    drawn: Mutex<HashMap<(String, u32), Option<std::sync::Arc<Drawn>>>>,
}

/// A name drawn as a row shows it: how much of each pixel the letters cover, from 0 to 1, row
/// after row, from `INK_PAD` columns left of its first lit column and `INK_PAD` rows above its
/// first lit row.
pub struct Drawn {
    pub width: usize,
    pub height: usize,
    pub shade: Vec<f32>,
}

fn lexend() -> Option<&'static Lexend> {
    static LEXEND: OnceLock<Option<Lexend>> = OnceLock::new();
    LEXEND.get_or_init(|| Some(Lexend { names: Weight::new(NAME_WEIGHT)?, levels: Weight::new(LEVEL_WEIGHT)?, drawn: Mutex::new(HashMap::new()) })).as_ref()
}

/// The width a name's line is measured at, in pixels at reference size; `None` when the font
/// lacks one of its characters.
pub fn name_width(text: &str) -> Option<f32> {
    let lexend = lexend()?;
    Some(lexend.names.ink(text)? * NAME_SIZE / lexend.names.units + NAME_OFFSET)
}

/// The width a level is measured at, in pixels at reference size.
pub fn level_width(text: &str) -> Option<f32> {
    let lexend = lexend()?;
    Some(lexend.levels.ink(text)? * LEVEL_SIZE / lexend.levels.units + LEVEL_OFFSET)
}

/// `text` drawn as a row's name at `scale`; `None` when the font lacks one of its characters.
pub fn draw(text: &str, scale: f32) -> Option<std::sync::Arc<Drawn>> {
    let lexend = lexend()?;
    let key = (text.to_owned(), (scale * 100.0).round() as u32);
    if let Some(drawn) = lexend.drawn.lock().expect("drawn").get(&key) {
        return drawn.clone();
    }
    let drawn = draw_now(&lexend.names, text, scale).map(std::sync::Arc::new);
    let mut kept = lexend.drawn.lock().expect("drawn");
    if kept.len() >= DRAWN_KEPT {
        kept.clear();
    }
    kept.insert(key, drawn.clone());
    drawn
}

fn draw_now(weight: &Weight, text: &str, scale: f32) -> Option<Drawn> {
    draw_at(weight, text, scale, NAME_SIZE)
}

/// `text` drawn at another weight and size than the names', for measuring which the game uses.
#[cfg(test)]
pub fn draw_as(weight: f32, size: f32, text: &str, scale: f32) -> Option<Drawn> {
    draw_at(&Weight::new(weight)?, text, scale, size)
}

fn draw_at(weight: &Weight, text: &str, scale: f32, size: f32) -> Option<Drawn> {
    let glyphs = weight.shaped(text)?;
    let px = size * scale;
    let to_px = px / weight.units;
    // The font scaled so that an em is `px` pixels (ab_glyph scales by ascent minus descent).
    let scale_by = ab_glyph::PxScale::from(px * weight.drawer.height_unscaled() / weight.units);
    let ascent = weight.drawer.ascent_unscaled() * to_px;
    let (width, height) = ((glyphs.last().map_or(0.0, |(_, at)| *at) * to_px + 3.0 * px).ceil() as usize + 8, (ascent - weight.drawer.descent_unscaled() * to_px).ceil() as usize + 8);
    let mut coverage = vec![0f32; width * height];
    for (glyph, at) in glyphs {
        let placed = ab_glyph::GlyphId(glyph).with_scale_and_position(scale_by, ab_glyph::point(4.0 + at * to_px, 4.0 + ascent));
        if let Some(outlined) = weight.drawer.outline_glyph(placed) {
            let bounds = outlined.px_bounds();
            outlined.draw(|x, y, c| {
                let (x, y) = (bounds.min.x as i32 + x as i32, bounds.min.y as i32 + y as i32);
                if x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height {
                    let at = y as usize * width + x as usize;
                    coverage[at] = (coverage[at] + c).min(1.0);
                }
            });
        }
    }
    // Cut as `locator::row_writing` cuts what it reads: from the first lit column and row, less
    // the pad; as many rows as it keeps.
    let lit = |at: usize| coverage[at] > LIT;
    let first_column = (0..width).find(|x| (0..height).any(|y| lit(y * width + x)))?;
    let last_column = (0..width).rev().find(|x| (0..height).any(|y| lit(y * width + x)))?;
    let first_row = (0..height).find(|y| (0..width).any(|x| lit(y * width + x)))?;
    let pad = (INK_PAD * scale).round() as i32;
    let (from_x, from_y) = (first_column as i32 - pad, first_row as i32 - pad);
    let kept_width = (last_column - first_column + 1) as i32 + 2 * pad;
    let kept_height = (22.0 * scale).round().max(1.0) as i32;
    let mut shade = Vec::with_capacity((kept_width * kept_height) as usize);
    for y in from_y..from_y + kept_height {
        for x in from_x..from_x + kept_width {
            let inside = x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height;
            shade.push(if inside { coverage[y as usize * width + x as usize] } else { 0.0 });
        }
    }
    Some(Drawn { width: kept_width as usize, height: kept_height as usize, shade })
}
