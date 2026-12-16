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

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use locator::RowText;
use serde::{Deserialize, Serialize};

/// Pixels, at reference size, within which a measured width matches a predicted one, and
/// beyond which it rules an item out. In between, nothing is decided.
const FITS: f32 = 3.0;
const RULED_OUT: f32 = 5.0;
/// Names a character must have been seen in before a width is predicted with it.
const SUPPORT: usize = 2;
/// Pixels, at reference size, by which the two rows of a pair must differ at least: a letter
/// is wider than that.
const PAIR_GAP: f32 = 4.0;
/// How many more letters, and how many times as many, a name must have than another to be
/// taken for the one written on two lines.
const WRAPPED_MORE: usize = 8;
const WRAPPED_RATIO: f32 = 1.4;
/// Names measured, at least, for each width worked out: fewer, and many sets of widths fit
/// the names as well, each predicting other names differently.
const NAMES_PER_WIDTH: usize = 2;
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
}

/// Widths worked out per character, with how many names each was seen in, and how closely
/// they fit what was measured.
#[derive(Default)]
struct Widths {
    of: HashMap<char, f32>,
    support: HashMap<char, usize>,
    constant: f32,
    loose: f32,
    measured: usize,
}

impl Widths {
    /// Least squares over `measured`, as (text, width): one width per character and one for
    /// the space around the text, from the normal equations.
    fn fit(measured: &[(Vec<char>, f32)]) -> Self {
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
        let loose = measured.iter().map(|(text, width)| (width - constant - text.iter().map(|c| of[c]).sum::<f32>()).abs()).sum::<f32>() / measured.len() as f32;
        Self { of, support, constant, loose, measured: measured.len() }
    }

