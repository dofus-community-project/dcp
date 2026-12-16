//! What the price service knows about an item.
//!
//! Asked in the background, so that reading the game never waits for the network.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::AppHandle;

use crate::journal::{Journal, Question};
use crate::marks::{Icons, Marks};
use crate::workshop::{Template, Workshop};

#[derive(Debug, Clone, Serialize)]
struct Tier {
    label: String,
    /// Which tier it is (`brut`, `bon`, `beau`): the overlay names it in the player's language.
    key: Option<String>,
    from: u64,
}

/// What an item is worth on a server, for the overlay.
#[derive(Debug, Clone, Serialize)]
struct Worth {
    item: u64,
    name: String,
    tiers: Vec<Tier>,
    /// Sales per day over the last month, when known.
    per_day: Option<f64>,
    /// What the service thinks each offer it knows is worth, as (identifier of that very
    /// item, value). Broken items are left out.
    valued: Vec<(u64, u64)>,
}

/// How long a description fetched from the service is reused.
const FRESH: Duration = Duration::from_secs(45);

/// What the reading side asks the service about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// What an item is worth on a server: emitted to the overlay as `worth`.
    Worth { server: u32, item: u64 },
    /// What a kind of item naturally is: handed to the workshop.
    Template { server: u32, item: u64 },
    /// What the player's own items of that kind are worth, each given by its roll as
    /// (effect, value) pairs: emitted to the overlay as `mine`.
    Mine { server: u32, item: u64, rolls: Vec<Vec<(u64, u64)>> },
    /// Which items of the list the player has open (a category of the marketplace) are waiting
    /// for a price reading: emitted to the overlay as `waiting`.
    Waiting { server: u32, category: u64, items: Vec<u64> },
    /// Where the player's own listings stand against what is on sale: emitted to the overlay
    /// as `selling`.
    Standing { server: u32, listings: Vec<crate::selling::Listing> },
    /// Whether the price history of the item the player has just opened is waiting.
    History { server: u32, item: u64 },
}

/// What the player's own items of a kind are worth, in the order they were asked.
#[derive(Debug, Clone, Serialize)]
struct Mine {
    item: u64,
    values: Vec<u64>,
}

