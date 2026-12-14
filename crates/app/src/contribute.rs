//! Sharing what the game shows with the price service.
//!
//! A reading is something the game server said about the marketplace or about the rune
//! workshop, with what is needed to place it: the game server, the time, what it is about.
//! Of the message itself only the fields the definitions describe are kept (see
//! `protocol::Definitions::described`): prices, rolls, sales. Whatever else the game put in
//! it, such as the text an item's line can carry, never gets here.
//!
//! Readings wait in an outbox kept on disk, so that none is lost when the service cannot be
//! reached; they leave in batches and are removed once the service has confirmed them.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine;
use protocol::Recognised;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

/// Time the game server has to answer a request of the game.
const ANSWER_WINDOW: Duration = Duration::from_secs(5);
const BATCH: usize = 200;
const SEND_EVERY: Duration = Duration::from_secs(4);
/// Readings kept at most while the service cannot be reached.
const OUTBOX_LIMIT: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub id: String,
    pub server: u32,
    pub at: f64,
    pub kind: String,
    #[serde(rename = "ref")]
    pub reference: u64,
    pub build: String,
    pub type_name: String,
    /// The message, reduced to the fields the definitions describe, base64.
    pub body: String,
    /// On a note for the player's own tools only, never on what is shared: what tells one of
    /// their characters from another, without saying which (see `personal::Sources`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl Reading {
    pub fn new(server: u32, unix_ms: u64, kind: &str, reference: u64, type_name: &str, body: &[u8]) -> Self {
        let at = unix_ms as f64 / 1000.0;
        let content = hex(&Sha1::digest(body));
        let id = hex(&Sha1::digest(format!("{server}|{kind}|{reference}|{at:.3}|{content}").as_bytes()));
        Self {
            id,
            server,
            at,
            kind: kind.to_owned(),
            reference,
            build: String::new(),
            type_name: type_name.to_owned(),
            body: base64::engine::general_purpose::STANDARD.encode(body),
            source: None,
        }
    }

    /// The same reading as a note about one character: two characters told the same thing at
    /// the same instant are two notes.
    pub fn from_source(mut self, source: &str) -> Self {
        self.id = hex(&Sha1::digest(format!("{}|{source}", self.id).as_bytes()));
        self.source = Some(source.to_owned());
        self
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Decides which messages are readings. Listens to what the game asks, because an answer
/// "nothing on sale" looks exactly like the acknowledgement of a closed window: only the
/// request that came just before tells them apart.
#[derive(Default)]
pub struct Session {
    asked: HashMap<u64, (bool, Instant)>,
}

impl Session {
    /// Call for every recognised message; returns the kind of reading it is, if it is one.
    pub fn observe(&mut self, found: &Recognised) -> Option<(&'static str, u64)> {
        let reference = found.reference.unwrap_or(0);
        match found.name.as_str() {
            "market_request" => {
                if self.asked.len() > 256 {
                    self.asked.clear();
                }
                self.asked.insert(reference, (found.content.get("follow").is_some(), Instant::now()));
                None
            }
            "average_prices" => Some(("prix", 0)),
            "sales_history" => Some(("cours", reference)),
            "item_offers" => {
                let offers = found.content.get("offers").map_or(0, |offers| offers.list().len());
                (offers > 0 || self.just_opened(reference)).then_some(("lots", reference))
            }
            // The rune workshop: what is put on the bench (the item, then each rune) and the
            // outcome of every rune played. An item put on another bench carries no remainder.
            "workshop_placed" => found.content.get("remainder").is_some().then_some(("atelier", reference)),
            "forge_result" => Some(("clic", reference)),
            "category_items" => {
                let items = found.content.get("items").map_or(0, |items| items.list().len());
                (items > 0 && self.just_opened(reference)).then_some(("liste", reference))
            }
            _ => None,
        }
    }

    fn just_opened(&self, target: u64) -> bool {
        self.asked.get(&target).is_some_and(|(follow, at)| *follow && at.elapsed() <= ANSWER_WINDOW)
    }
}

/// Readings waiting to be sent.
#[derive(Clone)]
pub struct Outbox {
    waiting: Arc<Mutex<Vec<Reading>>>,
    /// Last content queued for each (server, kind, reference): the game repeats itself, and a
    /// reading that says nothing new is not worth sending.
    latest: Arc<Mutex<HashMap<(u32, String, u64), String>>>,
    file: Option<PathBuf>,
}

impl Outbox {
    /// Opens the outbox kept in `file`, with whatever was left from the previous run.
    pub fn open(file: Option<PathBuf>) -> Self {
        let waiting = file
            .as_ref()
            .and_then(|file| fs::read_to_string(file).ok())
            .map(|text| text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect())
            .unwrap_or_default();
        Self { waiting: Arc::new(Mutex::new(waiting)), latest: Arc::default(), file }
    }

    /// Passes what is waiting through `described` again: a reading queued by an earlier
    /// release may still hold the message as the game sent it. One that is not recognised any
    /// more is dropped.
    pub fn reduce(&self, described: impl Fn(&[u8]) -> Option<Vec<u8>>) {
        let coding = base64::engine::general_purpose::STANDARD;
        let mut waiting = self.waiting.lock().expect("outbox");
        let before = waiting.clone();
        *waiting = before
            .iter()
            .filter_map(|reading| {
                let body = coding.decode(&reading.body).ok()?;
                let kept = described(&body)?;
                Some(if kept == body { reading.clone() } else { Reading::new(reading.server, (reading.at * 1000.0).round() as u64, &reading.kind, reading.reference, &reading.type_name, &kept) })
            })
            .collect();
        if *waiting != before {
            self.save(&waiting);
        }
    }

    pub fn add(&self, reading: Reading) {
        // Market answers repeat themselves; workshop outcomes do not: two runes in a row can
        // leave the item exactly as it was, and both count.
        if matches!(reading.kind.as_str(), "lots" | "cours" | "liste" | "prix") {
            let key = (reading.server, reading.kind.clone(), reading.reference);
            if self.latest.lock().expect("outbox").insert(key, reading.body.clone()).as_ref() == Some(&reading.body) {
                return;
            }
        }
        let mut waiting = self.waiting.lock().expect("outbox");
        if waiting.len() < OUTBOX_LIMIT && !waiting.iter().any(|known| known.id == reading.id) {
            waiting.push(reading);
            self.save(&waiting);
        }
    }

    /// Drops what is waiting and that the player does not share any more: a switch turned off
    /// also holds for what was read before and has not left yet.
    pub fn keep(&self, shared: impl Fn(&str) -> bool) {
        let mut waiting = self.waiting.lock().expect("outbox");
        let before = waiting.len();
        waiting.retain(|reading| shared(&reading.kind));
        if waiting.len() != before {
            self.save(&waiting);
            // What is read again once the switch is back on is new, not a repetition.
            self.latest.lock().expect("outbox").clear();
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.waiting.lock().expect("outbox").len()
    }

    fn next_batch(&self) -> Vec<Reading> {
        self.waiting.lock().expect("outbox").iter().take(BATCH).cloned().collect()
    }

    fn confirm(&self, sent: &[Reading]) {
        let mut waiting = self.waiting.lock().expect("outbox");
        waiting.retain(|reading| !sent.iter().any(|done| done.id == reading.id));
        self.save(&waiting);
    }

    fn save(&self, waiting: &[Reading]) {
        let Some(file) = &self.file else {
            return;
        };
        if let Some(folder) = file.parent() {
            let _ = fs::create_dir_all(folder);
        }
        let text: String = waiting.iter().filter_map(|reading| serde_json::to_string(reading).ok()).map(|line| line + "\n").collect();
        let _ = fs::write(file, text);
    }

    /// Sends what is waiting, for as long as the application runs, with the access the
    /// settings hold at that moment: the player may sign in or out while it runs. Nothing is
    /// sent without the address of the service and an access to it.
    ///
    /// Everything sent is written to `journal` as it leaves. `kept` is told what the service
    /// kept, by kind of reading (what it already had does not count), and what the service
    /// holds for the account, when there is one.
    pub fn start_sending(&self, base: String, settings: crate::settings::Shared, journal: crate::journal::Journal, watch: Watch, kept: impl Fn(HashMap<String, u64>, Option<Standing>) + Send + 'static) {
        if base.is_empty() {
            return;
        }
        let outbox = self.clone();
        std::thread::spawn(move || {
            let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(30)).user_agent(crate::AGENT).build();
            let address = format!("{}/v1/ingest", base.trim_end_matches('/'));
            // The points the service holds for the account are asked for at the start, whenever
            // the player signs in or out, and then now and then for as long as they are signed
            // in (see `Watch`). Signed out, nothing is asked at all.
            let mut counted_for: Option<String> = None;
            let mut asked: Option<Instant> = None;
            let mut failed: Option<Instant> = None;
            loop {
                let (token, email) = { let chosen = settings.get(); (chosen.token, chosen.email) };
                let changed = counted_for.as_deref() != Some(email.as_str());
                let wanted = watch.now.swap(false, std::sync::atomic::Ordering::Relaxed);
                if email.is_empty() {
                    if changed {
                        counted_for = Some(email.clone());
                        kept(HashMap::new(), None); // signed out: back to this machine's own count
                    }
                } else if (changed || wanted || asked.is_none_or(|at| at.elapsed() >= (watch.period)())) && !failed.is_some_and(|at| at.elapsed() < ASK_AGAIN_AFTER_FAILURE) {
                    asked = Some(Instant::now());
                    let known = agent.get(&format!("{}/v1/account", base.trim_end_matches('/'))).set("Authorization", &format!("Bearer {token}")).call();
                    // An access the service no longer accepts is found out here: closed from
                    // the site, or gone with the account. Any other failure changes nothing.
                    if known.as_ref().is_err_and(crate::account::refused_access) && settings.expire(&token) {
                        continue;
                    }
                    let standing = known.ok().and_then(|reply| reply.into_string().ok()).and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok()).and_then(|answer| Standing::read(&answer));
                    match standing {
                        Some(_) => {
                            (counted_for, failed) = (Some(email.clone()), None);
                            kept(HashMap::new(), standing);
                        }
                        None => failed = Some(Instant::now()), // asked again a little later
                    }
                }
                // A turn lasts `SEND_EVERY`, cut short when the window asks for the account now.
                let turn = Instant::now();
                while turn.elapsed() < SEND_EVERY && !watch.now.load(std::sync::atomic::Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(250));
                }
                {
                    let chosen = settings.get();
                    outbox.keep(|kind| chosen.shares(kind));
                }
                if token.is_empty() {
                    continue; // signed out: readings wait
                }
                let batch = outbox.next_batch();
                if batch.is_empty() {
                    continue;
                }
                let body = serde_json::json!({ "collector": "dcp", "observations": batch });
                let reply = agent
                    .post(&address)
                    .set("Authorization", &format!("Bearer {token}"))
                    .set("Content-Type", "application/json")
                    .send_string(&body.to_string());
                let reply = match reply {
                    Ok(reply) => reply,
                    Err(error) => {
                        // Refused for the access itself: signed out here, and what waits keeps
                        // waiting. Anything else is tried again at the next turn.
                        if crate::account::refused_access(&error) {
                            settings.expire(&token);
                        }
                        continue;
                    }
                };
                outbox.confirm(&batch);
                let answer = reply.into_string().ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
                let counts = |name: &str| -> Option<HashMap<String, u64>> {
                    let kinds = answer.as_ref()?[name].as_object()?;
                    Some(kinds.iter().filter_map(|(kind, count)| Some((kind.clone(), count.as_u64()?))).collect())
                };
                let more = answer.as_ref().and_then(|answer| answer["bonus"].as_f64()).unwrap_or(0.0);
                journal.shared_with(&batch, counts("credited").as_ref(), more);
                kept(counts("kinds").unwrap_or_default(), answer.as_ref().and_then(|answer| Standing::read(&answer["account"])));
            }
        });
    }
}

