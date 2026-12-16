//! Telling apart items that share an icon by what their row writes (see `locator::row_text`):
//! the width of the name, the number of its lines, the width of the level, dashes or figures
//! for the average price. Never by where the row sits in the list.
//!
//! The widths a name or a level takes are not given: they are learnt from the rows recognised
//! for sure by their icon, as the player goes. Each character is taken to take the same width
//! wherever it is written, and the widths are worked out from every name measured so far (a
//! sum of widths per name). A width is only predicted for a name whose every character has
//! been seen in several names, and only trusted while the names measured fit the widths
//! closely. What was learnt is kept on this machine, like the icons learnt from clicks.
//!
//! The letters and their widths are the game's font's, Lexend (see `lexend`): each look-alike's
//! name is drawn in it, cut where the game would cut it, and set against the row; its width is
//! the font's own, advances and kerning. Nothing to learn first: names are read from the very
//! first rows, in every language, at any size. The font is checked against the rows read for
//! sure by their icon, and set aside when the game no longer writes as it draws (an update has
//! changed the game's font): what is learnt here then takes over, and nothing is named by a
//! font the game no longer uses.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use locator::{InkLine, RowText, RowWriting};
use serde::{Deserialize, Serialize};

/// Pixels, at reference size, within which a measured width matches a predicted one, and
/// beyond which it rules an item out. In between, nothing is decided.
const FITS: f32 = 1.5;
const RULED_OUT: f32 = 2.5;
/// Names a character must have been seen in before a width is predicted with it.
const SUPPORT: usize = 2;
/// Pixels, at reference size, beyond which a measured name does not fit the widths worked
/// out from the others: the row was not the item it was taken for.
const OUTLIER: f32 = 4.0;
/// Pixels, at reference size, by which the two rows of a pair must differ at least: a letter
/// is wider than that.
const PAIR_GAP: f32 = 4.0;
/// How many more letters, and how many times as many, a name must have than another to be
/// taken for the one written on two lines.
const WRAPPED_MORE: usize = 8;
const WRAPPED_RATIO: f32 = 1.4;
/// Above this mean gap between the names measured and the widths worked out, the widths are
/// not trusted.
const LOOSE: f32 = 1.5;
/// Names measured at most, the latest kept.
const KEPT: usize = 2000;

/// What rows recognised for sure wrote: by item, the name's width and lines, the level's width.
#[derive(Default, Serialize, Deserialize)]
struct Seen {
    names: HashMap<u64, (f32, u8)>,
    levels: HashMap<u64, f32>,
    /// The width of the second line of a name written on two.
    #[serde(default)]
    rests: HashMap<u64, f32>,
    /// The letters as the game draws them, by the size the marketplace is drawn at (in
    /// hundredths): what each looks like along its width, averaged over the names it was read in.
    #[serde(default)]
    letters: HashMap<u32, HashMap<char, Glyph>>,
}

/// A letter as the game draws it: how bright it is, row after row, `RESOLUTION` samples a
/// pixel along its width, averaged over `count` readings.
#[derive(Clone, Serialize, Deserialize)]
struct Glyph {
    rows: usize,
    samples: usize,
    shade: Vec<u8>,
    count: u32,
}

/// Samples kept a pixel along a letter.
const RESOLUTION: f32 = 2.0;
/// Columns of background left of a line's first lit column in what is read of it (see
/// `locator::row_writing`), at reference size.
const INK_PAD: f32 = 2.0;
/// Readings of a letter after which a new one weighs no more: the letter stays what most
/// readings say.
const READINGS: u32 = 32;
/// Readings of a letter before it is used to read a name.
const READ_ENOUGH: u32 = 2;
/// Sizes and letters kept at most.
const SIZES: usize = 4;
const LETTERS: usize = 200;
/// Names read for sure kept to cut letters from, the latest.
const READINGS_KEPT: usize = 300;
/// How alike a name composed of learnt letters must be to the row at least, and by how much
/// more than any other look-alike, for the row to be named by its letters.
const READ_AT_LEAST: f32 = 0.8;
/// The same for a name drawn in the game's font. On 464 recorded rows, a row's own name drawn
/// is at least 0.994 alike to it, and at least 0.065 more than any look-alike's.
const DRAWN_AT_LEAST: f32 = 0.95;
const READ_APART: f32 = 0.03;
/// Checks of the game's font against rows read for sure, kept per size (the latest), and how
/// many must pass before it is used at that size: then at most a quarter of those kept may fail.
const CHECKS: usize = 20;
const CHECKS_PASSED: usize = 2;
/// Checks after which the font is set aside at a size when half of them fail: the game no
/// longer writes as it draws.
const CHECKS_TO_DROP: usize = 10;

/// Widths worked out per character, with how many names each was seen in, and how closely
/// they fit what was measured.
#[derive(Default)]
struct Widths {
    of: HashMap<char, f32>,
    support: HashMap<char, usize>,
    constant: f32,
    loose: f32,
    #[cfg(test)]
    measured: usize,
    /// The names that fit the widths worst, for the bench.
    #[cfg(test)]
    worst: Vec<(String, f32)>,
}

impl Widths {
    /// Least squares over `measured`, as (text, width): one width per character and one for
    /// the space around the text, from the normal equations.
    fn fit(measured: &[(Vec<char>, f32)]) -> Self {
        // A row taken for an item it is not (an icon recognised wrongly) does not fit: it is let
        // go, and the widths worked out again without it, a few times over.
        let mut kept: Vec<(Vec<char>, f32)> = measured.to_vec();
        let mut widths = Self::solve(&kept);
        for _ in 0..4 {
            let before = kept.len();
            kept.retain(|(text, width)| widths.gap(text, *width).abs() <= OUTLIER);
            if kept.len() == before || kept.len() * 10 < measured.len() * 8 {
                break;
            }
            widths = Self::solve(&kept);
        }
        widths
    }

    /// How far a measured width is from the one worked out.
    fn gap(&self, text: &[char], width: f32) -> f32 {
        width - self.constant - text.iter().map(|c| self.of.get(c).copied().unwrap_or(0.0)).sum::<f32>()
    }

    fn solve(measured: &[(Vec<char>, f32)]) -> Self {
        let mut support: HashMap<char, usize> = HashMap::new();
        for (text, _) in measured {
            for c in text.iter().collect::<HashSet<_>>() {
                *support.entry(*c).or_default() += 1;
            }
        }
        if measured.is_empty() {
            return Self { loose: f32::MAX, ..Self::default() };
        }
        let mut chars: Vec<char> = support.keys().copied().collect();
        chars.sort_unstable();
        let index: HashMap<char, usize> = chars.iter().enumerate().map(|(at, c)| (*c, at)).collect();
        // Unknowns: each character's width, then the constant.
        let n = chars.len() + 1;
        let mut normal = vec![vec![0f64; n + 1]; n];
        for (text, width) in measured {
            let mut row = vec![0f64; n];
            for c in text {
                row[index[c]] += 1.0;
            }
            row[n - 1] = 1.0;
            for a in 0..n {
                if row[a] == 0.0 {
                    continue;
                }
                for b in 0..n {
                    normal[a][b] += row[a] * row[b];
                }
                normal[a][n] += row[a] * f64::from(*width);
            }
        }
        // A touch of ridge: a character seen in few names stays near the others.
        for (a, line) in normal.iter_mut().enumerate().take(n) {
            line[a] += 1e-3;
        }
        // Gauss-Jordan elimination with partial pivoting.
        for column in 0..n {
            let pivot = (column..n).max_by(|a, b| normal[*a][column].abs().total_cmp(&normal[*b][column].abs())).unwrap_or(column);
            normal.swap(column, pivot);
            let lead = normal[column][column];
            if lead.abs() < 1e-12 {
                continue;
            }
            for value in normal[column].iter_mut() {
                *value /= lead;
            }
            for other in 0..n {
                if other != column {
                    let factor = normal[other][column];
                    if factor != 0.0 {
                        for k in column..=n {
                            normal[other][k] -= factor * normal[column][k];
                        }
                    }
                }
            }
        }
        let of: HashMap<char, f32> = chars.iter().enumerate().map(|(at, c)| (*c, normal[at][n] as f32)).collect();
        let constant = normal[n - 1][n] as f32;
        let loose = measured.iter().map(|(text, width)| (width - constant - text.iter().map(|c| of[c]).sum::<f32>()).abs()).sum::<f32>() / measured.len().max(1) as f32;
        #[cfg(test)]
        let worst = {
            let mut gaps: Vec<(String, f32)> = measured.iter().map(|(text, width)| (text.iter().collect(), width - constant - text.iter().map(|c| of[c]).sum::<f32>())).collect();
            gaps.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
            gaps.truncate(8);
            gaps
        };
        Self { of, support, constant, loose, #[cfg(test)] measured: measured.len(), #[cfg(test)] worst }
    }

    fn predict(&self, text: &[char]) -> Option<f32> {
        if self.loose > LOOSE || text.iter().any(|c| self.support.get(c).copied().unwrap_or(0) < SUPPORT) {
            return None;
        }
        Some(self.constant + text.iter().map(|c| self.of[c]).sum::<f32>())
    }
}

/// The writing as it is worked out at one size: from the game's font when it is used there
/// (`lexend`), from what is learnt here otherwise.
#[derive(Clone, Copy)]
struct View<'a> {
    lexend: bool,
    names: &'a Widths,
    levels: &'a Widths,
    wrap: Option<(f32, f32)>,
    letters: Option<&'a HashMap<char, Glyph>>,
}