/// Starts the lookup thread.
///
/// Lookups are off when the address of the service is not known. A lookup says something of
/// what the player is doing (the item they look at, the rolls of their own), so:
/// - none is made without an account: signed out, nothing leaves the machine;
/// - those that only feed the marketplace overlay are not made while it is switched off;
/// - each one that is made is written to `journal` as it leaves.
pub fn start(app: AppHandle, base: String, workshop: Arc<Mutex<Workshop>>, marks: Marks, settings: crate::settings::Shared, journal: Journal) -> Sender<Lookup> {
    let (requests, queue) = channel::<Lookup>();
    std::thread::spawn(move || {
        if base.is_empty() {
            return;
        }
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(8)).user_agent(crate::AGENT).build();
        let mut sheets: HashMap<(u32, u64), (Instant, Option<serde_json::Value>)> = HashMap::new();
        let base = base.trim_end_matches('/').to_owned();
        // The prints of the items' icons, to recognise the rows of the game's lists, then the
        // level, name and category of every item. Both are kept on this machine: what was
        // fetched last time serves at once, and is replaced when the service has something new.
        let kept = |name: &str| crate::settings::folder().map(|folder| folder.join(name));
        let fresh = |path: &str, name: &str, learn: &dyn Fn(&serde_json::Value) -> bool| {
            let file = kept(name);
            let before = file.as_ref().and_then(|file| std::fs::read_to_string(file).ok());
            if let Some(value) = before.as_ref().and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok()) {
                learn(&value);
            }
            let Some(text) = agent.get(&format!("{base}{path}")).call().ok().and_then(|reply| reply.into_string().ok()) else {
                return;
            };
            if before.as_deref() == Some(text.as_str()) {
                return;
            }
            if serde_json::from_str::<serde_json::Value>(&text).ok().is_some_and(|value| learn(&value)) {
                if let Some(file) = file {
                    let _ = std::fs::write(file, text);
                }
            }
        };
        fresh("/v1/reference/icones", "icons.json", &|reference| Icons::parse(reference).map(|icons| marks.learn_icons(icons)).is_some());
        fresh("/v1/items/order", "items.json", &|answer| {
            let Some(items) = answer["items"].as_object() else {
                return false;
            };
            marks.learn_order(items.iter().filter_map(|(item, entry)| Some((item.parse().ok()?, (entry[0].as_u64()? as u32, entry[1].as_str()?.to_owned(), entry[2].as_u64().unwrap_or(0) as u32)))).collect());
            true
        });
        names(base.clone(), marks.clone());
        let post = |address: &str, asked: &str, token: &str| post(&agent, &settings, address, asked, token);
        for lookup in queue {
            // The player has no listing left: nothing to ask, the overlay is told at once.
            if matches!(&lookup, Lookup::Standing { listings, .. } if listings.is_empty()) {
                crate::debug::tell(&app, "selling", &crate::selling::Standing::default());
                continue;
            }
            let chosen = settings.get();
            if chosen.token.is_empty() || (!chosen.overlay_market && !matches!(lookup, Lookup::Template { .. })) {
                continue;
            }
            let (server, item) = match &lookup {
                Lookup::Worth { server, item } | Lookup::Template { server, item } => (*server, *item),
                Lookup::Waiting { server, category, items } => {
                    let asked = serde_json::json!({ "gids": items }).to_string();
                    journal.asked(Question::List, *server, *category, asked.len());
                    let began = Instant::now();
                    let answer = post(&format!("{base}/v1/servers/{server}/waiting"), &asked, &chosen.token);
                    if crate::debug::recording() {
                        crate::debug::note("answered", &serde_json::json!({ "list": category, "asked": items.len(), "ms": began.elapsed().as_millis() as u64, "answer": answer }));
                    }
                    if let Some(waiting) = answer.as_ref().and_then(|answer| answer["waiting"].as_array()) {
                        marks.waiting(*category, waiting.iter().filter_map(|item| item["gid"].as_u64()));
                        marks.urgent(*category, waiting.iter().filter(|item| item["urgent"].as_bool() == Some(true)).filter_map(|item| item["gid"].as_u64()));
                    }
                    if let Some(due) = answer.as_ref().and_then(|answer| answer["history"].as_array()) {
                        marks.histories(*category, due.iter().filter_map(serde_json::Value::as_u64));
                        let missing = answer.as_ref().and_then(|answer| answer["history_urgent"].as_array());
                        marks.urgent_histories(*category, missing.into_iter().flatten().filter_map(serde_json::Value::as_u64));
                    }
                    continue;
                }
                Lookup::History { server, item } => {
                    let asked = serde_json::json!({ "gids": [item] }).to_string();
                    journal.asked(Question::History, *server, *item, asked.len());
                    let began = Instant::now();
                    let answer = post(&format!("{base}/v1/servers/{server}/waiting"), &asked, &chosen.token);
                    if crate::debug::recording() {
                        crate::debug::note("answered", &serde_json::json!({ "history": item, "ms": began.elapsed().as_millis() as u64, "answer": answer }));
                    }
                    if answer.as_ref().and_then(|answer| answer["history"].as_array()).is_some_and(|due| due.iter().any(|gid| gid.as_u64() == Some(*item))) {
                        let urgent = answer.as_ref().and_then(|answer| answer["history_urgent"].as_array()).is_some_and(|missing| missing.iter().any(|gid| gid.as_u64() == Some(*item)));
                        marks.history_waiting(*item, urgent);
                    } else if answer.is_some() {
                        marks.history_not_waiting(*item);
                    }
                    continue;
                }
                Lookup::Standing { server, listings } => {
                    let asked = serde_json::json!({ "listings": listings }).to_string();
                    journal.asked(Question::Listings, *server, listings.len() as u64, asked.len());
                    // The names of the listings the overlay shows, in the player's language.
                    let answer = post(&format!("{base}/v1/servers/{server}/standing{}", in_language()), &asked, &chosen.token);
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
                    if let Some(standing) = answer.as_ref().and_then(|answer| crate::selling::Standing::from_answer(answer, now)) {
                        crate::debug::tell(&app, "selling", &standing);
                    }
                    continue;
                }
                Lookup::Mine { server, item, rolls } => {
                    let asked = serde_json::json!({ "rolls": rolls }).to_string();
                    journal.asked(Question::Mine, *server, *item, asked.len());
                    let answer = post(&format!("{base}/v1/servers/{server}/objects/{item}/value"), &asked, &chosen.token);
                    if let Some(values) = answer.as_ref().and_then(|answer| answer["values"].as_array()) {
                        let values: Vec<u64> = values.iter().filter_map(|value| value["fair"].as_u64()).collect();
                        if !values.is_empty() {
                            crate::debug::tell(&app, "mine", &Mine { item: *item, values });
                        }
                    }
                    continue;
                }
            };
            if !sheets.get(&(server, item)).is_some_and(|(at, _)| at.elapsed() < FRESH) {
                let address = format!("{base}/v1/servers/{server}/objects/{item}");
                // Asked with the player's access: the service gives the prices of the moment to
                // players who share theirs.
                journal.asked(if matches!(lookup, Lookup::Template { .. }) { Question::Lines } else { Question::Worth }, server, item, 0);
                let answered = agent.get(&address).set("Authorization", &format!("Bearer {}", chosen.token)).call();
                if answered.as_ref().is_err_and(crate::account::refused_access) {
                    settings.expire(&chosen.token); // signed out: nothing more is asked
                    continue;
                }
                let fetched = answered.ok().and_then(|reply| reply.into_string().ok()).and_then(|text| serde_json::from_str(&text).ok());
                sheets.insert((server, item), (Instant::now(), fetched));
            }
            let sheet = &sheets[&(server, item)].1;
            match lookup {
                Lookup::Worth { .. } => {
                    if let Some(worth) = sheet.as_ref().and_then(|sheet| worth(item, sheet)) {
                        crate::debug::tell(&app, "worth", &worth);
                    }
                }
                Lookup::Template { .. } => {
                    let mut workshop = workshop.lock().expect("workshop");
                    workshop.learn(item, sheet.as_ref().and_then(Template::from_sheet));
                    crate::debug::tell(&app, "forge", &workshop.view());
                }
                Lookup::Mine { .. } | Lookup::Waiting { .. } | Lookup::History { .. } | Lookup::Standing { .. } => {}
            }
        }
    });
    requests
}