/// How closely the account is looked after while signed in. The service is asked for the
/// account's summary every `period()` (the application asks more often while its window is
/// on screen), and at once when `now` is raised (the window has just been shown). One small
/// request: it is how an access closed from elsewhere is found out without waiting for the
/// game to speak, and how the points shown follow what the player does on the site.
pub struct Watch {
    pub period: Box<dyn Fn() -> Duration + Send>,
    pub now: Arc<std::sync::atomic::AtomicBool>,
}

#[cfg(test)]
impl Watch {
    pub fn every(period: Duration) -> Self {
        Self { period: Box::new(move || period), now: Arc::default() }
    }
}

/// How long the service is left alone after it failed to give the account's summary.
const ASK_AGAIN_AFTER_FAILURE: Duration = Duration::from_secs(30);

/// What the service holds for the player's account.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Standing {
    pub points: f64,
    /// Items whose prices of the moment can still be opened on the site.
    pub access: Option<u64>,
}

impl Standing {
    fn read(account: &serde_json::Value) -> Option<Self> {
        Some(Self { points: account["points"].as_f64()?, access: account["consultations"].as_i64().map(|left| left.max(0) as u64) })
    }
}

/// A reading whose server is not known yet, kept with the address it came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Held {
    address: String,
    unix_ms: u64,
    kind: String,
    reference: u64,
    type_name: String,
    body: String,
}

