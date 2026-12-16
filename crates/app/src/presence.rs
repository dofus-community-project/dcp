//! Whether the game is open, and whether it is on a server the application hears.
//!
//! What the window and the icon say of the game is drawn from facts that hold at the moment
//! they are read, never from the last message heard: a player standing still receives almost
//! nothing, and a game that was closed says nothing either, so silence proves nothing. Every
//! second, Windows is asked two things, as the Task Manager shows them:
//!
//! - which programs are running: each `Dofus.exe` is one game open. Only their names are
//!   looked at, nothing is read from them;
//! - which connections are open, and which program holds each (see `owners`): a game that
//!   holds a connection to the game's port is on a server. One that is closed, killed or that
//!   has crashed holds none, since Windows ends a program's connections with the program, and
//!   back at the login screen the connection to the server is over too.
//!
//! A connection to the game's port held by another program counts only once the capture has
//! heard the game's own messages on it: the game is then reached through that program (a
//! proxy), and it stops counting when that connection ends.
//!
//! A connection that ends while its game is still running is kept for `GRACE` before the game
//! is said to have left its server: changing server or character closes one connection and
//! opens another, and that is not leaving. A game whose program has ended is gone at once.
//! Should Windows' list of connections be unreadable, nothing is concluded from it: the
//! connections heard lately stand in for it, and a game that has ended still ends.
//!
//! Nothing of this is kept or sent: it only says what the window and the icon show, and
//! whether an update may restart the application now.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};
use windows::Win32::Foundation::{CloseHandle, ERROR_NO_MORE_FILES};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};

use crate::owners::Held;

/// How often Windows is asked.
const EVERY: Duration = Duration::from_secs(1);
/// How long a connection that has ended is still counted while its game runs.
const GRACE: Duration = Duration::from_secs(5);
/// How long a connection heard stands in for Windows' list when that list cannot be read.
const HEARD_LATELY: Duration = Duration::from_secs(120);
/// How long what was heard of a connection is remembered at all.
const HEARD_KEPT: Duration = Duration::from_secs(1800);

/// A connection of a game: the address of its server, and the port it leaves from on this machine.
pub type Key = (Ipv4Addr, u16);

/// When the capture last delivered a message of each connection. Filled by the reading side.
#[derive(Clone, Default)]
pub struct Heard(Arc<Mutex<HashMap<Key, Instant>>>);

impl Heard {
    pub fn note(&self, key: Key) {
        self.0.lock().expect("heard").insert(key, Instant::now());
    }

    /// The connections heard within `within`, or ever (as remembered) when `None`.
    fn keys(&self, within: Option<Duration>) -> HashSet<Key> {
        let mut heard = self.0.lock().expect("heard");
        heard.retain(|_, at| at.elapsed() < HEARD_KEPT);
        heard.iter().filter(|(_, at)| within.is_none_or(|within| at.elapsed() < within)).map(|(key, _)| *key).collect()
    }
}

/// What Windows said at one moment, and what was heard.
#[derive(Debug, Default)]
pub struct Facts {
    /// Every running program, by process identifier, and whether it is the game. `None` when
    /// the list could not be read.
    pub programs: Option<HashMap<u32, bool>>,
    /// The machine's open connections. `None` when the list could not be read.
    pub connections: Option<Vec<Held>>,
    /// Connections on which the game's messages were heard.
    pub heard: HashSet<Key>,
    /// Connections heard lately, standing in for Windows' list when it could not be read.
    pub heard_lately: HashSet<Key>,
}

#[derive(Debug, Clone, Copy)]
struct Session {
    /// The program that holds the connection, when Windows has said.
    program: Option<u32>,
    /// When Windows (or, failing it, the capture) last showed it open.
    seen: Instant,
}

/// What is known of the games, from one moment to the next.
#[derive(Debug, Default)]
pub struct Presence {
    sessions: HashMap<Key, Session>,
    games: BTreeSet<u32>,
}

