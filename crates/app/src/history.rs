//! The player's own record of the rune workshop, kept on this machine and never sent.
//!
//! - `workshop.jsonl`: what the rune workshop said, as it said it, reduced to the fields the
//!   definitions name, with its time and game server. The runes played are worked out from
//!   these; should they ever be worked out wrongly, they can be worked out again.
//! - `forge.jsonl`: the runes played, as worked out (see `workshop::Click`).
//!
//! Neither grows without end: past its limit by a tenth, the oldest lines are dropped and the
//! newest `limit` kept. The files are written by a thread of their own: the reading of the
//! game hands a line over and never waits for the disk. A line that cannot be written (disk
//! full, file locked) is lost, and nothing else; a file that cannot be cut back stays as it
//! was and is tried again a tenth later. A file is only ever replaced whole, by a copy written
//! beside it first.
//!
//! Until 0.3.0 the definitions also took an ingredient put on a crafting bench, an item put on
//! the crusher and the outcome of a craft for the rune workshop's. Those lines are recognisable
//! for certain (see `crafted`) and are dropped when the files are opened, with the runes worked
//! out from such an outcome.

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};

use base64::Engine;
use reader::wire::{fields, Value as Field};

/// What the rune workshop said, kept: two messages for each rune (the rune put on the bench,
/// then its outcome), so about as many runes as `forge.jsonl` keeps.
pub const WORKSHOP_LIMIT: usize = 40_000;
/// Runes played, kept.
pub const RUNES_LIMIT: usize = 20_000;

enum Line {
    Workshop(String),
    Rune(String),
}

/// Hands lines over to the thread that writes them.
#[derive(Clone)]
pub struct History {
    lines: Option<Sender<Line>>,
}

impl History {
    /// Opens both files in `folder` and starts the thread that keeps them; without a folder,
    /// nothing is kept.
    pub fn open(folder: Option<PathBuf>) -> Self {
        let Some(folder) = folder else {
            return Self { lines: None };
        };
        let (lines, queue) = channel::<Line>();
        std::thread::spawn(move || {
            let _ = fs::create_dir_all(&folder);
            let (workshop, runes) = (folder.join("workshop.jsonl"), folder.join("forge.jsonl"));
            let (said, played) = sorted(read(&workshop), read(&runes));
            let mut workshop = Kept::open(workshop, WORKSHOP_LIMIT, said);
            let mut runes = Kept::open(runes, RUNES_LIMIT, played);
            for line in queue {
                match line {
                    Line::Workshop(line) => workshop.add(&line),
                    Line::Rune(line) => runes.add(&line),
                }
            }
        });
        Self { lines: Some(lines) }
    }

    /// Adds what the rune workshop has just said.
    pub fn workshop(&self, message: &str, unix_ms: u64, server: Option<u32>, body: &[u8]) {
        let line = serde_json::json!({ "at": unix_ms as f64 / 1000.0, "server": server, "message": message, "body": base64::engine::general_purpose::STANDARD.encode(body) });
        self.send(Line::Workshop(line.to_string()));
    }

    /// Adds a played rune.
    pub fn rune(&self, click: &crate::workshop::Click) {
        if let Ok(line) = serde_json::to_string(click) {
            self.send(Line::Rune(line));
        }
    }

    fn send(&self, line: Line) {
        if let Some(lines) = &self.lines {
            let _ = lines.send(line);
        }
    }
}

/// One of the files, with how many lines it holds.
struct Kept {
    file: PathBuf,
    limit: usize,
    count: usize,
}

impl Kept {
    /// Takes the file as `lines` says it should be: written again only when that is not what
    /// it holds, and cut back to `limit` if it is over.
    fn open(file: PathBuf, limit: usize, (lines, changed): (Vec<String>, bool)) -> Self {
        let over = lines.len() > limit;
        let lines = newest(lines, limit);
        let count = lines.len();
        if changed || over {
            replace(&file, &lines);
        }
        Self { file, limit, count }
    }

    fn add(&mut self, line: &str) {
        let written = fs::OpenOptions::new().create(true).append(true).open(&self.file).and_then(|mut file| writeln!(file, "{line}"));
        if written.is_err() {
            return;
        }
        self.count += 1;
        if self.count > self.limit + self.limit / 10 {
            let lines = newest(read(&self.file), self.limit);
            // Cut back or not, the next try is a tenth later.
            replace(&self.file, &lines);
            self.count = self.limit;
        }
    }
}

/// The lines of a file; none when it cannot be read.
fn read(file: &Path) -> Vec<String> {
    fs::read_to_string(file).map(|text| text.lines().filter(|line| !line.trim().is_empty()).map(str::to_owned).collect()).unwrap_or_default()
}