/// How long a reading is worth keeping without knowing its server.
const HELD_FOR_MS: u64 = 3 * 24 * 3600 * 1000;
const HELD_LIMIT: usize = 5_000;

fn held_file() -> Option<PathBuf> {
    Some(crate::settings::folder()?.join("held.jsonl"))
}

fn read_held(file: &PathBuf) -> Vec<Held> {
    fs::read_to_string(file).map(|text| text.lines().filter_map(|line| serde_json::from_str(line).ok()).collect()).unwrap_or_default()
}

fn write_held(file: &PathBuf, held: &[Held]) {
    if let Some(folder) = file.parent() {
        let _ = fs::create_dir_all(folder);
    }
    let text: String = held.iter().filter_map(|one| serde_json::to_string(one).ok()).map(|line| line + "\n").collect();
    let _ = fs::write(file, text);
}

/// Keeps aside a reading made on a server that is not known: one whose host name is neither in
/// the definitions nor learnt at login. It is filed under the address it came from, never
/// under "the current server": if that address is identified later it still names the right
/// server, whatever the player has done since.
pub fn hold(address: &str, unix_ms: u64, kind: &str, reference: u64, type_name: &str, body: &[u8]) {
    let Some(file) = held_file() else {
        return;
    };
    let mut held = read_held(&file);
    if held.len() >= HELD_LIMIT {
        return;
    }
    held.push(Held {
        address: address.to_owned(),
        unix_ms,
        kind: kind.to_owned(),
        reference,
        type_name: type_name.to_owned(),
        body: base64::engine::general_purpose::STANDARD.encode(body),
    });
    write_held(&file, &held);
}