/// Where the games stand.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    /// The programs of the games that are open.
    pub games: BTreeSet<u32>,
    /// The connections of the games to their servers.
    pub sessions: Vec<Key>,
}

impl Presence {
    /// Takes what Windows says at `now` and returns where the games stand.
    pub fn update(&mut self, now: Instant, facts: &Facts) -> Seen {
        // Whether a program is still running; `None` when Windows could not say.
        let running = |program: u32| facts.programs.as_ref().map(|programs| programs.contains_key(&program));
        let is_game = |program: u32| facts.programs.as_ref().is_some_and(|programs| programs.get(&program) == Some(&true));
        let listed: Vec<(Key, Option<u32>)> = match &facts.connections {
            Some(held) => held
                .iter()
                .filter(|one| one.remote_port == reader::GAME_PORT)
                .map(|one| ((one.remote, one.local_port), Some(one.program)))
                .filter(|(key, program)| program.is_some_and(is_game) || facts.heard.contains(key))
                .collect(),
            // Nothing can be concluded from a list that could not be read: what was heard
            // lately stands in for it, under the program already known to hold it.
            None => facts.heard_lately.iter().map(|key| (*key, self.sessions.get(key).and_then(|session| session.program))).collect(),
        };
        let shown: HashSet<Key> = listed.iter().map(|(key, _)| *key).collect();
        // A game holds one connection to its server: one it no longer lists is behind it.
        let holding: HashSet<u32> = listed.iter().filter_map(|(_, program)| *program).collect();
        for (key, program) in listed {
            self.sessions.insert(key, Session { program, seen: now });
        }
        self.sessions.retain(|key, session| {
            if shown.contains(key) {
                return true;
            }
            let program_ended = session.program.and_then(running) == Some(false);
            let replaced = session.program.is_some_and(|program| holding.contains(&program));
            !program_ended && !replaced && now.saturating_duration_since(session.seen) < GRACE
        });
        let holders = self.sessions.values().filter_map(|session| session.program);
        self.games = match &facts.programs {
            Some(programs) => programs.iter().filter(|(_, game)| **game).map(|(program, _)| *program).chain(holders).collect(),
            // The list of programs could not be read: nothing is concluded, those known stay.
            None => self.games.iter().copied().chain(holders).collect(),
        };
        let mut sessions: Vec<Key> = self.sessions.keys().copied().collect();
        sessions.sort_unstable();
        Seen { games: self.games.clone(), sessions }
    }
}

/// What the window and the icon say of the game.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Game {
    /// A game is open.
    pub open: bool,
    /// A game is on a server.
    pub playing: bool,
    /// The servers of the games that are on one, by name, when known.
    pub servers: Vec<String>,
}

/// The latest `Game`, shared with whatever tells the windows.
#[derive(Default)]
pub struct Now(Mutex<Game>);

impl Now {
    pub fn get(&self) -> Game {
        self.0.lock().expect("game").clone()
    }

    fn set(&self, game: Game) {
        *self.0.lock().expect("game") = game;
    }
}

/// The program a recording played instead of the game stands for.
const REPLAYED: u32 = u32::MAX;

