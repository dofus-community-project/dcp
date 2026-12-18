//! What the game says on its own while the player plays.
//!
//! With the application open and the game running, two things are noted without the player
//! doing anything, and told to the service every few minutes:
//!
//! - the time played: for each clock hour and game server, the minutes during which the game
//!   said something. Sixty of them, even over several sessions, earn five points; the service
//!   does the sum. There is no cap per day. The service only counts the minutes of an hour
//!   once a character met in that hour, on that server, has reached it;
//! - the characters met: those who are where the player arrives and those who come by. Of
//!   each, its level and what it looks like (the numbers the game draws it from, which say
//!   its class), and a mark that stands for it. Its name, its guild and everything else the game says of it stay here. This is
//!   what lets the site say how many players a server has, of which classes and levels.
//!
//! The player's own character is one of them: the game lists it on every map the player
//! arrives on. An hour spent without changing maps has no such list, so the character played
//! is noted again, as it was last listed, at the start of each hour in which the game talks
//! (see `Played`): a quiet hour of play counts like any other.
//!
//! The mark of a character is worked out here from the number the game gives it: the number
//! itself is never sent. Two players who meet the same character send the same mark, so that
//! it is counted once.
//!
//! Signed out, or with the switch off, nothing is noted, and switching it off lets go of
//! what was noted and not told yet.

use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use protocol::Value;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

/// Clock hours kept while they wait to be told: beyond two days the service no longer
/// takes them.
const KEPT_HOURS: u64 = 48;
/// Characters noted in one clock hour on one server, at most: far more than a player meets.
const SEEN_AT_MOST: usize = 5000;
const TELL_EVERY: Duration = Duration::from_secs(600);
const LOOK_EVERY: Duration = Duration::from_secs(20);
const TELL_AGAIN_AFTER_FAILURE: Duration = Duration::from_secs(300);

/// A character met: its mark, the first numbers of what it is drawn from (its own body, then
/// what it rides or carries), and its rank as the game gives it (`level` in the middle).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    mark: String,
    skins: Vec<u64>,
    rank: [u64; 3],
}

impl Seen {
    /// What is kept of each player in a `character_seen` or `map_actors` message. The game
    /// lists monsters and other figures the same way: they carry no rank and are left out.
    pub fn read_all(server: u32, content: &Value) -> Vec<Self> {
        Self::read_numbered(server, content).into_iter().map(|(seen, _)| seen).collect()
    }

    /// The same, each with the number the game gives it, which stays on this machine.
    fn read_numbered(server: u32, content: &Value) -> Vec<(Self, u64)> {
        content.get("characters").map(Value::list).unwrap_or_default().iter().filter_map(|character| Self::read(server, character)).collect()
    }

    fn read(server: u32, character: &Value) -> Option<(Self, u64)> {
        let identifier = character.get("identifier").and_then(Value::number)?;
        let actor = character.get("actor")?;
        let rank = actor.get("who")?.get("player")?.get("details")?.get("rank")?;
        let number = |name: &str| rank.get(name).and_then(Value::number).unwrap_or(0);
        if number("level") == 0 {
            return None;
        }
        let look = actor.get("look")?;
        let first = |look: &Value| look.get("skins").map(Value::list).unwrap_or_default().first().and_then(Value::number);
        let mut skins: Vec<u64> = first(look).into_iter().collect();
        for carried in look.get("carried").map(Value::list).unwrap_or_default() {
            skins.extend(carried.get("look").and_then(first));
        }
        skins.truncate(4);
        Some((Self { mark: mark(server, identifier), skins, rank: [number("first"), number("level"), number("third")] }, identifier))
    }
}

/// The mark that stands for a character: the same on every machine, and not its number.
fn mark(server: u32, identifier: u64) -> String {
    let digest = Sha1::digest(format!("dcp-seen-1|{server}|{identifier}").as_bytes());
    digest[..12].iter().map(|byte| format!("{byte:02x}")).collect()
}

/// How many different maps must have listed the one character left before it is taken for
/// the one played, to mark the player's own notes (see `Played::sure`).
pub const SURE_AFTER: usize = 3;