impl View<'_> {
    /// A letter as learnt here, read enough times.
    fn glyph(&self, c: char) -> Option<&Glyph> {
        self.letters.and_then(|letters| letters.get(&c)).filter(|glyph| glyph.count >= READ_ENOUGH)
    }
}

/// The places the game may cut `name` onto a second line, in order: after a space (not
/// written) or after a hyphen; for each, the first line and the rest.
fn cuts(name: &str) -> Vec<(String, String)> {
    name.char_indices()
        .filter_map(|(at, c)| match c {
            ' ' if at > 0 => Some((name[..at].to_owned(), name[at + 1..].to_owned())),
            '-' if at + 1 < name.len() => Some((name[..at + 1].to_owned(), name[at + 1..].to_owned())),
            _ => None,
        })
        .filter(|(first, rest)| !first.trim().is_empty() && !rest.trim().is_empty())
        .collect()
}

/// The size the marketplace is drawn at, in hundredths.
fn hundredths(scale: f32) -> u32 {
    (scale * 100.0).round() as u32
}

/// What was learnt of the writing of the rows.
#[derive(Default)]
pub struct Writing {
    seen: Seen,
    names: Widths,
    levels: Widths,
    file: Option<PathBuf>,
    /// Names measured since the widths were last worked out.
    fresh: usize,
    /// Where the game wraps a name onto a second line, as far as is known: no line is wider
    /// than the first width, and a line that would be wider than the second is wrapped.
    wrap: Option<(f32, f32)>,
    /// Lines seen written whole on a first line, and lines seen wrapped before their last
    /// word: what the widths alone leave in doubt near the width where the game wraps.
    whole_lines: HashSet<String>,
    wrapped_lines: HashSet<String>,
    /// The latest lines of names read for sure, with what they say: the letters are cut from
    /// them again each time the widths are worked out again, so that a letter cut with widths
    /// not settled yet does not linger.
    readings: std::collections::VecDeque<(String, Vec<InkLine>, f32)>,
    /// By size, whether the latest rows read for sure were written as the game's font draws
    /// them; the sizes at which it was set aside.
    checks: HashMap<u32, std::collections::VecDeque<bool>>,
    dropped: HashSet<u32>,
}

/// What an item writes on its row, as the reference of items says.
pub struct Written<'a> {
    pub item: u64,
    pub name: &'a str,
    pub level: u32,
    /// Whether the game has an average price for it; `None` when that is not known.
    pub averaged: Option<bool>,
}

impl Writing {
    /// Brings back what was learnt before, kept in `file`.
    pub fn open(file: Option<PathBuf>) -> Self {
        let seen = file.as_ref().and_then(|file| std::fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        Self { seen, file, fresh: usize::MAX / 2, ..Self::default() }
    }

    /// Adds what was learnt elsewhere, kept in `file` (the bench: other recorded visits).
    #[cfg(test)]
    pub fn merge(&mut self, file: &std::path::Path) {
        let Some(other) = std::fs::read_to_string(file).ok().and_then(|text| serde_json::from_str::<Seen>(&text).ok()) else {
            return;
        };
        for (item, name) in other.names {
            self.seen.names.entry(item).or_insert(name);
        }
        for (item, level) in other.levels {
            self.seen.levels.entry(item).or_insert(level);
        }
        for (item, rest) in other.rests {
            self.seen.rests.entry(item).or_insert(rest);
        }
        for (size, letters) in other.letters {
            let kept = self.seen.letters.entry(size).or_default();
            for (c, glyph) in letters {
                kept.entry(c).or_insert(glyph);
            }
        }
        self.fresh += 1;
    }

    /// Keeps what was learnt in `file` from now on (the bench).
    #[cfg(test)]
    pub fn keep_in(&mut self, file: std::path::PathBuf) {
        self.file = Some(file);
    }

    /// Whether the game's font is used at `size`: once rows read for sure there have shown that
    /// the game writes as it draws (see `check`).
    fn trusted(&self, size: u32) -> bool {
        // The game's font set aside (`DCP_BENCH_NO_FONT`): what is learnt here alone, for the bench.
        #[cfg(test)]
        if std::env::var_os("DCP_BENCH_NO_FONT").is_some() {
            return false;
        }
        let Some(checks) = self.checks.get(&size) else {
            return false;
        };
        let passed = checks.iter().filter(|passed| **passed).count();
        !self.dropped.contains(&size) && passed >= CHECKS_PASSED && (checks.len() - passed) * 4 <= checks.len()
    }

    /// The writing as it is worked out at `size`.
    fn view(&self, size: u32) -> View<'_> {
        if self.trusted(size) {
            self.font_view()
        } else {
            self.local_view(size)
        }
    }

