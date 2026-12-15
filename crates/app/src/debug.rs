//! Trial aids, off unless asked for through the environment.
//!
//! - `DCP_DEBUG`: every event sent to the interface is noted in `events.log`, in the
//!   data folder, with its size.
//! - `DCP_REPLAY`: a recording is played instead of listening to the game, as if its
//!   messages were arriving now from the address given by `DCP_REPLAY_ADDRESS`, to as many
//!   games at once as `DCP_REPLAY_GAMES` says (one by default).
//! - `DCP_NO_READER` (with `DCP_DEBUG`): the capture service is taken as
//!   missing, or as coming from another release when the value is `outdated`, to see what the
//!   window says then without touching the service installed on the machine.
//! - `DCP_WELCOME` (with `DCP_DEBUG`): the first-launch setup is gone through again,
//!   whatever the settings say.
//!
//! The names these variables had in earlier releases (`PLAYER_TOOL_…`) are still accepted.

use std::io::Write;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reader::channel::Record;
use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// Sends an event to the interface, and notes it when asked to.
pub fn tell<T: Serialize + Clone>(app: &AppHandle, name: &str, payload: &T) {
    let _ = app.emit(name, payload.clone());
    note(name, payload);
}

fn text(name: &str) -> Option<String> {
    crate::settings::variable(name)?.into_string().ok()
}

/// Whether the journal is kept.
pub fn on() -> bool {
    crate::settings::variable("DEBUG").is_some()
}

/// While debugging, the reason to take the capture service as unreachable, if asked for.
pub fn without_reader() -> Option<std::io::Error> {
    let asked = text("NO_READER").filter(|_| on())?;
    Some(if asked == "outdated" { std::io::ErrorKind::InvalidData.into() } else { std::io::ErrorKind::NotFound.into() })
}

/// Writes to the journal, while debugging, without telling the windows.
pub fn note<T: Serialize>(name: &str, payload: &T) {
    if !on() {
        return;
    }
    let Some(file) = crate::settings::folder().map(|folder| folder.join("events.log")) else {
        return;
    };
    let text = serde_json::to_string(payload).unwrap_or_default();
    if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let shown: String = text.chars().take(700).collect();
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let _ = writeln!(out, "{now} {name} {} {shown}", text.len());
    }
}

/// The messages of a recording, stamped with the current time. Each line of a recording is
/// `{"t": seconds, "in": bool, "type": name, "raw": hex frame}`.
pub fn replay() -> Option<impl Iterator<Item = Record>> {
    let path = text("REPLAY")?;
    let address: Ipv4Addr = text("REPLAY_ADDRESS")?.parse().ok()?;
    let text = std::fs::read_to_string(path).ok()?;
    let lines: Vec<String> = text.lines().map(str::to_owned).collect();
    // As many games as asked, each on a connection of its own, told the same things in turn.
    let games: u16 = self::text("REPLAY_GAMES").and_then(|games| games.parse().ok()).unwrap_or(1).clamp(1, 64);
    Some(lines.into_iter().filter_map(move |line| {
        let entry: serde_json::Value = serde_json::from_str(&line).ok()?;
        let raw = entry["raw"].as_str()?;
        let bytes = (0..raw.len() / 2).map(|i| u8::from_str_radix(&raw[2 * i..2 * i + 2], 16)).collect::<Result<Vec<u8>, _>>().ok()?;
        std::thread::sleep(Duration::from_millis(3));
        let incoming = entry["in"].as_bool()?;
        Some((0..games).map(move |game| Record {
            incoming,
            server: SocketAddrV4::new(address, reader::GAME_PORT),
            client: 50_000 + game,
            unix_ms: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64),
            bytes: bytes.clone(),
        }))
    }).flatten())
}

/// Checks, when `DCP_SELFTEST` is set, that the desktop copy shows the same thing as a
/// plain photograph of the screen, and how long each takes. The result goes to `events.log`.
pub fn check_desktop() {
    if crate::settings::variable("SELFTEST").is_none() {
        return;
    }
    let report = || -> Option<String> {
        let area = crate::game::Area { x: 200, y: 200, width: 600, height: 400 };
        let mut copy = crate::desktop::Desktop::following(area.x, area.y)?;
        let mut pictured = false;
        for _ in 0..20 {
            pictured |= copy.refresh(Duration::from_millis(100), &[])?;
            if pictured {
                break;
            }
        }
        let started = std::time::Instant::now();
        let mut fast = Vec::new();
        for _ in 0..50 {
            let _ = copy.refresh(Duration::from_millis(0), &[]);
            fast = copy.read(area)?;
        }
        let per_read = started.elapsed().as_secs_f64() * 1000.0 / 50.0;
        let started = std::time::Instant::now();
        let slow = crate::game::picture(area)?;
        let photograph = started.elapsed().as_secs_f64() * 1000.0;
        let same = fast.chunks_exact(4).zip(slow.chunks_exact(4)).filter(|(a, b)| (0..3).all(|i| a[i].abs_diff(b[i]) <= 3)).count();
        Some(format!("pictured {pictured}, {same} of {} pixels alike, {per_read:.2} ms per read against {photograph:.2} ms for a photograph", fast.len() / 4))
    };
    let line = report().unwrap_or_else(|| "desktop copy unavailable".to_owned());
    if let Some(file) = crate::settings::folder().map(|folder| folder.join("events.log")) {
        if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
            let _ = writeln!(out, "selftest {line}");
        }
    }
}

/// Where the time of the screen-following thread goes, written to the journal every few
/// seconds while debugging.
pub struct Load {
    since: std::time::Instant,
    pub frames: u32,
    pub looks: u32,
    /// Waiting for the next picture included.
    pub refresh: std::time::Duration,
    pub check: std::time::Duration,
    pub look: std::time::Duration,
    pub list: std::time::Duration,
    /// Of which, reading the list's strip, and how many times.
    pub strip: std::time::Duration,
    pub strips: u32,
}

impl Default for Load {
    fn default() -> Self {
        let zero = std::time::Duration::ZERO;
        Self { since: std::time::Instant::now(), frames: 0, looks: 0, refresh: zero, check: zero, look: zero, list: zero, strip: zero, strips: 0 }
    }
}

impl Load {
    pub fn report(&mut self, app: &AppHandle) {
        if self.since.elapsed() < std::time::Duration::from_secs(5) {
            return;
        }
        if crate::settings::variable("DEBUG").is_some() && self.frames > 0 {
            let ms = |d: std::time::Duration| d.as_millis() as u64;
            tell(app, "load", &serde_json::json!({ "frames": self.frames, "looks": self.looks, "refresh_ms": ms(self.refresh), "check_ms": ms(self.check), "look_ms": ms(self.look), "list_ms": ms(self.list), "strip_ms": ms(self.strip), "strips": self.strips }));
        }
        *self = Self::default();
    }
}
