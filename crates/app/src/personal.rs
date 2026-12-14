//! What the player's own tools on the site need: their purchases, sales, listings, stock,
//! kamas and runes played.
//!
//! This is another matter than sharing prices. A note is about the player alone: it goes to
//! their account and nowhere else, earns nothing, and is only taken when one of the tools they
//! switched on needs it (see `Settings::keeps`).
//!
//! A note is a message of the game as the game sent it, reduced to the fields the definitions
//! name (`protocol::Definitions::described`), with its own time and game server. Nothing is
//! worked out here: no total, no margin, no reading of what the message means beyond its
//! kind. The service keeps the message and derives from it, so that a definition or a formula
//! found wrong later can be put right from what was kept. What the definitions name in these
//! messages is numbers: items, quantities, prices, rolls, kamas. Never a name, a place or a
//! word of the game's chat.
//!
//! Notes wait in a file of their own. They only leave once the service has said which kinds it
//! takes, with the player's access, and are removed once it has confirmed them. A service
//! that does not know them yet is asked again an hour later: nothing is sent to it meanwhile,
//! and nothing is shown as an error. Turning a tool off drops what was waiting for it.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha1::{Digest, Sha1};

use crate::contribute::Reading as Note;
use crate::journal::Journal;
use crate::settings::Shared;

/// The game's words for something bought at the marketplace (message `purchase_notice`).
pub const PURCHASE: &str = "perso-achat";
/// The game's words for a sale paid to the bank (`sale_notice`).
pub const SALE: &str = "perso-vente";
/// What sold while the player was away, told at login: an amount for each sale, and nothing
/// about which item it was (`offline_sales`).
pub const SOLD_AWAY: &str = "perso-ventes-absence";
/// The player's listings as the marketplace gives them (`own_listings`), then each one put
/// up (`listing_added`), repriced (`listing_changed`) or gone (`listing_removed`).
pub const LISTINGS: &str = "perso-annonces";
pub const LISTED: &str = "perso-annonce-posee";
pub const REPRICED: &str = "perso-annonce-changee";
pub const UNLISTED: &str = "perso-annonce-retiree";
/// A whole stock with its kamas (`inventory`): the character's, the bank's, or one that
/// could not be told to be either. The message is the same; only the kind differs.
pub const INVENTORY: &str = "perso-inventaire";
pub const BANK: &str = "perso-banque";
pub const STOCK: &str = "perso-stock";
/// The character's sheet, of which the definitions name the kamas alone (`character_sheet`).
pub const SHEET: &str = "perso-fiche";
/// What is put on the rune workshop (`workshop_placed`) and each rune's outcome (`forge_result`).
pub const BENCH: &str = "perso-atelier";
pub const RUNE: &str = "perso-rune";

/// Kinds that are a whole state and weigh a lot: a newer one replaces the one still waiting.
const STATES: [&str; 3] = [INVENTORY, BANK, STOCK];
/// Kinds the game repeats as they are: the same content again is not a new note.
const REPEATED: [&str; 5] = [INVENTORY, BANK, STOCK, SHEET, LISTINGS];
/// Notes kept at most while the service does not take them.
const LIMIT: usize = 5_000;
const BATCH: usize = 100;
/// How many of the last contents of a repeated kind are remembered.
const REMEMBERED: usize = 4;
const LOOK_EVERY: Duration = Duration::from_secs(15);
/// How long before the service is asked again what it takes: after it answered, after it
/// could not be reached, and after it said it does not know these notes.
const ASK_AGAIN: Duration = Duration::from_secs(6 * 3600);
const ASK_AGAIN_UNREACHED: Duration = Duration::from_secs(600);
const ASK_AGAIN_UNKNOWN: Duration = Duration::from_secs(3600);

/// Tells the notes of one character from those of another without saying who either is.
///
/// The game names each character by a number. That number never leaves this machine: what a
/// note carries is the start of a digest of it mixed with a secret drawn at random here once
/// and kept in the data folder. The same character gives the same mark on this machine, from
/// one day to the next; on another machine, or without the secret, the mark says nothing and
/// cannot be matched to anything.
pub struct Sources {
    salt: Vec<u8>,
}

impl Sources {
    /// Reads the secret kept in `file`, drawing and keeping one the first time.
    pub fn open(file: Option<PathBuf>) -> Self {
        let kept = file.as_ref().and_then(|file| fs::read(file).ok()).filter(|salt| salt.len() >= 32);
        let salt = kept.unwrap_or_else(|| {
            let salt = random(32);
            if let Some(file) = &file {
                if let Some(folder) = file.parent() {
                    let _ = fs::create_dir_all(folder);
                }
                let _ = fs::write(file, &salt);
            }
            salt
        });
        Self { salt }
    }