    /// The game's font alone (it draws at any size).
    fn font_view(&self) -> View<'_> {
        View { lexend: true, names: &self.names, levels: &self.levels, wrap: Some(crate::lexend::WRAP), letters: None }
    }

    /// What is learnt here alone, at `size`.
    fn local_view(&self, size: u32) -> View<'_> {
        View { lexend: false, names: &self.names, levels: &self.levels, wrap: self.wrap, letters: self.seen.letters.get(&size) }
    }

    /// A row read for sure as `item` by its icon wrote so: whether the game's font draws it the
    /// same, by the width of the name and by its letters, at the row's size. When half of the
    /// latest checks fail, the font is set aside: the game has changed how it writes, and the
    /// writing is learnt here again rather than a row named by what the game no longer draws.
    pub fn check(&mut self, item: &Written, writing: &RowWriting) {
        let size = hundredths(writing.scale);
        if self.dropped.contains(&size) {
            return;
        }
        let view = self.font_view();
        let mut verdicts = Vec::new();
        if writing.text.name_lines == 1 {
            if let Some(width) = crate::lexend::name_width(item.name) {
                verdicts.push((width - writing.text.name_width).abs() <= RULED_OUT);
            }
        }
        let lines = &writing.lines;
        if !lines.is_empty() && lines.len() == usize::from(writing.text.name_lines.min(2)) {
            if let Some(alike) = self.line_texts(view, item.name, lines, writing.scale).and_then(|texts| texts.iter().zip(lines).map(|(text, line)| self.likeness(view, text, line, writing.scale)).sum::<Option<f32>>()) {
                verdicts.push(alike / lines.len() as f32 >= DRAWN_AT_LEAST);
            }
        }
        if verdicts.is_empty() {
            return;
        }
        let checks = self.checks.entry(size).or_default();
        checks.push_back(verdicts.iter().all(|passed| *passed));
        if checks.len() > CHECKS {
            checks.pop_front();
        }
        let failed = checks.iter().filter(|passed| !**passed).count();
        if checks.len() >= CHECKS_TO_DROP && failed * 2 >= checks.len() {
            self.dropped.insert(size);
        }
    }

    /// A row recognised for sure as `item` wrote `text`.
    pub fn saw(&mut self, item: &Written, text: &RowText) {
        let name = (text.name_width, text.name_lines);
        if self.seen.names.get(&item.item).is_some_and(|before| (before.0 - name.0).abs() < 0.5 && before.1 == name.1) {
            return;
        }
        if self.seen.names.len() >= KEPT {
            if let Some(first) = self.seen.names.keys().next().copied() {
                self.seen.names.remove(&first);
                self.seen.levels.remove(&first);
            }
        }
        self.seen.names.insert(item.item, name);
        self.seen.levels.insert(item.item, text.level_width);
        if text.name_lines == 2 {
            self.seen.rests.insert(item.item, text.name_rest);
        } else {
            self.seen.rests.remove(&item.item);
        }
        self.fresh += 1;
    }

    /// Works the widths out again when names were measured since, and keeps what was learnt.
    pub fn settle(&mut self, names_of: impl Fn(u64) -> Option<(String, u32)>) {
        if self.fresh == 0 {
            return;
        }
        self.fresh = 0;
        let (mut names, mut levels) = (Vec::new(), Vec::new());
        for (item, (width, lines)) in &self.seen.names {
            let Some((name, level)) = names_of(*item) else {
                continue;
            };
            // Only names written on one line: a wrapped one is not as wide as its letters.
            if *lines == 1 {
                names.push((name.chars().collect::<Vec<char>>(), *width));
            }
            if let Some(width) = self.seen.levels.get(item) {
                levels.push((level.to_string().chars().collect::<Vec<char>>(), *width));
            }
        }
        self.names = Widths::fit(&names);
        self.levels = Widths::fit(&levels);
        // Names on two lines: where each was cut is found from the width of its first line,
        // its two lines are measured text too, and they tell where the game wraps.
        let widest = self.seen.names.values().map(|(width, _)| *width).fold(0f32, f32::max);
        let mut narrowest_wrapped = f32::MAX;
        let mut more = names.clone();
        let (mut whole_lines, mut wrapped_lines) = (HashSet::new(), HashSet::new());
        // A name on one line is a line written whole, every beginning of it too.
        for (item, (_, lines)) in &self.seen.names {
            if let (Some((name, _)), 1) = (names_of(*item), *lines) {
                whole_lines.extend(cuts(&name).into_iter().map(|(first, _)| first));
                whole_lines.insert(name);
            }
        }
        for (item, (first, lines)) in &self.seen.names {
            let (Some((name, _)), 2, Some(rest)) = (names_of(*item), *lines, self.seen.rests.get(item)) else {
                continue;
            };
            let places = cuts(&name);
            let fitting: Vec<usize> = (0..places.len()).filter(|at| self.names.predict(&places[*at].0.chars().collect::<Vec<_>>()).is_some_and(|width| (width - first).abs() <= FITS)).collect();
            let [at] = fitting[..] else {
                continue;
            };
            let longer = places.get(at + 1).map_or(name.clone(), |next| next.0.clone());
            more.push((places[at].0.chars().collect(), *first));
            more.push((places[at].1.chars().collect(), *rest));
            whole_lines.insert(places[at].0.clone());
            if let Some(width) = self.names.predict(&longer.chars().collect::<Vec<_>>()) {
                narrowest_wrapped = narrowest_wrapped.min(width);
            }
            wrapped_lines.insert(longer);
        }
        if more.len() > names.len() {
            self.names = Widths::fit(&more);
        }
        self.wrap = (narrowest_wrapped < f32::MAX && widest < narrowest_wrapped).then_some((widest, narrowest_wrapped));
        (self.whole_lines, self.wrapped_lines) = (whole_lines, wrapped_lines);
        // The letters cut again from the names read lately, with the widths as they stand now.
        // A letter not read lately stays as it was learnt before.
        if !self.readings.is_empty() {
            let mut fresh: HashMap<u32, HashMap<char, Glyph>> = HashMap::new();
            for (name, lines, scale) in &self.readings {
                // Learnt for when the game's font is set aside: with the widths learnt here.
                let size = hundredths(*scale);
                let view = self.local_view(size);
                if view.names.loose <= LOOSE {
                    self.learn_letters(view, name, lines, *scale, fresh.entry(size).or_default());
                }
            }
            for (size, letters) in fresh {
                if !self.seen.letters.contains_key(&size) && self.seen.letters.len() >= SIZES {
                    continue;
                }
                let kept = self.seen.letters.entry(size).or_default();
                for (c, glyph) in letters {
                    if kept.contains_key(&c) || kept.len() < LETTERS {
                        kept.insert(c, glyph);
                    }
                }
            }
        }
        if let Some(file) = &self.file {
            if let Some(folder) = file.parent() {
                let _ = std::fs::create_dir_all(folder);
            }
            if let Ok(text) = serde_json::to_string(&self.seen) {
                let _ = std::fs::write(file, text);
            }
        }
    }

    /// The width `text` takes, between two bounds: in the game's font, its own; as learnt here,
    /// a letter learnt counts its width, one not learnt yet anything between the narrowest and
    /// the widest letter learnt. `None` before anything is learnt.
    fn bounds(&self, view: View, text: &str) -> Option<(f32, f32)> {
        // The game's font says it to the pixel; a character it lacks leaves the width unknown.
        if view.lexend {
            return crate::lexend::name_width(text).map(|width| (width, width));
        }
        let names = view.names;
        if names.loose > LOOSE || names.of.is_empty() {
            return None;
        }
        let known = |c: &char| names.support.get(c).copied().unwrap_or(0) >= SUPPORT;
        let (narrowest, widest) = names.of.iter().filter(|(c, _)| known(c)).fold((f32::MAX, 0f32), |(low, high), (_, width)| (low.min(*width), high.max(*width)));
        let (mut low, mut high) = (names.constant, names.constant);
        for c in text.chars() {
            if known(&c) {
                low += names.of[&c];
                high += names.of[&c];
            } else {
                low += narrowest.max(0.0);
                high += widest;
            }
        }
        Some((low, high))
    }

    /// The ways `name` may be written, as worked out: (lines, bounds of the first line's
    /// width, of the second's). Several when it cannot be told whether the game wraps it
    /// at a space or after a hyphen; none when nothing is learnt yet. The last of each is where
    /// it is cut (see `cuts`).
    fn predict(&self, view: View, name: &str) -> Vec<(u8, (f32, f32), (f32, f32), usize)> {
        let Some(whole) = self.bounds(view, name) else {
            return Vec::new();
        };
        let measured_widest = self.seen.names.values().map(|(width, _)| *width).fold(0f32, f32::max);
        let (widest, wrapped) = view.wrap.unwrap_or((measured_widest, f32::MAX));
        // Every place the first line may end: where it surely fits, up to where it surely
        // does not.
        let places = cuts(name);
        let mut ways = Vec::new();
        for (at, (first, rest)) in places.iter().enumerate() {
            // The first line if it went on to the next place.
            let text = places.get(at + 1).map_or(name, |next| next.0.as_str());
            let Some(longer) = self.bounds(view, text) else {
                return ways;
            };
            let fits = self.whole_lines.contains(text) || longer.1 + FITS <= widest;
            let wraps = self.wrapped_lines.contains(text) || longer.0 >= wrapped + FITS;
            if !fits {
                // Wrapped here, perhaps: the rest on a second line, if it holds on one.
                if let (Some(first), Some(rest)) = (self.bounds(view, first), self.bounds(view, rest)) {
                    if rest.0 <= widest + FITS {
                        ways.push((2, first, rest, at));
                    }
                }
            }
            if wraps {
                return ways;
            }
        }
        ways.push((1, whole, (0.0, 0.0), places.len()));
        ways
    }

    /// Which of `candidates`, items that share the row's icon, the row is, by what it writes:
    /// the one item that fits while every other is ruled out. `None` when that is not sure.
    /// For each of `candidates`: whether its writing fits what the row writes, and whether it
    /// is ruled out by it.
    fn judge(&self, view: View, candidates: &[Written], text: &RowText) -> Vec<(u64, bool, bool)> {
        // How far a way of writing is from what the row writes, and whether it is known
        // closely enough to say the row is it.
        let gap = |(lines, first, rest, _): (u8, (f32, f32), (f32, f32), usize)| -> (f32, bool) {
            if lines != text.name_lines {
                return (f32::MAX, true);
            }
            let off = |(low, high): (f32, f32), measured: f32| if measured < low { low - measured } else if measured > high { measured - high } else { 0.0 };
            let tight = |(low, high): (f32, f32)| high - low <= 1.0;
            let mut far = off(first, text.name_width);
            let mut close = tight(first);
            if lines == 2 {
                far = far.max(off(rest, text.name_rest));
                close &= tight(rest);
            }
            (far, close)
        };
        // For each candidate: does it fit, is it ruled out.
        candidates
            .iter()
            .map(|candidate| {
                let ways: Vec<(u8, (f32, f32), (f32, f32), usize)> = match self.seen.names.get(&candidate.item) {
                    // Measured before on a row of its own: the best there is.
                    Some((width, lines)) => {
                        let rest = self.seen.rests.get(&candidate.item).copied().unwrap_or(0.0);
                        vec![(*lines, (*width, *width), (rest, rest), 0)]
                    }
                    None => self.predict(view, candidate.name),
                };
                let gaps: Vec<(f32, bool)> = ways.into_iter().map(gap).collect();
                let name_fits = gaps.iter().any(|(far, close)| *close && *far <= FITS);
                let name_out = !gaps.is_empty() && gaps.iter().all(|(far, _)| *far > RULED_OUT);
                let level_text = candidate.level.to_string();
                let level = self.seen.levels.get(&candidate.item).copied().or_else(|| if view.lexend { crate::lexend::level_width(&level_text) } else { view.levels.predict(&level_text.chars().collect::<Vec<_>>()) }).map(|width| (width - text.level_width).abs());
                let price = candidate.averaged.map(|averaged| if averaged == !text.dashes { 0.0 } else { f32::MAX });
                let others_fit = [level, price].iter().flatten().all(|gap| *gap <= FITS);
                let others_out = [level, price].iter().flatten().any(|gap| *gap > RULED_OUT);
                (candidate.item, name_fits && others_fit, name_out || others_out)
            })
            .collect()
    }

    /// Which of `candidates` the row is by what it writes, at `size` (see `judge`).
    pub fn tell(&self, candidates: &[Written], text: &RowText, size: u32) -> Option<u64> {
        let judged = self.judge(self.view(size), candidates, text);
        let fitting: Vec<u64> = judged.iter().filter(|(_, fits, _)| *fits).map(|(item, ..)| *item).collect();
        if let [one] = fitting[..] {
            return judged.iter().all(|(item, _, out)| *item == one || *out).then_some(one);
        }
        // None fits for sure, but every other one is ruled out by what its own rows wrote when
        // they were seen for sure (not by a width worked out): the one left is the row. The
        // icon already says it is one of them.
        let measured = |item: u64| self.seen.names.contains_key(&item);
        let left: Vec<u64> = judged.iter().filter(|(item, _, out)| !(measured(*item) && *out)).map(|(item, ..)| *item).collect();
        match left[..] {
            [one] if fitting.is_empty() && !measured(one) && judged.iter().filter(|(item, ..)| *item != one).all(|(item, ..)| measured(*item)) && judged.len() > 1 => Some(one),
            _ => None,
        }
    }

    /// A row read for sure as `item` drew its name so: its letters are learnt from it (see
    /// `settle`).
    pub fn saw_letters(&mut self, item: &Written, writing: &RowWriting) {
        if writing.lines.is_empty() || writing.lines.len() != usize::from(writing.text.name_lines.min(2)) {
            return;
        }
        if self.readings.len() >= READINGS_KEPT {
            self.readings.pop_front();
        }
        self.readings.push_back((item.name.to_owned(), writing.lines.clone(), writing.scale));
        self.fresh += 1;
    }

    /// The text each of `lines` holds when they write `name`: where the name was cut, from
    /// the width of its first line. `None` when that is not sure.
    fn line_texts(&self, view: View, name: &str, lines: &[InkLine], scale: f32) -> Option<Vec<String>> {
        if lines.len() == 1 {
            return Some(vec![name.to_owned()]);
        }
        let first = (lines[0].width as f32 - 2.0 * INK_PAD * scale) / scale;
        let places = cuts(name);
        let fitting: Vec<&(String, String)> = places.iter().filter(|(text, _)| self.bounds(view, text).is_some_and(|(low, high)| high - low <= 1.0 && (low - first).abs() <= FITS)).collect();
        let [(first, rest)] = fitting[..] else {
            return None;
        };
        Some(vec![first.clone(), rest.clone()])
    }

    /// Where each letter of `text` starts along a line read of it, and how wide it is, in
    /// pixels at `scale`. `None` when a letter's width is not known.
    fn places(view: View, text: &str, scale: f32) -> Option<Vec<(char, f32, f32)>> {
        let mut at = (INK_PAD - view.names.constant / 2.0) * scale;
        text.chars()
            .map(|c| {
                let width = *view.names.of.get(&c)? * scale;
                let place = (c, at, width);
                at += width;
                Some(place)
            })
            .collect()
    }

    /// Learns the letters of `name` from its lines into `letters`; false when they cannot be
    /// cut with the widths as they stand.
    fn learn_letters(&self, view: View, name: &str, lines: &[InkLine], scale: f32, letters: &mut HashMap<char, Glyph>) -> bool {
        let Some(texts) = self.line_texts(view, name, lines, scale) else {
            return false;
        };
        let Some(places) = texts.iter().map(|text| Self::places(view, text, scale)).collect::<Option<Vec<_>>>() else {
            return false;
        };
        for (line, places) in lines.iter().zip(places) {
            for (c, at, width) in places {
                let samples = (width * RESOLUTION).ceil().max(1.0) as usize;
                let reading: Vec<f32> = (0..line.height).flat_map(|row| (0..samples).map(move |k| (row, k))).map(|(row, k)| shade_at(line, row, at + (k as f32 + 0.5) / RESOLUTION - 0.5)).collect();
                let room = letters.len() < LETTERS;
                match letters.get_mut(&c) {
                    Some(glyph) if glyph.rows == line.height => {
                        // The widths are worked out again as names come: a reading is laid
                        // along the letter as first kept.
                        let along = |row: usize, k: usize| {
                            let u = (k as f32 + 0.5) * samples as f32 / glyph.samples as f32 - 0.5;
                            let (i, f) = (u.max(0.0).floor() as usize, u.max(0.0).fract());
                            let (i, j) = (i.min(samples - 1), (i + 1).min(samples - 1));
                            reading[row * samples + i] * (1.0 - f) + reading[row * samples + j] * f
                        };
                        let weight = glyph.count.min(READINGS) as f32;
                        for row in 0..glyph.rows {
                            for k in 0..glyph.samples {
                                let kept = &mut glyph.shade[row * glyph.samples + k];
                                *kept = ((f32::from(*kept) * weight + along(row, k)) / (weight + 1.0)).round() as u8;
                            }
                        }
                        glyph.count += 1;
                    }
                    Some(_) => {}
                    None if room => {
                        letters.insert(c, Glyph { rows: line.height, samples, shade: reading.iter().map(|value| value.round() as u8).collect(), count: 1 });
                    }
                    None => {}
                }
            }
        }
        true
    }

    /// The line `text` makes with the letters learnt, `width` pixels wide and as many rows
    /// as they hold: `None` when a letter is missing or read too few times.
    fn compose(view: View<'_>, text: &str, scale: f32, width: usize) -> Option<(usize, Vec<f32>)> {
        let places = Self::places(view, text, scale)?;
        let glyphs: Vec<&Glyph> = places.iter().map(|(c, ..)| view.glyph(*c)).collect::<Option<Vec<_>>>()?;
        let rows = glyphs.first()?.rows;
        let mut line = vec![0f32; rows * width];
        for x in 0..width {
            let centre = x as f32 + 0.5;
            let Some(at) = places.iter().position(|(_, from, wide)| centre >= *from && centre < from + wide) else {
                continue;
            };
            let (glyph, from) = (glyphs[at], places[at].1);
            let u = ((centre - from) * RESOLUTION - 0.5).max(0.0);
            let (i, f) = (u.floor() as usize, u.fract());
            let (i, j) = (i.min(glyph.samples - 1), (i + 1).min(glyph.samples - 1));
            for row in 0..rows.min(glyph.rows) {
                let shade = |k: usize| f32::from(glyph.shade[row * glyph.samples + k]);
                line[row * width + x] = shade(i) * (1.0 - f) + shade(j) * f;
            }
        }
        Some((rows, line))
    }

    /// How alike the line `text` composed of learnt letters is to `line` as read, from -1 to 1:
    /// both a little blurred, the best of a pixel's shift each way.
    fn likeness(&self, view: View, text: &str, line: &InkLine, scale: f32) -> Option<f32> {
        if view.lexend {
            return drawn_likeness(text, line, scale);
        }
        // As wide as the wider of the two: a name longer than the row must not be cut to it.
        let long = ((view.names.constant + text.chars().map(|c| view.names.of.get(&c).copied().unwrap_or(0.0)).sum::<f32>() + 2.0 * INK_PAD) * scale).ceil() as usize;
        let wide = line.width.max(long) + 6;
        let (rows, composed) = Self::compose(view, text, scale, wide)?;
        Some(set_against(&composed, rows, wide, line))
    }

    /// Which of `candidates`, items that share the row's icon, the row is by the letters of
    /// its name: each name composed of the letters learnt, cut where the game would cut it,
    /// set against the row. `None` unless one is clearly alike and every other clearly less,
    /// or when a letter of one of them is not learnt yet.
    pub fn tell_letters(&self, candidates: &[Written], writing: &RowWriting) -> Option<u64> {
        let lines = &writing.lines;
        let view = self.view(hundredths(writing.scale));
        // Those the widths of the row already rule out are out: the letters decide among the others.
        let out: HashSet<u64> = self.judge(view, candidates, &writing.text).into_iter().filter(|(_, _, out)| *out).map(|(item, ..)| item).collect();
        let candidates: Vec<&Written> = candidates.iter().filter(|candidate| !out.contains(&candidate.item)).collect();
        if lines.is_empty() || candidates.len() < 2 {
            // One left once the others are out is the widths' to say (see `tell`), not the letters'.
            return None;
        }
        let mut scores: Vec<(f32, u64)> = Vec::new();
        for candidate in candidates {
            let places = cuts(candidate.name);
            let ways: Vec<Vec<String>> = if lines.len() == 1 {
                vec![vec![candidate.name.to_owned()]]
            } else {
                self.predict(view, candidate.name).into_iter().filter(|way| way.0 == 2).map(|way| vec![places[way.3].0.clone(), places[way.3].1.clone()]).collect()
            };
            if ways.is_empty() {
                // Not written on as many lines: as far from the row as can be.
                scores.push((-1.0, candidate.item));
                continue;
            }
            let mut best = f32::MIN;
            for way in ways {
                let mut total = 0f32;
                for (text, line) in way.iter().zip(lines) {
                    let alike = self.likeness(view, text, line, writing.scale)?;
                    total += alike;
                }
                best = best.max(total / lines.len() as f32);
            }
            scores.push((best, candidate.item));
        }
        scores.sort_by(|a, b| b.0.total_cmp(&a.0));
        let (best, second) = (scores[0], scores[1]);
        let least = if view.lexend { DRAWN_AT_LEAST } else { READ_AT_LEAST };
        (best.0 >= least && best.0 - second.0 >= READ_APART).then_some(best.1)
    }

    /// Letters learnt at `scale`, read enough times to be used.
    #[cfg(test)]
    pub fn letters_known(&self, scale: f32) -> usize {
        self.seen.letters.get(&hundredths(scale)).map_or(0, |letters| letters.values().filter(|glyph| glyph.count >= READ_ENOUGH).count())
    }

    /// What rows of `item` wrote when seen for sure.
    #[cfg(test)]
    pub fn measured_of(&self, item: u64) -> Option<(f32, u8)> {
        self.seen.names.get(&item).copied()
    }

    /// Two rows that share an icon with two items, shown together: when one name is the
    /// other with more written after it ("Amourlette Hernel", "Amourlette Hernelle"), the
    /// longer one is the wider row, whatever the letters' widths. Returns the items of the
    /// rows written `first` and `second`, when that is sure.
    pub fn tell_pair(&self, (a, b): (&Written, &Written), (first, second): (&RowText, &RowText)) -> Option<(u64, u64)> {
        let length = |written: &Written| written.name.chars().count();
        let (short, long) = if length(b) > length(a) { (a, b) } else { (b, a) };
        // One name on two lines, the other on one: the one wrapped is the name with far more
        // letters, whatever their widths.
        if first.name_lines != second.name_lines {
            if length(long) < length(short) + WRAPPED_MORE || (length(long) as f32) < WRAPPED_RATIO * length(short) as f32 {
                return None;
            }
            return Some(if first.name_lines < second.name_lines { (short.item, long.item) } else { (long.item, short.item) });
        }
        if first.name_lines != 1 || (first.name_width - second.name_width).abs() < PAIR_GAP {
            return None;
        }
        if !long.name.starts_with(short.name) || long.name.len() == short.name.len() {
            return None;
        }
        Some(if first.name_width < second.name_width { (short.item, long.item) } else { (long.item, short.item) })
    }

    /// What was learnt, said in a line, and how each of `names` is worked out to be written.
    #[cfg(test)]
    pub fn state(&self, names: &[&str]) -> String {
        let singles = self.seen.names.values().filter(|(_, lines)| *lines == 1).count();
        let font = format!("font: used {}, set aside {:?}, checks {:?}; ", self.trusted(100), self.dropped, self.checks.get(&100).map(|checks| (checks.len(), checks.iter().filter(|passed| !**passed).count())));
        format!("{font}{} names measured ({singles} on one line), {} letters, fit within {:.2} px on {} lines, wrap {:?}; worst {:?}; {:?}", self.seen.names.len(), self.names.of.len(), self.names.loose, self.names.measured, self.wrap, self.names.worst, names.iter().map(|name| (name.to_string(), self.predict(self.view(100), name), self.names.predict(&name.chars().collect::<Vec<_>>()), name.chars().filter(|c| self.names.support.get(c).copied().unwrap_or(0) < SUPPORT).collect::<String>())).collect::<Vec<_>>())
    }

    /// How many names have been measured.
    pub fn measured(&self) -> usize {
        self.seen.names.len()
    }
}

