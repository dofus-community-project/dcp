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
                    let answer = agent
                        .post(&format!("{base}/v1/servers/{server}/waiting"))
                        .set("Content-Type", "application/json")
                        .send_string(&asked)
                        .ok()
                        .and_then(|reply| reply.into_string().ok())
                        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
                    if let Some(waiting) = answer.as_ref().and_then(|answer| answer["waiting"].as_array()) {
                        marks.waiting(waiting.iter().filter_map(|item| item["gid"].as_u64()));
                        marks.urgent(waiting.iter().filter(|item| item["urgent"].as_bool() == Some(true)).filter_map(|item| item["gid"].as_u64()));
                    }
                    if let Some(due) = answer.as_ref().and_then(|answer| answer["history"].as_array()) {
                        marks.histories(due.iter().filter_map(serde_json::Value::as_u64));
                        let missing = answer.as_ref().and_then(|answer| answer["history_urgent"].as_array());
                        marks.urgent_histories(missing.into_iter().flatten().filter_map(serde_json::Value::as_u64));
                    }
                    continue;
                }
                Lookup::History { server, item } => {
                    let asked = serde_json::json!({ "gids": [item] }).to_string();
                    journal.asked(Question::History, *server, *item, asked.len());
                    let answer = agent
                        .post(&format!("{base}/v1/servers/{server}/waiting"))
                        .set("Content-Type", "application/json")
                        .send_string(&asked)
                        .ok()
                        .and_then(|reply| reply.into_string().ok())
                        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
                    if answer.as_ref().and_then(|answer| answer["history"].as_array()).is_some_and(|due| due.iter().any(|gid| gid.as_u64() == Some(*item))) {
                        let urgent = answer.as_ref().and_then(|answer| answer["history_urgent"].as_array()).is_some_and(|missing| missing.iter().any(|gid| gid.as_u64() == Some(*item)));
                        marks.history_waiting(*item, urgent);
                    }
                    continue;
                }
                Lookup::Standing { server, listings } => {
                    let asked = serde_json::json!({ "listings": listings }).to_string();
                    journal.asked(Question::Listings, *server, listings.len() as u64, asked.len());
                    let answer = agent
                        .post(&format!("{base}/v1/servers/{server}/standing"))
                        .set("Content-Type", "application/json")
                        .send_string(&asked)
                        .ok()
                        .and_then(|reply| reply.into_string().ok())
                        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
                    if let Some(standing) = answer.as_ref().and_then(|answer| crate::selling::Standing::from_answer(answer, now)) {
                        crate::debug::tell(&app, "selling", &standing);
                    }
                    continue;
                }
                Lookup::Mine { server, item, rolls } => {
                    let asked = serde_json::json!({ "rolls": rolls }).to_string();
                    journal.asked(Question::Mine, *server, *item, asked.len());
                    let answer = agent
                        .post(&format!("{base}/v1/servers/{server}/objects/{item}/value"))
                        .set("Content-Type", "application/json")
                        .send_string(&asked)
                        .ok()
                        .and_then(|reply| reply.into_string().ok())
                        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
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

fn worth(item: u64, sheet: &serde_json::Value) -> Option<Worth> {
    let tiers = sheet["tiers"]
        .as_array()
        .map(|tiers| {
            tiers
                .iter()
                .filter_map(|tier| Some(Tier { label: tier["label"].as_str()?.to_owned(), from: tier["from"].as_u64()? }))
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
}
