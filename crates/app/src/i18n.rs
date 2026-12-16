//! The words of the application, in the player's language.
//!
//! Every text a player reads lives in one catalogue per language, `crates/app/locales/{code}.json`,
//! and what is listened to is declared once per language, in `definitions/listened.json` (French)
//! and `definitions/listened.{code}.json`. Both are embedded when the program is built (see
//! `build.rs`): a language is added by adding these two files, and nothing else. The windows get
//! their words from here (`texts`), so that a text has one place and one only.
//!
//! The language is the one the player chose in the window, or else the one of Windows when the
//! application speaks it, or else English. A text a catalogue lacks is said in French; the tests
//! make sure none lacks any.

use std::collections::BTreeMap;
use std::sync::{OnceLock, RwLock};

use serde::Serialize;
use serde_json::Value;
use tauri::{AppHandle, Emitter, State};

include!(concat!(env!("OUT_DIR"), "/languages.rs"));

/// The language every text is first written in, and the one a missing text is said in.
pub const SOURCE: &str = "fr";
/// The language of a player whose Windows speaks none of the application's.
const FALLBACK: &str = "en";

/// A catalogue, its nested objects flattened to keys joined by dots. A value is a text, a list
/// of texts, or the forms of a text by number (`one`, `other`).
pub type Catalogue = BTreeMap<String, Value>;

fn catalogues() -> &'static BTreeMap<&'static str, Catalogue> {
    static PARSED: OnceLock<BTreeMap<&'static str, Catalogue>> = OnceLock::new();
    PARSED.get_or_init(|| CATALOGS.iter().map(|(code, text)| (*code, flatten(serde_json::from_str(text).expect("a catalogue reads")))).collect())
}

/// The catalogue of a language, if the application speaks it.
pub fn catalogue(code: &str) -> Option<&'static Catalogue> {
    catalogues().get(code)
}

/// Whether an object is the forms of a text by number rather than a group of texts.
pub fn by_number(value: &serde_json::Map<String, Value>) -> bool {
    value.contains_key("other") && value.keys().all(|form| ["zero", "one", "two", "few", "many", "other"].contains(&form.as_str()))
}

pub fn flatten(value: Value) -> Catalogue {
    fn walk(prefix: &str, value: Value, into: &mut Catalogue) {
        match value {
            Value::Object(map) if !by_number(&map) => {
                for (key, inner) in map {
                    walk(&if prefix.is_empty() { key } else { format!("{prefix}.{key}") }, inner, into);
                }
            }
            other => {
                into.insert(prefix.to_owned(), other);
            }
        }
    }
    let mut into = Catalogue::new();
    walk("", value, &mut into);
    into
}

/// The languages the application speaks, by code.
pub fn languages() -> impl Iterator<Item = &'static str> {
    CATALOGS.iter().map(|(code, _)| *code)
}

/// The code of a language the application speaks, as it is spelt there.
fn known(code: &str) -> Option<&'static str> {
    languages().find(|known| known.eq_ignore_ascii_case(code))
}

/// The language spoken now. French until `choose` has been called, which keeps tests in French.
static CURRENT: RwLock<&'static str> = RwLock::new(SOURCE);

pub fn current() -> &'static str {
    *CURRENT.read().expect("language")
}

/// Settles the language from the player's choice (`""`: Windows' own), and returns it.
pub fn choose(choice: &str) -> &'static str {
    let chosen = known(choice).unwrap_or_else(system);
    *CURRENT.write().expect("language") = chosen;
    chosen
}

/// The language of Windows, when the application speaks it: the first of the player's languages
/// that it speaks, as such or by its family (`pt-PT` is spoken as `pt-br`), else English.
pub fn system() -> &'static str {
    static FOUND: OnceLock<&'static str> = OnceLock::new();
    FOUND.get_or_init(|| matching(&preferred()))
}

pub fn matching(tags: &[String]) -> &'static str {
    let family = |code: &str| code.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase();
    for tag in tags {
        if let Some(code) = known(&tag.replace('_', "-")).or_else(|| languages().find(|code| family(code) == family(tag))) {
            return code;
        }
    }
    known(FALLBACK).unwrap_or(SOURCE)
}

/// The player's languages for Windows' own interface, the preferred first (`fr-FR`, `en-US`…).
fn preferred() -> Vec<String> {
    use windows::core::PWSTR;
    use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let (mut count, mut length) = (0u32, 0u32);
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, PWSTR::null(), &mut length) }.is_err() || length == 0 {
        return Vec::new();
    }
    let mut buffer = vec![0u16; length as usize];
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, PWSTR(buffer.as_mut_ptr()), &mut length) }.is_err() {
        return Vec::new();
    }
    // Names one after the other, each ended by a zero, the list by two.
    buffer.split(|unit| *unit == 0).filter(|name| !name.is_empty()).map(String::from_utf16_lossy).collect()
}

/// What a key holds in the language spoken now, or in French when that language lacks it.
fn found(key: &str) -> Option<&'static Value> {
    catalogue(current()).and_then(|own| own.get(key)).or_else(|| catalogue(SOURCE)?.get(key))
}