/// How alike `text`, drawn in the game's font at `scale` (see `lexend`), is to `line` as read;
/// `None` when the font lacks one of its characters.
fn drawn_likeness(text: &str, line: &InkLine, scale: f32) -> Option<f32> {
    let drawn = crate::lexend::draw(text, scale)?;
    Some(drawn_against(&drawn, line))
}

/// How alike `text` drawn in the game's font is to `line`, for the bench.
#[cfg(test)]
pub fn drawn_alike(text: &str, line: &InkLine, scale: f32) -> Option<f32> {
    drawn_likeness(text, line, scale)
}

fn drawn_against(drawn: &crate::lexend::Drawn, line: &InkLine) -> f32 {
    let background = background(line);
    // As wide as the wider of the two: a name longer than the row must not be cut to it.
    let wide = line.width.max(drawn.width) + 6;
    let composed: Vec<f32> = (0..drawn.height).flat_map(|y| (0..wide).map(move |x| (y, x))).map(|(y, x)| background + if x < drawn.width { drawn.shade[y * drawn.width + x] * (255.0 - background) } else { 0.0 }).collect();
    set_against(&composed, drawn.height, wide, line)
}

/// The row's own background, around what was read of a line (its first column, left of the name).
fn background(line: &InkLine) -> f32 {
    (0..line.height).map(|row| f32::from(line.ink[row * line.width])).sum::<f32>() / line.height.max(1) as f32
}