    /// The mark of the character the game numbers `identifier`.
    pub fn of(&self, identifier: u64) -> String {
        let mut digest = Sha1::new();
        digest.update(&self.salt);
        digest.update(identifier.to_le_bytes());
        format!("c-{}", digest.finalize().iter().take(8).map(|byte| format!("{byte:02x}")).collect::<String>())
    }

    /// A mark for a connection whose character is not known (the application was started
    /// after the character was chosen): it tells this connection from the others for as long
    /// as it lasts, and says by its first letter that it will not be the same next time.
    pub fn passing() -> String {
        format!("t-{}", random(8).iter().map(|byte| format!("{byte:02x}")).collect::<String>())
    }
}

/// Bytes drawn at random by the system: each hasher the standard library makes is keyed anew.
fn random(count: usize) -> Vec<u8> {
    use std::hash::{BuildHasher, Hasher};
    let mut out = Vec::with_capacity(count + 8);
    while out.len() < count {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_usize(out.len());
        out.extend_from_slice(&hasher.finish().to_le_bytes());
    }
    out.truncate(count);
    out
}

/// Notes waiting to be sent.
#[derive(Clone)]
pub struct Notes {
    waiting: Arc<Mutex<Vec<Note>>>,
    /// What was lately noted of each repeated kind, by (server, kind): the last few contents
    /// are remembered, not the last one only, since the game gives the inventory in two
    /// forms, by turns.
    latest: Arc<Mutex<HashMap<(u32, String, Option<String>), Vec<String>>>>,
    file: Option<PathBuf>,
}

impl Notes {
    /// Opens the notes kept in `file`, with whatever was left from the previous run.
    pub fn open(file: Option<PathBuf>) -> Self {
        let waiting = file
            .as_ref()
            .and_then(|file| fs::read_to_string(file).ok())
            .map(|text| text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect())
            .unwrap_or_default();
        Self { waiting: Arc::new(Mutex::new(waiting)), latest: Arc::default(), file }
    }

    pub fn add(&self, note: Note) {
        if REPEATED.contains(&note.kind.as_str()) {
            let said: String = Sha1::digest(note.body.as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect();
            let mut latest = self.latest.lock().expect("notes");
            let lately = latest.entry((note.server, note.kind.clone(), note.source.clone())).or_default();
            if lately.contains(&said) {
                return;
            }
            lately.push(said);
            if lately.len() > REMEMBERED {
                lately.remove(0);
            }
        }
        let mut waiting = self.waiting.lock().expect("notes");
        if STATES.contains(&note.kind.as_str()) {
            waiting.retain(|known| !(known.server == note.server && known.kind == note.kind && known.source == note.source));
        }
        if waiting.iter().any(|known| known.id == note.id) {
            return;
        }
        if waiting.len() >= LIMIT {
            waiting.remove(0);
        }
        waiting.push(note);
        self.save(&waiting);
    }

    /// Drops what is waiting for a tool the player has switched off.
    pub fn keep(&self, wanted: impl Fn(&str) -> bool) {
        let mut waiting = self.waiting.lock().expect("notes");
        let before = waiting.len();
        waiting.retain(|note| wanted(&note.kind));
        if waiting.len() != before {
            self.save(&waiting);
            self.latest.lock().expect("notes").clear();
        }
    }

    #[cfg(test)]
    pub fn all(&self) -> Vec<Note> {
        self.waiting.lock().expect("notes").clone()
    }

    fn next_batch(&self, taken: &[String]) -> Vec<Note> {
        self.waiting.lock().expect("notes").iter().filter(|note| taken.contains(&note.kind)).take(BATCH).cloned().collect()
    }

    fn confirm(&self, sent: &[Note]) {
        let mut waiting = self.waiting.lock().expect("notes");
        waiting.retain(|note| !sent.iter().any(|done| done.id == note.id));
        self.save(&waiting);
    }

    fn save(&self, waiting: &[Note]) {
        let Some(file) = &self.file else {
            return;
        };
        if let Some(folder) = file.parent() {
            let _ = fs::create_dir_all(folder);
        }
        let text: String = waiting.iter().filter_map(|note| serde_json::to_string(note).ok()).map(|line| line + "\n").collect();
        let _ = fs::write(file, text);
    }

    /// Sends what is waiting, for as long as the application runs, to the account the settings
    /// hold at that moment. Everything sent is written to `journal` as it leaves.
    pub fn start_sending(&self, base: String, settings: Shared, journal: Journal) {
        let notes = self.clone();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(30)).user_agent(crate::AGENT).build();
            let address = format!("{}/v1/account/readings", base.trim_end_matches('/'));
            // The kinds the service takes for the account asked with, and when to ask again.
            let mut taken: Vec<String> = Vec::new();
            let mut asked: Option<(String, Instant, Duration)> = None;
            loop {
                std::thread::sleep(LOOK_EVERY);
                let chosen = settings.get();
                notes.keep(|kind| chosen.keeps(kind));
                if chosen.token.is_empty() || notes.waiting.lock().expect("notes").is_empty() {
                    continue; // signed out, or nothing to send: nothing is asked either
                }
                if !asked.as_ref().is_some_and(|(token, at, wait)| *token == chosen.token && at.elapsed() < *wait) {
                    let (kinds, wait) = match agent.get(&address).set("Authorization", &format!("Bearer {}", chosen.token)).call() {
                        Ok(reply) => (accepted(reply.into_string().ok().as_deref()), ASK_AGAIN),
                        Err(error) if crate::account::refused_access(&error) => {
                            settings.expire(&chosen.token);
                            continue;
                        }
                        Err(ureq::Error::Status(..)) => (Vec::new(), ASK_AGAIN_UNKNOWN),
                        Err(ureq::Error::Transport(_)) => (Vec::new(), ASK_AGAIN_UNREACHED),
                    };
                    taken = kinds;
                    asked = Some((chosen.token.clone(), Instant::now(), wait));
                }
                let batch = notes.next_batch(&taken);
                if batch.is_empty() {
                    continue;
                }
                let sent = agent
                    .post(&address)
                    .set("Authorization", &format!("Bearer {}", chosen.token))
                    .set("Content-Type", "application/json")
                    .send_string(&json!({ "readings": batch }).to_string());
                match sent {
                    Ok(_) => {
                        notes.confirm(&batch);
                        journal.noted(&batch);
                    }
                    // Refused: what the service takes is asked again, later. Nothing is lost.
                    Err(error) => {
                        if crate::account::refused_access(&error) {
                            settings.expire(&chosen.token);
                        }
                        taken.clear();
                        let wait = if matches!(error, ureq::Error::Transport(_)) { ASK_AGAIN_UNREACHED } else { ASK_AGAIN_UNKNOWN };
                        asked = Some((chosen.token.clone(), Instant::now(), wait));
                    }
                }
            }
        });
    }
}

