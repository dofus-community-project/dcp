//! What the game says on its own while the player plays.
//!
//! With the application open and the game running, two things are noted without the player
//! doing anything, and told to the service every few minutes:
//!
//! - the time played: for each clock hour and game server, the minutes during which the game
//!   said something. Sixty of them, even over several sessions, earn five points; the service
//!   does the sum. There is no cap per day;
//! - the characters met: those who are where the player arrives and those who come by. Of
//!   each, its level and what it looks like (the numbers the game draws it from, which say
//!   its class), and a mark that stands for it. Its name, its guild and everything else the game says of it stay here. This is
//!   what lets the site say how many players a server has, of which classes and levels.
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

/// Clock hours kept while they wait to be told: beyond three days the service no longer
/// takes them.
const KEPT_HOURS: u64 = 72;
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
        content.get("characters").map(Value::list).unwrap_or_default().iter().filter_map(|character| Self::read(server, character)).collect()
    }

    fn read(server: u32, character: &Value) -> Option<Self> {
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
        Some(Self { mark: mark(server, identifier), skins, rank: [number("first"), number("level"), number("third")] })
    }
}

/// The mark that stands for a character: the same on every machine, and not its number.
fn mark(server: u32, identifier: u64) -> String {
    let digest = Sha1::digest(format!("dcp-seen-1|{server}|{identifier}").as_bytes());
    digest[..12].iter().map(|byte| format!("{byte:02x}")).collect()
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

    /// The game said something. True when a minute was added.
    fn heard(&mut self, server: u32, unix_ms: u64) -> bool {
        let (minute, slice) = (unix_ms / 60_000, self.slice(server, unix_ms));
        if minute <= slice.minute {
            return false;
        }
        slice.minute = minute;
        slice.minutes += 1;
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

    /// The game has just said something on `server`.
    pub fn heard(&self, server: u32, unix_ms: u64) {
        let mut noted = self.noted.lock().expect("background");
        if noted.heard(server, unix_ms) {
            self.save(&noted);
        }
    }

    /// Characters are where the player is: just arrived, or already there when the player came.
    pub fn saw(&self, server: u32, unix_ms: u64, content: &Value) {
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
            noted.heard(290, START + second * 1000);
            if second >= 60 * 60 {
                noted.heard(294, START + second * 1000 + 1);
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
            noted.heard(290, START + minute * 60_000);
        }
        noted.saw(290, START, someone("a"));
        let first = noted.to_tell();
        // More happens while the first telling is on its way.
        noted.heard(290, START + 10 * 60_000);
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
        noted.heard(290, START);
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
            background.heard(290, START + minute * 60_000);
        }
        let again = Background::open(Some(file.clone()));
        assert_eq!(again.noted.lock().expect("background").to_tell()[0].minutes, 5);
        again.forget();
        assert!(Background::open(Some(file.clone())).noted.lock().expect("background").to_tell().is_empty());
        let _ = fs::remove_file(&file);
    }
}
