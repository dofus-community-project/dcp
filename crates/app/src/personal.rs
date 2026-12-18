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
//! messages is numbers: items, quantities, prices, rolls, kamas; and the time of a sale, as the
//! game writes it. Never a name, a place or a word of the game's chat.
//!
//! Notes wait in a file of their own. They only leave once the service has said which kinds it
//! takes, with the player's access, and are removed once it has confirmed them. A service
//! that does not know them yet is asked again an hour later: nothing is sent to it meanwhile,
//! and nothing is shown as an error. Turning a tool off drops what was waiting for it.
//!
//! Each note carries the mark of the character it is about (`Sources`), and the version of the
//! game when it is known. A note heard before the game has said which character was chosen
//! waits for it (`Stamp`); a mark is kept for each connection still open, so that the
//! application started again in the middle of a session keeps it (`Connections`).

use std::collections::HashMap;
use std::fs;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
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
/// The detail the game gives when the player opens it (`own_sales`): their last sales, up to a
/// thousand, oldest first, each with its kamas, its item, roll and quantity, and its time. The
/// sales made while away are the newest of them; the others come again in each detail.
pub const SOLD_DETAIL: &str = "perso-ventes-detail";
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
const REPEATED: [&str; 6] = [INVENTORY, BANK, STOCK, SHEET, LISTINGS, SOLD_DETAIL];
/// Notes kept at most while the service does not take them.
const LIMIT: usize = 5_000;
const BATCH: usize = 100;
/// How long the notes of a connection whose character is not known yet are held, in
/// milliseconds of the game's messages, and how many at most (see `Stamp`).
const HELD_FOR: u64 = 30 * 60 * 1000;
const HELD_AT_MOST: usize = 2_000;
/// Once the character is known, how much longer notes wait for the version of the game, in
/// milliseconds: the game shows it a second or two after the choice.
const VERSION_WAIT: u64 = 10 * 1000;
/// A version of the game at most, as the service takes it.
pub const BUILD_LENGTH: usize = 24;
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

/// What the notes of one connection carry, and those it holds until that is known.
///
/// At each login the game tells the character's kamas a moment before it says which character
/// was chosen. A note taken then is held, with those that follow it, until the choice is told:
/// they then all take that character's mark. Once the character is known, notes wait a little
/// longer for the version of the game (`VERSION_WAIT`, see `fights::Fights::version_of`).
/// Nothing held is let go: past `HELD_FOR` or `HELD_AT_MOST`, or when the connection ends
/// first, what is held leaves as it is, under the connection's passing mark, and what follows
/// leaves at once. Held in memory only: what is held when the application closes is lost.
pub struct Stamp {
    /// The character's mark once the game has told it (or a run before kept it, see
    /// `Connections`); until then the connection's passing mark (`Sources::passing`).
    pub source: String,
    /// Whether `source` is a character's.
    pub known: bool,
    /// The version of the game this connection speaks, once known; empty until then.
    pub build: String,
    held: Vec<Note>,
    /// When the first note still held was heard, and when the character was told, in
    /// milliseconds since 1970.
    since: Option<u64>,
    told: Option<u64>,
    /// What was held has left: notes leave as they come.
    flowing: bool,
}

impl Default for Stamp {
    fn default() -> Self {
        Self { source: Sources::passing(), known: false, build: String::new(), held: Vec::new(), since: None, told: None, flowing: false }
    }
}

impl Stamp {
    /// The same connection, for another character: the version stays, nothing else does.
    pub fn next(&self) -> Self {
        Self { build: self.build.clone(), ..Self::default() }
    }

    /// A note of this connection, heard at `at`: queued in `notes` with what tells it, or held.
    pub fn note(&mut self, notes: &Notes, note: Note, at: u64) {
        if self.flowing {
            notes.add(self.stamped(note));
            return;
        }
        self.since.get_or_insert(at);
        // A whole state replaces the one held, as it does the one waiting to be sent.
        if STATES.contains(&note.kind.as_str()) {
            self.held.retain(|known| !(known.server == note.server && known.kind == note.kind));
        }
        self.held.push(note);
        self.tick(notes, at);
    }