/// What asks the service for names in the language the application speaks (`?lang=en`); nothing
/// in French, which the service speaks by default.
fn in_language() -> String {
    let lang = crate::i18n::current();
    if lang == crate::i18n::SOURCE { String::new() } else { format!("?lang={lang}") }
}

/// The items' names in the language the application speaks, for the window to show: asked of the
/// service in that language and kept beside the French list (`items.{code}.json`), replaced when
/// the service has something new. The French list stays the one the game's order is read from
/// (see `Marks`); in French nothing more is asked.
pub fn names(base: String, marks: Marks) {
    let lang = crate::i18n::current();
    if lang == crate::i18n::SOURCE || base.is_empty() {
        marks.learn_names(HashMap::new());
        return;
    }
    std::thread::spawn(move || {
        let learn = |text: &str| -> bool {
            let Some(items) = serde_json::from_str::<serde_json::Value>(text).ok().and_then(|answer| answer["items"].as_object().cloned()) else {
                return false;
            };
            let names: HashMap<u64, String> = items.iter().filter_map(|(item, entry)| Some((item.parse().ok()?, entry[1].as_str()?.to_owned()))).collect();
            // The player may have chosen another language in the meantime.
            if names.is_empty() || crate::i18n::current() != lang {
                return false;
            }
            marks.learn_names(names);
            true
        };
        let file = crate::settings::folder().map(|folder| folder.join(format!("items.{lang}.json")));
        let before = file.as_ref().and_then(|file| std::fs::read_to_string(file).ok());
        if let Some(text) = &before {
            learn(text);
        }
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(30)).user_agent(crate::AGENT).build();
        let address = format!("{}/v1/items/order?lang={lang}", base.trim_end_matches('/'));
        let Some(text) = agent.get(&address).call().ok().and_then(|reply| reply.into_string().ok()) else {
            return;
        };
        if before.as_deref() != Some(text.as_str()) && learn(&text) {
            if let Some(file) = file {
                let _ = std::fs::write(file, text);
            }
        }
    });
}

/// Asks the service a question about what the player does (their listings, their own items, the
/// list they have open), with their access, as the description of an item is asked: the
/// service answers players who share, and knows who asks. An access it refuses signs this
/// machine out, and nothing more is asked until the player signs in again. `None` when there is
/// no answer to use.
fn post(agent: &ureq::Agent, settings: &crate::settings::Shared, address: &str, asked: &str, token: &str) -> Option<serde_json::Value> {
    let answered = agent.post(address).set("Authorization", &format!("Bearer {token}")).set("Content-Type", "application/json").send_string(asked);
    if answered.as_ref().is_err_and(crate::account::refused_access) {
        settings.expire(token);
        return None;
    }
    answered.ok().and_then(|reply| reply.into_string().ok()).and_then(|text| serde_json::from_str(&text).ok())
}