/// How alike a line drawn (`rows` rows of `wide` pixels, as bright as a row draws them) is to
/// `line` as read, from -1 to 1: both a little blurred, the best of a pixel's shift each way.
fn set_against(composed: &[f32], rows: usize, wide: usize, line: &InkLine) -> f32 {
    let read: Vec<f32> = line.ink.iter().map(|value| f32::from(*value)).collect();
    let (width, height) = (wide + 4, line.height.max(rows) + 2);
    let background = background(line);
    let canvas = |values: &[f32], wide: usize, high: usize, dx: i32, dy: i32| {
        let mut out = vec![background; width * height];
        for y in 0..high {
            for x in 0..wide {
                let (cx, cy) = (x as i32 + 4 + dx, y as i32 + 1 + dy);
                if cx >= 0 && cy >= 0 && (cx as usize) < width && (cy as usize) < height {
                    out[cy as usize * width + cx as usize] = values[y * wide + x];
                }
            }
        }
        blurred(&out, width, height)
    };
    let seen = canvas(&read, line.width, line.height, 0, 0);
    // Blurred once; shifted a pixel each way, what lies outside is the background.
    let made = canvas(&composed, wide, rows, 0, 0);
    let mut best = f32::MIN;
    let mut shifted = vec![background; width * height];
    for dx in -1i32..=1 {
        for dy in -1i32..=1 {
            for y in 0..height as i32 {
                for x in 0..width as i32 {
                    let (from_x, from_y) = (x - dx, y - dy);
                    shifted[(y as usize) * width + x as usize] = if from_x >= 0 && from_y >= 0 && (from_x as usize) < width && (from_y as usize) < height { made[from_y as usize * width + from_x as usize] } else { background };
                }
            }
            best = best.max(correlation(&seen, &shifted));
        }
    }
    best
}