/// The character a connection plays, as the map lists tell it. The game lists the player's
/// own character on every map the player arrives on: it is the one character found in all the
/// lists of that connection. Nothing else is needed, and nothing else is listened to for it.
/// While several remain (characters that travel together), none is taken.
#[derive(Debug, Default, Clone)]
pub struct Played {
    /// The characters found in every list so far, as last listed, each with the number the
    /// game gives it (never sent); none before the first list.
    with: Option<Vec<(Seen, u64)>>,
    /// The maps listed since the characters found in every list started again, by the number
    /// the game gives them (kept in memory only): up to `SURE_AFTER`.
    maps: Vec<u64>,
}

impl Played {
    /// The player has arrived on a map, where the game lists these characters.
    pub fn arrived(&mut self, server: u32, content: &Value) {
        self.listed(Seen::read_numbered(server, content), content.get("map").and_then(Value::number));
    }

    fn listed(&mut self, here: Vec<(Seen, u64)>, map: Option<u64>) {
        if here.is_empty() {
            return;
        }
        let still: Vec<(Seen, u64)> = match &self.with {
            Some(with) => here.iter().filter(|(seen, _)| with.iter().any(|(kept, _)| kept.mark == seen.mark)).cloned().collect(),
            None => Vec::new(),
        };
        // Nobody is left: another character is played on this connection, it starts again.
        if still.is_empty() {
            self.with = Some(here);
            self.maps.clear();
        } else {
            self.with = Some(still);
        }
        if let Some(map) = map.filter(|map| !self.maps.contains(map) && self.maps.len() < SURE_AFTER) {
            self.maps.push(map);
        }
    }

    /// The character played, once the lists leave no doubt.
    pub fn one(&self) -> Option<&Seen> {
        match self.with.as_deref() {
            Some([(one, _)]) => Some(one),
            _ => None,
        }
    }

    /// The number the game gives the character played, when it is sure enough to mark the
    /// player's own notes: a wrong character is worse than none. It is the only character
    /// found in every list since they started again, and those lists came from `SURE_AFTER`
    /// different maps at least: the same map listed again proves nothing more, and characters
    /// that travel together leave more than one.
    pub fn sure(&self) -> Option<u64> {
        match self.with.as_deref() {
            Some([(_, number)]) if self.maps.len() >= SURE_AFTER => Some(*number),
            _ => None,
        }
    }
}

/// One clock hour on one game server.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Slice {
    server: u32,
    /// The clock hour, counted since 1970.
    hour: u64,
    /// The last minute counted, since 1970.
    minute: u64,
    minutes: u32,
    /// Minutes the service has been told of.
    told: u32,
    /// Characters met and not told yet.
    seen: Vec<Seen>,
    /// Marks already noted in this hour: a character is told once an hour.
    known: HashSet<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Noted {
    slices: Vec<Slice>,
}

impl Noted {
    fn slice(&mut self, server: u32, unix_ms: u64) -> &mut Slice {
        let hour = unix_ms / 3_600_000;
        let at = match self.slices.iter().position(|slice| slice.server == server && slice.hour == hour) {
            Some(at) => at,
            None => {
                self.slices.retain(|slice| slice.hour + KEPT_HOURS >= hour);
                self.slices.push(Slice { server, hour, ..Slice::default() });
                self.slices.len() - 1
            }
        };
        &mut self.slices[at]
    }

    /// The game said something, on a connection that plays `played` as far as is known. True
    /// when a minute was added. An hour with no character noted yet gets the one played: at
    /// the start of each hour, or as soon as it is known.
    fn heard(&mut self, server: u32, unix_ms: u64, played: Option<&Seen>) -> bool {
        let (minute, slice) = (unix_ms / 60_000, self.slice(server, unix_ms));
        if minute <= slice.minute {
            return false;
        }
        slice.minute = minute;
        slice.minutes += 1;
        if let Some(played) = played.filter(|_| slice.known.is_empty()) {
            slice.known.insert(played.mark.clone());
            slice.seen.push(played.clone());
        }
        true
    }

    /// A character arrived where the player is. True when it was not noted yet this hour.
    fn saw(&mut self, server: u32, unix_ms: u64, seen: Seen) -> bool {
        let slice = self.slice(server, unix_ms);
        if slice.known.len() >= SEEN_AT_MOST || !slice.known.insert(seen.mark.clone()) {
            return false;
        }
        slice.seen.push(seen);
        true
    }

