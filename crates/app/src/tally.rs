//! What the player has earned by sharing.
//!
//! Only what the price service keeps counts: something it already had earns nothing. An item
//! opened is worth half a point, its price history a whole one, as are a list and the day's
//! average prices; a rune outcome is a fifth of a point, and putting an item or a rune on the
//! bench nothing by itself. There is no cap: sharing is give and take, and a player who gives
//! a lot is never held back. Made-up contributions are the service's business to detect, not
//! a reason to limit everyone.
//!
//! This is the local count. The count that will decide what a player may consult is the
//! service's own, once accounts exist.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Points are counted in tenths.
const ITEM: u64 = 5;
const HISTORY: u64 = 10;
const LIST: u64 = 10;
const RUNE_OUTCOME: u64 = 2;

/// Tenths of a point a reading of this kind is worth when the service gives points for it.
pub fn tenths(kind: &str) -> u64 {
    match kind {
        "lots" => ITEM,
        "cours" => HISTORY,
        "liste" | "prix" => LIST,
        "clic" => RUNE_OUTCOME,
        _ => 0,
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tally {
    tenths: u64,
    /// How earlier releases counted; read once and turned into tenths.
    #[serde(skip_serializing)]
    fifths: u64,
    #[serde(skip)]
    file: Option<PathBuf>,
}

impl Tally {
    pub fn load(file: Option<PathBuf>) -> Self {
        let mut tally: Tally =
            file.as_ref().and_then(|file| fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        tally.tenths += std::mem::take(&mut tally.fifths) * 2;
        tally.file = file;
        tally
    }

    /// Tenths of a point earned so far.
    pub fn tenths(&self) -> u64 {
        self.tenths
    }

    /// Credits what the service has just kept, by kind of reading.
    pub fn credit(&mut self, kept: &HashMap<String, u64>) {
        for (kind, count) in kept {
            self.tenths += tenths(kind) * count;
        }
        if let Some(file) = &self.file {
            if let Some(folder) = file.parent() {
                let _ = fs::create_dir_all(folder);
            }
            if let Ok(text) = serde_json::to_string(self) {
                let _ = fs::write(file, text);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(pairs: &[(&str, u64)]) -> HashMap<String, u64> {
        pairs.iter().map(|(kind, count)| ((*kind).to_owned(), *count)).collect()
    }

    #[test]
    fn an_item_is_half_a_point_its_history_one_and_five_rune_outcomes_one() {
        let mut tally = Tally::default();
        tally.credit(&kept(&[("lots", 3), ("cours", 2), ("clic", 9), ("atelier", 10)]));
        assert_eq!(tally.tenths(), 15 + 20 + 18); // benches nothing
        tally.credit(&kept(&[("clic", 1)]));
        assert_eq!(tally.tenths(), 55);
    }

    #[test]
    fn what_an_earlier_release_counted_is_kept() {
        let file = std::env::temp_dir().join(format!("tally-old-{}.json", std::process::id()));
        fs::write(&file, r#"{"fifths": 33}"#).expect("written");
        let mut tally = Tally::load(Some(file.clone()));
        assert_eq!(tally.tenths(), 66);
        tally.credit(&kept(&[("lots", 1)]));
        assert_eq!(Tally::load(Some(file.clone())).tenths(), 71);
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn a_player_who_gives_a_lot_is_never_held_back() {
        let mut tally = Tally::default();
        tally.credit(&kept(&[("clic", 5_000), ("lots", 2_000)]));
        assert_eq!(tally.tenths(), 20_000);
    }

    #[test]
    fn the_count_survives_a_restart() {
        let file = std::env::temp_dir().join(format!("tally-test-{}.json", std::process::id()));
        let _ = fs::remove_file(&file);
        let mut tally = Tally::load(Some(file.clone()));
        tally.credit(&kept(&[("lots", 7)]));
        assert_eq!(Tally::load(Some(file.clone())).tenths(), 35);
        let _ = fs::remove_file(&file);
    }
}