/// Asks Windows where the games stand, every second, and has the windows told. `name` gives
/// the name of the server at an address, when known. `replaying`: a recording is played
/// instead of listening to the game, and what it says stands for the game.
pub fn watch(app: AppHandle, heard: Heard, name: impl Fn(Ipv4Addr) -> Option<(u32, String)> + Send + 'static, replaying: bool) {
    std::thread::spawn(move || {
        let mut presence = Presence::default();
        loop {
            let facts = if replaying {
                let heard = heard.keys(None);
                let connections = heard.iter().map(|(remote, port)| Held { local_port: *port, remote: *remote, remote_port: reader::GAME_PORT, program: REPLAYED }).collect();
                Facts { programs: Some(HashMap::from([(REPLAYED, true)])), connections: Some(connections), heard, heard_lately: HashSet::new() }
            } else {
                Facts { programs: running(), connections: crate::owners::connections(), heard: heard.keys(None), heard_lately: heard.keys(Some(HEARD_LATELY)) }
            };
            let seen = presence.update(Instant::now(), &facts);
            let mut servers: Vec<(u32, String)> = seen.sessions.iter().filter_map(|(address, _)| name(*address)).collect();
            servers.sort_unstable();
            servers.dedup();
            let game = Game { open: !seen.games.is_empty(), playing: !seen.sessions.is_empty(), servers: servers.into_iter().map(|(_, name)| name).collect() };
            app.state::<Now>().set(game);
            // Told every time, not only on a change: whatever else tells the windows at the
            // same moment, the last word is this one (`publish` says nothing twice).
            crate::republish(&app);
            std::thread::sleep(EVERY);
        }
    });
}