/// How bright `line` is at row `row`, at `x` pixels along it (between two pixels, a mix).
fn shade_at(line: &InkLine, row: usize, x: f32) -> f32 {
    let x = x.clamp(0.0, (line.width - 1) as f32);
    let (i, f) = (x.floor() as usize, x.fract());
    let j = (i + 1).min(line.width - 1);
    let value = |k: usize| f32::from(line.ink[row * line.width + k]);
    value(i) * (1.0 - f) + value(j) * f
}

/// A picture a little blurred, a pixel each way: what lands between two pixels lands alike.
fn blurred(values: &[f32], width: usize, height: usize) -> Vec<f32> {
    let mut across = values.to_vec();
    for y in 0..height {
        for x in 1..width.saturating_sub(1) {
            let at = y * width + x;
            across[at] = (values[at - 1] + 2.0 * values[at] + values[at + 1]) / 4.0;
        }
    }
    let mut out = across.clone();
    for y in 1..height.saturating_sub(1) {
        for x in 0..width {
            let at = y * width + x;
            out[at] = (across[at - width] + 2.0 * across[at] + across[at + width]) / 4.0;
        }
    }
    out
}

/// How alike two pictures of the same size are, from -1 to 1, whatever their brightness.
fn correlation(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len() as f32;
    let (mean_a, mean_b) = (a.iter().sum::<f32>() / n, b.iter().sum::<f32>() / n);
    let (mut both, mut only_a, mut only_b) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (x - mean_a, y - mean_b);
        both += x * y;
        only_a += x * x;
        only_b += y * y;
    }
    if only_a <= 0.0 || only_b <= 0.0 {
        0.0
    } else {
        both / (only_a * only_b).sqrt()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(name_width: f32, level_width: f32, dashes: bool) -> RowText {
        RowText { name_width, name_lines: 1, name_rest: 0.0, level_width, dashes }
    }

    /// Widths of a made-up font: one width per letter.
    fn width(name: &str) -> f32 {
        4.0 + name.chars().map(|c| if c.is_uppercase() { 12.0 } else if "il' ".contains(c) { 3.0 } else { 9.0 }).sum::<f32>()
    }

    /// What is learnt from `count` rows recognised for sure, of names made of the letters of
    /// the look-alikes' names and others.
    fn learnt(count: u64) -> Writing {
        let letters: Vec<char> = "AEFLRTabcdefhiklmnoprstuvxz '".chars().collect();
        let mut state = 7u64;
        let mut next = |below: usize| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % below
        };
        let reference: HashMap<u64, (String, u32)> = (1..=count).map(|item| (item, ((0..4 + next(12)).map(|_| letters[next(letters.len())]).collect::<String>(), 1))).collect();
        let mut writing = Writing::default();
        for (item, (name, _)) in &reference {
            writing.saw(&Written { item: *item, name, level: 1, averaged: None }, &text(width(name), 5.0, true));
        }
        writing.settle(|item| reference.get(&item).cloned());
        writing
    }

    #[test]
    fn look_alikes_are_told_apart_by_the_width_of_their_names_once_their_letters_are_known() {
        // Too few rows measured: many sets of widths fit them, nothing is predicted.
        let young = learnt(20);
        let twins = [Written { item: 1_020, name: "Artefact Air", level: 1, averaged: None }, Written { item: 1_021, name: "Artefact Eau", level: 1, averaged: None }];
        assert_eq!(young.tell(&twins, &text(width("Artefact Air"), 5.0, true), 100), None);
        let writing = learnt(200);
        let twins = [Written { item: 2_020, name: "Artefact Air", level: 1, averaged: None }, Written { item: 2_021, name: "Artefact Eau", level: 1, averaged: None }];
        assert_eq!(writing.tell(&twins, &text(width("Artefact Air"), 5.0, true), 100), Some(2_020));
        assert_eq!(writing.tell(&twins, &text(width("Artefact Eau"), 5.0, true), 100), Some(2_021));
        // A width between the two: not decided.
        assert_eq!(writing.tell(&twins, &text((width("Artefact Air") + width("Artefact Eau")) / 2.0, 5.0, true), 100), None);
        // A letter never seen: nothing is predicted, nothing is decided.
        let unknown = [Written { item: 2_022, name: "Artefact Zyx", level: 1, averaged: None }, Written { item: 2_020, name: "Artefact Air", level: 1, averaged: None }];
        assert_eq!(writing.tell(&unknown, &text(width("Artefact Air"), 5.0, true), 100), None);
    }

    #[test]
    fn the_average_price_rules_out_what_the_name_cannot() {
        let writing = learnt(200);
        // Two items written alike: only the dashes of the price column tell them apart.
        let twins = [Written { item: 2_030, name: "Alliance", level: 1, averaged: Some(true) }, Written { item: 2_031, name: "Alliance", level: 1, averaged: Some(false) }];
        assert_eq!(writing.tell(&twins, &text(width("Alliance"), 5.0, true), 100), Some(2_031));
        assert_eq!(writing.tell(&twins, &text(width("Alliance"), 5.0, false), 100), Some(2_030));
        // Average prices not known: nothing to tell them apart.
        let unknown = [Written { item: 2_030, name: "Alliance", level: 1, averaged: None }, Written { item: 2_031, name: "Alliance", level: 1, averaged: None }];
        assert_eq!(writing.tell(&unknown, &text(width("Alliance"), 5.0, true), 100), None);
    }

    #[test]
    fn a_look_alike_clicked_once_is_known_by_its_own_measure_wherever_it_shows() {
        // Nothing learnt of the letters: only what rows of these very items wrote.
        let mut writing = Writing::default();
        let hernel = Written { item: 12_237, name: "Amourlette Hernel", level: 60, averaged: None };
        let hernelle = Written { item: 12_238, name: "Amourlette Hernelle", level: 60, averaged: None };
        let twins = [Written { ..hernel }, Written { ..hernelle }];
        assert_eq!(writing.tell(&twins, &text(150.0, 15.0, true), 100), None);
        // The player opened Amourlette Hernel: its row wrote 150 pixels.
        writing.saw(&Written { item: 12_237, name: "Amourlette Hernel", level: 60, averaged: None }, &text(150.0, 15.0, true));
        // A row of 150 could still be Hernelle, never measured: not decided.
        assert_eq!(writing.tell(&twins, &text(150.0, 15.0, true), 100), None);
        // A row of 167 is not Hernel, measured: it is the other one.
        assert_eq!(writing.tell(&twins, &text(167.0, 15.0, true), 100), Some(12_238));
        // A row of 152 is neither sure nor ruled out: not decided.
        assert_eq!(writing.tell(&twins, &text(152.0, 15.0, true), 100), None);
        // Both opened once: each is known by its own measure.
        writing.saw(&Written { item: 12_238, name: "Amourlette Hernelle", level: 60, averaged: None }, &text(167.0, 15.0, true));
        assert_eq!(writing.tell(&twins, &text(150.0, 15.0, true), 100), Some(12_237));
        assert_eq!(writing.tell(&twins, &text(167.0, 15.0, true), 100), Some(12_238));
    }

    #[test]
    fn two_look_alikes_shown_together_are_told_apart_when_one_name_goes_on_from_the_other() {
        let writing = Writing::default();
        let hernel = Written { item: 12_237, name: "Amourlette Hernel", level: 60, averaged: None };
        let hernelle = Written { item: 12_238, name: "Amourlette Hernelle", level: 60, averaged: None };
        assert_eq!(writing.tell_pair((&hernel, &hernelle), (&text(172.0, 19.0, true), &text(189.0, 19.0, true))), Some((12_237, 12_238)));
        assert_eq!(writing.tell_pair((&hernelle, &hernel), (&text(189.0, 19.0, true), &text(172.0, 19.0, true))), Some((12_238, 12_237)));
        // Too close to tell, or names that do not go on from one another: nothing.
        assert_eq!(writing.tell_pair((&hernel, &hernelle), (&text(172.0, 19.0, true), &text(174.0, 19.0, true))), None);
        // One of them on two lines: the far longer name.
        let shield = Written { item: 18_659, name: "Bouclier en Mousse", level: 25, averaged: None };
        let trial = Written { item: 17_627, name: "Bouclier expérimental en mousse", level: 80, averaged: None };
        let wrapped = RowText { name_lines: 2, ..text(206.0, 19.0, true) };
        assert_eq!(writing.tell_pair((&shield, &trial), (&text(180.0, 19.0, false), &wrapped)), Some((18_659, 17_627)));
        assert_eq!(writing.tell_pair((&shield, &trial), (&wrapped, &text(180.0, 19.0, false))), Some((17_627, 18_659)));
        let other = Written { item: 2_392, name: "Dragolyre Remaniée", level: 42, averaged: None };
        assert_eq!(writing.tell_pair((&hernel, &other), (&text(172.0, 19.0, true), &text(190.0, 19.0, true))), None);
    }

    /// Made-up fonts: each letter a pattern of its own, as wide as `letter_width` says. The
    /// second (`font` 1) is the game's after an update: other widths, other shapes.
    fn letter_width(c: char, font: usize) -> usize {
        if c == ' ' {
            4
        } else {
            5 + (c as usize * 7 + font * 3) % 6
        }
    }

    /// `text` drawn in one of those fonts, as a row would show it: background around, white letters.
    fn drawn(text: &str, font: usize) -> InkLine {
        let (pad, rows) = (2usize, 22usize);
        let width: usize = text.chars().map(|c| letter_width(c, font)).sum::<usize>() + 2 * pad;
        let mut ink = vec![40u8; width * rows];
        let mut at = pad;
        for c in text.chars() {
            let wide = letter_width(c, font);
            if c != ' ' {
                for row in 2..18 {
                    for x in 0..wide {
                        // Edges always lit, so that the line's width is the sum of its letters'.
                        let lit = x == 0 || x == wide - 1 || (row / 4 + (x / 2) * ((c as usize + font * 2) % 7 + 1)) % 3 == 0;
                        if lit {
                            ink[row * width + at + x] = 230;
                        }
                    }
                }
            }
            at += wide;
        }
        InkLine { width, height: rows, ink }
    }

    fn read(text: &str) -> RowWriting {
        read_in(text, 0)
    }

    fn read_in(text: &str, font: usize) -> RowWriting {
        let width = text.chars().map(|c| letter_width(c, font)).sum::<usize>() as f32;
        RowWriting { text: RowText { name_lines: 1, ..text_of(width) }, lines: vec![drawn(text, font)], scale: 1.0 }
    }

    /// The names of 120 items, made of the letters of the look-alikes to come.
    fn names() -> HashMap<u64, (String, u32)> {
        let letters: Vec<char> = "Mabcdeklorstu".chars().collect();
        let mut state = 11u64;
        let mut next = |below: usize| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % below
        };
        let mut word = |length: usize| (0..length).map(|_| letters[next(letters.len())]).collect::<String>();
        (1..=120).map(|item| (item, ((0..1 + item as usize % 3).map(|at| word(2 + (item as usize + at) % 4)).collect::<Vec<_>>().join(" "), 1))).collect()
    }

    /// What `writing` learns from rows of `names` read for sure, written in `font`.
    fn taught(writing: &mut Writing, names: &HashMap<u64, (String, u32)>, font: usize) {
        for (item, (name, _)) in names {
            let written = Written { item: *item, name, level: 1, averaged: None };
            let row = read_in(name, font);
            writing.saw(&written, &row.text);
            writing.saw_letters(&written, &row);
        }
        writing.settle(|item| names.get(&item).cloned());
    }

    fn text_of(width: f32) -> RowText {
        RowText { name_width: width, name_lines: 1, name_rest: 0.0, level_width: 5.0, dashes: true }
    }

    #[test]
    fn look_alikes_as_wide_as_each_other_are_told_apart_by_their_letters() {
        // Rows read for sure teach the letters, names made of the letters of those to come.
        let mut writing = Writing::default();
        taught(&mut writing, &names(), 0);
        // Two names exactly as wide: the widths cannot tell them apart, the letters can.
        let twins = [Written { item: 2_001, name: "Mo aaa", level: 1, averaged: None }, Written { item: 2_002, name: "Mo bls", level: 1, averaged: None }];
        assert_eq!(writing.tell(&twins, &read("Mo aaa").text, 100), None);
        assert_eq!(writing.tell_letters(&twins, &read("Mo aaa")), Some(2_001));
        assert_eq!(writing.tell_letters(&twins, &read("Mo bls")), Some(2_002));
        // A letter never read: no decision from the letters.
        let unknown = [Written { item: 2_001, name: "Mo aaa", level: 1, averaged: None }, Written { item: 2_003, name: "Mo zzz", level: 1, averaged: None }];
        assert_eq!(writing.tell_letters(&unknown, &read("Mo aaa")), None);
    }

    /// The twins of the tests: two names exactly as wide in the first font.
    fn twins() -> [Written<'static>; 2] {
        [Written { item: 2_001, name: "Mo aaa", level: 1, averaged: None }, Written { item: 2_002, name: "Mo bls", level: 1, averaged: None }]
    }

    /// `text` as a row of level 60 draws it in the game's font: white on the row's dark background.
    fn in_lexend(text: &str) -> RowWriting {
        let drawn = crate::lexend::draw(text, 1.0).expect("drawn");
        let ink = drawn.shade.iter().map(|cover| (43.0 + cover * 212.0).round() as u8).collect();
        let name_width = crate::lexend::name_width(text).expect("width").round();
        RowWriting { text: RowText { name_lines: 1, level_width: crate::lexend::level_width("60").expect("level").round(), ..text_of(name_width) }, lines: vec![InkLine { width: drawn.width, height: drawn.height, ink }], scale: 1.0 }
    }

    #[test]
    fn names_are_read_in_the_game_s_font_from_the_first_rows_once_the_game_is_seen_to_write_so() {
        let mut writing = Writing::default();
        let twins = [Written { item: 33_269, name: "Muldo Ambre et Prune", level: 60, averaged: None }, Written { item: 33_264, name: "Muldo Ambre et Corail", level: 60, averaged: None }];
        // As wide as each other: the widths alone cannot tell them apart.
        assert!((crate::lexend::name_width(twins[0].name).unwrap() - crate::lexend::name_width(twins[1].name).unwrap()).abs() < FITS);
        // Nothing learnt here, nothing checked yet: nothing decided.
        assert_eq!(writing.tell_letters(&twins, &in_lexend("Muldo Ambre et Prune")), None);
        // Two rows read for sure by their icon, written as the font draws them: it is used.
        for (item, name) in [(1, "Dragodinde Amande"), (2, "Volkorne Indigo")] {
            writing.check(&Written { item, name, level: 60, averaged: None }, &in_lexend(name));
        }
        assert!(writing.trusted(100));
        assert_eq!(writing.tell_letters(&twins, &in_lexend("Muldo Ambre et Prune")), Some(33_269));
        assert_eq!(writing.tell_letters(&twins, &in_lexend("Muldo Ambre et Corail")), Some(33_264));
        // Widths from the font too: two names far apart.
        let apart = [Written { item: 3, name: "Muldo Ambre", level: 60, averaged: None }, Written { item: 4, name: "Muldo Ambre et Turquoise", level: 60, averaged: None }];
        assert_eq!(writing.tell(&apart, &in_lexend("Muldo Ambre").text, 100), Some(3));
        // At another size, not checked yet: not used there.
        assert_eq!(writing.tell_letters(&twins, &RowWriting { scale: 0.85, ..in_lexend("Muldo Ambre et Prune") }), None);
        // A name the font cannot draw is not read: its letters are unknown.
        let unknown = [Written { item: 5, name: "Muldo Ambre et \u{2603}", level: 60, averaged: None }, Written { item: 33_270, name: "Muldo Ambre et Ivoire", level: 60, averaged: None }];
        assert_eq!(writing.tell_letters(&unknown, &in_lexend("Muldo Ambre et Ivoire")), None);
    }

    #[test]
    fn a_name_is_cut_where_the_game_cuts_it_after_a_space_or_a_hyphen() {
        let places = cuts("Muldo Ambre et Aigue-marine");
        assert_eq!(places.iter().map(|(first, _)| first.as_str()).collect::<Vec<_>>(), ["Muldo", "Muldo Ambre", "Muldo Ambre et", "Muldo Ambre et Aigue-"]);
        assert_eq!(places[3].1, "marine");
        assert!(cuts("Kwak").is_empty());
    }

    #[test]
    fn the_game_s_font_is_set_aside_when_the_game_no_longer_writes_so_and_nothing_is_named_by_it() {
        let mut writing = Writing::default();
        // The game was updated: its rows are written in another font than Lexend.
        let names = names();
        let mut items: Vec<&u64> = names.keys().collect();
        items.sort_unstable();
        for item in items.iter().take(CHECKS_TO_DROP) {
            let name = &names[*item].0;
            writing.check(&Written { item: **item, name, level: 1, averaged: None }, &read_in(name, 1));
            // Never used meanwhile: no row is named by what the game no longer draws.
            assert_eq!(writing.tell_letters(&twins(), &read_in("Mo aaa", 1)), None);
            assert_eq!(writing.tell_letters(&twins(), &read_in("Mo bls", 1)), None);
        }
        assert!(writing.dropped.contains(&100));
        // Rows written as it draws no longer bring it back in this session.
        for (item, name) in [(1, "Dragodinde Amande"), (2, "Volkorne Indigo")] {
            writing.check(&Written { item, name, level: 60, averaged: None }, &in_lexend(name));
        }
        assert!(!writing.trusted(100));
        // What is learnt here of the new font reads the names again.
        taught(&mut writing, &names, 1);
        let new = |name| read_in(name, 1);
        // Two names exactly as wide in the new font.
        let new_twins = [Written { item: 2_005, name: "Mo ccc", level: 1, averaged: None }, Written { item: 2_006, name: "Mo ooo", level: 1, averaged: None }];
        assert_eq!(writing.tell(&new_twins, &new("Mo ccc").text, 100), None);
        assert_eq!(writing.tell_letters(&new_twins, &new("Mo ccc")), Some(2_005));
        assert_eq!(writing.tell_letters(&new_twins, &new("Mo ooo")), Some(2_006));
    }

    /// How the game's font, drawn, stands against recorded rows (`DCP_FONT_LINES`: files of the
    /// rows of a visit as the bench writes them with `DCP_BENCH_LINES`, separated by `;`): the
    /// widths measured against the font's, and each row's own name against its look-alikes'.
    #[test]
    fn the_game_s_font_against_recorded_rows() {
        let Some(files) = std::env::var_os("DCP_FONT_LINES") else {
            return;
        };
        let rows: Vec<serde_json::Value> = files.to_string_lossy().split(';').filter(|file| !file.is_empty()).flat_map(|file| std::fs::read_to_string(file).expect("lines").lines().map(|line| serde_json::from_str(line).expect("row")).collect::<Vec<_>>()).collect();
        let line_of = |value: &serde_json::Value| InkLine { width: value["width"].as_u64().unwrap() as usize, height: value["height"].as_u64().unwrap() as usize, ink: value["ink"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as u8).collect() };
        // Widths of names on one line.
        let mut gaps: Vec<f32> = Vec::new();
        for row in rows.iter().filter(|row| row["name_lines"] == 1) {
            if let Some(width) = crate::lexend::name_width(row["name"].as_str().unwrap()) {
                gaps.push(row["name_width"].as_f64().unwrap() as f32 - width);
            }
        }
        gaps.sort_by(f32::total_cmp);
        let mean = gaps.iter().map(|gap| gap.abs()).sum::<f32>() / gaps.len().max(1) as f32;
        eprintln!("widths: {} names on one line, {:.2} px apart on average, from {:.2} to {:.2}, {} beyond 1.5", gaps.len(), mean, gaps[0], gaps[gaps.len() - 1], gaps.iter().filter(|gap| gap.abs() > 1.5).count());
        let mut levels: Vec<f32> = rows.iter().filter_map(|row| Some(row["level_width"].as_f64()? as f32 - crate::lexend::level_width(&row["level"].as_u64()?.to_string())?)).collect();
        levels.sort_by(f32::total_cmp);
        eprintln!("levels: {} rows, from {:.2} to {:.2}", levels.len(), levels[0], levels[levels.len() - 1]);
        // Letters: the row's own name, drawn, against each look-alike's.
        let alike = |name: &str, lines: &[InkLine], scale: f32| -> Option<f32> {
            if lines.len() == 1 {
                return drawn_likeness(name, &lines[0], scale);
            }
            // On two lines: the best of every place the game may cut the name.
            cuts(name).iter().filter_map(|(first, rest)| Some((drawn_likeness(first, &lines[0], scale)? + drawn_likeness(rest, &lines[1], scale)?) / 2.0)).reduce(f32::max)
        };
        // What drawing a name costs, the first time (then it is kept): every name of the rows.
        let began = std::time::Instant::now();
        let drawn = rows.iter().filter_map(|row| crate::lexend::draw(&format!("{} ", row["name"].as_str()?), 1.0)).count();
        eprintln!("drawing: {:.3} ms a name ({drawn} names)", began.elapsed().as_secs_f64() * 1000.0 / drawn.max(1) as f64);
        let (mut own_scores, mut margins, mut beaten) = (Vec::new(), Vec::new(), Vec::new());
        for row in &rows {
            let lines: Vec<InkLine> = row["lines"].as_array().unwrap().iter().map(line_of).collect();
            if lines.is_empty() || lines.len() != row["name_lines"].as_u64().unwrap().min(2) as usize {
                continue;
            }
            let (name, scale) = (row["name"].as_str().unwrap(), row["scale"].as_f64().unwrap() as f32);
            let Some(own) = alike(name, &lines, scale) else {
                continue;
            };
            own_scores.push(own);
            let others: Vec<(f32, String)> = row["candidates"].as_array().unwrap().iter().filter_map(|candidate| candidate[2].as_str()).filter(|other| *other != name).filter_map(|other| Some((alike(other, &lines, scale)?, other.to_owned()))).collect();
            if let Some((best, other)) = others.iter().max_by(|a, b| a.0.total_cmp(&b.0)) {
                margins.push(own - best);
                if *best >= own - 0.03 {
                    beaten.push(format!("{name} {own:.3} / {other} {best:.3}"));
                }
            }
        }
        own_scores.sort_by(f32::total_cmp);
        margins.sort_by(f32::total_cmp);
        let at = |values: &[f32], share: f32| values[((values.len() - 1) as f32 * share) as usize];
        eprintln!("own name: {} rows, least {:.3}, 5 % {:.3}, median {:.3}", own_scores.len(), own_scores[0], at(&own_scores, 0.05), at(&own_scores, 0.5));
        eprintln!("ahead of the best look-alike: {} rows, least {:.3}, 5 % {:.3}, median {:.3}; within 0.03 or behind: {}", margins.len(), margins[0], at(&margins, 0.05), at(&margins, 0.5), beaten.len());
        for line in beaten.iter().take(15) {
            eprintln!("  {line}");
        }        // Which weight and size the game's names are: the font drawn otherwise, on names on one line.
        if std::env::var_os("DCP_FONT_WEIGHTS").is_some() {
            for weight in [500.0, 550.0, 600.0, 650.0, 700.0] {
                for size in [18.5, 19.0, 19.5] {
                    let mut scores: Vec<f32> = rows.iter().filter(|row| row["name_lines"] == 1).step_by(3).filter_map(|row| {
                        let line = line_of(&row["lines"][0]);
                        Some(drawn_against(&crate::lexend::draw_as(weight, size, row["name"].as_str()?, row["scale"].as_f64()? as f32)?, &line))
                    }).collect();
                    scores.sort_by(f32::total_cmp);
                    eprintln!("weight {weight} size {size}: least {:.4}, median {:.4}", scores[0], scores[scores.len() / 2]);
                }
            }
        }
    }
}