    /// What there is to tell: the slices with minutes or characters the service does not have.
    fn to_tell(&self) -> Vec<Told> {
        self.slices
            .iter()
            .filter(|slice| slice.minutes > slice.told || !slice.seen.is_empty())
            .map(|slice| Told { server: slice.server, hour: slice.hour, minutes: slice.minutes, seen: slice.seen.clone() })
            .collect()
    }

    /// The service has taken `told`: what it holds is not told again, and an hour that is
    /// over with nothing left to tell is let go.
    fn told(&mut self, told: &[Told], now_hour: u64) {
        for sent in told {
            if let Some(slice) = self.slices.iter_mut().find(|slice| slice.server == sent.server && slice.hour == sent.hour) {
                slice.told = slice.told.max(sent.minutes);
                slice.seen.retain(|seen| !sent.seen.contains(seen));
            }
        }
        self.slices.retain(|slice| slice.hour >= now_hour || slice.minutes > slice.told || !slice.seen.is_empty());
    }
}

/// What is told of one clock hour on one server. This is all that leaves the machine.
#[derive(Debug, Clone, PartialEq, Serialize)]
struct Told {
    server: u32,
    hour: u64,
    minutes: u32,
    seen: Vec<Seen>,
}

#[derive(Clone)]
pub struct Background {
    noted: Arc<Mutex<Noted>>,
    file: Option<PathBuf>,
}