/// Every running program, and whether it is the game: only the names of their files are
/// looked at. `None` when Windows could not list them.
pub fn running() -> Option<HashMap<u32, bool>> {
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut programs = HashMap::new();
        let mut next = Process32FirstW(snapshot, &mut entry);
        while next.is_ok() {
            let length = entry.szExeFile.iter().position(|unit| *unit == 0).unwrap_or(entry.szExeFile.len());
            let file = String::from_utf16_lossy(&entry.szExeFile[..length]);
            programs.insert(entry.th32ProcessID, crate::game::is_game_file(&file));
            next = Process32NextW(snapshot, &mut entry);
        }
        let _ = CloseHandle(snapshot);
        // Only a list read to its end says which programs are not running.
        match next {
            Err(error) if error.code() == ERROR_NO_MORE_FILES.to_hresult() && !programs.is_empty() => Some(programs),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER: [u8; 4] = [54, 75, 207, 24];
    const OTHER: [u8; 4] = [52, 31, 96, 105];
    const GAME: u32 = 31_808;
    const SECOND_GAME: u32 = 31_900;

    fn connection(remote: [u8; 4], port: u16, program: u32) -> Held {
        Held { local_port: port, remote: remote.into(), remote_port: reader::GAME_PORT, program }
    }

    /// Windows' lists at one moment: the games running, other programs, the connections.
    fn facts(games: &[u32], connections: &[Held]) -> Facts {
        let mut programs: HashMap<u32, bool> = games.iter().map(|program| (*program, true)).collect();
        programs.extend([(4, false), (700, false), (12_000, false)]);
        Facts { programs: Some(programs), connections: Some(connections.to_vec()), ..Facts::default() }
    }

    /// Feeds one moment every second from `start`, `seconds` times, and returns the last word.
    fn run(presence: &mut Presence, start: Instant, from: u64, seconds: u64, facts: &Facts) -> Seen {
        let mut seen = Seen::default();
        for second in from..from + seconds {
            seen = presence.update(start + Duration::from_secs(second), facts);
        }
        seen
    }

    fn playing(seen: &Seen) -> bool {
        !seen.sessions.is_empty()
    }

    #[test]
    fn a_game_on_its_server_is_heard_and_closing_it_is_seen_at_once() {
        let (mut presence, start) = (Presence::default(), Instant::now());
        let on = facts(&[GAME], &[connection(SERVER, 53_625, GAME)]);
        let seen = run(&mut presence, start, 0, 3, &on);
        assert!(playing(&seen) && seen.games == BTreeSet::from([GAME]));
        // Closed normally: the game ends its connection, then its program ends. The program
        // still runs for a moment without its connection: still on its server for that moment.
        let closing = facts(&[GAME], &[]);
        assert!(playing(&presence.update(start + Duration::from_secs(3), &closing)));
        let closed = facts(&[], &[]);
        let seen = presence.update(start + Duration::from_secs(4), &closed);
        assert!(!playing(&seen) && seen.games.is_empty());
    }

    #[test]
    fn a_game_killed_or_crashed_is_gone_the_next_second_even_if_its_connection_lingers() {
        let (mut presence, start) = (Presence::default(), Instant::now());
        run(&mut presence, start, 0, 2, &facts(&[GAME], &[connection(SERVER, 53_625, GAME)]));
        // Killed: no goodbye to the server. Windows no longer lists its program; whatever
        // it says of the connection, the game is gone.
        let seen = presence.update(start + Duration::from_secs(2), &facts(&[], &[]));
        assert!(!playing(&seen) && seen.games.is_empty());
        // Should Windows still list the connection under a program that has ended, it does
        // not belong to a game: nothing is open.
        let mut presence = Presence::default();
        run(&mut presence, start, 0, 2, &facts(&[GAME], &[connection(SERVER, 53_625, GAME)]));
        let seen = presence.update(start + Duration::from_secs(2), &facts(&[], &[connection(SERVER, 53_625, GAME)]));
        assert!(!playing(&seen) && seen.games.is_empty());
    }

    #[test]
    fn back_at_the_login_screen_the_game_is_open_and_no_longer_on_a_server() {
        let (mut presence, start) = (Presence::default(), Instant::now());
        run(&mut presence, start, 0, 10, &facts(&[GAME], &[connection(SERVER, 53_625, GAME)]));
        // Disconnected: the program runs, its connection has ended. Within the grace it is
        // still said to be on its server, and once the grace is over, no longer.
        let login = facts(&[GAME], &[]);
        let during = run(&mut presence, start, 10, 4, &login);
        assert!(playing(&during));
        let after = run(&mut presence, start, 14, 2, &login);
        assert!(!playing(&after) && after.games == BTreeSet::from([GAME]));
        // It stays that way for as long as it lasts: silence changes nothing.
        let later = run(&mut presence, start, 16, 600, &login);
        assert!(!playing(&later) && later.games == BTreeSet::from([GAME]));
    }

    #[test]
    fn changing_server_or_character_never_shows_the_game_off_its_server() {
        let (mut presence, start) = (Presence::default(), Instant::now());
        run(&mut presence, start, 0, 5, &facts(&[GAME], &[connection(SERVER, 53_625, GAME)]));
        // The game leaves the first server, has no connection for three seconds, then is on
        // another server: on a server throughout, and only the new one is named after.
        let between = run(&mut presence, start, 5, 3, &facts(&[GAME], &[]));
        assert!(playing(&between));
        let seen = presence.update(start + Duration::from_secs(8), &facts(&[GAME], &[connection(OTHER, 53_700, GAME)]));
        assert_eq!(seen.sessions, vec![(OTHER.into(), 53_700)]);
        // Both listed for a moment (the first one closing): the newer is the only one counted
        // once the older is no longer listed, and the older goes at once.
        let both = presence.update(start + Duration::from_secs(9), &facts(&[GAME], &[connection(OTHER, 53_700, GAME), connection(SERVER, 53_800, GAME)]));
        assert_eq!(both.sessions.len(), 2);
        let seen = presence.update(start + Duration::from_secs(10), &facts(&[GAME], &[connection(SERVER, 53_800, GAME)]));
        assert_eq!(seen.sessions, vec![(SERVER.into(), 53_800)]);
    }

    #[test]
    fn of_two_games_the_one_closed_goes_and_the_other_stays_on_its_server() {
        let (mut presence, start) = (Presence::default(), Instant::now());
        let two = facts(&[GAME, SECOND_GAME], &[connection(SERVER, 53_625, GAME), connection(OTHER, 53_626, SECOND_GAME)]);
        let seen = run(&mut presence, start, 0, 3, &two);
        assert_eq!((seen.games.len(), seen.sessions.len()), (2, 2));
        let seen = presence.update(start + Duration::from_secs(3), &facts(&[SECOND_GAME], &[connection(OTHER, 53_626, SECOND_GAME)]));
        assert_eq!((seen.games, seen.sessions), (BTreeSet::from([SECOND_GAME]), vec![(OTHER.into(), 53_626)]));
        // And the other way round: the second game goes to the login screen, the first plays on.
        let mut presence = Presence::default();
        run(&mut presence, start, 0, 3, &two);
        let seen = run(&mut presence, start, 3, 6, &facts(&[GAME, SECOND_GAME], &[connection(SERVER, 53_625, GAME)]));
        assert_eq!((seen.games.len(), seen.sessions), (2, vec![(SERVER.into(), 53_625)]));
    }

    #[test]
    fn a_game_closed_then_opened_again_is_seen_each_time() {
        let (mut presence, start) = (Presence::default(), Instant::now());
        run(&mut presence, start, 0, 3, &facts(&[GAME], &[connection(SERVER, 53_625, GAME)]));
        assert!(!playing(&presence.update(start + Duration::from_secs(3), &facts(&[], &[]))));
        // Opened again: another program, another connection.
        let open = presence.update(start + Duration::from_secs(4), &facts(&[40_000], &[]));
        assert!(!playing(&open) && open.games == BTreeSet::from([40_000]));
        let on = presence.update(start + Duration::from_secs(9), &facts(&[40_000], &[connection(SERVER, 54_000, 40_000)]));
        assert!(playing(&on) && on.sessions == vec![(SERVER.into(), 54_000)]);
    }

    #[test]
    fn started_before_or_after_the_game_it_says_the_same() {
        let start = Instant::now();
        // After: the first moment already shows the game on its server, before it says anything.
        let mut after = Presence::default();
        assert!(playing(&after.update(start, &facts(&[GAME], &[connection(SERVER, 53_625, GAME)]))));
        // Before: nothing, then the game open, then on its server.
        let mut before = Presence::default();
        let nothing = before.update(start, &facts(&[], &[]));
        assert!(!playing(&nothing) && nothing.games.is_empty());
        assert!(!playing(&before.update(start + Duration::from_secs(20), &facts(&[GAME], &[]))));
        assert!(playing(&before.update(start + Duration::from_secs(60), &facts(&[GAME], &[connection(SERVER, 53_625, GAME)]))));
    }

    #[test]
    fn a_player_standing_still_for_hours_stays_heard() {
        // Nothing heard at all: the connection open and the program running are what count.
        let (mut presence, start) = (Presence::default(), Instant::now());
        let on = facts(&[GAME], &[connection(SERVER, 53_625, GAME)]);
        for second in 0..4 * 3600 {
            assert!(playing(&presence.update(start + Duration::from_secs(second), &on)));
        }
    }

    #[test]
    fn after_sleep_or_a_lost_network_what_windows_says_on_waking_is_what_counts() {
        let (mut presence, start) = (Presence::default(), Instant::now());
        run(&mut presence, start, 0, 3, &facts(&[GAME], &[connection(SERVER, 53_625, GAME)]));
        // Hours later (asleep): the connection was dropped meanwhile and the game is at its
        // login screen. No grace is owed to a connection last seen hours ago: off its server
        // at the first look.
        let waking = start + Duration::from_secs(5 * 3600);
        let seen = presence.update(waking, &facts(&[GAME], &[]));
        assert!(!playing(&seen) && seen.games == BTreeSet::from([GAME]));
        // Or the game still holds its connection for a moment on waking, then lets it go as it
        // finds the server gone (as with a lost network): the grace, then off its server.
        let mut presence = Presence::default();
        run(&mut presence, start, 0, 3, &facts(&[GAME], &[connection(SERVER, 53_625, GAME)]));
        assert!(playing(&presence.update(waking, &facts(&[GAME], &[connection(SERVER, 53_625, GAME)]))));
        let seen = presence.update(waking + Duration::from_secs(1), &facts(&[GAME], &[]));
        assert!(playing(&seen));
        let seen = run(&mut presence, waking, 6, 1, &facts(&[GAME], &[]));
        assert!(!playing(&seen) && !seen.games.is_empty());
        // Woken with the game closed while asleep: nothing.
        let mut presence = Presence::default();
        run(&mut presence, start, 0, 3, &facts(&[GAME], &[connection(SERVER, 53_625, GAME)]));
        assert_eq!(presence.update(waking, &facts(&[], &[])), Seen::default());
    }

    #[test]
    fn another_program_on_the_game_port_counts_only_once_the_game_is_heard_through_it() {
        let (mut presence, start) = (Presence::default(), Instant::now());
        // Something else talks to a port 5555 somewhere: not a game.
        let stranger = facts(&[], &[connection(OTHER, 60_000, 700)]);
        let seen = presence.update(start, &stranger);
        assert!(!playing(&seen) && seen.games.is_empty());
        // The game reached through a program that relays it: once its messages are heard on
        // that connection, it counts, and it stops counting when that connection ends.
        let mut relayed = facts(&[], &[connection(SERVER, 60_001, 700)]);
        relayed.heard.insert((SERVER.into(), 60_001));
        let seen = presence.update(start + Duration::from_secs(1), &relayed);
        assert!(playing(&seen) && seen.games == BTreeSet::from([700]));
        let mut ended = facts(&[], &[]);
        ended.heard = relayed.heard.clone();
        let seen = run(&mut presence, start, 2, 6, &ended);
        assert!(!playing(&seen) && seen.games.is_empty());
    }

    #[test]
    fn when_windows_cannot_say_nothing_is_concluded_and_an_ended_game_still_ends() {
        let (mut presence, start) = (Presence::default(), Instant::now());
        run(&mut presence, start, 0, 3, &facts(&[GAME], &[connection(SERVER, 53_625, GAME)]));
        // The connections could not be read, nothing heard lately (a player standing still):
        // within the grace still on its server; and the game itself still open.
        let unreadable = Facts { connections: None, ..facts(&[GAME], &[]) };
        assert!(playing(&presence.update(start + Duration::from_secs(3), &unreadable)));
        // Heard lately: that stands for the list.
        let mut heard = Facts { connections: None, ..facts(&[GAME], &[]) };
        heard.heard_lately.insert((SERVER.into(), 53_625));
        assert!(playing(&run(&mut presence, start, 4, 30, &heard)));
        // The programs could not be read either: the game known stays open.
        let blind = Facts { programs: None, connections: None, ..Facts::default() };
        let seen = run(&mut presence, start, 34, 10, &blind);
        assert!(!playing(&seen) && seen.games == BTreeSet::from([GAME]));
        // Readable again, the game closed: gone.
        assert_eq!(presence.update(start + Duration::from_secs(45), &facts(&[], &[])), Seen::default());
    }

    #[test]
    fn the_list_of_programs_says_which_are_the_game() {
        let programs = running().expect("Windows lists the programs");
        assert_eq!(programs.get(&std::process::id()), Some(&false));
        assert!(programs.len() > 10);
    }

    /// What a stand-in for the game does, when this very test program is started as one (see
    /// the trial below): it connects to the game port opened by the trial, then obeys its input,
    /// one word a line. `leave`: ends its connection and keeps running, as the game does back at
    /// the login screen. `quit`: ends its connection and stops, as a game closed normally.
    #[test]
    #[ignore = "started by the trial below, as a stand-in for the game"]
    fn stand_in() {
        use std::io::BufRead;
        use std::net::{Shutdown, TcpStream};
        let Some(port) = std::env::var("DCP_STAND_IN").ok().and_then(|port| port.parse::<u16>().ok()) else {
            return;
        };
        let mut connection = Some(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).expect("connected"));
        for line in std::io::stdin().lock().lines() {
            let word = line.unwrap_or_default();
            if let Some(open) = connection.take() {
                let _ = open.shutdown(Shutdown::Both);
            }
            if word.trim() == "quit" {
                break;
            }
        }
    }

    /// The real thing, on this machine: stand-ins for the game (this test program, under the
    /// game's file name) connect to a game port opened here; then one is killed, one goes back
    /// to the login screen and later quits, and one opened afterwards is closed normally. What
    /// Windows lists is read as the application reads it. Every game actually running on the
    /// machine is left out of what is checked.
    #[test]
    fn stand_ins_for_the_game_are_seen_open_on_their_server_and_gone() {
        use std::io::Write;
        use std::net::TcpListener;
        use std::process::{Child, Command, Stdio};
        let Ok(server) = TcpListener::bind((Ipv4Addr::LOCALHOST, reader::GAME_PORT)) else {
            eprintln!("the game port is taken on this machine: trial skipped");
            return;
        };
        let folder = std::env::temp_dir().join(format!("presence-trial-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        let game = folder.join("Dofus.exe");
        std::fs::copy(std::env::current_exe().expect("this program"), &game).expect("stand-in");
        let mut accepted = Vec::new();
        let mut start = || -> Child {
            let child = Command::new(&game)
                .args(["presence::tests::stand_in", "--exact", "--ignored", "--test-threads=1"])
                .env("DCP_STAND_IN", reader::GAME_PORT.to_string())
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .expect("stand-in started");
            accepted.push(server.accept().expect("stand-in connected").0);
            child
        };
        let say = |child: &mut Child, word: &str| writeln!(child.stdin.as_mut().expect("input"), "{word}").expect("said");
        let mut presence = Presence::default();
        // The stand-ins among the games open, and those of them on a server.
        let mut look = |mine: &[u32]| -> (BTreeSet<u32>, BTreeSet<u32>) {
            let connections = crate::owners::connections();
            let seen = presence.update(Instant::now(), &Facts { programs: running(), connections: connections.clone(), ..Facts::default() });
            let holder = |port: u16| connections.iter().flatten().find(|one| one.local_port == port).map(|one| one.program);
            let held = presence.sessions.iter().filter(|(key, _)| key.0 == Ipv4Addr::LOCALHOST).filter_map(|(key, session)| session.program.or_else(|| holder(key.1)));
            (seen.games.into_iter().filter(|program| mine.contains(program)).collect(), held.filter(|program| mine.contains(program)).collect())
        };
        let wait = |milliseconds: u64| std::thread::sleep(Duration::from_millis(milliseconds));
        let (mut first, mut second) = (start(), start());
        let (one, two) = (first.id(), second.id());
        wait(300);
        // Two games open, each on its server.
        assert_eq!(look(&[one, two]), (BTreeSet::from([one, two]), BTreeSet::from([one, two])));
        // The first is killed: it says no goodbye. Gone at the next look; the second plays on.
        first.kill().expect("killed");
        let _ = first.wait();
        assert_eq!(look(&[one, two]), (BTreeSet::from([two]), BTreeSet::from([two])));
        // The second goes back to the login screen: still on its server for the grace, then
        // open and on no server, for as long as it stays there.
        say(&mut second, "leave");
        wait(300);
        assert_eq!(look(&[two]), (BTreeSet::from([two]), BTreeSet::from([two])));
        wait(GRACE.as_millis() as u64 + 200);
        assert_eq!(look(&[two]), (BTreeSet::from([two]), BTreeSet::new()));
        wait(1_500);
        assert_eq!(look(&[two]), (BTreeSet::from([two]), BTreeSet::new()));
        // Then it quits.
        say(&mut second, "quit");
        let _ = second.wait();
        assert_eq!(look(&[one, two]), (BTreeSet::new(), BTreeSet::new()));
        // Opened afterwards, then closed normally: seen, then gone at the next look.
        let mut third = start();
        let three = third.id();
        wait(300);
        assert_eq!(look(&[three]), (BTreeSet::from([three]), BTreeSet::from([three])));
        say(&mut third, "quit");
        let _ = third.wait();
        assert_eq!(look(&[three]), (BTreeSet::new(), BTreeSet::new()));
        drop(accepted);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
