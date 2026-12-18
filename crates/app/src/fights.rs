//! The player's fights, sent to their account on the site to be watched again.
//!
//! With the switch "Mes combats" on and an account signed in, each fight that ends is sent by
//! itself to the player's account, where it arrives private. Nothing of it is shown here: the
//! site is where a fight is watched, kept, named and shared.
//!
//! What is kept, and nothing else:
//!
//! - during a fight, from the message that opens it to the one that closes it, the messages
//!   whose type the site lists (`/v1/software`, asked by `update`). Their type names change at
//!   each update of the game, which is why they come from the site and are not written here.
//!   They are kept whole, as the game wrote them: the site is what reads them;
//! - inside a dungeon, between its fights, the two messages of each change of map: the map the
//!   player arrives on and the clock of the game server. That is what lets the site take a
//!   whole dungeon as one entry and time it. The site says which maps are inside a dungeon
//!   (`/v1/dungeons/maps`);
//! - outside dungeons, the last map arrived on, in memory only and replaced by the next: it is
//!   the map a dungeon is entered from, should the next one be inside a dungeon. It is never
//!   written to disk, and never sent otherwise.
//!
//! Just after an update of the game, the site does not list the new names yet: it learns them
//! from the first fights it is sent. A fight is then recognised by the shape of its opening and
//! closing messages, and a change of map by the shape of the clock that follows it (see
//! `shapes`). Every message of such a fight is held, but only what the game says during fights
//! alone leaves (`shapes::sendable`), marked as of a version the site does not read yet. The
//! site keeps it and shows it once it has learnt the version. The names of the changes of map
//! are learnt the same way, from a first dungeon.
//!
//! A passage through a dungeon runs from the map before its first map to the first map outside
//! it, with the clock that follows. It is also closed where it stands when it reaches a bound
//! (`PASSAGE_LASTS`, `PASSAGE_FRAMES`, `PASSAGE_BYTES`) or when its connection has said nothing
//! for `SILENT`. Closed with at least one whole fight it is sent in one piece; without any it
//! is dropped. Should the site not know the dungeon, its fights are sent one by one.
//!
//! A fight whose end never comes (a start after a start, a connection that went silent, the
//! application closed) is dropped. Inside a passage its opening message alone stays, so that
//! the site knows the passage was cut.
//!
//! What is closed waits in a folder of the data directory, one file each, until the site has
//! taken it: at most `WAITING_AT_MOST` of them and `WAITING_BYTES`, the oldest dropped first.
//!
//! Signed out, nothing is recorded; what was waiting keeps waiting for the next sign-in. With
//! the switch off nothing is recorded, and what was waiting is forgotten.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use reader::wire;
use serde::{Deserialize, Serialize};

use crate::journal::Journal;
use crate::settings::Shared;
use crate::shapes;

/// One message at most, as the site takes it (400 000 signs once encoded).
const BODY_BYTES: usize = 300_000;
/// A type name at most, as the site takes it.
const TYPE_LENGTH: usize = 12;
/// A fight at most: far beyond the longest there is. One that goes over is dropped.
const FIGHT_FRAMES: usize = 20_000;
const FIGHT_BYTES: usize = 4 * 1024 * 1024;
/// A passage through a dungeon at most: the site takes 60 000 messages in one piece.
const PASSAGE_FRAMES: usize = 50_000;
const PASSAGE_BYTES: usize = 6 * 1024 * 1024;
/// How long a passage may stay open, in milliseconds: three hours.
const PASSAGE_LASTS: u64 = 3 * 3600 * 1000;
/// A connection that has said nothing for this long, in milliseconds, has ended.
const SILENT: u64 = 120 * 1000;
/// What waits to be sent, at most.
const WAITING_AT_MOST: usize = 20;
const WAITING_BYTES: u64 = 24 * 1024 * 1024;
/// Maps the site may list as inside a dungeon, at most.
const MAPS_AT_MOST: usize = 100_000;

const LOOK_EVERY: Duration = Duration::from_secs(5);
/// The pause between two fights sent one after the other.
const BETWEEN: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 2 });
/// After a failure (no network, a site that is unwell or asks to slow down) the next try
/// waits this long, then twice as long each time, up to the longest wait.
const FIRST_WAIT: Duration = Duration::from_secs(30);
const LONGEST_WAIT: Duration = Duration::from_secs(3600);
/// When a fight the site cannot take yet is offered again.
const LATER: Duration = Duration::from_secs(3600);
/// How often the maps of the dungeons are asked for, and how soon again after a failure.
const MAPS_EVERY: Duration = Duration::from_secs(3600);
const MAPS_AGAIN: Duration = Duration::from_secs(300);

/// The names the messages of a fight carry in one version of the game.
#[derive(Debug, Clone, PartialEq)]
struct Table {
    game: String,
    start: String,
    end: String,
    /// The two messages of a change of map, when the site names them.
    place: Option<String>,
    clock: Option<String>,
    types: HashSet<String>,
}

/// The tables the site gives, the newest version of the game first. One that names no start
/// or no end, or that is not written as expected, is left out.
fn tables(told: &serde_json::Value) -> Vec<Arc<Table>> {
    let numbers = |game: &str| game.split('.').map(|part| part.parse().unwrap_or(0)).collect::<Vec<u64>>();
    let mut read: Vec<Arc<Table>> = told
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(game, table)| {
            let types: HashSet<String> = table["types"].as_array()?.iter().filter_map(|name| name.as_str()).filter(|name| !name.is_empty() && name.len() <= TYPE_LENGTH).map(str::to_owned).collect();
            let named = |what: &str| table[what].as_str().filter(|name| types.contains(*name)).map(str::to_owned);
            Some(Arc::new(Table { game: game.clone(), start: named("start")?, end: named("end")?, place: named("place"), clock: named("clock"), types }))
        })
        .collect();
    read.sort_by(|one, other| numbers(&other.game).cmp(&numbers(&one.game)));
    read
}

/// What the site has said: the messages of a fight, and the maps that are inside a dungeon.
#[derive(Default)]
struct Known {
    tables: Vec<Arc<Table>>,
    /// Map → dungeon.
    maps: HashMap<u64, u64>,
}

/// One message kept, as it came.
#[derive(Debug, Clone, PartialEq)]
struct Frame {
    /// When it was heard, in milliseconds since 1970.
    at: u64,
    kind: String,
    body: Vec<u8>,
}

/// One message as it is sent: seconds, type name, body in base64.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Sent {
    t: f64,
    #[serde(rename = "type")]
    kind: String,
    body: String,
}

/// A fight, or a whole passage through a dungeon, closed and waiting to be sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    /// A passage through a dungeon, sent in one piece.
    run: bool,
    /// When it was closed, in milliseconds since 1970.
    at: u64,
    /// The game server it was played on, sent with it and named in the journal; 0 when it
    /// was not recognised.
    server: u32,
    /// The names of the messages that open and close a fight in these frames.
    start: String,
    end: String,
    /// How many whole fights it holds.
    fights: u32,
    frames: Vec<Sent>,
    /// Recognised by its shape: the site does not read this version of the game yet, or (a
    /// passage) does not name its changes of map yet.
    #[serde(default)]
    unread: bool,
    /// Every message of its fights is still held: what may leave of them is decided when it
    /// leaves (`shapes::sendable`).
    #[serde(default)]
    whole: bool,
    /// The names of the two messages of a change of map, recognised by their shape.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    place: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    clock: Option<String>,
}

/// A message of an entry, its body decoded, as `shapes::sendable` looks at it.
struct Decoded(String, Vec<u8>);

impl shapes::Held for Decoded {
    fn kind(&self) -> &str {
        &self.0
    }

    fn body(&self) -> &[u8] {
        &self.1
    }
}

impl Entry {
    fn of(run: bool, at: u64, server: u32, table: &Table, fights: u32, frames: &[Frame]) -> Self {
        let frames = frames.iter().map(|frame| Sent { t: frame.at as f64 / 1000.0, kind: frame.kind.clone(), body: base64::engine::general_purpose::STANDARD.encode(&frame.body) }).collect();
        let unread = table.game.is_empty();
        Self { run, at, server, start: table.start.clone(), end: table.end.clone(), fights, frames, unread, whole: unread, place: None, clock: None }
    }

    /// The whole fights of a passage, each as an entry of its own.
    fn apart(&self) -> Vec<Entry> {
        let mut found = Vec::new();
        let mut current: Option<Vec<Sent>> = None;
        for frame in &self.frames {
            if frame.kind == self.start {
                current = Some(vec![frame.clone()]);
            } else if let Some(frames) = current.as_mut() {
                frames.push(frame.clone());
                if frame.kind == self.end {
                    found.push(Entry { run: false, fights: 1, frames: current.take().unwrap_or_default(), start: self.start.clone(), end: self.end.clone(), place: None, clock: None, ..*self });
                }
            }
        }
        found
    }