/// Hands over the held readings whose address now names a server, and forgets those that
/// waited too long. `server_at` is the resolution of the servers' own host names; `described`
/// reduces a message to the fields the definitions describe, in case an earlier release held
/// it as the game sent it; `shared` says whether a kind of reading is still shared, and what
/// is not is forgotten.
pub fn release(server_at: impl Fn(std::net::Ipv4Addr) -> Option<u32>, described: impl Fn(&[u8]) -> Option<Vec<u8>>, shared: impl Fn(&str) -> bool, now_ms: u64) -> Vec<Reading> {
    let Some(file) = held_file() else {
        return Vec::new();
    };
    let held = read_held(&file);
    if held.is_empty() {
        return Vec::new();
    }
    let (mut ready, mut waiting) = (Vec::new(), Vec::new());
    for one in held {
        if now_ms.saturating_sub(one.unix_ms) > HELD_FOR_MS || !shared(&one.kind) {
            continue;
        }
        match one.address.parse().ok().and_then(&server_at) {
            Some(server) => {
                let body = base64::engine::general_purpose::STANDARD.decode(&one.body).ok().and_then(|body| described(&body));
                ready.extend(body.map(|body| Reading::new(server, one.unix_ms, &one.kind, one.reference, &one.type_name, &body)));
            }
            None => waiting.push(one),
        }
    }
    write_held(&file, &waiting);
    ready
}