/// The newest `limit` lines: the last ones.
fn newest(mut lines: Vec<String>, limit: usize) -> Vec<String> {
    let extra = lines.len().saturating_sub(limit);
    lines.drain(..extra);
    lines
}

/// Replaces a file whole with `lines`, through a copy written beside it: if anything fails,
/// the file stays as it was.
fn replace(file: &Path, lines: &[String]) -> bool {
    let beside = file.with_extension("jsonl.new");
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    if fs::write(&beside, text).is_ok() && fs::rename(&beside, file).is_ok() {
        return true;
    }
    let _ = fs::remove_file(&beside);
    false
}

/// Both files without what came from a crafting bench or the crusher, and whether anything
/// was dropped from each.
fn sorted(workshop: Vec<String>, runes: Vec<String>) -> ((Vec<String>, bool), (Vec<String>, bool)) {
    let mut crafts: HashSet<(u64, u64)> = HashSet::new();
    let before = workshop.len();
    let workshop: Vec<String> = workshop
        .into_iter()
        .filter(|line| match crafted(line) {
            Some(Some(outcome)) => {
                crafts.insert(outcome);
                false
            }
            Some(None) => false,
            None => true,
        })
        .collect();
    let dropped = workshop.len() != before;
    let before = runes.len();
    let runes: Vec<String> = runes
        .into_iter()
        .filter(|line| {
            let click: Option<serde_json::Value> = serde_json::from_str(line).ok();
            let about = click.as_ref().and_then(|click| Some((click["at"].as_f64()?.to_bits(), click["instance"].as_u64()?)));
            !about.is_some_and(|about| crafts.contains(&about))
        })
        .collect();
    let left = runes.len() != before;
    ((workshop, dropped), (runes, left))
}