    /// Of a fight held whole, only what the game says during fights alone stays (see `shapes`);
    /// between fights, only the changes of map. `outside`: the type names heard outside fights.
    fn sift(&mut self, outside: &HashSet<String>) {
        if !self.whole {
            return;
        }
        let decode = |frame: &Sent| Decoded(frame.kind.clone(), base64::engine::general_purpose::STANDARD.decode(&frame.body).unwrap_or_default());
        let mut kept = vec![false; self.frames.len()];
        let mut opened: Option<usize> = None;
        for (at, frame) in self.frames.iter().enumerate() {
            if frame.kind == self.start {
                opened = Some(at);
                kept[at] = true; // an opening alone says that a fight was cut
            } else if let (Some(from), true) = (opened, frame.kind == self.end) {
                let fight: Vec<Decoded> = self.frames[from..=at].iter().map(decode).collect();
                for (step, sendable) in shapes::sendable(&fight, outside).into_iter().enumerate() {
                    kept[from + step] = sendable;
                }
                opened = None;
            } else if opened.is_none() {
                kept[at] = Some(&frame.kind) == self.place.as_ref() || Some(&frame.kind) == self.clock.as_ref();
            }
        }
        let mut keep = kept.into_iter();
        self.frames.retain(|_| keep.next().unwrap_or(false));
        self.whole = false;
    }

    /// The site now names this version: only the messages it lists stay, and the changes of map.
    fn named(&mut self, table: &Table) {
        let (place, clock) = (self.place.clone(), self.clock.clone());
        self.frames.retain(|frame| table.types.contains(&frame.kind) || Some(&frame.kind) == place.as_ref() || Some(&frame.kind) == clock.as_ref());
        self.whole = false;
        // A passage whose changes of map the site does not name yet stays to be learnt.
        self.unread = self.run && !(table.place.is_some() && table.clock.is_some());
    }

    /// What is sent: the frames, the game server they were read on when it is known, and
    /// whether the site is yet to learn this version of the game.
    fn told(&self) -> String {
        let mut told = serde_json::json!({ "frames": self.frames });
        if self.server != 0 {
            told["server"] = self.server.into();
        }
        if self.unread {
            told["unread"] = true.into();
        }
        told.to_string()
    }
}

/// A fight being played.
struct Fight {
    frames: Vec<Frame>,
    bytes: usize,
    /// It went over a bound: only its opening message is still held.
    over: bool,
}

impl Fight {
    fn push(&mut self, frame: Frame) {
        if self.over {
            return;
        }
        self.bytes += frame.body.len();
        if frame.body.len() > BODY_BYTES || self.frames.len() >= FIGHT_FRAMES || self.bytes > FIGHT_BYTES {
            self.over = true;
            self.frames.truncate(1);
            return;
        }
        self.frames.push(frame);
    }

    /// A message of a fight recognised by its shape: every one is held, within the same bounds,
    /// except one larger than the site takes, which cannot be of the fight.
    fn hold(&mut self, frame: Frame) {
        if frame.body.len() <= BODY_BYTES {
            self.push(frame);
        }
    }
}

/// A passage through a dungeon being made.
struct Passage {
    dungeon: u64,
    /// When its first message was heard.
    opened: u64,
    frames: Vec<Frame>,
    bytes: usize,
    fights: u32,
}

impl Passage {
    fn push(&mut self, frame: Frame) {
        self.bytes += frame.body.len();
        self.frames.push(frame);
    }

    fn full(&self) -> bool {
        self.frames.len() > PASSAGE_FRAMES || self.bytes > PASSAGE_BYTES
    }

    /// The passage as it is sent, when it holds a whole fight.
    fn closed(self, at: u64, server: u32, table: &Table) -> Option<Entry> {
        (self.fights > 0).then(|| Entry::of(true, at, server, table, self.fights, &self.frames))
    }
}

/// What is followed of one connection of the game.
#[derive(Default)]
struct Recorder {
    /// The version of the game this connection speaks, once a fight has shown it. One the site
    /// does not name yet has no `game`: its names are those this connection has shown.
    table: Option<Arc<Table>>,
    server: u32,
    fight: Option<Fight>,
    passage: Option<Passage>,
    /// The passage just left, waiting for the clock of the map it was left for.
    leaving: Option<Passage>,
    /// The last map arrived on outside any dungeon, and its clock: never more than these two.
    outside: Vec<Frame>,
    /// The clock that follows the last change of map is still to come.
    clock_wanted: bool,
    /// Outside fights, while the changes of map are known by their shape: the last message,
    /// when it has the shape of an arrival on a map. It is one if a clock follows.
    arrival: Option<Frame>,
    /// The names of the two messages of a change of map, once recognised by their shape.
    trip: Option<(String, String)>,
    /// When this connection last said anything.
    heard: u64,
}

/// The map a change of map arrives on.
fn map_of(body: &[u8]) -> Option<u64> {
    wire::fields(body)?.iter().rev().find_map(|(number, value)| match value {
        wire::Value::Varint(map) if *number == 1 => Some(*map),
        _ => None,
    })
}

impl Recorder {
    /// The version of this connection when the site names it.
    fn named(&self) -> Option<&Arc<Table>> {
        self.table.as_ref().filter(|table| !table.game.is_empty())
    }

    /// A message of this connection. What it closes is added to `closed`.
    fn take(&mut self, known: &Known, at: u64, kind: &str, body: &[u8], closed: &mut Vec<Entry>) {
        self.heard = at;
        // The version of the game: the one whose fights this connection opens, and until it
        // has opened one, the newest the site knows.
        let mut table = self.table.clone().or_else(|| known.tables.first().cloned());
        // A version not named yet is left as soon as the site names its fights.
        if !table.as_ref().is_some_and(|table| table.start == kind && !table.game.is_empty()) {
            if let Some(other) = known.tables.iter().find(|table| table.start == kind) {
                // Another version than was thought: nothing followed so far can be trusted.
                *self = Self { server: self.server, heard: at, ..Self::default() };
                table = Some(other.clone());
            } else if self.named().is_none() && self.fight.is_none() && body.len() <= BODY_BYTES && shapes::is_start(body) {
                // The game has been updated: a fight of a version the site does not name yet.
                let end = self.table.as_ref().map(|table| table.end.clone()).unwrap_or_default();
                table = Some(Arc::new(Table { game: String::new(), start: kind.to_owned(), end, place: None, clock: None, types: HashSet::new() }));
            }
        }
        let Some(mut table) = table else {
            return;
        };
        let unread = table.game.is_empty();
        let frame = || Frame { at, kind: kind.to_owned(), body: body.to_vec() };
        if kind == table.start && (!unread || shapes::is_start(body)) {
            self.expire(at, &table, closed);
            self.table = Some(table.clone());
            self.leave(at, &table, closed);
            self.cut();
            self.clock_wanted = false;
            self.arrival = None;
            self.fight = Some(Fight { frames: vec![frame()], bytes: body.len(), over: body.len() > BODY_BYTES });
            return;
        }
        if unread {
            if let Some(fight) = self.fight.as_mut() {
                // Every message of the fight is held: what leaves of it is decided when it leaves.
                fight.hold(frame());
                if shapes::is_end(body) {
                    if table.end != kind {
                        table = Arc::new(Table { end: kind.to_owned(), ..(*table).clone() });
                        self.table = Some(table.clone());
                    }
                    self.ended(at, &table, closed);
                }
                return;
            }
        } else if self.fight.is_some() {
            if !table.types.contains(kind) {
                return;
            }
            self.expire(at, &table, closed);
            // A fight is read without the changes of map.
            if table.place.as_deref() == Some(kind) || table.clock.as_deref() == Some(kind) {
                return;
            }
            let Some(fight) = self.fight.as_mut() else {
                return;
            };
            fight.push(frame());
            if kind == table.end {
                self.ended(at, &table, closed);
            }
            return;
        }
        // Outside fights: the changes of map, by their names when the site gives them for this
        // connection's version (or, before it has opened a fight, for the newest version),
        // otherwise by their shape.
        let named = self.named().or(if self.table.is_none() { known.tables.first() } else { None }).filter(|table| table.place.is_some() && table.clock.is_some()).cloned();
        let (place, mut clock) = named.as_ref().map_or((false, false), |table| (table.place.as_deref() == Some(kind), table.clock.as_deref() == Some(kind)));
        let arrival = self.arrival.take();
        if !place && !clock && self.named().is_none_or(|table| table.place.is_none() || table.clock.is_none()) {
            if body.len() <= BODY_BYTES && shapes::is_place(body) {
                self.arrival = Some(frame());
                return;
            }
            let Some(arrival) = arrival.filter(|_| shapes::is_clock(body, at)) else {
                return;
            };
            self.trip = Some((arrival.kind.clone(), kind.to_owned()));
            self.expire(at, &table, closed);
            if let Some(map) = map_of(&arrival.body) {
                self.arrived(known.maps.get(&map).copied(), arrival, &table, closed);
            }
            clock = true;
        } else if place || clock {
            self.expire(at, &table, closed);
        }
        if !place && !clock {
            return;
        }
        if place {
            if let Some(map) = map_of(body).filter(|_| body.len() <= BODY_BYTES) {
                self.arrived(known.maps.get(&map).copied(), frame(), &table, closed);
            }
        } else if std::mem::take(&mut self.clock_wanted) && body.len() <= BODY_BYTES {
            // The clock goes with the map just arrived on, wherever that map was noted.
            if let Some(passage) = self.passage.as_mut() {
                passage.push(frame());
            } else if self.outside.len() == 1 {
                self.outside.push(frame());
            }
            if let Some(mut left) = self.leaving.take() {
                left.push(frame());
                closed.extend(self.closed(left, at, &table));
            }
        }
    }