impl Background {
    pub fn open(file: Option<PathBuf>) -> Self {
        let noted = file.as_ref().and_then(|file| fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        Self { noted: Arc::new(Mutex::new(noted)), file }
    }

    /// The game has just said something on `server`, on a connection that plays `played` as
    /// far as is known. Signed out, or with the switch off, nothing is noted.
    pub fn heard(&self, chosen: &crate::settings::Settings, server: u32, unix_ms: u64, played: Option<&Seen>) {
        if !chosen.notes_background() {
            return;
        }
        let mut noted = self.noted.lock().expect("background");
        if noted.heard(server, unix_ms, played) {
            self.save(&noted);
        }
    }

    /// Characters are where the player is: just arrived, or already there when the player came.
    /// Signed out, or with the switch off, nothing is noted.
    pub fn saw(&self, chosen: &crate::settings::Settings, server: u32, unix_ms: u64, content: &Value) {
        if !chosen.notes_background() {
            return;
        }
        let met = Seen::read_all(server, content);
        if !met.is_empty() {
            let mut noted = self.noted.lock().expect("background");
            for seen in met {
                noted.saw(server, unix_ms, seen);
            }
        }
    }

    fn save(&self, noted: &Noted) {
        if let Some(file) = &self.file {
            if let Some(folder) = file.parent() {
                let _ = fs::create_dir_all(folder);
            }
            if let Ok(text) = serde_json::to_string(noted) {
                let _ = fs::write(file, text);
            }
        }
    }

    /// The player has switched it off: nothing stays.
    fn forget(&self) {
        let mut noted = self.noted.lock().expect("background");
        if *noted != Noted::default() {
            *noted = Noted::default();
            self.save(&noted);
        }
    }

    /// Tells the service what was noted, every few minutes. `shared` is called with the game
    /// server, how many characters were just told and the points just given; `refresh` is
    /// raised when points came, so that the account's count is asked for again.
    pub fn start_telling(&self, base: String, settings: crate::settings::Shared, refresh: Arc<AtomicBool>, shared: impl Fn(u32, usize, f64) + Send + 'static) {
        if base.is_empty() {
            return;
        }
        let background = self.clone();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(30)).user_agent(crate::AGENT).build();
            let address = format!("{}/v1/account/hours", base.trim_end_matches('/'));
            let mut waited = TELL_EVERY; // what waited from the last run is told at once
            loop {
                std::thread::sleep(LOOK_EVERY);
                waited += LOOK_EVERY;
                let chosen = settings.get();
                if !chosen.share_background {
                    background.forget();
                    continue;
                }
                if chosen.token.is_empty() || waited < TELL_EVERY {
                    continue;
                }
                let telling = background.noted.lock().expect("background").to_tell();
                if telling.is_empty() {
                    continue;
                }
                waited = Duration::ZERO;
                let reply = agent
                    .post(&address)
                    .set("Authorization", &format!("Bearer {}", chosen.token))
                    .set("Content-Type", "application/json")
                    .send_string(&serde_json::json!({ "hours": telling }).to_string());
                match reply {
                    Ok(reply) => {
                        let now_hour = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs() / 3600);
                        {
                            let mut noted = background.noted.lock().expect("background");
                            noted.told(&telling, now_hour);
                            background.save(&noted);
                        }
                        let credited = reply.into_string().ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()).and_then(|answer| answer["credited"].as_f64()).unwrap_or(0.0);
                        let mut servers: Vec<u32> = telling.iter().map(|told| told.server).collect();
                        servers.dedup();
                        for (at, server) in servers.iter().enumerate() {
                            let met = telling.iter().filter(|told| told.server == *server).map(|told| told.seen.len()).sum();
                            shared(*server, met, if at == 0 { credited } else { 0.0 });
                        }
                        if credited > 0.0 {
                            refresh.store(true, Ordering::Relaxed);
                        }
                    }
                    Err(error) => {
                        // The access itself was refused: signed out here, the rest keeps waiting.
                        if crate::account::refused_access(&error) {
                            settings.expire(&chosen.token);
                        }
                        std::thread::sleep(TELL_AGAIN_AFTER_FAILURE);
                    }
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: u64 = 1_797_001_200_000; // the first second of a clock hour

    fn someone(mark: &str) -> Seen {
        Seen { mark: mark.to_owned(), skins: vec![91], rank: [72, 200, 3] }
    }

    fn signed_in() -> crate::settings::Settings {
        crate::settings::Settings { token: "held".to_owned(), ..crate::settings::Settings::default() }
    }

    /// The marks of what there is to tell, hour by hour (counted from `START`).
    fn marks_told(noted: &Noted) -> Vec<(u64, u32, Vec<String>)> {
        noted.to_tell().iter().map(|told| (told.hour - START / 3_600_000, told.minutes, told.seen.iter().map(|seen| seen.mark.clone()).collect())).collect()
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

    fn number(field: u64, value: u64) -> Vec<u8> {
        [varint(field << 3), varint(value)].concat()
    }

    fn bytes(field: u64, inner: &[u8]) -> Vec<u8> {
        [varint(field << 3 | 2), varint(inner.len() as u64), inner.to_vec()].concat()
    }

    /// A player as the game lists it: number, look (skins, and a mount carried with its own
    /// skins), name, rank. And a monster: a number and a look, no rank.
    fn player(identifier: u64, skin: u64, level: u64) -> Vec<u8> {
        let mount = bytes(5, &bytes(3, &bytes(1, &varint(4543))));
        let look = [bytes(1, &[varint(skin), varint(5431)].concat()), mount].concat();
        let rank = [number(1, 72), number(2, level), number(3, 3)].concat();
        let who = bytes(6, &[bytes(2, b"Someone"), bytes(3, &bytes(7, &rank))].concat());
        bytes(1, &[number(1, identifier), bytes(3, &[bytes(1, &look), bytes(3, &who)].concat())].concat())
    }

    fn monster() -> Vec<u8> {
        bytes(1, &[number(1, u64::MAX - 2), bytes(3, &bytes(1, &bytes(1, &varint(45))))].concat())
    }

    #[test]
    fn players_are_read_from_those_arriving_and_from_those_already_there_and_monsters_are_not() {
        let definitions = protocol::Definitions::parse(protocol::BUNDLED).expect("bundled definitions are valid");
        // Someone arrives.
        let arriving = player(332_998_508_834, 91, 200);
        let found = definitions.recognise(protocol::Direction::In, &arriving).expect("recognised");
        assert_eq!(found.name, "character_seen");
        let met = Seen::read_all(290, &found.content);
        assert_eq!(met, vec![Seen { mark: mark(290, 332_998_508_834), skins: vec![91, 4543], rank: [72, 200, 3] }]);
        // The player arrives on a map: two players and a monster are there, listed in field 14.
        let listed = |actor: Vec<u8>| bytes(14, &actor[2..]); // the same actor, under the map's field
        let map = [number(11, 84_805_897), listed(player(1, 110, 120)), listed(monster()), listed(player(2, 6246, 60)), number(15, 178)].concat();
        let found = definitions.recognise(protocol::Direction::In, &map).expect("recognised");
        assert_eq!(found.name, "map_actors");
        let met = Seen::read_all(294, &found.content);
        assert_eq!(met.iter().map(|seen| (seen.skins[0], seen.rank[1])).collect::<Vec<_>>(), vec![(110, 120), (6246, 60)]);
        // Nothing of a name is kept, and nothing of it may leave.
        let kept = definitions.described(protocol::Direction::In, &arriving).expect("described");
        assert!(!kept.windows(7).any(|window| window == b"Someone"));
        assert!(!kept.windows(6).any(|window| window == &varint(332_998_508_834)[..]));
    }

    #[test]
    fn minutes_are_counted_by_clock_hour_and_by_server() {
        let mut noted = Noted::default();
        // A message every second for ninety minutes on one server, the last thirty also on another.
        for second in 0..90 * 60 {
            noted.heard(290, START + second * 1000, None);
            if second >= 60 * 60 {
                noted.heard(294, START + second * 1000 + 1, None);
            }
        }
        let told = noted.to_tell();
        let minutes: Vec<(u32, u64, u32)> = told.iter().map(|told| (told.server, told.hour - START / 3_600_000, told.minutes)).collect();
        assert_eq!(minutes, vec![(290, 0, 60), (290, 1, 30), (294, 1, 30)]);
    }

    #[test]
    fn a_character_is_told_once_an_hour_however_often_it_comes_by() {
        let mut noted = Noted::default();
        assert!(noted.saw(290, START, someone("a")));
        assert!(!noted.saw(290, START + 60_000, someone("a")));
        assert!(noted.saw(290, START + 61_000, someone("b")));
        assert!(noted.saw(290, START + 3_600_000, someone("a")));
        assert!(noted.saw(294, START, someone("a")));
        assert_eq!(noted.to_tell().iter().map(|told| told.seen.len()).collect::<Vec<_>>(), vec![2, 1, 1]);
    }

    #[test]
    fn what_the_service_took_is_not_told_again_and_what_came_since_is() {
        let mut noted = Noted::default();
        for minute in 0..10 {
            noted.heard(290, START + minute * 60_000, None);
        }
        noted.saw(290, START, someone("a"));
        let first = noted.to_tell();
        // More happens while the first telling is on its way.
        noted.heard(290, START + 10 * 60_000, None);
        noted.saw(290, START + 10 * 60_000, someone("b"));
        noted.told(&first, START / 3_600_000);
        let second = noted.to_tell();
        assert_eq!((second.len(), second[0].minutes, second[0].seen.clone()), (1, 11, vec![someone("b")]));
        noted.told(&second, START / 3_600_000);
        assert!(noted.to_tell().is_empty());
        // The hour is still running: it is kept, so that "a" is not told a second time.
        assert!(!noted.saw(290, START + 20 * 60_000, someone("a")));
        // Once the hour is over and told, it is let go.
        noted.told(&[], START / 3_600_000 + 1);
        assert!(noted.slices.is_empty());
    }

    #[test]
    fn the_mark_is_the_same_everywhere_and_is_not_the_number() {
        assert_eq!(mark(290, 332_998_508_834), mark(290, 332_998_508_834));
        assert_ne!(mark(290, 332_998_508_834), mark(294, 332_998_508_834));
        assert_eq!(mark(290, 332_998_508_834).len(), 24);
        assert!(!mark(290, 332_998_508_834).contains("332998508834"));
    }

    #[test]
    fn only_marks_numbers_and_minutes_are_told() {
        let mut noted = Noted::default();
        noted.heard(290, START, None);
        noted.saw(290, START, someone("a"));
        let told = serde_json::json!({ "hours": noted.to_tell() }).to_string();
        assert_eq!(told, format!(r#"{{"hours":[{{"hour":{},"minutes":1,"seen":[{{"mark":"a","rank":[72,200,3],"skins":[91]}}],"server":290}}]}}"#, START / 3_600_000));
    }

    #[test]
    fn what_is_noted_survives_a_restart_and_switching_off_lets_go_of_it() {
        let file = std::env::temp_dir().join(format!("background-test-{}.json", std::process::id()));
        let _ = fs::remove_file(&file);
        let background = Background::open(Some(file.clone()));
        for minute in 0..5 {
            background.heard(&signed_in(), 290, START + minute * 60_000, None);
        }
        let again = Background::open(Some(file.clone()));
        assert_eq!(again.noted.lock().expect("background").to_tell()[0].minutes, 5);
        again.forget();
        assert!(Background::open(Some(file.clone())).noted.lock().expect("background").to_tell().is_empty());
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn the_character_played_is_the_one_found_in_every_map_list_of_its_connection() {
        let definitions = protocol::Definitions::parse(protocol::BUNDLED).expect("bundled definitions are valid");
        let listed = |actor: Vec<u8>| bytes(14, &actor[2..]);
        let map = |players: &[(u64, u64)]| {
            let actors: Vec<u8> = players.iter().flat_map(|&(identifier, level)| listed(player(identifier, 91, level))).collect();
            let message = [number(11, 84_805_897), actors, listed(monster()), number(15, 178)].concat();
            let found = definitions.recognise(protocol::Direction::In, &message).expect("recognised");
            assert_eq!(found.name, "map_actors");
            found.content
        };
        let mut played = Played::default();
        assert_eq!(played.one(), None);
        // The first map has three players on it: any of them could be the one played.
        played.arrived(290, &map(&[(7, 150), (8, 60), (9, 200)]));
        assert_eq!(played.one(), None);
        // The next one leaves no doubt. It is kept as last listed: a level gained shows.
        played.arrived(290, &map(&[(10, 33), (7, 151)]));
        assert_eq!(played.one(), Some(&Seen { mark: mark(290, 7), skins: vec![91, 4543], rank: [72, 151, 3] }));
        played.arrived(290, &map(&[(7, 151), (11, 90)]));
        assert_eq!(played.one().map(|seen| seen.mark.clone()), Some(mark(290, 7)));
        // Another character is played on this connection: it starts again from its first map.
        played.arrived(290, &map(&[(12, 80), (13, 20)]));
        assert_eq!(played.one(), None);
        played.arrived(290, &map(&[(12, 80)]));
        assert_eq!(played.one().map(|seen| seen.mark.clone()), Some(mark(290, 12)));
        // Two characters that go everywhere together: neither is taken for the one played.
        let mut together = Played::default();
        together.arrived(290, &map(&[(20, 200), (21, 200), (22, 5)]));
        together.arrived(290, &map(&[(21, 200), (20, 200)]));
        assert_eq!(together.one(), None);
    }

    #[test]
    fn the_character_played_marks_the_players_notes_only_after_three_different_maps() {
        let definitions = protocol::Definitions::parse(protocol::BUNDLED).expect("bundled definitions are valid");
        let listed = |actor: Vec<u8>| bytes(14, &actor[2..]);
        let map = |on: u64, players: &[(u64, u64)]| {
            let actors: Vec<u8> = players.iter().flat_map(|&(identifier, level)| listed(player(identifier, 91, level))).collect();
            let message = [number(11, on), actors, listed(monster()), number(15, 178)].concat();
            let found = definitions.recognise(protocol::Direction::In, &message).expect("recognised");
            // The number of the map is read here and never leaves.
            assert_eq!(found.content.get("map").and_then(Value::number), Some(on));
            assert!(!definitions.described(protocol::Direction::In, &message).expect("described").windows(4).any(|window| window == &number(11, on)[..4]));
            found.content
        };
        let mut played = Played::default();
        played.arrived(290, &map(84_805_897, &[(7, 150), (8, 60)]));
        played.arrived(290, &map(84_805_898, &[(7, 150)]));
        // One character left, but on two maps only: sure enough for the hours played, not for the notes.
        assert!(played.one().is_some() && played.sure().is_none());
        // The same map again proves nothing more.
        played.arrived(290, &map(84_805_898, &[(7, 150), (9, 10)]));
        assert_eq!(played.sure(), None);
        played.arrived(290, &map(84_805_899, &[(7, 150), (9, 10)]));
        assert_eq!(played.sure(), Some(7));
        // Another character on this connection: it starts again from its first map.
        played.arrived(290, &map(84_805_900, &[(12, 80)]));
        assert_eq!(played.sure(), None);
        // A team that moves together: two characters on every map, however many maps.
        let mut team = Played::default();
        for on in 0..10 {
            team.arrived(290, &map(84_805_000 + on, &[(20, 200), (21, 200), (30 + on, 5)]));
        }
        assert_eq!((team.one(), team.sure()), (None, None));
    }

    #[test]
    fn an_hour_with_the_game_talking_and_no_list_still_carries_the_character_played_once() {
        let mut noted = Noted::default();
        let me = someone("me");
        // Two hours and a half without changing maps, the game talking every second.
        for second in 0..150 * 60 {
            noted.heard(290, START + second * 1000, Some(&me));
        }
        let me_once = vec!["me".to_owned()];
        assert_eq!(marks_told(&noted), vec![(0, 60, me_once.clone()), (1, 60, me_once.clone()), (2, 30, me_once.clone())]);
        // Told, it is not told again within the hour.
        let told = noted.to_tell();
        noted.told(&told, START / 3_600_000 + 2);
        noted.heard(290, START + 150 * 60_000, Some(&me));
        assert_eq!(marks_told(&noted), vec![(2, 31, Vec::new())]);
        // An hour that already has a character met needs nothing more.
        let mut noted = Noted::default();
        noted.saw(290, START, someone("b"));
        noted.heard(290, START, Some(&me));
        assert_eq!(marks_told(&noted), vec![(0, 1, vec!["b".to_owned()])]);
        // Minutes noted before the character played is known: it comes with the next minute.
        let mut noted = Noted::default();
        for minute in 0..5 {
            noted.heard(290, START + minute * 60_000, None);
        }
        assert_eq!(marks_told(&noted), vec![(0, 5, Vec::new())]);
        noted.heard(290, START + 5 * 60_000, Some(&me));
        noted.heard(290, START + 6 * 60_000, Some(&me));
        assert_eq!(marks_told(&noted), vec![(0, 7, me_once)]);
    }

    #[test]
    fn nothing_is_noted_while_the_game_is_silent() {
        let mut noted = Noted::default();
        let me = someone("me");
        // Known, and silent: nothing at all.
        assert!(noted.to_tell().is_empty());
        // The game talks in the first hour and the fourth: nothing of the two in between.
        noted.heard(290, START, Some(&me));
        noted.heard(290, START + 3 * 3_600_000 + 60_000, Some(&me));
        assert_eq!(marks_told(&noted), vec![(0, 1, vec!["me".to_owned()]), (3, 1, vec!["me".to_owned()])]);
    }

    #[test]
    fn signed_out_or_switched_off_nothing_is_noted() {
        let me = someone("me");
        let definitions = protocol::Definitions::parse(protocol::BUNDLED).expect("bundled definitions are valid");
        let arriving = definitions.recognise(protocol::Direction::In, &player(7, 91, 150)).expect("recognised");
        let signed_out = crate::settings::Settings { token: String::new(), ..signed_in() };
        let switched_off = crate::settings::Settings { share_background: false, ..signed_in() };
        let setting_up = crate::settings::Settings { welcoming: true, ..signed_in() };
        for chosen in [signed_out, switched_off, setting_up] {
            // The map lists are not even listened to: the character played is never known.
            assert!(!chosen.listens_to("map_actors") && !chosen.listens_to("character_seen"));
            let background = Background::open(None);
            for minute in 0..90 {
                background.heard(&chosen, 290, START + minute * 60_000, Some(&me));
            }
            background.saw(&chosen, 290, START, &arriving.content);
            assert!(background.noted.lock().expect("background").to_tell().is_empty());
        }
        let background = Background::open(None);
        background.heard(&signed_in(), 290, START, Some(&me));
        background.saw(&signed_in(), 290, START, &arriving.content);
        assert_eq!(background.noted.lock().expect("background").to_tell()[0].seen.len(), 2);
    }
}