    fn predict(&self, text: &[char]) -> Option<f32> {
        if self.loose > LOOSE || self.measured < NAMES_PER_WIDTH * (self.of.len() + 1) || text.iter().any(|c| self.support.get(c).copied().unwrap_or(0) < SUPPORT) {
            return None;
        }
        Some(self.constant + text.iter().map(|c| self.of[c]).sum::<f32>())
    }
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
        if let Some(file) = &self.file {
            if let Some(folder) = file.parent() {
                let _ = std::fs::create_dir_all(folder);
            }
            if let Ok(text) = serde_json::to_string(&self.seen) {
                let _ = std::fs::write(file, text);
            }
        }
    }

    /// Which of `candidates`, items that share the row's icon, the row is, by what it writes:
    /// the one item that fits while every other is ruled out. `None` when that is not sure.
    pub fn tell(&self, candidates: &[Written], text: &RowText) -> Option<u64> {
        // How far each candidate is from what the row writes, on each measure it can be
        // judged on: `None` when it cannot be.
        let judged: Vec<(u64, Vec<Option<f32>>)> = candidates
            .iter()
            .map(|candidate| {
                let name: Vec<char> = candidate.name.chars().collect();
                let seen = self.seen.names.get(&candidate.item);
                let by_name = match seen {
                    // Measured before on a row of its own: the best there is.
                    Some((width, lines)) if *lines == text.name_lines => Some((width - text.name_width).abs()),
                    Some(_) => Some(f32::MAX),
                    None if text.name_lines == 1 => self.names.predict(&name).map(|width| (width - text.name_width).abs()),
                    None => None,
                };
                let by_level = self.seen.levels.get(&candidate.item).copied().or_else(|| self.levels.predict(&candidate.level.to_string().chars().collect::<Vec<_>>())).map(|width| (width - text.level_width).abs());
                let by_price = candidate.averaged.map(|averaged| if averaged == !text.dashes { 0.0 } else { f32::MAX });
                (candidate.item, vec![by_name, by_level, by_price])
            })
            .collect();
        let fits = |gaps: &[Option<f32>]| gaps[0].is_some_and(|gap| gap <= FITS) && gaps.iter().flatten().all(|gap| *gap <= FITS);
        let ruled_out = |gaps: &[Option<f32>]| gaps.iter().flatten().any(|gap| *gap > RULED_OUT);
        let fitting: Vec<u64> = judged.iter().filter(|(_, gaps)| fits(gaps)).map(|(item, _)| *item).collect();
        if let [one] = fitting[..] {
            return judged.iter().all(|(item, gaps)| *item == one || ruled_out(gaps)).then_some(one);
        }
        // None fits for sure, but every other one is ruled out by what its own rows wrote when
        // they were seen for sure (not by a width worked out): the one left is the row. The
        // icon already says it is one of them.
        let measured = |item: u64| self.seen.names.contains_key(&item);
        let left: Vec<u64> = judged.iter().filter(|(item, gaps)| !(measured(*item) && ruled_out(gaps))).map(|(item, _)| *item).collect();
        match left[..] {
            [one] if fitting.is_empty() && !measured(one) && judged.iter().filter(|(item, _)| *item != one).all(|(item, _)| measured(*item)) && judged.len() > 1 => Some(one),
            _ => None,
        }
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

    /// How many names have been measured.
    pub fn measured(&self) -> usize {
        self.seen.names.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(name_width: f32, level_width: f32, dashes: bool) -> RowText {
        RowText { name_width, name_lines: 1, level_width, dashes }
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
        assert_eq!(young.tell(&twins, &text(width("Artefact Air"), 5.0, true)), None);
        let writing = learnt(200);
        let twins = [Written { item: 2_020, name: "Artefact Air", level: 1, averaged: None }, Written { item: 2_021, name: "Artefact Eau", level: 1, averaged: None }];
        assert_eq!(writing.tell(&twins, &text(width("Artefact Air"), 5.0, true)), Some(2_020));
        assert_eq!(writing.tell(&twins, &text(width("Artefact Eau"), 5.0, true)), Some(2_021));
        // A width between the two: not decided.
        assert_eq!(writing.tell(&twins, &text((width("Artefact Air") + width("Artefact Eau")) / 2.0, 5.0, true)), None);
        // A letter never seen: nothing is predicted, nothing is decided.
        let unknown = [Written { item: 2_022, name: "Artefact Zyx", level: 1, averaged: None }, Written { item: 2_020, name: "Artefact Air", level: 1, averaged: None }];
        assert_eq!(writing.tell(&unknown, &text(width("Artefact Air"), 5.0, true)), None);
    }

    #[test]
    fn the_average_price_rules_out_what_the_name_cannot() {
        let writing = learnt(200);
        // Two items written alike: only the dashes of the price column tell them apart.
        let twins = [Written { item: 2_030, name: "Alliance", level: 1, averaged: Some(true) }, Written { item: 2_031, name: "Alliance", level: 1, averaged: Some(false) }];
        assert_eq!(writing.tell(&twins, &text(width("Alliance"), 5.0, true)), Some(2_031));
        assert_eq!(writing.tell(&twins, &text(width("Alliance"), 5.0, false)), Some(2_030));
        // Average prices not known: nothing to tell them apart.
        let unknown = [Written { item: 2_030, name: "Alliance", level: 1, averaged: None }, Written { item: 2_031, name: "Alliance", level: 1, averaged: None }];
        assert_eq!(writing.tell(&unknown, &text(width("Alliance"), 5.0, true)), None);
    }

    #[test]
    fn a_look_alike_clicked_once_is_known_by_its_own_measure_wherever_it_shows() {
        // Nothing learnt of the letters: only what rows of these very items wrote.
        let mut writing = Writing::default();
        let hernel = Written { item: 12_237, name: "Amourlette Hernel", level: 60, averaged: None };
        let hernelle = Written { item: 12_238, name: "Amourlette Hernelle", level: 60, averaged: None };
        let twins = [Written { ..hernel }, Written { ..hernelle }];
        assert_eq!(writing.tell(&twins, &text(150.0, 15.0, true)), None);
        // The player opened Amourlette Hernel: its row wrote 150 pixels.
        writing.saw(&Written { item: 12_237, name: "Amourlette Hernel", level: 60, averaged: None }, &text(150.0, 15.0, true));
        // A row of 150 could still be Hernelle, never measured: not decided.
        assert_eq!(writing.tell(&twins, &text(150.0, 15.0, true)), None);
        // A row of 167 is not Hernel, measured: it is the other one.
        assert_eq!(writing.tell(&twins, &text(167.0, 15.0, true)), Some(12_238));
        // A row of 153 is neither sure nor ruled out: not decided.
        assert_eq!(writing.tell(&twins, &text(153.5, 15.0, true)), None);
        // Both opened once: each is known by its own measure.
        writing.saw(&Written { item: 12_238, name: "Amourlette Hernelle", level: 60, averaged: None }, &text(167.0, 15.0, true));
        assert_eq!(writing.tell(&twins, &text(150.0, 15.0, true)), Some(12_237));
        assert_eq!(writing.tell(&twins, &text(167.0, 15.0, true)), Some(12_238));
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
}