    /// A passage that has lasted too long is closed where it stands.
    fn expire(&mut self, at: u64, table: &Table, closed: &mut Vec<Entry>) {
        if self.passage.as_ref().is_some_and(|passage| at.saturating_sub(passage.opened) > PASSAGE_LASTS) {
            self.leave(at, table, closed);
            if let Some(passage) = self.passage.take() {
                closed.extend(self.closed(passage, at, table));
            }
        }
    }

    /// A passage as it is sent, when it holds a whole fight, with the names of its changes of
    /// map when they were recognised by their shape.
    fn closed(&self, passage: Passage, at: u64, table: &Table) -> Option<Entry> {
        let mut entry = passage.closed(at, self.server, table)?;
        let named = self.named().is_some_and(|table| table.place.is_some() && table.clock.is_some());
        if let (false, Some((place, clock))) = (named, &self.trip) {
            (entry.place, entry.clock) = (Some(place.clone()), Some(clock.clone()));
            entry.unread = true;
        }
        Some(entry)
    }

    /// The fight being played has ended.
    fn ended(&mut self, at: u64, table: &Table, closed: &mut Vec<Entry>) {
        let Some(fight) = self.fight.take() else {
            return;
        };
        if fight.over {
            self.fight = Some(fight);
            self.cut();
            return;
        }
        if let Some(passage) = self.passage.as_mut() {
            passage.bytes += fight.bytes;
            passage.frames.extend(fight.frames);
            passage.fights += 1;
            if passage.full() {
                closed.extend(self.passage.take().and_then(|passage| self.closed(passage, at, table)));
            }
        } else {
            closed.push(Entry::of(false, at, self.server, table, 1, &fight.frames));
        }
    }

    /// The player has arrived on a map, inside `dungeon` or outside any.
    fn arrived(&mut self, dungeon: Option<u64>, frame: Frame, table: &Table, closed: &mut Vec<Entry>) {
        let at = frame.at;
        self.leave(at, table, closed);
        self.clock_wanted = true;
        match (self.passage.as_mut(), dungeon) {
            (Some(passage), Some(dungeon)) if passage.dungeon == dungeon => {
                passage.push(frame);
                if passage.full() {
                    closed.extend(self.passage.take().and_then(|passage| self.closed(passage, at, table)));
                }
            }
            (Some(passage), _) => {
                // The first map outside the dungeon closes the passage, once its clock has come.
                passage.push(frame.clone());
                self.leaving = self.passage.take();
                match dungeon {
                    Some(dungeon) => self.passage = Some(Passage { dungeon, opened: at, bytes: frame.body.len(), frames: vec![frame], fights: 0 }),
                    None => self.outside = vec![frame],
                }
            }
            (None, Some(dungeon)) => {
                // The map the dungeon is entered from opens the passage, when it was seen.
                let mut frames = std::mem::take(&mut self.outside);
                frames.push(frame);
                self.passage = Some(Passage { dungeon, opened: frames[0].at, bytes: frames.iter().map(|frame| frame.body.len()).sum(), frames, fights: 0 });
            }
            (None, None) => self.outside = vec![frame],
        }
    }

    /// The passage that was waiting for its last clock is closed without it.
    fn leave(&mut self, at: u64, table: &Table, closed: &mut Vec<Entry>) {
        closed.extend(self.leaving.take().and_then(|left| self.closed(left, at, table)));
    }

    /// The fight being played will never end: it is dropped. Inside a passage its opening
    /// message stays, which tells the site that the passage was cut.
    fn cut(&mut self) {
        if let (Some(mut fight), Some(passage)) = (self.fight.take(), self.passage.as_mut()) {
            fight.frames.truncate(1);
            fight.frames.into_iter().for_each(|start| passage.push(start));
        }
    }

    /// The connection has ended: what it leaves is closed.
    fn finish(mut self, at: u64, closed: &mut Vec<Entry>) {
        let Some(table) = self.table.clone() else {
            return; // no fight was ever opened: there is nothing to send
        };
        self.cut();
        self.leave(at, &table, closed);
        closed.extend(self.passage.take().and_then(|passage| self.closed(passage, at, &table)));
    }
}

/// What waits to be sent: one file each in a folder, named so that they sort by age.
struct Store {
    folder: Option<PathBuf>,
    /// File name and size, the oldest first.
    held: Vec<(String, u64)>,
    next: u64,
}

impl Store {
    fn open(folder: Option<PathBuf>) -> Self {
        let mut held: Vec<(String, u64)> = folder
            .as_ref()
            .and_then(|folder| fs::read_dir(folder).ok())
            .into_iter()
            .flatten()
            .filter_map(|file| {
                let file = file.ok()?;
                let name = file.file_name().into_string().ok().filter(|name| name.ends_with(".json"))?;
                Some((name, file.metadata().ok()?.len()))
            })
            .collect();
        held.sort();
        let next = held.iter().filter_map(|(name, _)| name.trim_end_matches(".json").rsplit('-').next()?.parse::<u64>().ok()).max().map_or(0, |last| last + 1);
        let mut store = Self { folder, held, next };
        store.bound();
        store
    }

    /// Keeps an entry. Without a folder to write to, nothing is kept.
    fn add(&mut self, entry: &Entry) {
        let (Some(folder), Ok(text)) = (&self.folder, serde_json::to_string(entry)) else {
            return;
        };
        let name = format!("{:016}-{:08}.json", entry.at, self.next);
        self.next += 1;
        if fs::create_dir_all(folder).is_ok() && fs::write(folder.join(&name), &text).is_ok() {
            self.held.push((name, text.len() as u64));
            self.held.sort();
            self.bound();
        }
    }

    /// Drops the oldest entries beyond what may wait.
    fn bound(&mut self) {
        while self.held.len() > WAITING_AT_MOST || (self.held.len() > 1 && self.held.iter().map(|(_, bytes)| bytes).sum::<u64>() > WAITING_BYTES) {
            let name = self.held[0].0.clone();
            self.remove(&name);
        }
        if self.held.first().is_some_and(|(_, bytes)| *bytes > WAITING_BYTES) {
            let name = self.held[0].0.clone();
            self.remove(&name);
        }
    }

    fn read(&self, name: &str) -> Option<Entry> {
        serde_json::from_str(&fs::read_to_string(self.folder.as_ref()?.join(name)).ok()?).ok()
    }

    fn remove(&mut self, name: &str) {
        if let Some(folder) = &self.folder {
            let _ = fs::remove_file(folder.join(name));
        }
        self.held.retain(|(held, _)| held != name);
    }

    fn clear(&mut self) {
        for (name, _) in std::mem::take(&mut self.held) {
            if let Some(folder) = &self.folder {
                let _ = fs::remove_file(folder.join(name));
            }
        }
    }
}

/// How the site answered a fight offered to it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Answer {
    Taken,
    /// It cannot read this version of the game yet: the fight waits.
    Unknown,
    /// Incomplete or unreadable: it will never be taken.
    Refused,
    /// The access was refused: the fight waits for the next sign-in.
    SignedOut,
    /// Anything else the site refuses for now (a version of the application it no longer
    /// takes, a site that does not take fights yet): the fight waits.
    NotNow,
    /// No network, a site that is unwell or asks to slow down: everything waits.
    Failed,
}

fn answer(reply: &Result<ureq::Response, ureq::Error>) -> Answer {
    match reply {
        Ok(_) => Answer::Taken,
        Err(ureq::Error::Status(409, _)) => Answer::Unknown,
        Err(ureq::Error::Status(413 | 422, _)) => Answer::Refused,
        Err(ureq::Error::Status(401, _)) => Answer::SignedOut,
        Err(ureq::Error::Status(429 | 500..=599, _)) | Err(ureq::Error::Transport(_)) => Answer::Failed,
        Err(ureq::Error::Status(..)) => Answer::NotNow,
    }
}