/// Whether a line of `workshop.jsonl` is not the rune workshop's: `Some` when it certainly is
/// not, with, for the outcome of a craft, its time (as bits) and the item made, which the runes
/// worked out from it carry too. `None` for every other line, unreadable ones included.
///
/// The rune workshop always tells the item's remainder, also when it is zero, and only takes
/// items with effects: runes, and the equipment they are played on. An item without effects
/// put down with a remainder is an ingredient on a crafting bench; one put down without a
/// remainder is on the crusher; an outcome without a remainder is a craft's.
fn crafted(line: &str) -> Option<Option<(u64, u64)>> {
    let line: serde_json::Value = serde_json::from_str(line).ok()?;
    let body = base64::engine::general_purpose::STANDARD.decode(line["body"].as_str()?).ok()?;
    let top = fields(&body)?;
    let bytes_of = |parsed: &[(u64, Field)], number: u64| {
        parsed.iter().find_map(|(at, field)| match field {
            Field::Bytes(bytes) if *at == number => Some(bytes.to_vec()),
            _ => None,
        })
    };
    let has = |parsed: &[(u64, Field)], number: u64| parsed.iter().any(|(at, _)| *at == number);
    match line["message"].as_str()? {
        "workshop_placed" => {
            let slot = bytes_of(&top, 4)?;
            let item = bytes_of(&fields(&slot)?, 2)?;
            let item = fields(&item)?;
            (!has(&top, 1) || !has(&item, 2)).then_some(None)
        }
        "forge_result" => {
            let state = bytes_of(&top, 2)?;
            let state = fields(&state)?;
            if has(&state, 4) {
                return None;
            }
            let item = bytes_of(&state, 1)?;
            let instance = fields(&item)?.iter().find_map(|(at, field)| match field {
                Field::Varint(value) if *at == 4 => Some(*value),
                _ => None,
            })?;
            Some(Some((line["at"].as_f64()?.to_bits(), instance)))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn varint(mut value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            if value == 0 {
                out.push(byte);
                return out;
            }
            out.push(byte | 0x80);
        }
    }
    fn number(field: u64, value: u64) -> Vec<u8> {
        [varint(field << 3), varint(value)].concat()
    }
    fn bytes(field: u64, content: &[u8]) -> Vec<u8> {
        [varint(field << 3 | 2), varint(content.len() as u64), content.to_vec()].concat()
    }
    fn remainder(value: f32) -> Vec<u8> {
        [vec![0x0d], value.to_le_bytes().to_vec()].concat()
    }
    fn said(at: f64, message: &str, body: &[u8]) -> String {
        serde_json::json!({ "at": at, "server": 290, "message": message, "body": base64::engine::general_purpose::STANDARD.encode(body) }).to_string()
    }
    fn played(at: f64, instance: u64) -> String {
        serde_json::json!({ "at": at, "server": 290, "item": 9200, "instance": instance, "rune": null, "before": null, "after": [[], 0.0], "passed": true }).to_string()
    }

    #[test]
    fn what_came_from_a_crafting_bench_or_the_crusher_is_dropped_and_nothing_else() {
        let equipment = [bytes(2, &[number(8, 118), number(2, 30)].concat()), number(4, 555), number(6, 2438)].concat();
        let rune = [bytes(2, &[number(8, 118), number(2, 1)].concat()), number(4, 556), number(6, 1519)].concat();
        let ingredient = [number(4, 600), number(5, 3), number(6, 9100)].concat();
        let made = [bytes(2, &[number(8, 118), number(2, 12)].concat()), number(4, 601), number(6, 9200)].concat();
        let state_remainder = [vec![0x25], 0f32.to_le_bytes().to_vec()].concat();
        let workshop = vec![
            said(1.0, "workshop_placed", &[remainder(2.4), bytes(4, &[number(1, 63), bytes(2, &equipment)].concat())].concat()),
            said(2.0, "workshop_placed", &[remainder(0.0), bytes(4, &[number(1, 63), bytes(2, &rune)].concat())].concat()),
            said(3.0, "forge_result", &[bytes(2, &[bytes(1, &equipment), state_remainder].concat()), number(3, 2)].concat()),
            said(4.0, "workshop_placed", &[remainder(0.0), bytes(4, &[number(1, 63), bytes(2, &ingredient)].concat())].concat()),
            said(5.0, "workshop_placed", &bytes(4, &[number(1, 63), bytes(2, &equipment)].concat())),
            said(6.0, "forge_result", &[bytes(2, &bytes(1, &made)), number(3, 2)].concat()),
            "not a line of ours".to_owned(),
        ];
        // The rune played at 3, and the craft's outcome at 6 taken for one; another item made
        // at the same time is not that one.
        let runes = vec![played(3.0, 555), played(6.0, 601), played(6.0, 777)];
        let ((workshop_left, dropped), (runes_left, left)) = sorted(workshop.clone(), runes.clone());
        assert!(dropped && left);
        assert_eq!(workshop_left, vec![workshop[0].clone(), workshop[1].clone(), workshop[2].clone(), workshop[6].clone()]);
        assert_eq!(runes_left, vec![runes[0].clone(), runes[2].clone()]);
        // Sorted once, there is nothing more to sort.
        let ((again, dropped), (_, left)) = sorted(workshop_left.clone(), runes_left);
        assert_eq!((again, dropped, left), (workshop_left, false, false));
    }

    #[test]
    fn each_file_keeps_its_newest_lines_and_is_cut_back_a_tenth_past_its_limit() {
        let folder = std::env::temp_dir().join(format!("history-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("folder");
        let file = folder.join("forge.jsonl");
        // Opened over its limit: cut back at once.
        fs::write(&file, (0..25).map(|at| format!("{at}\n")).collect::<String>()).expect("file");
        let mut kept = Kept::open(file.clone(), 20, (read(&file), false));
        assert_eq!(read(&file), (5..25).map(|at| at.to_string()).collect::<Vec<_>>());
        // Up to a tenth over, it grows; one more, and it is cut back to the newest 20.
        (25..27).for_each(|at| kept.add(&at.to_string()));
        assert_eq!(read(&file).len(), 22);
        kept.add("27");
        assert_eq!(read(&file), (8..28).map(|at| at.to_string()).collect::<Vec<_>>());
        assert!(!folder.join("forge.jsonl.new").exists());
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_that_cannot_be_replaced_stays_as_it_was() {
        let folder = std::env::temp_dir().join(format!("history-locked-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("folder");
        let file = folder.join("workshop.jsonl");
        fs::write(&file, "a\nb\n").expect("file");
        // Where the copy would be written, a folder stands: nothing can be written there.
        fs::create_dir_all(folder.join("workshop.jsonl.new")).expect("in the way");
        assert!(!replace(&file, &["b".to_owned()]));
        assert_eq!(read(&file), vec!["a", "b"]);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn lines_are_handed_over_and_written_by_their_own_thread() {
        let folder = std::env::temp_dir().join(format!("history-thread-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let history = History::open(Some(folder.clone()));
        history.workshop("workshop_placed", 1_500, Some(290), &[1, 2]);
        let file = folder.join("workshop.jsonl");
        for _ in 0..200 {
            if !read(&file).is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let written: Vec<serde_json::Value> = read(&file).iter().filter_map(|line| serde_json::from_str(line).ok()).collect();
        assert_eq!(written, vec![serde_json::json!({ "at": 1.5, "server": 290, "message": "workshop_placed", "body": "AQI=" })]);
        // Without a folder, nothing is kept and nothing fails.
        History::open(None).workshop("forge_result", 1, None, &[]);
        let _ = fs::remove_dir_all(&folder);
    }
}