/// A text of the catalogue, if one has it.
pub fn lookup(key: &str) -> Option<&'static str> {
    found(key).and_then(Value::as_str)
}

/// A text of the catalogue, as it is written; nothing when no catalogue has it (the tests make
/// sure every key the application asks for is there).
pub fn text(key: &str) -> &'static str {
    lookup(key).unwrap_or("")
}

/// A text with its `{name}`s filled in.
pub fn say(key: &str, values: &[(&str, &str)]) -> String {
    fill(text(key), values)
}

/// A text whose form follows a number, the number written as `{n}`. Only whole counts of one or
/// more are said this way: one is singular, anything else plural.
pub fn count(key: &str, n: u64, values: &[(&str, &str)]) -> String {
    let form = match found(key) {
        Some(Value::Object(forms)) => forms.get(if n == 1 { "one" } else { "other" }).or_else(|| forms.get("other")).and_then(Value::as_str).unwrap_or(key),
        Some(Value::String(text)) => text,
        _ => key,
    };
    let n = grouped(n);
    fill(form, &[&[("n", n.as_str())], values].concat())
}

fn fill(text: &str, values: &[(&str, &str)]) -> String {
    values.iter().fold(text.to_owned(), |text, (name, value)| text.replace(&format!("{{{name}}}"), value))
}

/// A whole number as the language writes it: every digit, in threes held together by the
/// language's own mark from `number.grouping_from` on (a thin space that does not break, in
/// French). Never "k" for thousands, which is the kama in the game.
pub fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let from = found("number.grouping_from").and_then(Value::as_u64).unwrap_or(1000);
    if number < from {
        return digits;
    }
    let mark = text("number.group");
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            out.push_str(mark);
        }
        out.push(digit);
    }
    out
}

/// One language, as the window offers it.
#[derive(Debug, Clone, Serialize)]
pub struct Language {
    code: &'static str,
    name: &'static str,
}

/// Everything a window says, in the language spoken now.
#[derive(Debug, Clone, Serialize)]
pub struct Texts {
    lang: &'static str,
    /// How the browser's own formats name the language (`fr-FR`).
    intl: &'static str,
    /// What the player chose: a language, or `""` for Windows' own.
    choice: String,
    /// Windows' own language, as the application speaks it.
    system: &'static str,
    languages: Vec<Language>,
    /// The catalogue of the language, with French for anything it lacks.
    messages: Catalogue,
    /// What is listened to, as the language declares it.
    listened: Value,
}