struct Inner {
    known: Known,
    recorders: HashMap<(Ipv4Addr, u16), Recorder>,
    store: Store,
    /// The type names heard outside fights since the application started, and how many
    /// messages were: what tells apart what the game says during fights alone (see `shapes`).
    outside: HashSet<String>,
    heard_outside: u64,
    /// When the maps of the dungeons were last asked for, and how long that holds.
    maps_asked: Option<(Instant, Duration)>,
}

#[derive(Clone)]
pub struct Fights {
    inner: Arc<Mutex<Inner>>,
}

impl Fights {
    /// `folder` is where what waits to be sent is kept, with what an earlier run left there.
    pub fn open(folder: Option<PathBuf>) -> Self {
        Self { inner: Arc::new(Mutex::new(Inner { known: Known::default(), recorders: HashMap::new(), store: Store::open(folder), outside: HashSet::new(), heard_outside: 0, maps_asked: None })) }
    }

    /// The site has said which messages make a fight, by version of the game (the `fights`
    /// of `/v1/software`). When it says none, nothing is recorded.
    pub fn learn(&self, told: &serde_json::Value) {
        self.inner.lock().expect("fights").known.tables = tables(told);
    }

    /// The version of the game a connection speaks, from two of its messages heard one just
    /// after the other: when they are the change of map and the clock that follows it in a
    /// version the site names, it is that version. The game sends that pair as soon as the
    /// character arrives on a map, the first one included; two names chosen at random by the
    /// game would not fall on the pair of another version.
    pub fn version_of(&self, first: &str, then: &str) -> Option<String> {
        let inner = self.inner.lock().expect("fights");
        let table = inner.known.tables.iter().find(|table| table.place.as_deref() == Some(first) && table.clock.as_deref() == Some(then))?;
        Some(table.game.clone()).filter(|game| !game.is_empty() && game.len() <= crate::personal::BUILD_LENGTH && game.chars().all(|c| c.is_ascii_graphic()))
    }

    /// The site has said which maps are inside a dungeon: `{"maps": {map: dungeon}}`.
    fn learn_maps(&self, told: &serde_json::Value) {
        let maps = told["maps"].as_object().into_iter().flatten().take(MAPS_AT_MOST).filter_map(|(map, dungeon)| Some((map.parse().ok()?, dungeon.as_u64()?))).collect();
        self.inner.lock().expect("fights").known.maps = maps;
    }

    /// Asks the site for the maps of the dungeons, now and then, while changes of map are
    /// followed. Asked without saying who asks.
    pub fn look_for_maps(&self, agent: &ureq::Agent, base: &str) {
        {
            let mut inner = self.inner.lock().expect("fights");
            let wanted = inner.known.tables.iter().any(|table| table.place.is_some());
            if !wanted || inner.maps_asked.is_some_and(|(at, holds)| at.elapsed() < holds) {
                return;
            }
            inner.maps_asked = Some((Instant::now(), MAPS_AGAIN));
        }
        let told = agent.get(&format!("{}/v1/dungeons/maps", base.trim_end_matches('/'))).call().ok().and_then(|reply| reply.into_string().ok()).and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        if let Some(told) = told.filter(|told| told["maps"].is_object()) {
            self.learn_maps(&told);
            self.inner.lock().expect("fights").maps_asked = Some((Instant::now(), MAPS_EVERY));
        }
    }

    /// A message the game received on `connection`, heard at `unix_ms`. Called for every
    /// message while fights are recorded: all but those of a fight, and the changes of map,
    /// are let go here.
    pub fn frame(&self, connection: (Ipv4Addr, u16), server: Option<u32>, unix_ms: u64, kind: &str, body: &[u8]) {
        let mut inner = self.inner.lock().expect("fights");
        let Inner { known, recorders, store, outside, heard_outside, .. } = &mut *inner;
        if known.tables.is_empty() {
            return;
        }
        let recorder = recorders.entry(connection).or_default();
        recorder.server = server.unwrap_or(recorder.server);
        let fighting = recorder.fight.is_some();
        let mut closed = Vec::new();
        recorder.take(known, unix_ms, kind, body, &mut closed);
        if !fighting && recorder.fight.is_none() {
            *heard_outside += 1;
            if outside.len() < shapes::OUTSIDE_AT_MOST {
                outside.insert(kind.to_owned());
            }
        }
        for mut entry in closed {
            // What may leave is decided as soon as it can be: what does not leave is not kept.
            if *heard_outside >= shapes::HEARD_FIRST {
                entry.sift(outside);
            }
            store.add(&entry);
        }
    }

    /// Lets go of the connections that have said nothing for a while: the fight they were in
    /// is dropped, the passage they were in is closed.
    pub fn settle(&self, unix_ms: u64) {
        let mut inner = self.inner.lock().expect("fights");
        let Inner { recorders, store, .. } = &mut *inner;
        let silent: Vec<(Ipv4Addr, u16)> = recorders.iter().filter(|(_, recorder)| unix_ms.saturating_sub(recorder.heard) > SILENT).map(|(connection, _)| *connection).collect();
        let mut closed = Vec::new();
        for connection in silent {
            recorders.remove(&connection).into_iter().for_each(|recorder| recorder.finish(unix_ms, &mut closed));
        }
        closed.iter().for_each(|entry| store.add(entry));
    }

    /// The player has switched fights off: nothing stays, in memory or on disk.
    pub fn forget(&self) {
        let mut inner = self.inner.lock().expect("fights");
        inner.recorders.clear();
        inner.store.clear();
    }

    /// How many fights or passages wait to be sent.
    #[cfg(test)]
    fn waiting(&self) -> usize {
        self.inner.lock().expect("fights").store.held.len()
    }

    /// Offers the site what waits, the oldest first. `later` holds what it could not take
    /// yet and when to offer it again. False when it failed and everything must wait.
    pub fn deliver(&self, agent: &ureq::Agent, base: &str, settings: &Shared, journal: &Journal, later: &mut HashMap<String, Instant>) -> bool {
        let base = base.trim_end_matches('/');
        let mut offered: HashSet<String> = HashSet::new();
        loop {
            let token = settings.get().token;
            if token.is_empty() {
                return true;
            }
            let next = {
                let inner = self.inner.lock().expect("fights");
                later.retain(|name, _| inner.store.held.iter().any(|(held, _)| held == name));
                inner.store.held.iter().map(|(name, _)| name).find(|name| !offered.contains(*name) && !later.get(*name).is_some_and(|at| Instant::now() < *at)).cloned()
            };
            let Some(name) = next else {
                return true;
            };
            offered.insert(name.clone());
            let read = self.inner.lock().expect("fights").store.read(&name);
            let Some(mut entry) = read else {
                self.inner.lock().expect("fights").store.remove(&name); // not readable: nothing to send
                continue;
            };
            {
                let inner = self.inner.lock().expect("fights");
                if entry.unread {
                    // The site may have learnt this version since: it is then sent as any other.
                    if let Some(table) = inner.known.tables.iter().find(|table| table.start == entry.start && table.end == entry.end) {
                        entry.named(table);
                    }
                }
                if entry.whole {
                    if inner.heard_outside < shapes::HEARD_FIRST {
                        continue; // not enough heard outside fights yet to know what may leave
                    }
                    entry.sift(&inner.outside);
                }
            }
            let told = entry.told();
            let reply = agent
                .post(&format!("{base}/v1/account/{}", if entry.run { "runs" } else { "fights" }))
                .set("Authorization", &format!("Bearer {token}"))
                .set("Content-Type", "application/json")
                .send_string(&told);
            let waiting = reply.as_ref().is_ok_and(|reply| reply.status() == 202);
            match answer(&reply) {
                Answer::Taken => {
                    self.inner.lock().expect("fights").store.remove(&name);
                    journal.fights(entry.server, entry.run, entry.fights, told.len(), waiting);
                    std::thread::sleep(BETWEEN);
                }
                Answer::Refused => {
                    // A passage the site does not take as one: its fights are offered one by
                    // one, in its place. A fight it does not take is dropped.
                    let mut inner = self.inner.lock().expect("fights");
                    inner.store.remove(&name);
                    if entry.run {
                        entry.apart().iter().for_each(|fight| inner.store.add(fight));
                    }
                }
                Answer::Unknown | Answer::NotNow => {
                    later.insert(name, Instant::now() + LATER);
                }
                Answer::SignedOut => {
                    settings.expire(&token);
                    return true;
                }
                Answer::Failed => return false,
            }
        }
    }

