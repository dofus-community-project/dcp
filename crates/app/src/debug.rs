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
//! - `DCP_RECORD`, in a trial copy built with the `record` feature only (never in a release):
//!   it records a visit to the marketplace, to play it again on the bench (see the tests of
//!   `market` and `list`, and `essais/Enregistrer une visite HDV.cmd`). The value names the folder that stands for
//!   the data folder: the copy keeps nothing in the player's own, shares nothing (as with
//!   `DCP_REPLAY`), never touches the programs Windows starts with the session and never
//!   updates itself. It keeps the journal (`events.log`), every message (`trace.jsonl`) and, in
//!   `pictures`, the parts of the screen it reads to place the marks.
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
    crate::settings::variable("DEBUG").is_some() || recording()
}

/// Whether this copy is a trial recording a visit (`DCP_RECORD`).
pub fn recording() -> bool {
    cfg!(feature = "record") && crate::settings::variable("RECORD").is_some()
}

/// Keeps, while recording, a part of the screen that was read: `kind` says which, `left` and
/// `top` where it is in the game's client area, `pixels` the picture as Windows gives it (blue
/// first, four bytes a pixel). The same picture twice in a row is kept once. Written to
/// `pictures` in the data folder by a thread of its own, so that the timing of what is
/// recorded stays that of the game; pictures are let go rather than delay anything.
pub fn picture(kind: &'static str, left: i32, top: i32, width: u32, height: u32, pixels: &[u8]) {
    #[cfg(feature = "record")]
    {
        use std::sync::mpsc::{sync_channel, SyncSender};
        use std::sync::{Mutex, OnceLock};
        type Picture = (u128, &'static str, i32, i32, u32, u32, Vec<u8>);
        static WRITER: OnceLock<Option<SyncSender<Picture>>> = OnceLock::new();
        static LAST: OnceLock<Mutex<std::collections::HashMap<&'static str, u64>>> = OnceLock::new();
        if !recording() || pixels.len() != (width * height * 4) as usize {
            return;
        }
        let print = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (left, top, width, height, pixels).hash(&mut hasher);
            hasher.finish()
        };
        if LAST.get_or_init(Default::default).lock().expect("pictures").insert(kind, print) == Some(print) {
            return;
        }
        let writer = WRITER.get_or_init(|| {
            let folder = crate::settings::folder()?.join("pictures");
            std::fs::create_dir_all(&folder).ok()?;
            let (send, receive) = sync_channel::<Picture>(64);
            std::thread::spawn(move || {
                for (at, kind, left, top, width, height, pixels) in receive {
                    let file = folder.join(format!("{at}-{kind}-{left}-{top}.png"));
                    let Ok(out) = std::fs::File::create(file) else {
                        continue;
                    };
                    let mut encoder = png::Encoder::new(std::io::BufWriter::new(out), width, height);
                    encoder.set_color(png::ColorType::Rgb);
                    encoder.set_compression(png::Compression::Fast);
                    let rgb: Vec<u8> = pixels.chunks_exact(4).flat_map(|pixel| [pixel[2], pixel[1], pixel[0]]).collect();
                    if let Ok(mut writer) = encoder.write_header() {
                        let _ = writer.write_image_data(&rgb);
                    }
                }
            });
            Some(send)
        });
        if let Some(writer) = writer {
            let at = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
            let _ = writer.try_send((at, kind, left, top, width, height, pixels.to_vec()));
        }
    }
    #[cfg(not(feature = "record"))]
    let _ = (kind, left, top, width, height, pixels);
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
        // Whole while recording: the bench plays the journal again.
        let shown: String = text.chars().take(if recording() { usize::MAX } else { 700 }).collect();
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
        if on() && self.frames > 0 {
            let ms = |d: std::time::Duration| d.as_millis() as u64;
            tell(app, "load", &serde_json::json!({ "frames": self.frames, "looks": self.looks, "refresh_ms": ms(self.refresh), "check_ms": ms(self.check), "look_ms": ms(self.look), "list_ms": ms(self.list), "strip_ms": ms(self.strip), "strips": self.strips }));
        }
        *self = Self::default();
    }
}