fn name_of(code: &'static str) -> &'static str {
    match catalogue(code).and_then(|own| own.get("language.name")) {
        Some(Value::String(name)) => name,
        _ => code,
    }
}

/// The declaration of what is listened to, in a language; in French when it has none.
pub fn listened(code: &str) -> Value {
    let text = LISTENED.iter().find(|(known, _)| *known == code).or_else(|| LISTENED.iter().find(|(known, _)| *known == SOURCE)).map_or("{}", |(_, text)| text);
    serde_json::from_str(text).unwrap_or_default()
}

#[tauri::command]
pub fn texts(settings: State<crate::settings::Shared>) -> Texts {
    let lang = current();
    let mut messages = catalogue(SOURCE).cloned().unwrap_or_default();
    if let Some(own) = catalogue(lang) {
        messages.extend(own.iter().map(|(key, value)| (key.clone(), value.clone())));
    }
    Texts {
        lang,
        intl: text("language.intl"),
        choice: settings.get().language,
        system: system(),
        languages: languages().map(|code| Language { code, name: name_of(code) }).collect(),
        messages,
        listened: listened(lang),
    }
}

/// The player chooses the language (`""`: Windows' own). The windows start again in it.
#[tauri::command]
pub fn set_language(code: String, settings: State<crate::settings::Shared>, journal: State<crate::journal::Journal>, app: AppHandle) {
    let choice = if code.is_empty() { String::new() } else { known(&code).map(str::to_owned).unwrap_or_default() };
    let before = current();
    settings.set_language(&choice);
    if choose(&choice) != before {
        crate::reword(&app);
        crate::service::names(settings.get().address().to_owned(), journal.marks());
    }
    let _ = app.emit("language", current());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|tag| (*tag).to_owned()).collect()
    }

    #[test]
    fn windows_language_is_spoken_as_such_or_by_its_family_else_english() {
        assert_eq!(matching(&tags(&["fr-FR", "en-US"])), "fr");
        assert_eq!(matching(&tags(&["fr-CA"])), "fr");
        assert_eq!(matching(&tags(&["es-MX"])), "es");
        assert_eq!(matching(&tags(&["pt-BR"])), "pt-br");
        assert_eq!(matching(&tags(&["pt-PT"])), "pt-br");
        assert_eq!(matching(&tags(&["de-DE", "es-ES"])), "es");
        assert_eq!(matching(&tags(&["de-DE"])), "en");
        assert_eq!(matching(&[]), "en");
    }

    /// The `{name}`s a text expects, and the tags it carries: a translation keeps both.
    fn shape(value: &Value) -> (BTreeSet<String>, Vec<String>, String) {
        let texts: Vec<&str> = match value {
            Value::String(text) => vec![text],
            Value::Array(list) => list.iter().filter_map(Value::as_str).collect(),
            Value::Object(forms) => forms.values().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        let mut names = BTreeSet::new();
        let mut tags = Vec::new();
        for text in &texts {
            let mut rest = *text;
            while let Some(open) = rest.find('{') {
                let close = rest[open..].find('}').map_or(rest.len(), |close| open + close);
                names.insert(rest[open + 1..close].to_owned());
                rest = &rest[(close + 1).min(rest.len())..];
            }
            let mut rest = *text;
            while let Some(open) = rest.find('<') {
                let tag: String = rest[open + 1..].chars().take_while(|c| *c == '/' || c.is_ascii_alphabetic()).collect();
                tags.push(tag);
                rest = &rest[open + 1..];
            }
        }
        tags.sort();
        let kind = match value {
            Value::Array(list) => format!("a list of {}", list.len()),
            Value::Object(forms) if forms.contains_key("one") => "forms by number".to_owned(),
            Value::Object(_) => "forms by number, without one".to_owned(),
            Value::String(_) => "a text".to_owned(),
            other => format!("{other}"),
        };
        (names, tags, kind)
    }

    /// Every language says everything French says, with the same `{name}`s, the same tags, and
    /// lists of the same length: nothing is ever said in French by default.
    #[test]
    fn every_catalogue_says_everything_and_keeps_its_names_and_tags() {
        let french = catalogue(SOURCE).expect("French");
        for code in languages() {
            let own = catalogue(code).expect("a catalogue");
            let (theirs, ours): (BTreeSet<&String>, BTreeSet<&String>) = (own.keys().collect(), french.keys().collect());
            assert_eq!(ours.difference(&theirs).collect::<Vec<_>>(), Vec::<&&String>::new(), "{code} lacks these");
            assert_eq!(theirs.difference(&ours).collect::<Vec<_>>(), Vec::<&&String>::new(), "{code} has these, French does not");
            for (key, value) in french {
                // What the language is and how it writes numbers is its own.
                if key.starts_with("language.") || key.starts_with("number.") {
                    continue;
                }
                assert_eq!(shape(&own[key]), shape(value), "{code}: {key}");
                if let Value::String(text) = &own[key] {
                    assert!(!text.trim().is_empty(), "{code}: {key} is empty");
                }
            }
            for key in ["language.name", "language.intl", "language.site", "number.group", "number.million", "number.billion"] {
                assert!(own.get(key).and_then(Value::as_str).is_some_and(|text| !text.is_empty()), "{code}: {key}");
            }
            assert!(own.get("number.grouping_from").and_then(Value::as_u64).is_some(), "{code}: number.grouping_from");
        }
    }

    /// Each language declares what is listened to, and declares exactly what French declares:
    /// the same groups with the same switches, the same lines in the same order, each naming the
    /// same messages. Only the words change.
    #[test]
    fn every_language_declares_what_french_declares() {
        let french = listened(SOURCE);
        let skeleton = |declared: &Value| -> Value {
            let groups: Vec<Value> = declared["groups"]
                .as_array()
                .expect("groups")
                .iter()
                .map(|group| {
                    let lines: Vec<Value> = group["lines"].as_array().expect("lines").iter().map(|line| line["messages"].clone()).collect();
                    serde_json::json!({ "id": group["id"], "switches": group["switches"], "lines": lines })
                })
                .collect();
            serde_json::json!({ "groups": groups, "recognised_but_ignored": declared["recognised_but_ignored"] })
        };
        for code in languages() {
            assert!(LISTENED.iter().any(|(known, _)| *known == code), "definitions/listened.{code}.json is missing");
            let own = listened(code);
            assert_eq!(skeleton(&own), skeleton(&french), "{code} does not declare what French declares");
            for group in own["groups"].as_array().expect("groups") {
                assert!(group["title"].as_str().is_some_and(|title| !title.trim().is_empty()), "{code}: a group without a title");
                for line in group["lines"].as_array().expect("lines") {
                    assert!(line["text"].as_str().is_some_and(|text| !text.trim().is_empty()), "{code}: a line without words");
                }
            }
        }
        // And no declaration is left without its catalogue.
        for (code, _) in LISTENED {
            assert!(catalogue(code).is_some(), "definitions/listened.{code}.json has no catalogue");
        }
    }

    #[test]
    fn numbers_and_counts_are_written_as_the_language_writes_them() {
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(4125), "4\u{202f}125");
        assert_eq!(grouped(1_234_567), "1\u{202f}234\u{202f}567");
        assert_eq!(count("journal.about.met", 1, &[]), "1 personnage croisé");
        assert_eq!(count("journal.about.met", 1200, &[]), "1\u{202f}200 personnages croisés");
        assert_eq!(say("server.numbered", &[("n", "290")]), "Serveur 290");
    }
}