/// Adds a played rune to the player's own history, kept on this machine.
pub fn keep_click(click: &crate::workshop::Click) {
    use std::io::Write;
    let Some(file) = outbox_file().map(|file| file.with_file_name("forge.jsonl")) else {
        return;
    };
    if let Some(folder) = file.parent() {
        let _ = fs::create_dir_all(folder);
    }
    let Ok(line) = serde_json::to_string(click) else {
        return;
    };
    if let Ok(mut history) = fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = writeln!(history, "{line}");
    }
}

/// Adds what the rune workshop has just said to the player's own record of it, kept on this
/// machine: the message as it came, reduced to the fields the definitions name, with its time
/// and game server. The history of runes played is worked out from these; should it ever be
/// worked out wrongly, it can be worked out again.
pub fn keep_workshop(message: &str, unix_ms: u64, server: Option<u32>, body: &[u8]) {
    use std::io::Write;
    let Some(file) = outbox_file().map(|file| file.with_file_name("workshop.jsonl")) else {
        return;
    };
    if let Some(folder) = file.parent() {
        let _ = fs::create_dir_all(folder);
    }
    let line = serde_json::json!({ "at": unix_ms as f64 / 1000.0, "server": server, "message": message, "body": base64::engine::general_purpose::STANDARD.encode(body) });
    if let Ok(mut record) = fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = writeln!(record, "{line}");
    }
}

/// Where the outbox is kept on this machine.
pub fn outbox_file() -> Option<PathBuf> {
    Some(crate::settings::folder()?.join("outbox.jsonl"))
}