    /// The game has said, at `at`, which character this connection plays.
    pub fn chosen(&mut self, notes: &Notes, source: String, at: u64) {
        (self.source, self.known, self.told) = (source, true, Some(at));
        self.tick(notes, at);
    }

    /// The version of the game this connection speaks, now known.
    pub fn version(&mut self, notes: &Notes, build: String, at: u64) {
        self.build = build;
        self.tick(notes, at);
    }

    /// Time passes on this connection: what was held leaves once it is known, or past its bound.
    pub fn tick(&mut self, notes: &Notes, at: u64) {
        let known = self.known && (!self.build.is_empty() || self.told.is_some_and(|told| at >= told + VERSION_WAIT));
        let bound = self.since.is_some_and(|since| at >= since + HELD_FOR) || self.held.len() >= HELD_AT_MOST;
        if !self.flowing && (known || bound) {
            self.end(notes);
        }
    }

    /// The connection has ended, or plays another character: what is held leaves as it is.
    pub fn end(&mut self, notes: &Notes) {
        for note in std::mem::take(&mut self.held) {
            notes.add(self.stamped(note));
        }
        (self.flowing, self.since) = (true, None);
    }

    #[cfg(test)]
    pub fn holds(&self) -> usize {
        self.held.len()
    }

    fn stamped(&self, note: Note) -> Note {
        Note { build: self.build.clone(), ..note.from_source(&self.source) }
    }
}

/// Which character each connection of the game still open plays, kept in the data folder
/// (`connections.json`) so that the application, started again while the game is connected,
/// keeps the character's mark instead of taking a passing one for the rest of the session.
///
/// A connection is told by the address of its game server, the port it leaves from and the
/// program that holds it, as Windows lists them (see `owners`). It is forgotten as soon as
/// Windows lists it no more. A program that started after its mark was kept is another one,
/// to which Windows has given the number and the port again: its mark is not taken.
pub struct Connections {
    file: Option<PathBuf>,
    kept: Vec<Kept>,
}

/// One connection, and what it plays.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub server: Ipv4Addr,
    pub port: u16,
    pub program: u32,
    pub source: String,
    #[serde(default)]
    pub build: String,
    /// When the character was told, in milliseconds since 1970.
    pub since: u64,
}