fn worth(item: u64, sheet: &serde_json::Value) -> Option<Worth> {
    let tiers = sheet["tiers"]
        .as_array()
        .map(|tiers| {
            tiers
                .iter()
                .filter_map(|tier| Some(Tier { label: tier["label"].as_str()?.to_owned(), key: tier["key"].as_str().map(str::to_owned), from: tier["from"].as_u64()? }))
                .collect()
        })
        .unwrap_or_default();
    let valued = sheet["listings"]
        .as_array()
        .map(|listings| {
            listings
                .iter()
                .filter(|listing| listing["broken"].as_array().map_or(true, Vec::is_empty))
                .filter_map(|listing| Some((listing["lot"].as_u64()?, listing["fair"].as_u64()?)))
                .collect()
        })
        .unwrap_or_default();
    Some(Worth { item, name: sheet["name"].as_str()?.to_owned(), tiers, per_day: sheet["per_day"].as_f64(), valued })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_tiers_that_have_a_price() {
        let sheet = serde_json::json!({
            "name": "Masque du Granduk", "per_day": 1.73,
            "tiers": [{"label": "Jet brut", "from": 1000000}, {"label": "Bon jet", "from": 1100000}, {"label": "Beau jet", "from": null}],
            "listings": [{"lot": 11, "fair": 2695600, "broken": []}, {"lot": 12, "fair": 900000, "broken": ["Vitalité"]}, {"lot": 13, "fair": null, "broken": []}],
        });
        let found = worth(14082, &sheet).expect("worth");
        assert_eq!(found.valued, vec![(11, 2_695_600)]);
        assert_eq!((found.tiers.len(), found.tiers[1].from, found.per_day), (2, 1_100_000, Some(1.73)));
        assert!(worth(1, &serde_json::json!({"tiers": []})).is_none());
    }

    /// A site that answers every request with `status` and `body`, and notes what it was
    /// asked: (request line, authorization, body).
    fn answering(status: u16, body: &'static str) -> (String, Arc<Mutex<Vec<(String, String, String)>>>) {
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
                    let (head, sent) = text.split_once("\r\n\r\n")?;
                    let length = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").and_then(|length| length.trim().parse::<usize>().ok())).unwrap_or(0);
                    (sent.len() >= length).then(|| (head.to_owned(), sent.to_owned()))
                };
                let (head, sent) = loop {
                    if let Some(found) = whole(&request) {
                        break found;
                    }
                    match stream.read(&mut buffer) {
                        Ok(read) if read > 0 => request.extend_from_slice(&buffer[..read]),
                        _ => break (String::new(), String::new()),
                    }
                };
                let access = head.lines().find_map(|line| line.strip_prefix("Authorization:")).unwrap_or("").trim().to_owned();
                noted.lock().expect("asked").push((head.lines().next().unwrap_or("").to_owned(), access, sent));
                let _ = stream.write_all(format!("HTTP/1.1 {status} Told\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
            }
        });
        (address, asked)
    }

    #[test]
    fn a_question_about_the_players_own_play_carries_their_access() {
        let (base, asked) = answering(200, r#"{"waiting": []}"#);
        let settings = crate::settings::Shared::load(None);
        settings.sign_in("held", "someone@example.org");
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
        for path in ["/v1/servers/290/standing", "/v1/servers/290/objects/2438/value", "/v1/servers/290/waiting"] {
            let answer = post(&agent, &settings, &format!("{base}{path}"), r#"{"gids": [2438]}"#, "held");
            assert_eq!(answer, Some(serde_json::json!({"waiting": []})));
        }
        let asked = asked.lock().expect("asked").clone();
        assert_eq!(asked.iter().map(|(line, ..)| line.split(' ').nth(1).unwrap_or("")).collect::<Vec<_>>(), ["/v1/servers/290/standing", "/v1/servers/290/objects/2438/value", "/v1/servers/290/waiting"]);
        assert!(asked.iter().all(|(line, access, sent)| line.starts_with("POST ") && access == "Bearer held" && sent == r#"{"gids": [2438]}"#));
        assert_eq!(settings.get().token, "held");
    }

    #[test]
    fn an_access_refused_on_a_question_signs_out_and_anything_else_does_not() {
        let settings = crate::settings::Shared::load(None);
        let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(10)).build();
        // The service is unwell, or cannot be reached: no answer, and still signed in.
        settings.sign_in("held", "someone@example.org");
        let (unwell, _) = answering(503, "{}");
        assert_eq!(post(&agent, &settings, &format!("{unwell}/v1/servers/290/standing"), "{}", "held"), None);
        assert_eq!(post(&agent, &settings, "http://127.0.0.1:9/v1/servers/290/standing", "{}", "held"), None);
        assert_eq!((settings.get().token.as_str(), settings.get().expired), ("held", false));
        // The service refuses the access: signed out, as everywhere else.
        let (refusing, _) = answering(401, "{}");
        assert_eq!(post(&agent, &settings, &format!("{refusing}/v1/servers/290/objects/2438/value"), "{}", "held"), None);
        assert_eq!((settings.get().token.as_str(), settings.get().expired), ("", true));
    }
}