#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{Definitions, Direction, BUNDLED};

    #[test]
    fn a_reading_has_the_identifier_the_service_expects() {
        let reading = Reading::new(290, 1_796_819_077_048, "lots", 2438, "kfj", &[8, 16, 24, 134, 19]);
        assert_eq!(reading.id, "4be9ff8b88464184c183a10c174f726e84411d43");
        assert_eq!((reading.at, reading.body.as_str()), (1_796_819_077.048, "CBAYhhM="));
    }

    #[test]
    fn an_empty_answer_is_a_reading_only_right_after_the_game_asked() {
        let definitions = Definitions::parse(BUNDLED).unwrap();
        let empty = definitions.recognise(Direction::In, &[8, 16, 24, 134, 19]).expect("offers without any offer");
        let mut session = Session::default();
        assert_eq!(session.observe(&empty), None);
        let asked = definitions.recognise(Direction::Out, &[8, 134, 19, 16, 1]).expect("request");
        assert_eq!(session.observe(&asked), None);
        assert_eq!(session.observe(&empty), Some(("lots", 2438)));
    }

    #[test]
    fn the_outbox_survives_a_restart_and_forgets_what_was_confirmed() {
        let file = std::env::temp_dir().join(format!("outbox-test-{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&file);
        let outbox = Outbox::open(Some(file.clone()));
        let first = Reading::new(290, 1000, "lots", 1, "abc", &[1]);
        outbox.add(first.clone());
        outbox.add(first.clone());
        outbox.add(Reading::new(290, 1500, "lots", 1, "abc", &[1])); // same content a moment later
        outbox.add(Reading::new(290, 2000, "lots", 2, "abc", &[2]));
        assert_eq!(outbox.len(), 2);
        // Two runes in a row that leave the item unchanged are two outcomes.
        outbox.add(Reading::new(290, 3000, "clic", 7, "abc", &[9]));
        outbox.add(Reading::new(290, 3500, "clic", 7, "abc", &[9]));
        assert_eq!(outbox.len(), 4);
        outbox.confirm(&outbox.next_batch()[2..]);
        let reopened = Outbox::open(Some(file.clone()));
        assert_eq!(reopened.len(), 2);
        reopened.confirm(&[first]);
        assert_eq!(Outbox::open(Some(file.clone())).len(), 1);
        let _ = fs::remove_file(&file);
    }

/// Reads a whole request, body included, so that the answer never crosses it on the way.
    fn whole_request(stream: &mut std::net::TcpStream) -> String {
        use std::io::Read;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let mut request = Vec::new();
        let mut part = [0u8; 4096];
        loop {
            let text = String::from_utf8_lossy(&request).into_owned();
            if let Some(head) = text.find("\r\n\r\n") {
                let length = text.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").and_then(|value| value.trim().parse::<usize>().ok())).unwrap_or(0);
                if request.len() >= head + 4 + length {
                    return text;
                }
            }
            match stream.read(&mut part) {
                Ok(read) if read > 0 => request.extend_from_slice(&part[..read]),
                _ => return text,
            }
        }
    }

    /// A service that answers every request with `status`, and counts them.
    fn answering(status: u16) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::Write;
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("listening");
        let address = format!("http://{}", listener.local_addr().expect("address"));
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let _ = whole_request(&mut stream);
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let _ = stream.write_all(format!("HTTP/1.1 {status} Told\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}").as_bytes());
            }
        });
        (address, asked)
    }

    fn signed_in_with_one_reading_waiting(name: &str) -> (crate::settings::Shared, Outbox, PathBuf) {
        let file = std::env::temp_dir().join(format!("outbox-{name}-{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&file);
        let settings = crate::settings::Shared::load(None);
        settings.sign_in("held", "someone@example.org");
        let outbox = Outbox::open(Some(file.clone()));
        outbox.add(Reading::new(290, 1000, "lots", 1, "abc", &[1]));
        (settings, outbox, file)
    }

    #[test]
    fn a_refused_access_signs_out_keeps_what_waits_and_is_not_asked_again() {
        let (address, asked) = answering(401);
        let (settings, outbox, file) = signed_in_with_one_reading_waiting("refused");
        outbox.start_sending(address, settings.clone(), crate::journal::Journal::open(None, crate::marks::Marks::default()), Watch::every(Duration::from_secs(3600)), |_, _| {});
        // Longer than two turns of the sender.
        std::thread::sleep(SEND_EVERY * 2 + Duration::from_secs(1));
        let now = settings.get();
        assert_eq!((now.token.as_str(), now.email.as_str(), now.expired), ("", "", true));
        // Found out at the first question, and nothing asked since: no reading was sent.
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
        // What was waiting still waits, in memory and on disk, for the next sign-in.
        assert_eq!((outbox.len(), Outbox::open(Some(file.clone())).len()), (1, 1));
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn a_service_that_is_unwell_or_out_of_reach_never_signs_out() {
        let (address, asked) = answering(503);
        let (settings, outbox, file) = signed_in_with_one_reading_waiting("unwell");
        outbox.start_sending(address, settings.clone(), crate::journal::Journal::open(None, crate::marks::Marks::default()), Watch::every(Duration::from_secs(3600)), |_, _| {});
        let (elsewhere, away, other) = signed_in_with_one_reading_waiting("unreached");
        away.start_sending("http://127.0.0.1:9".to_owned(), elsewhere.clone(), crate::journal::Journal::open(None, crate::marks::Marks::default()), Watch::every(Duration::from_secs(3600)), |_, _| {});
        std::thread::sleep(SEND_EVERY + Duration::from_secs(2));
        for (settings, outbox) in [(&settings, &outbox), (&elsewhere, &away)] {
            let now = settings.get();
            assert_eq!((now.token.as_str(), now.email.as_str(), now.expired), ("held", "someone@example.org", false));
            assert_eq!(outbox.len(), 1);
        }
        assert!(asked.load(std::sync::atomic::Ordering::SeqCst) >= 2); // it goes on trying
        let _ = (fs::remove_file(&file), fs::remove_file(&other));
    }

    /// A service that gives the account's summary `good` times, then answers `after`.
    fn summary_then(good: usize, after: u16) -> (String, Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::Write;
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("listening");
        let address = format!("http://{}", listener.local_addr().expect("address"));
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = asked.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let _ = whole_request(&mut stream);
                let before = count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let (status, body) = if before < good { (200, format!(r#"{{"points": {}, "consultations": 7}}"#, 12 + before)) } else { (after, "{}".to_owned()) };
                let _ = stream.write_all(format!("HTTP/1.1 {status} Told\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            }
        });
        (address, asked)
    }

    #[test]
    fn an_access_closed_from_the_site_is_found_out_without_the_game_saying_anything() {
        // Accepted at launch, then closed from elsewhere. Nothing waits to be sent: only the
        // watch over the account speaks to the service.
        let (address, asked) = summary_then(1, 401);
        let settings = crate::settings::Shared::load(None);
        settings.sign_in("held", "someone@example.org");
        let points = Arc::new(Mutex::new(Vec::new()));
        let seen = points.clone();
        Outbox::open(None).start_sending(address, settings.clone(), crate::journal::Journal::open(None, crate::marks::Marks::default()), Watch::every(Duration::from_secs(1)), move |_, account| {
            seen.lock().unwrap().push(account.map(|account| account.points));
        });
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!((settings.get().token.as_str(), points.lock().unwrap().as_slice()), ("held", &[Some(12.0)][..]));
        // Within a period and a turn of the sender, the refusal is heard.
        std::thread::sleep(Duration::from_secs(1) + SEND_EVERY + Duration::from_secs(1));
        let now = settings.get();
        assert_eq!((now.token.as_str(), now.email.as_str(), now.expired), ("", "", true));
        // Signed out: the count goes back to this machine's own, and nothing more is asked.
        let so_far = asked.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(so_far, 2);
        std::thread::sleep(SEND_EVERY + Duration::from_secs(2));
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), so_far);
        assert_eq!(points.lock().unwrap().last(), Some(&None));
    }

    #[test]
    fn the_watch_follows_the_points_and_is_not_fooled_by_a_service_that_is_unwell() {
        // Two good answers (the points have moved on the site), then the service is unwell.
        let (address, asked) = summary_then(2, 503);
        let settings = crate::settings::Shared::load(None);
        settings.sign_in("held", "someone@example.org");
        let points = Arc::new(Mutex::new(Vec::new()));
        let seen = points.clone();
        let watch = Watch::every(Duration::from_secs(1));
        let now = watch.now.clone();
        Outbox::open(None).start_sending(address, settings.clone(), crate::journal::Journal::open(None, crate::marks::Marks::default()), watch, move |_, account| {
            seen.lock().unwrap().push(account.map(|account| (account.points, account.access)));
        });
        std::thread::sleep(Duration::from_millis(700));
        // The window has just been shown: asked at once, not at the next period.
        now.store(true, std::sync::atomic::Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(900));
        assert_eq!(points.lock().unwrap().as_slice(), &[Some((12.0, Some(7))), Some((13.0, Some(7)))][..]);
        std::thread::sleep(SEND_EVERY + Duration::from_secs(2));
        assert_eq!((settings.get().token.as_str(), settings.get().expired), ("held", false));
        assert!(asked.load(std::sync::atomic::Ordering::SeqCst) >= 3);
        assert_eq!(points.lock().unwrap().len(), 2); // what is shown stays as last known
    }

    #[test]
    fn signed_out_nothing_is_asked_at_all() {
        let (address, asked) = summary_then(100, 200);
        let settings = crate::settings::Shared::load(None);
        let watch = Watch::every(Duration::from_millis(500));
        let now = watch.now.clone();
        let outbox = Outbox::open(None);
        outbox.add(Reading::new(290, 1000, "lots", 1, "abc", &[1]));
        outbox.start_sending(address, settings, crate::journal::Journal::open(None, crate::marks::Marks::default()), watch, |_, _| {});
        now.store(true, std::sync::atomic::Ordering::Relaxed);
        std::thread::sleep(SEND_EVERY + Duration::from_secs(2));
        assert_eq!((asked.load(std::sync::atomic::Ordering::SeqCst), outbox.len()), (0, 1));
    }

    #[test]
    fn eight_games_reading_the_same_prices_share_them_once_and_each_server_keeps_its_own() {
        let definitions = Definitions::parse(BUNDLED).unwrap();
        let asked = definitions.recognise(Direction::Out, &[8, 134, 19, 16, 1]).expect("request");
        let offers = [8, 16, 24, 134, 19];
        let answer = definitions.recognise(Direction::In, &offers).expect("offers without any offer");
        let outbox = Outbox::open(None);
        // Each game has its own connection, asks for item 2438 and is answered the same.
        let mut games: Vec<Session> = (0..8).map(|_| Session::default()).collect();
        for (at, game) in games.iter_mut().enumerate() {
            assert_eq!(game.observe(&asked), None);
            let (kind, reference) = game.observe(&answer).expect("a reading");
            outbox.add(Reading::new(290, 1_000 + at as u64, kind, reference, "abc", &offers));
        }
        assert_eq!(outbox.len(), 1);
        // A game that did not ask does not take another's answer for its own.
        assert_eq!(Session::default().observe(&answer), None);
        // The same item on another server is another reading, filed under that server.
        outbox.add(Reading::new(295, 2_000, "lots", 2438, "abc", &offers));
        assert_eq!(outbox.next_batch().iter().map(|reading| reading.server).collect::<Vec<_>>(), vec![290, 295]);
        // What is shared never says which game it came from.
        assert!(outbox.next_batch().iter().all(|reading| reading.source.is_none()));
    }

    #[test]
    fn a_switch_turned_off_also_holds_for_what_has_not_left_yet() {
        let file = std::env::temp_dir().join(format!("outbox-keep-{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&file);
        let outbox = Outbox::open(Some(file.clone()));
        outbox.add(Reading::new(290, 1000, "lots", 1, "abc", &[1]));
        outbox.add(Reading::new(290, 2000, "prix", 0, "abc", &[2]));
        outbox.add(Reading::new(290, 3000, "clic", 7, "abc", &[9]));
        let mut settings = crate::settings::Settings::default();
        outbox.keep(|kind| settings.shares(kind));
        assert_eq!(outbox.len(), 3);
        settings.share_market = false;
        outbox.keep(|kind| settings.shares(kind));
        assert_eq!(outbox.next_batch().iter().map(|reading| reading.kind.as_str()).collect::<Vec<_>>(), vec!["clic"]);
        assert_eq!(Outbox::open(Some(file.clone())).len(), 1);
        // Back on: the same price read again is shared again.
        outbox.add(Reading::new(290, 4000, "lots", 1, "abc", &[1]));
        assert_eq!(outbox.len(), 2);
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn what_an_earlier_release_queued_is_reduced_before_it_leaves() {
        let definitions = Definitions::parse(BUNDLED).unwrap();
        // Offers of item 2438, one of them with a line of text the definitions do not describe.
        let signed = [vec![0x40, 126], vec![0x3a, 4], b"Name".to_vec()].concat();
        let offer = [vec![0x08, 7], vec![0x12, 1, 50], vec![0x22, signed.len() as u8], signed, vec![0x28, 134, 19]].concat();
        let body = [vec![0x08, 16], vec![0x12, offer.len() as u8], offer, vec![0x18, 134, 19]].concat();
        let outbox = Outbox::open(None);
        outbox.add(Reading::new(290, 1000, "lots", 2438, "abc", &body));
        outbox.add(Reading::new(290, 2000, "lots", 1, "abc", &[0xff])); // not a message at all
        outbox.reduce(|body| definitions.described(Direction::In, body));
        let left = outbox.next_batch();
        assert_eq!(left.len(), 1);
        let sent = base64::engine::general_purpose::STANDARD.decode(&left[0].body).unwrap();
        assert!(sent.len() < body.len() && !sent.windows(4).any(|window| window == b"Name"));
        assert_eq!(definitions.recognise(Direction::In, &sent), definitions.recognise(Direction::In, &body));
        assert_eq!(left[0], Reading::new(290, 1000, "lots", 2438, "abc", &sent));
    }
}