/// The kinds of notes the service says it takes: `{"accepts": ["perso-achat", …]}`.
fn accepted(answer: Option<&str>) -> Vec<String> {
    let answer: Option<Value> = answer.and_then(|text| serde_json::from_str(text).ok());
    answer
        .as_ref()
        .and_then(|answer| answer["accepts"].as_array())
        .map(|kinds| kinds.iter().filter_map(|kind| kind.as_str()).filter(|kind| kind.starts_with("perso-")).map(str::to_owned).collect())
        .unwrap_or_default()
}

/// Where the notes are kept on this machine.
pub fn notes_file() -> Option<PathBuf> {
    Some(crate::settings::folder()?.join("personal.jsonl"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    #[test]
    fn a_stock_replaces_the_one_still_waiting_and_an_event_never_does() {
        let file = std::env::temp_dir().join(format!("notes-test-{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&file);
        let notes = Notes::open(Some(file.clone()));
        notes.add(Note::new(290, 1000, INVENTORY, 2, "abc", &[1, 2]));
        notes.add(Note::new(290, 2000, INVENTORY, 2, "abc", &[1, 2])); // the game said it again
        notes.add(Note::new(290, 3000, INVENTORY, 3, "abc", &[1, 2, 3]));
        notes.add(Note::new(290, 3500, INVENTORY, 2, "abc", &[1, 2])); // its other form, by turns
        notes.add(Note::new(291, 3000, INVENTORY, 2, "abc", &[1, 2])); // another server: another stock
        notes.add(Note::new(290, 4000, PURCHASE, 2438, "luc", &[7]));
        notes.add(Note::new(290, 5000, PURCHASE, 2438, "luc", &[7])); // the same thing bought twice
        notes.add(Note::new(290, 6000, SHEET, 0, "kwb", &[9]));
        notes.add(Note::new(290, 7000, SHEET, 0, "kwb", &[9]));
        let waiting = notes.all();
        let kinds: Vec<(u32, &str, u64)> = waiting.iter().map(|note| (note.server, note.kind.as_str(), note.reference)).collect();
        assert_eq!(kinds, vec![(290, INVENTORY, 3), (291, INVENTORY, 2), (290, PURCHASE, 2438), (290, PURCHASE, 2438), (290, SHEET, 0)]);
        // A note is the message as it came, with its own time and server.
        assert_eq!((notes.all()[2].at, notes.all()[2].body.as_str(), notes.all()[2].type_name.as_str()), (4.0, "Bw==", "luc"));
        assert_eq!(Notes::open(Some(file.clone())).all(), notes.all());
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn eight_characters_each_keep_their_own_stock_and_none_is_named() {
        let file = std::env::temp_dir().join(format!("source-test-{}.salt", std::process::id()));
        let _ = fs::remove_file(&file);
        let sources = Sources::open(Some(file.clone()));
        let marks: Vec<String> = (0..8u64).map(|character| sources.of(123_456_789_000 + character)).collect();
        // Told apart, the same from one run to the next, and nothing of the number in them.
        assert_eq!(marks.iter().collect::<std::collections::HashSet<_>>().len(), 8);
        assert_eq!(Sources::open(Some(file.clone())).of(123_456_789_003), marks[3]);
        assert!(marks.iter().all(|mark| mark.len() == 18 && mark.starts_with("c-") && !mark.contains("123456789")));
        assert!(marks.iter().chain([&Sources::passing()]).all(|mark| mark.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')));
        // Another machine has another secret: the same character is not the same mark there.
        assert_ne!(Sources::open(None).of(123_456_789_003), marks[3]);
        assert_ne!(Sources::passing(), Sources::passing());

        let notes = Notes::open(None);
        for (at, mark) in marks.iter().enumerate() {
            // Each character's inventory, then the same again, then one changed.
            notes.add(Note::new(290, 1000, INVENTORY, 2, "abc", &[1, 2]).from_source(mark));
            notes.add(Note::new(290, 2000, INVENTORY, 2, "abc", &[1, 2]).from_source(mark));
            notes.add(Note::new(290, 3000 + at as u64, INVENTORY, 3, "abc", &[1, 2, at as u8]).from_source(mark));
        }
        let waiting = notes.all();
        assert_eq!(waiting.len(), 8);
        assert_eq!(waiting.iter().map(|note| note.source.clone().unwrap()).collect::<std::collections::HashSet<_>>().len(), 8);
        assert!(waiting.iter().all(|note| note.reference == 3));
        // On the wire: a short mark, and no field for it on what is shared.
        let sent = serde_json::to_string(&waiting[0]).unwrap();
        assert!(sent.contains(&format!(r#""source":"{}""#, marks[0])));
        assert!(!serde_json::to_string(&Note::new(290, 1000, "lots", 2438, "abc", &[1])).unwrap().contains("source"));
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn a_tool_switched_off_drops_what_was_waiting_for_it() {
        let notes = Notes::open(None);
        notes.add(Note::new(290, 1000, PURCHASE, 1, "a", &[1]));
        notes.add(Note::new(290, 2000, SHEET, 0, "a", &[2]));
        notes.add(Note::new(290, 3000, RUNE, 1, "a", &[3]));
        notes.add(Note::new(290, 4000, BANK, 1, "a", &[4]));
        let mut settings = Settings { follow_trade: true, follow_forge: true, follow_profit: true, ..Settings::default() };
        notes.keep(|kind| settings.keeps(kind));
        assert_eq!(notes.all().len(), 4);
        settings.follow_profit = false;
        notes.keep(|kind| settings.keeps(kind));
        assert_eq!(notes.all().iter().map(|note| note.kind.as_str()).collect::<Vec<_>>(), vec![PURCHASE, RUNE, BANK]);
        (settings.follow_trade, settings.follow_forge) = (false, false);
        notes.keep(|kind| settings.keeps(kind));
        assert!(notes.all().is_empty());
        // Nothing is taken for a tool that is off, and all of them are off unless turned on.
        assert!(!Settings::default().keeps(PURCHASE) && !Settings::default().keeps(SHEET) && !Settings::default().keeps(RUNE));
    }

    #[test]
    fn only_what_the_service_says_it_takes_is_sent() {
        assert_eq!(accepted(Some(r#"{"accepts": ["perso-achat", "lots", "perso-fiche", 3]}"#)), vec!["perso-achat", "perso-fiche"]);
        assert!(accepted(Some("not json")).is_empty() && accepted(Some("{}")).is_empty() && accepted(None).is_empty());
        let notes = Notes::open(None);
        notes.add(Note::new(290, 1000, PURCHASE, 1, "a", &[1]));
        notes.add(Note::new(290, 2000, RUNE, 1, "a", &[2]));
        assert!(notes.next_batch(&[]).is_empty());
        assert_eq!(notes.next_batch(&[RUNE.to_owned()]).len(), 1);
    }
}