    /// Sends what waits for as long as the application runs, and keeps what is recorded in
    /// line with the player's choice.
    pub fn start_sending(&self, base: String, settings: Shared, journal: Journal) {
        if base.is_empty() {
            return;
        }
        let fights = self.clone();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).user_agent(crate::AGENT).build();
            let mut later: HashMap<String, Instant> = HashMap::new();
            let (mut not_before, mut wait) = (Instant::now(), FIRST_WAIT);
            loop {
                std::thread::sleep(LOOK_EVERY);
                let chosen = settings.get();
                if !chosen.share_fights {
                    fights.forget();
                    continue;
                }
                fights.settle(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_millis() as u64));
                if chosen.token.is_empty() {
                    continue; // signed out: nothing is recorded, what waits keeps waiting
                }
                fights.look_for_maps(&agent, &base);
                if Instant::now() < not_before {
                    continue;
                }
                if fights.deliver(&agent, &base, &settings, &journal, &mut later) {
                    wait = FIRST_WAIT;
                } else {
                    not_before = Instant::now() + wait;
                    wait = (wait * 2).min(LONGEST_WAIT);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: u64 = 1_797_000_000_000;
    const HERE: (Ipv4Addr, u16) = (Ipv4Addr::new(10, 0, 0, 1), 50_001);

    /// What the site says of one version of the game, with names made up for these tests.
    fn said() -> serde_json::Value {
        serde_json::json!({ "9.9.9.9": { "start": "aaa", "end": "zzz", "turn": "ttt", "place": "ppp", "clock": "ccc", "types": ["aaa", "ccc", "mmm", "ppp", "ttt", "zzz"] } })
    }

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

    /// A change of map as the game words it: the map in its first field.
    fn place(map: u64) -> Vec<u8> {
        [varint(1 << 3), varint(map)].concat()
    }

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("dcp-fights-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    /// Fights that know the made-up version, and maps 500 to 502 as dungeon 8, 600 as dungeon 9.
    fn knowing(name: &str) -> (Fights, PathBuf) {
        let folder = scratch(name);
        let fights = Fights::open(Some(folder.clone()));
        fights.learn(&said());
        fights.learn_maps(&serde_json::json!({ "maps": { "500": 8, "501": 8, "502": 8, "600": 9 } }));
        (fights, folder)
    }

    /// Feeds messages one second apart: (type name, body).
    fn feed(fights: &Fights, from: u64, frames: &[(&str, Vec<u8>)]) -> u64 {
        for (at, (kind, body)) in frames.iter().enumerate() {
            fights.frame(HERE, Some(290), from + at as u64 * 1000, kind, body);
        }
        from + frames.len() as u64 * 1000
    }

    fn kept(fights: &Fights) -> Vec<Entry> {
        let inner = fights.inner.lock().expect("fights");
        inner.store.held.iter().map(|(name, _)| inner.store.read(name).expect("readable")).collect()
    }

    fn kinds(entry: &Entry) -> String {
        entry.frames.iter().map(|frame| frame.kind.as_str()).collect::<Vec<_>>().join(" ")
    }

    fn one_fight() -> Vec<(&'static str, Vec<u8>)> {
        vec![("aaa", vec![8, 1]), ("ttt", vec![8, 2]), ("mmm", vec![8, 3]), ("zzz", vec![8, 4])]
    }

    #[test]
    fn the_tables_are_those_the_site_gives_newest_first_and_a_broken_one_is_left_out() {
        let told = serde_json::json!({
            "3.8.4.8": { "start": "aba", "end": "abb", "types": ["aba", "abb", "abg"] },
            "3.10.1.2": { "start": "abc", "end": "abd", "place": "abe", "clock": "abf", "types": ["abc", "abd", "abe", "abf"] },
            "3.9.0.0": { "start": "nope", "end": "abd", "types": ["abd"] },
            "3.9.1.0": { "end": "abd", "types": ["abd"] },
            "3.9.2.0": "bientôt",
        });
        let read = tables(&told);
        assert_eq!(read.iter().map(|table| table.game.as_str()).collect::<Vec<_>>(), vec!["3.10.1.2", "3.8.4.8"]);
        assert_eq!((read[0].place.as_deref(), read[1].place.as_deref(), read[1].clock.as_deref()), (Some("abe"), None, None));
        // An answer without fights, or one that makes no sense, gives no table at all.
        assert!(tables(&serde_json::Value::Null).is_empty() && tables(&serde_json::json!([1, 2])).is_empty());
    }

    #[test]
    fn the_version_of_the_game_is_told_by_a_change_of_map_and_its_clock() {
        let fights = Fights::open(None);
        assert_eq!(fights.version_of("jrx", "lty"), None); // the site has said nothing yet
        fights.learn(&serde_json::json!({
            "3.8.4.8": { "start": "kdg", "end": "jyd", "place": "jrx", "clock": "lty", "types": ["kdg", "jyd", "jrx", "lty"] },
            "3.8.4.9": { "start": "cslo", "end": "csgl", "place": "csaf", "clock": "cuca", "types": ["cslo", "csgl", "csaf", "cuca"] },
        }));
        assert_eq!(fights.version_of("jrx", "lty").as_deref(), Some("3.8.4.8"));
        assert_eq!(fights.version_of("csaf", "cuca").as_deref(), Some("3.8.4.9"));
        // One of the two alone, the two the other way round, or two of different versions: nothing.
        assert_eq!(fights.version_of("ipm", "lty"), None);
        assert_eq!(fights.version_of("lty", "jrx"), None);
        assert_eq!(fights.version_of("jrx", "cuca"), None);
    }

    #[test]
    fn a_fight_is_kept_from_its_start_to_its_end_and_nothing_around_it() {
        let (fights, folder) = knowing("bounds");
        // Before the fight: messages of the listed types that belong to no fight, and others.
        let at = feed(&fights, START, &[("mmm", vec![1]), ("ttt", vec![2]), ("xxx", vec![3]), ("zzz", vec![4])]);
        assert!(kept(&fights).is_empty());
        // The fight, with a message of an unlisted type and a change of map in the middle.
        let at = feed(&fights, at, &[("aaa", vec![8, 1]), ("xxx", vec![9]), ("ttt", vec![8, 2]), ("ppp", place(500)), ("ccc", vec![16, 5]), ("mmm", vec![8, 3]), ("zzz", vec![8, 4])]);
        feed(&fights, at, &[("mmm", vec![7]), ("ttt", vec![7])]);
        let waiting = kept(&fights);
        assert_eq!(waiting.len(), 1);
        assert_eq!((waiting[0].run, waiting[0].fights, waiting[0].server, kinds(&waiting[0]).as_str()), (false, 1, 290, "aaa ttt mmm zzz"));
        // Each message as it came: its time in seconds, its body whole.
        assert_eq!(waiting[0].frames[0], Sent { t: (START + 4000) as f64 / 1000.0, kind: "aaa".to_owned(), body: base64::engine::general_purpose::STANDARD.encode([8, 1]) });
        assert_eq!(waiting[0].told(), serde_json::json!({ "frames": waiting[0].frames, "server": 290 }).to_string());
        assert!(!waiting[0].told().contains("\"me\""));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_game_server_goes_with_a_fight_also_after_a_restart_and_is_left_out_when_unknown() {
        let (fights, folder) = knowing("server");
        // A connection whose server was never recognised, then one on server 294.
        for (at, (kind, body)) in one_fight().iter().enumerate() {
            fights.frame(HERE, None, START + at as u64, kind, body);
        }
        for (at, (kind, body)) in one_fight().iter().enumerate() {
            fights.frame((Ipv4Addr::new(10, 0, 0, 2), 50_002), Some(294), START + 10 + at as u64, kind, body);
        }
        // What the next run finds says the same.
        let waiting = kept(&Fights::open(Some(folder.clone())));
        let told: Vec<serde_json::Value> = waiting.iter().map(|entry| serde_json::from_str(&entry.told()).expect("json")).collect();
        assert!(told[0].get("server").is_none() && told[0]["frames"].as_array().is_some_and(|frames| frames.len() == 4));
        assert_eq!(told[1]["server"], 294);
        // The fights of a passage sent one by one keep the server of the passage.
        let passage = Entry { run: true, ..waiting[1].clone() };
        assert!(passage.apart().iter().all(|fight| fight.server == 294 && fight.told().contains(r#""server":294"#)));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_fight_that_never_ends_is_dropped() {
        let (fights, folder) = knowing("cut");
        // A start after a start: the first fight is gone, the second is whole.
        let at = feed(&fights, START, &[("aaa", vec![8, 1]), ("ttt", vec![1]), ("aaa", vec![8, 2]), ("ttt", vec![2]), ("zzz", vec![3])]);
        assert_eq!(kept(&fights).iter().map(kinds).collect::<Vec<_>>(), vec!["aaa ttt zzz"]);
        assert_eq!(kept(&fights)[0].frames[0].body, base64::engine::general_purpose::STANDARD.encode([8, 2]));
        // A start, then the connection says nothing more: dropped once it has been silent long enough.
        let at = feed(&fights, at, &[("aaa", vec![8, 3]), ("ttt", vec![3])]);
        fights.settle(at + SILENT - 1000);
        assert_eq!(fights.inner.lock().expect("fights").recorders.len(), 1);
        fights.settle(at + SILENT);
        assert!(fights.inner.lock().expect("fights").recorders.is_empty());
        assert_eq!(fights.waiting(), 1);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn nothing_is_recorded_while_the_site_lists_nothing_or_without_the_shape_of_a_fight() {
        let folder = scratch("unknown");
        let fights = Fights::open(Some(folder.clone()));
        // Nothing learnt yet.
        feed(&fights, START, &one_fight());
        assert!(fights.waiting() == 0 && fights.inner.lock().expect("fights").recorders.is_empty());
        // Messages with a name the site does not list, and not shaped as the opening of a fight.
        fights.learn(&said());
        feed(&fights, START, &[("bbb", vec![8, 1]), ("ttt", vec![2]), ("zzz", vec![3])]);
        assert_eq!(fights.waiting(), 0);
        // The site no longer lists anything: nothing is recorded any more.
        fights.learn(&serde_json::Value::Null);
        feed(&fights, START, &one_fight());
        assert_eq!(fights.waiting(), 0);
        let _ = fs::remove_dir_all(&folder);
    }

    /// The game just updated: a fight whose names no table lists, as the game shapes it, with
    /// the game's chat in the middle and what the player won before its closing.
    fn updated_fight() -> Vec<(&'static str, Vec<u8>)> {
        use crate::shapes::tests::{chunk, end, number, start, ME, MONSTER};
        vec![
            ("cslo", start()),
            ("csfg", [number(9, ME), number(38, 300)].concat()),
            ("chat", [number(1, 0), chunk(2, b"on y va ?"), chunk(4, b"Kyuhei")].concat()),
            ("csak", [number(3, MONSTER), chunk(6, &[0x83, 0x01, 0x75])].concat()),
            ("csfg", [number(9, MONSTER), number(38, 300)].concat()),
            ("gain", number(1, 1_469_000)),
            ("csgl", end()),
        ]
    }

    /// Messages heard outside fights: the chat and the movements of others, enough of them.
    fn heard_outside(fights: &Fights, from: u64, count: u64) -> u64 {
        use crate::shapes::tests::{chunk, number};
        for at in 0..count {
            let (kind, body) = if at % 2 == 0 { ("chat", [number(1, 0), chunk(2, b"vends ceci"), chunk(4, b"Quelqu'un")].concat()) } else { ("csak", [number(3, 900_000_000_000 + at), chunk(6, &[0x10])].concat()) };
            fights.frame(HERE, Some(290), from + at, kind, &body);
        }
        from + count
    }

    #[test]
    fn after_an_update_of_the_game_a_fight_is_known_by_its_shape_and_only_what_belongs_to_fights_leaves() {
        let (fights, folder) = knowing("updated");
        // Just started: nothing heard outside fights yet, the fight is held whole, and waits.
        let at = feed(&fights, START, &updated_fight());
        let waiting = kept(&fights);
        assert_eq!(waiting.len(), 1);
        assert!(waiting[0].unread && waiting[0].whole && (waiting[0].start.as_str(), waiting[0].end.as_str()) == ("cslo", "csgl"));
        assert_eq!(kinds(&waiting[0]), "cslo csfg chat csak csfg gain csgl");
        let (address, asked) = answering(|_, _| 202);
        let (settings, journal, agent) = signed_in();
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut HashMap::new()));
        assert!(asked.lock().expect("asked").is_empty() && fights.waiting() == 1);
        // Once enough is heard outside fights, it leaves without the chat nor what was won,
        // marked as of a version the site does not read yet; the site keeps it to show later.
        let at = heard_outside(&fights, at, shapes::HEARD_FIRST);
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut HashMap::new()));
        let sent: serde_json::Value = serde_json::from_str(&asked.lock().expect("asked")[0].3).expect("json");
        let types: Vec<&str> = sent["frames"].as_array().expect("frames").iter().filter_map(|frame| frame["type"].as_str()).collect();
        assert_eq!((types, &sent["unread"], &sent["server"]), (vec!["cslo", "csfg", "csak", "csfg", "csgl"], &serde_json::json!(true), &serde_json::json!(290)));
        assert_eq!((fights.waiting(), serde_json::to_value(&journal.latest()[0]).expect("json")["kind"].clone()), (0, serde_json::json!("perso-combat-attente")));
        // A fight closed once enough is heard is kept already sifted: the chat is never written down.
        feed(&fights, at, &updated_fight());
        let waiting = kept(&fights);
        assert!(!waiting[0].whole && waiting[0].unread && kinds(&waiting[0]) == "cslo csfg csak csfg csgl");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn once_the_site_has_learnt_the_new_version_what_waits_leaves_as_any_fight() {
        let (fights, folder) = knowing("learnt");
        feed(&fights, START, &updated_fight());
        // The site has learnt the new names meanwhile.
        let mut told = said();
        told["9.9.9.10"] = serde_json::json!({ "start": "cslo", "end": "csgl", "types": ["cslo", "csak", "csfg", "csgl"] });
        fights.learn(&told);
        let (address, asked) = answering(|_, _| 200);
        let (settings, journal, agent) = signed_in();
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut HashMap::new()));
        let sent: serde_json::Value = serde_json::from_str(&asked.lock().expect("asked")[0].3).expect("json");
        let types: Vec<&str> = sent["frames"].as_array().expect("frames").iter().filter_map(|frame| frame["type"].as_str()).collect();
        assert_eq!(types, vec!["cslo", "csfg", "csak", "csfg", "csgl"]);
        assert!(sent.get("unread").is_none() && serde_json::to_value(&journal.latest()[0]).expect("json")["kind"] == "perso-combat");
        // And the next fights of that version are read with its names.
        feed(&fights, START + 60_000, &updated_fight());
        assert_eq!(kinds(&kept(&fights)[0]), "cslo csfg csak csfg csgl");
        assert!(!kept(&fights)[0].unread);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn after_an_update_a_dungeon_is_followed_by_the_shape_of_its_changes_of_map() {
        use crate::shapes::tests::number;
        let (fights, folder) = knowing("updated-dungeon");
        let at = heard_outside(&fights, START, shapes::HEARD_FIRST);
        // A change of map: the map, then the clock of the game server, under new names.
        let walk = |map: u64, at: u64| vec![("csaf", number(1, map)), ("cuca", [number(1, 60), number(2, at)].concat())];
        let frames = [walk(100, at), walk(500, at), updated_fight(), walk(501, at), updated_fight(), walk(101, at)].concat();
        feed(&fights, at, &frames);
        let waiting = kept(&fights);
        assert_eq!(waiting.len(), 1);
        assert!(waiting[0].run && waiting[0].unread && waiting[0].fights == 2);
        assert_eq!((waiting[0].place.as_deref(), waiting[0].clock.as_deref()), (Some("csaf"), Some("cuca")));
        assert_eq!(kinds(&waiting[0]), "csaf cuca csaf cuca cslo csfg csak csfg csgl csaf cuca cslo csfg csak csfg csgl csaf cuca");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_fight_of_another_version_of_the_game_is_read_with_its_own_names() {
        let (fights, folder) = knowing("versions");
        let mut told = said();
        told["9.9.9.8"] = serde_json::json!({ "start": "old", "end": "zzz", "types": ["old", "ooo", "zzz"] });
        fights.learn(&told);
        feed(&fights, START, &[("old", vec![1]), ("mmm", vec![2]), ("ooo", vec![3]), ("zzz", vec![4])]);
        let waiting = kept(&fights);
        assert_eq!((kinds(&waiting[0]).as_str(), waiting[0].start.as_str()), ("old ooo zzz", "old"));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_dungeon_is_one_passage_from_the_map_before_it_to_the_map_after_it() {
        let (fights, folder) = knowing("passage");
        let walk = |map: u64| vec![("ppp", place(map)), ("ccc", vec![16, 1])];
        // Outside: three maps crossed, a clock that follows no change of map, a fight.
        let mut frames = [walk(100), walk(101), vec![("ccc", vec![16, 9])], one_fight(), walk(102)].concat();
        // The dungeon: two rooms, a fight in each, a clock on its own in between.
        frames.extend([walk(500), one_fight(), vec![("ccc", vec![16, 9])], walk(501), one_fight()].concat());
        // Out again, and further away.
        frames.extend([walk(103), walk(104), walk(105)].concat());
        feed(&fights, START, &frames);
        let waiting = kept(&fights);
        assert_eq!(waiting.len(), 2);
        // The fight outside went by itself, without any map.
        assert_eq!((waiting[0].run, kinds(&waiting[0]).as_str()), (false, "aaa ttt mmm zzz"));
        // The passage: the map before, the rooms and their fights, the map after and its clock.
        assert_eq!((waiting[1].run, waiting[1].fights), (true, 2));
        assert_eq!(kinds(&waiting[1]), "ppp ccc ppp ccc aaa ttt mmm zzz ppp ccc aaa ttt mmm zzz ppp ccc");
        let maps: Vec<String> = waiting[1].frames.iter().filter(|frame| frame.kind == "ppp").map(|frame| frame.body.clone()).collect();
        let encoded = |map: u64| base64::engine::general_purpose::STANDARD.encode(place(map));
        assert_eq!(maps, vec![encoded(102), encoded(500), encoded(501), encoded(103)]);
        // Of the maps outside, only the last one arrived on is held, and only in memory.
        let inner = fights.inner.lock().expect("fights");
        let recorder = &inner.recorders[&HERE];
        assert_eq!(recorder.outside.iter().map(|frame| frame.body.clone()).collect::<Vec<_>>(), vec![place(105), vec![16, 1]]);
        assert!(recorder.passage.is_none() && recorder.leaving.is_none());
        drop(inner);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_passage_is_closed_by_another_dungeon_by_time_and_by_silence_and_dropped_without_a_fight() {
        let walk = |map: u64| vec![("ppp", place(map)), ("ccc", vec![16, 1])];
        // Walking through a dungeon without fighting sends nothing.
        let (fights, folder) = knowing("empty");
        feed(&fights, START, &[walk(100), walk(500), walk(501), walk(101), walk(102)].concat());
        assert_eq!(fights.waiting(), 0);
        // From one dungeon straight into another: the first is closed, the second opened.
        feed(&fights, START, &[walk(500), one_fight(), walk(600), one_fight(), walk(100)].concat());
        assert_eq!(kept(&fights).iter().map(kinds).collect::<Vec<_>>(), vec!["ppp ccc ppp ccc aaa ttt mmm zzz ppp ccc", "ppp ccc aaa ttt mmm zzz ppp ccc"]);
        let _ = fs::remove_dir_all(&folder);

        // A passage that never ends is closed after three hours, at the next message of a fight
        // or change of map; the fight then being played goes by itself.
        let (fights, folder) = knowing("long");
        let at = feed(&fights, START, &[walk(500), one_fight(), walk(501)].concat());
        feed(&fights, at + PASSAGE_LASTS, &one_fight());
        assert_eq!(kept(&fights).iter().map(|entry| (entry.run, kinds(entry))).collect::<Vec<_>>(), vec![(true, "ppp ccc aaa ttt mmm zzz ppp ccc".to_owned()), (false, "aaa ttt mmm zzz".to_owned())]);
        let _ = fs::remove_dir_all(&folder);

        // The connection goes silent in the middle of the second fight: the passage is closed
        // with the first, and the opening of the second says that it was cut.
        let (fights, folder) = knowing("silent");
        let at = feed(&fights, START, &[walk(500), one_fight(), walk(501), vec![("aaa", vec![8, 1]), ("ttt", vec![2])]].concat());
        fights.settle(at + SILENT + 1000);
        assert_eq!(kept(&fights).iter().map(|entry| (entry.fights, kinds(entry))).collect::<Vec<_>>(), vec![(1, "ppp ccc aaa ttt mmm zzz ppp ccc aaa".to_owned())]);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_fight_or_a_passage_beyond_its_bounds_is_let_go() {
        let (fights, folder) = knowing("large");
        // Too many messages: the fight is dropped, and the next one is kept as usual.
        fights.frame(HERE, None, START, "aaa", &[1]);
        for at in 0..FIGHT_FRAMES as u64 {
            fights.frame(HERE, None, START + at, "mmm", &[2]);
        }
        fights.frame(HERE, None, START + 1, "zzz", &[3]);
        assert_eq!(fights.waiting(), 0);
        // One message larger than the site takes: dropped too.
        fights.frame(HERE, None, START + 2, "aaa", &[1]);
        fights.frame(HERE, None, START + 3, "mmm", &vec![0; BODY_BYTES + 1]);
        fights.frame(HERE, None, START + 4, "zzz", &[3]);
        assert_eq!(fights.waiting(), 0);
        feed(&fights, START + 5, &one_fight());
        assert_eq!(kept(&fights).iter().map(kinds).collect::<Vec<_>>(), vec!["aaa ttt mmm zzz"]);
        // A passage that grows without end is closed where it stands, and sent if it holds a fight.
        feed(&fights, START, &[vec![("ppp", place(500))], one_fight()].concat());
        for at in 0..=PASSAGE_FRAMES as u64 {
            fights.frame(HERE, None, START + at, "ppp", &place(500 + at % 2));
        }
        let waiting = kept(&fights);
        assert_eq!((waiting.len(), waiting[1].run, waiting[1].frames.len()), (2, true, PASSAGE_FRAMES + 1));
        assert!(fights.inner.lock().expect("fights").recorders[&HERE].passage.as_ref().is_some_and(|passage| passage.frames.len() < 10));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn what_waits_survives_a_restart_within_its_bounds_the_oldest_dropped_first() {
        let (fights, folder) = knowing("store");
        for at in 0..WAITING_AT_MOST as u64 + 3 {
            feed(&fights, START + at * 10_000, &one_fight());
        }
        assert_eq!(fights.waiting(), WAITING_AT_MOST);
        // The three oldest went; the rest is found again by the next run, in order.
        let again = Fights::open(Some(folder.clone()));
        let waiting = kept(&again);
        assert_eq!(waiting.len(), WAITING_AT_MOST);
        assert_eq!(waiting[0].frames[0].t, (START + 30_000) as f64 / 1000.0);
        assert!(waiting.windows(2).all(|pair| pair[0].at < pair[1].at));
        // What the next run adds comes after what was there.
        again.learn(&said());
        feed(&again, START + 1_000_000, &one_fight());
        assert_eq!(kept(&again).last().expect("one").frames[0].t, (START + 1_000_000) as f64 / 1000.0);
        // In bytes too: entries of five megabytes each do not all stay.
        let mut store = Store::open(Some(scratch("store-bytes")));
        let heavy = |at: u64| Entry { run: false, at, server: 0, start: "aaa".to_owned(), end: "zzz".to_owned(), fights: 1, frames: vec![Sent { t: 0.0, kind: "aaa".to_owned(), body: "A".repeat(5 * 1024 * 1024) }], unread: false, whole: false, place: None, clock: None };
        (0..6).for_each(|at| store.add(&heavy(at)));
        assert_eq!(store.held.len(), 4);
        assert!(store.held.iter().map(|(_, bytes)| bytes).sum::<u64>() <= WAITING_BYTES);
        assert_eq!(store.read(&store.held[0].0).expect("readable").at, 2);
        // Forgetting leaves no file behind.
        store.clear();
        assert!(fs::read_dir(store.folder.as_ref().expect("folder")).expect("listed").next().is_none());
        let _ = (fs::remove_dir_all(&folder), fs::remove_dir_all(store.folder.as_ref().expect("folder")));
    }

    #[test]
    fn switching_off_forgets_what_was_recorded_and_what_was_waiting() {
        let (fights, folder) = knowing("off");
        // One fight waiting, a passage and a fight under way.
        feed(&fights, START, &[one_fight(), vec![("ppp", place(500)), ("aaa", vec![1]), ("ttt", vec![2])]].concat());
        assert_eq!((fights.waiting(), fs::read_dir(&folder).expect("listed").count()), (1, 1));
        fights.forget();
        assert_eq!((fights.waiting(), fs::read_dir(&folder).expect("listed").count()), (0, 0));
        assert!(fights.inner.lock().expect("fights").recorders.is_empty());
        // The end of the fight that was under way closes nothing.
        feed(&fights, START + 60_000, &[("zzz", vec![3])]);
        assert_eq!((fights.waiting(), Fights::open(Some(folder.clone())).waiting()), (0, 0));
        let _ = fs::remove_dir_all(&folder);
    }

    /// A site that answers each request as `status` says, from its path and how many requests
    /// came before, and notes what it was asked: (path, authorization, user agent, body).
    fn answering(status: impl Fn(&str, usize) -> u16 + Send + 'static) -> (String, Arc<Mutex<Vec<(String, String, String, String)>>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("listening");
        let address = format!("http://{}", listener.local_addr().expect("address"));
        let asked = Arc::new(Mutex::new(Vec::new()));
        let noted = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let (mut request, mut buffer) = (Vec::new(), [0u8; 4096]);
                let whole = |request: &[u8]| {
                    let text = String::from_utf8_lossy(request);
                    let (head, body) = text.split_once("\r\n\r\n")?;
                    let length = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").and_then(|length| length.trim().parse::<usize>().ok())).unwrap_or(0);
                    (body.len() >= length).then(|| (head.to_owned(), body.to_owned()))
                };
                let (head, body) = loop {
                    if let Some(found) = whole(&request) {
                        break found;
                    }
                    match stream.read(&mut buffer) {
                        Ok(read) if read > 0 => request.extend_from_slice(&buffer[..read]),
                        _ => break (String::new(), String::new()),
                    }
                };
                let header = |name: &str| head.lines().find_map(|line| line.strip_prefix(name)).unwrap_or("").trim().to_owned();
                let path = head.split(' ').nth(1).unwrap_or("").to_owned();
                let code = status(&path, noted.lock().expect("asked").len());
                noted.lock().expect("asked").push((path, header("Authorization:"), header("User-Agent:"), body));
                let _ = stream.write_all(format!("HTTP/1.1 {code} Told\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").as_bytes());
            }
        });
        (address, asked)
    }

    fn signed_in() -> (Shared, Journal, ureq::Agent) {
        let settings = Shared::load(None);
        settings.sign_in("held", "someone@example.org");
        (settings, Journal::open(None, crate::marks::Marks::default()), ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).user_agent(crate::AGENT).build())
    }

    #[test]
    fn a_fight_the_site_takes_is_sent_once_with_the_access_and_noted_in_the_journal() {
        let (fights, folder) = knowing("taken");
        feed(&fights, START, &[one_fight(), vec![("ppp", place(500))], one_fight(), vec![("ppp", place(100))], one_fight()].concat());
        let (address, asked) = answering(|_, _| 200);
        let (settings, journal, agent) = signed_in();
        let mut later = HashMap::new();
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut later));
        let asked = asked.lock().expect("asked").clone();
        // The oldest first; a passage to its own address; the access and the name of the application on each.
        assert_eq!(asked.iter().map(|(path, ..)| path.as_str()).collect::<Vec<_>>(), vec!["/v1/account/fights", "/v1/account/runs", "/v1/account/fights"]);
        assert!(asked.iter().all(|(_, access, agent, _)| access == "Bearer held" && agent == crate::AGENT));
        let sent: serde_json::Value = serde_json::from_str(&asked[0].3).expect("json");
        assert_eq!(sent.as_object().expect("object").keys().collect::<Vec<_>>(), vec!["frames", "server"]);
        // The game server of the connection goes with each, a passage included.
        assert!(asked.iter().all(|(_, _, _, body)| serde_json::from_str::<serde_json::Value>(body).expect("json")["server"] == 290));
        assert_eq!(sent["frames"][0], serde_json::json!({ "t": START as f64 / 1000.0, "type": "aaa", "body": "CAE=" }));
        assert_eq!(fights.waiting(), 0);
        let lines = journal.latest();
        assert_eq!(lines.len(), 3);
        // Nothing waits: nothing more is asked.
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut later));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_refused_access_signs_out_and_the_fight_waits_for_the_next_sign_in() {
        let (fights, folder) = knowing("signed-out");
        feed(&fights, START, &[one_fight(), one_fight()].concat());
        let (address, asked) = answering(|_, _| 401);
        let (settings, journal, agent) = signed_in();
        let mut later = HashMap::new();
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut later));
        assert_eq!((settings.get().token.as_str(), settings.get().expired), ("", true));
        // Found out at the first fight, nothing offered since, and both still wait, on disk too.
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut later));
        assert_eq!((asked.lock().expect("asked").len(), fights.waiting(), Fights::open(Some(folder.clone())).waiting()), (1, 2, 2));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_fight_of_a_version_the_site_cannot_read_yet_waits_and_the_others_go() {
        let (fights, folder) = knowing("unread");
        feed(&fights, START, &[one_fight(), one_fight()].concat());
        // The first is not read yet (409), the second is taken.
        let (address, asked) = answering(|_, before| if before == 0 { 409 } else { 200 });
        let (settings, journal, agent) = signed_in();
        let mut later = HashMap::new();
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut later));
        assert_eq!((asked.lock().expect("asked").len(), fights.waiting(), later.len()), (2, 1, 1));
        // It is not offered again before its time, and nobody was signed out.
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut later));
        assert_eq!((asked.lock().expect("asked").len(), settings.get().token.as_str()), (2, "held"));
        // Its time come, it is offered again and taken.
        later.values_mut().for_each(|at| *at = Instant::now());
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut later));
        assert_eq!((asked.lock().expect("asked").len(), fights.waiting(), later.len()), (3, 0, 0));
        // The same wait for a version of the application the site no longer takes (426).
        feed(&fights, START + 60_000, &one_fight());
        let (address, _) = answering(|_, _| 426);
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut later));
        assert_eq!((fights.waiting(), later.len()), (1, 1));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_fight_the_site_refuses_is_dropped_and_a_passage_it_refuses_is_sent_fight_by_fight() {
        let (fights, folder) = knowing("refused");
        feed(&fights, START, &[vec![("ppp", place(100)), ("ccc", vec![16, 1]), ("ppp", place(500))], one_fight(), vec![("ppp", place(501)), ("aaa", vec![9])], one_fight(), vec![("ppp", place(100))], one_fight()].concat());
        assert_eq!(kept(&fights).iter().map(|entry| (entry.run, entry.fights)).collect::<Vec<_>>(), vec![(true, 2), (false, 1)]);
        // The passage is refused; of its two fights offered next the first is refused too.
        let (address, asked) = answering(|path, before| if path.ends_with("/runs") || before == 1 { 422 } else { 200 });
        let (settings, journal, agent) = signed_in();
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut HashMap::new()));
        let asked = asked.lock().expect("asked").clone();
        assert_eq!(asked.iter().map(|(path, ..)| path.as_str()).collect::<Vec<_>>(), vec!["/v1/account/runs", "/v1/account/fights", "/v1/account/fights", "/v1/account/fights"]);
        // Each fight of the passage went whole and alone: no map, and nothing of the fight that was cut.
        for (_, _, _, body) in &asked[1..] {
            let sent: serde_json::Value = serde_json::from_str(body).expect("json");
            let types: Vec<&str> = sent["frames"].as_array().expect("frames").iter().filter_map(|frame| frame["type"].as_str()).collect();
            assert_eq!(types, vec!["aaa", "ttt", "mmm", "zzz"]);
        }
        assert_eq!((fights.waiting(), journal.latest().len()), (0, 2));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_site_that_is_unwell_out_of_reach_or_asks_to_slow_down_loses_nothing() {
        let (fights, folder) = knowing("unwell");
        feed(&fights, START, &[one_fight(), one_fight()].concat());
        let (settings, journal, agent) = signed_in();
        for status in [429, 503] {
            let (address, asked) = answering(move |_, _| status);
            assert!(!fights.deliver(&agent, &address, &settings, &journal, &mut HashMap::new()));
            // It stopped at the first: the second was not even offered.
            assert_eq!((asked.lock().expect("asked").len(), fights.waiting()), (1, 2));
        }
        assert!(!fights.deliver(&agent, "http://127.0.0.1:9", &settings, &journal, &mut HashMap::new()));
        assert_eq!((fights.waiting(), settings.get().token.as_str()), (2, "held"));
        // A site that does not take fights yet (no such address): they wait, without hammering it.
        let (address, asked) = answering(|_, _| 404);
        let mut later = HashMap::new();
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut later));
        assert!(fights.deliver(&agent, &address, &settings, &journal, &mut later));
        assert_eq!((asked.lock().expect("asked").len(), fights.waiting(), later.len()), (2, 2, 2));
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_maps_of_the_dungeons_are_asked_for_without_saying_who_asks() {
        let folder = scratch("maps");
        let fights = Fights::open(Some(folder.clone()));
        let (address, asked) = answering(|_, _| 200);
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).user_agent(crate::AGENT).build();
        // Not asked while no version of the game names the changes of map.
        fights.look_for_maps(&agent, &address);
        assert!(asked.lock().expect("asked").is_empty());
        fights.learn(&said());
        fights.look_for_maps(&agent, &address);
        fights.look_for_maps(&agent, &address); // not again so soon
        let asked = asked.lock().expect("asked").clone();
        assert_eq!(asked.len(), 1);
        assert_eq!((asked[0].0.as_str(), asked[0].1.as_str(), asked[0].2.as_str()), ("/v1/dungeons/maps", "", crate::AGENT));
        // What is read of the answer: map → dungeon, and nothing of what is not written that way.
        fights.learn_maps(&serde_json::json!({ "maps": { "123456789": 8, "carte": 9, "5": "huit" } }));
        assert_eq!(fights.inner.lock().expect("fights").known.maps, HashMap::from([(123_456_789, 8)]));
        let _ = fs::remove_dir_all(&folder);
    }
}