impl Connections {
    /// Reads what a previous run kept in `file`.
    pub fn open(file: Option<PathBuf>) -> Self {
        let kept: Vec<Kept> = file.as_ref().and_then(|file| fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        let sound = |kept: &Kept| kept.source.starts_with("c-") && kept.source.len() <= 32 && kept.source.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && kept.build.len() <= BUILD_LENGTH;
        Self { kept: kept.into_iter().filter(sound).collect(), file }
    }

    /// What the connection played before the application was started again. `started` asks
    /// when the program that holds it started, in milliseconds since 1970, as Windows tells:
    /// only asked when something was kept for this connection, and when Windows does not
    /// tell, nothing is taken.
    pub fn resume(&self, server: Ipv4Addr, port: u16, program: u32, started: impl FnOnce() -> Option<u64>) -> Option<Kept> {
        let kept = self.kept.iter().find(|kept| (kept.server, kept.port, kept.program) == (server, port, program))?;
        (started()? <= kept.since).then(|| kept.clone())
    }

    /// What a connection plays, now told.
    pub fn keep(&mut self, connection: Kept) {
        if self.kept.contains(&connection) {
            return;
        }
        self.kept.retain(|kept| (kept.server, kept.port) != (connection.server, connection.port));
        self.kept.push(connection);
        self.save();
    }

    /// Forgets the connections Windows lists no more. `listed`: the game's connections Windows
    /// lists, as (game server, port, program).
    pub fn settle(&mut self, listed: &[(Ipv4Addr, u16, u32)]) {
        let before = self.kept.len();
        self.kept.retain(|kept| listed.contains(&(kept.server, kept.port, kept.program)));
        if self.kept.len() != before {
            self.save();
        }
    }

    #[cfg(test)]
    pub fn all(&self) -> &[Kept] {
        &self.kept
    }

    fn save(&self) {
        let Some(file) = &self.file else {
            return;
        };
        if let Some(folder) = file.parent() {
            let _ = fs::create_dir_all(folder);
        }
        if let Ok(text) = serde_json::to_string(&self.kept) {
            let _ = fs::write(file, text);
        }
    }
}

/// Where the connections still open are kept on this machine.
pub fn connections_file() -> Option<PathBuf> {
    Some(crate::settings::folder()?.join("connections.json"))
}

/// Notes waiting to be sent.
#[derive(Clone)]
pub struct Notes {
    waiting: Arc<Mutex<Vec<Note>>>,
    /// What was last noted of each repeated kind, by (server, kind, character). Only the last
    /// content counts: kamas that go from one amount to another and back are noted each time.
    latest: Arc<Mutex<HashMap<(u32, String, Option<String>), String>>>,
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
            if latest.insert((note.server, note.kind.clone(), note.source.clone()), said.clone()) == Some(said) {
                return;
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
        notes.add(Note::new(290, 3500, INVENTORY, 2, "abc", &[1, 2])); // back as it was: a state of its own
        notes.add(Note::new(291, 3000, INVENTORY, 2, "abc", &[1, 2])); // another server: another stock
        notes.add(Note::new(290, 4000, PURCHASE, 2438, "luc", &[7]));
        notes.add(Note::new(290, 5000, PURCHASE, 2438, "luc", &[7])); // the same thing bought twice
        notes.add(Note::new(290, 6000, SHEET, 0, "kwb", &[9]));
        notes.add(Note::new(290, 7000, SHEET, 0, "kwb", &[9]));
        let waiting = notes.all();
        let kinds: Vec<(u32, &str, u64)> = waiting.iter().map(|note| (note.server, note.kind.as_str(), note.reference)).collect();
        assert_eq!(kinds, vec![(290, INVENTORY, 2), (291, INVENTORY, 2), (290, PURCHASE, 2438), (290, PURCHASE, 2438), (290, SHEET, 0)]);
        assert_eq!(waiting[0].at, 3.5);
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
    fn a_balance_back_to_an_earlier_value_is_noted() {
        let notes = Notes::open(None);
        let mark = Sources::open(None).of(111);
        // 4 578 500 kamas, then 4 578 356, then 4 578 500 again: three readings, three notes.
        for (at, kamas) in [(1000, 1u8), (2000, 1), (3000, 2), (4000, 1), (5000, 1)] {
            notes.add(Note::new(290, at, SHEET, 0, "kwb", &[26, 2, 24, kamas]).from_source(&mark));
        }
        let kept: Vec<(f64, u8)> = notes.all().iter().map(|note| (note.at, base64::Engine::decode(&base64::engine::general_purpose::STANDARD, &note.body).unwrap()[3])).collect();
        assert_eq!(kept, vec![(1.0, 1), (3.0, 2), (4.0, 1)]);
        // Each thing is compared with its own last content only: another character's, another kind's
        // or another server's say nothing of it.
        notes.add(Note::new(290, 6000, SHEET, 0, "kwb", &[26, 2, 24, 1]).from_source(&Sources::open(None).of(222)));
        notes.add(Note::new(291, 6000, SHEET, 0, "kwb", &[26, 2, 24, 1]).from_source(&mark));
        notes.add(Note::new(290, 6000, BANK, 0, "ivv", &[26, 2, 24, 1]).from_source(&mark));
        assert_eq!(notes.all().len(), 6);
    }

    /// A note as the game's message would give it, its body telling it from the others.
    fn heard(at: u64, kind: &str, what: u8) -> Note {
        Note::new(290, at, kind, 0, "abc", &[8, what])
    }

    #[test]
    fn a_reading_before_the_choice_takes_the_chosen_characters_mark() {
        let (notes, sources) = (Notes::open(None), Sources::open(None));
        let mut stamp = Stamp::default();
        let passing = stamp.source.clone();
        // At login: the kamas, then 40 ms later the character chosen, then the inventory.
        stamp.note(&notes, heard(1_000_000, SHEET, 1), 1_000_000);
        assert!(notes.all().is_empty() && stamp.holds() == 1);
        stamp.chosen(&notes, sources.of(111), 1_000_040);
        stamp.note(&notes, heard(1_000_150, INVENTORY, 2), 1_000_150);
        // Still held, for the version of the game, which comes a second or two later.
        assert!(notes.all().is_empty() && stamp.holds() == 2);
        stamp.version(&notes, "3.8.4.9".to_owned(), 1_001_600);
        let waiting = notes.all();
        assert_eq!(waiting.iter().map(|note| (note.kind.as_str(), note.source.clone().unwrap(), note.build.as_str())).collect::<Vec<_>>(), vec![(SHEET, sources.of(111), "3.8.4.9"), (INVENTORY, sources.of(111), "3.8.4.9")]);
        assert!(waiting.iter().all(|note| note.source.as_deref() != Some(passing.as_str())));
        // The same note as the service works it out: its mark is part of what makes it one.
        assert_eq!(waiting[0], Note { build: "3.8.4.9".to_owned(), ..heard(1_000_000, SHEET, 1).from_source(&sources.of(111)) });
        // What follows leaves at once.
        stamp.note(&notes, heard(1_002_000, PURCHASE, 3), 1_002_000);
        assert_eq!(notes.all().len(), 3);

        // A version the site does not name yet: ten seconds after the choice, notes leave without it.
        let notes = Notes::open(None);
        let mut stamp = Stamp::default();
        stamp.note(&notes, heard(2_000_000, SHEET, 1), 2_000_000);
        stamp.chosen(&notes, sources.of(222), 2_000_040);
        stamp.tick(&notes, 2_009_000);
        assert!(notes.all().is_empty());
        stamp.tick(&notes, 2_010_040);
        assert_eq!(notes.all().iter().map(|note| (note.source.clone().unwrap(), note.build.clone())).collect::<Vec<_>>(), vec![(sources.of(222), String::new())]);
    }

    #[test]
    fn held_notes_past_the_bound_leave_as_unknown() {
        let notes = Notes::open(None);
        // The application started while the character was already chosen: nothing says which.
        let mut stamp = Stamp::default();
        let passing = stamp.source.clone();
        assert!(passing.starts_with("t-"));
        stamp.note(&notes, heard(0, SHEET, 1), 0);
        stamp.note(&notes, heard(60_000, PURCHASE, 2), 60_000);
        stamp.tick(&notes, HELD_FOR - 1);
        assert!(notes.all().is_empty());
        // Half an hour later, nothing has come: what was held leaves as it is, and what follows at once.
        stamp.tick(&notes, HELD_FOR);
        stamp.note(&notes, heard(HELD_FOR + 1, PURCHASE, 3), HELD_FOR + 1);
        assert_eq!(notes.all().len(), 3);
        assert!(notes.all().iter().all(|note| note.source.as_deref() == Some(passing.as_str()) && note.build.is_empty()));

        // Two thousand notes held: they leave without waiting for the half hour.
        let notes = Notes::open(None);
        let mut stamp = Stamp::default();
        for at in 0..HELD_AT_MOST as u64 {
            stamp.note(&notes, Note::new(290, at, PURCHASE, at, "luc", &[8, 1]), at);
        }
        assert_eq!((notes.all().len(), stamp.holds()), (HELD_AT_MOST, 0));
        // A whole state replaces the one held, as it replaces the one waiting to be sent.
        let notes = Notes::open(None);
        let mut stamp = Stamp::default();
        stamp.note(&notes, heard(0, INVENTORY, 1), 0);
        stamp.note(&notes, heard(1, INVENTORY, 2), 1);
        assert_eq!(stamp.holds(), 1);
        // The connection ends before any character is told: nothing held is lost.
        stamp.note(&notes, heard(2, SALE, 3), 2);
        stamp.end(&notes);
        assert_eq!(notes.all().iter().map(|note| note.kind.as_str()).collect::<Vec<_>>(), vec![INVENTORY, SALE]);
    }

    #[test]
    fn a_restart_keeps_the_mark_of_a_connection_still_open_and_not_of_a_port_given_again() {
        let file = std::env::temp_dir().join(format!("connections-test-{}.json", std::process::id()));
        let _ = fs::remove_file(&file);
        let server: Ipv4Addr = [10, 0, 0, 1].into();
        let mark = Sources::open(None).of(111);
        let mut connections = Connections::open(Some(file.clone()));
        // The game started at 1 000, its character was told at 5 000.
        connections.keep(Kept { server, port: 50_001, program: 4_000, source: mark.clone(), build: "3.8.4.9".to_owned(), since: 5_000 });
        connections.keep(Kept { server, port: 50_002, program: 4_004, source: Sources::open(None).of(222), build: String::new(), since: 5_000 });
        // The application is started again: the same connection, the same program, its mark.
        let again = Connections::open(Some(file.clone()));
        let kept = again.resume(server, 50_001, 4_000, || Some(1_000)).expect("kept");
        assert_eq!((kept.source.as_str(), kept.build.as_str()), (mark.as_str(), "3.8.4.9"));
        // Another port, another program or another server: nothing.
        assert!(again.resume(server, 50_003, 4_000, || Some(1_000)).is_none() && again.resume(server, 50_001, 4_008, || Some(1_000)).is_none() && again.resume([10, 0, 0, 2].into(), 50_001, 4_000, || Some(1_000)).is_none());
        // The same port and program number, but a program started after the mark was kept: Windows
        // gave them again to another game. Nor is anything taken when Windows does not tell.
        assert!(again.resume(server, 50_001, 4_000, || Some(6_000)).is_none() && again.resume(server, 50_001, 4_000, || None).is_none());
        // A connection Windows lists no more is forgotten, on disk too.
        let mut again = again;
        again.settle(&[(server, 50_001, 4_000)]);
        assert_eq!(Connections::open(Some(file.clone())).all().iter().map(|kept| kept.port).collect::<Vec<_>>(), vec![50_001]);
        again.settle(&[]);
        assert!(Connections::open(Some(file.clone())).all().is_empty());
        // What is not a character's mark is not taken from the file.
        fs::write(&file, r#"[{"server":"10.0.0.1","port":1,"program":2,"source":"t-0011","since":3},{"server":"10.0.0.1","port":1,"program":2,"source":"c-00 11","since":3}]"#).unwrap();
        assert!(Connections::open(Some(file.clone())).all().is_empty());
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
    fn the_same_detail_of_sales_opened_again_is_noted_once() {
        let notes = Notes::open(None);
        let mark = Sources::open(None).of(111);
        // The detail opened, opened again with nothing sold in between, then after a sale: the
        // last one holds the sales of the first, which stays waiting all the same.
        notes.add(Note::new(290, 1000, SOLD_DETAIL, 2, "ldm", &[10, 2, 8, 1, 10, 2, 8, 2]).from_source(&mark));
        notes.add(Note::new(290, 9000, SOLD_DETAIL, 2, "ldm", &[10, 2, 8, 1, 10, 2, 8, 2]).from_source(&mark));
        notes.add(Note::new(290, 20000, SOLD_DETAIL, 3, "ldm", &[10, 2, 8, 1, 10, 2, 8, 2, 10, 2, 8, 3]).from_source(&mark));
        assert_eq!(notes.all().iter().map(|note| (note.at, note.reference)).collect::<Vec<_>>(), vec![(1.0, 2), (20.0, 3)]);
        // Another character's detail is theirs, even when it says the same.
        notes.add(Note::new(290, 21000, SOLD_DETAIL, 2, "ldm", &[10, 2, 8, 1, 10, 2, 8, 2]).from_source(&Sources::open(None).of(222)));
        assert_eq!(notes.all().len(), 3);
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
