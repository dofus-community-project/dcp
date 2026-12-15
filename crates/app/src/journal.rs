//! What has left this machine, for the player to read.
//!
//! Every request that says something about the player's game ends up here, at the moment it
//! leaves: the readings shared with the price service, and the questions asked to it for the
//! in-game display. The window shows the last lines as they come; a plain-text file next to
//! the settings keeps them, one per line:
//!
//! ```text
//! 1797080072 lots 6773 server 290 36 bytes
//! 1797080075 clic 88421 server 290 61 bytes item 2438
//! 1797080080 question-valeur 6773 server 290 0 bytes
//! ```
//!
//! time (seconds since 1970), kind, what it is about, game server, size of what was sent, and
//! the kind of item when the line is about one particular item.
//!
//! The file does not grow for ever. It holds thirty days of lines; then it is put aside under
//! the name of the earlier file, in place of the one that was there, and a new one is begun.
//! So what is kept on this machine is between thirty and sixty days, in two files, and never
//! more than twice `FILE_AT_MOST`. Putting a file aside is a change of name: nothing is read
//! or written again, whatever its size. Nothing here is done by the thread that reads the
//! game: the lines are written by the threads that send them. A file that cannot be written
//! or put aside (held by another program, a full disk) loses lines of the file and nothing
//! else: the window still shows them, and the next write tries again.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use base64::Engine;
use protocol::{Definitions, Direction, Value, BUNDLED};
use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::contribute::Reading;
use crate::marks::Marks;

/// Lines kept in memory for the window. The file keeps everything.
const KEPT: usize = 200;
/// How much of the end of the file is read back when the application starts.
const TAIL: u64 = 32 * 1024;
/// How far back what left is counted for the window's "today": a day on the player's clock,
/// with room for a change of hour.
const DAY: f64 = 26.0 * 3600.0;
/// How much of the end of the file is read back at most to count that day.
const DAY_AT_MOST: u64 = 8 * 1024 * 1024;
/// How long a file of the journal is written to before it is put aside for a new one.
const FILE_LASTS: f64 = 30.0 * 86_400.0;
/// And how large it may get before that, whatever its age: far more than thirty days of play.
const FILE_AT_MOST: u64 = 16 * 1024 * 1024;
/// A file that could not be put aside is tried again after this long, not at every line.
const TRY_AGAIN: std::time::Duration = std::time::Duration::from_secs(600);

/// A question asked to the price service for the in-game display. Nothing of it is kept there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    /// What an item is worth: the game server and the kind of item.
    Worth,
    /// The natural lines of the item on the bench: the game server and the kind of item.
    Lines,
    /// Which items of the open list nobody has seen the price of lately: their kinds.
    List,
    /// Whether the price history of the open item is wanted: its kind.
    History,
    /// What the player's own items of the open kind are worth: their rolls.
    Mine,
    /// Where the player's own listings stand: kind, price and roll of each.
    Listings,
}

impl Question {
    fn code(self) -> &'static str {
        match self {
            Question::Worth => "question-valeur",
            Question::Lines => "question-lignes",
            Question::List => "question-liste",
            Question::History => "question-cours",
            Question::Mine => "question-exemplaires",
            Question::Listings => "question-annonces",
        }
    }
}

/// What the window calls each kind of line.
fn label(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "lots" => "annonces",
        "cours" => "cours des ventes",
        "liste" => "liste",
        "prix" => "prix moyens",
        "atelier" => "posé à l'atelier",
        "clic" => "résultat de rune",
        "fond" => "collecte de fond : leur niveau et leur classe",
        "heure" => "collecte de fond : ton temps de jeu",
        // The window writes "pour toi" beside these: they go to the player's account only.
        "perso-achat" => "pour tes outils : un achat à l'HDV",
        "perso-vente" => "pour tes outils : une vente encaissée",
        "perso-ventes-absence" => "pour tes outils : le montant de chacune",
        "perso-annonces" => "pour tes outils : objet, prix et jet de chacune",
        "perso-annonce-posee" => "pour tes outils : une mise en vente",
        "perso-annonce-changee" => "pour tes outils : un prix changé",
        "perso-annonce-retiree" => "pour tes outils : une annonce partie",
        "perso-inventaire" => "pour tes outils : ce que tu portes",
        "perso-banque" => "pour tes outils : ce qu'elle contient",
        "perso-stock" => "pour tes outils : inventaire ou banque",
        "perso-fiche" => "pour tes outils : ton total",
        "perso-atelier" => "pour tes outils : posé à l'atelier",
        "perso-rune" => "pour tes outils : la rune et son résultat",
        "perso-combat" => "sur ton compte : toi seul le vois",
        "perso-donjon" => "sur ton compte, en un seul morceau : toi seul le vois",
        "perso-combat-attente" | "perso-donjon-attente" => "sur ton compte : le jeu vient d'être mis à jour, il s'affichera dès que le site connaîtra la nouvelle version",
        // The window writes "question" in front of these.
        "question-valeur" => "pour l'affichage en jeu : ce qu'il vaut",
        "question-lignes" => "pour l'affichage en jeu : ses lignes",
        "question-liste" => "pour l'affichage en jeu : les prix à voir",
        "question-cours" => "pour l'affichage en jeu : son cours",
        "question-exemplaires" => "pour l'affichage en jeu : le jet des tiens",
        "question-annonces" => "pour l'affichage en jeu : objet, prix et jet",
        _ => return None,
    })
}

/// One line, as it is kept.
#[derive(Debug, Clone, PartialEq)]
struct Line {
    id: u64,
    at: f64,
    kind: String,
    reference: u64,
    server: u32,
    bytes: usize,
    /// The kind of item the line is about, when it is about one.
    item: Option<u64>,
    /// Points the service gave for it, when that is known for this very line.
    points: Option<f64>,
}

/// One line, as the window shows it.
#[derive(Debug, Clone, Serialize)]
pub struct Shown {
    id: u64,
    at: f64,
    /// The kind of line, as the file names it: the window files the line under its family.
    kind: String,
    /// The item's name, or what stands for it.
    about: String,
    label: &'static str,
    question: bool,
    /// A note for the player's own tools, not something shared.
    personal: bool,
    server: String,
    points: Option<f64>,
}

/// What left since a given moment, for one kind of line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Count {
    /// How many lines.
    lines: u64,
    /// The sum of what each line counts: characters met, fights of a dungeon.
    total: u64,
}

#[derive(Default)]
struct Kept {
    lines: VecDeque<Line>,
    next: u64,
    /// Every line of the last day, reduced to what is counted: when, kind, what it counts.
    day: VecDeque<(f64, String, u64)>,
    /// When the first line of the file being written was written, and the size of that file.
    began: Option<f64>,
    bytes: u64,
    /// When putting the file aside last failed.
    failed: Option<std::time::Instant>,
}

#[derive(Clone)]
pub struct Journal {
    kept: Arc<Mutex<Kept>>,
    file: Option<PathBuf>,
    marks: Marks,
    definitions: Arc<Definitions>,
    app: Arc<OnceLock<AppHandle>>,
}

impl Journal {
    /// Opens the journal kept in `file`, with the end of what earlier sessions wrote.
    pub fn open(file: Option<PathBuf>, marks: Marks) -> Self {
        let definitions = Arc::new(Definitions::parse(BUNDLED).expect("bundled definitions are valid"));
        let mut kept = Kept::default();
        // The file may have been begun a moment ago: the end of the earlier one comes first.
        let files: Vec<PathBuf> = file.iter().flat_map(|file| [earlier(file), file.clone()]).collect();
        for line in files.iter().flat_map(|file| recent(file, now() - DAY)) {
            kept.day.push_back((line.at, line.kind, line.reference));
        }
        for line in files.iter().map(tail).collect::<String>().lines().filter_map(parse) {
            kept.push(line);
        }
        if let Some(file) = &file {
            kept.began = first(file);
            kept.bytes = fs::metadata(file).map_or(0, |known| known.len());
        }
        Self { kept: Arc::new(Mutex::new(kept)), file, marks, definitions, app: Arc::default() }
    }

    /// From now on new lines are shown in the window as they come.
    pub fn attach(&self, app: AppHandle) {
        let _ = self.app.set(app);
    }

    /// Readings have just been sent. `credited` is how many of each kind the service gave
    /// points for, when it said so: a line only shows points when the count leaves no doubt
    /// about which readings they are for.
    pub fn shared(&self, sent: &[Reading], credited: Option<&HashMap<String, u64>>) {
        self.shared_with(sent, credited, 0.0);
    }

    /// The same, when the service gave `more` points on top for prices that were really
    /// missing: it does not say for which readings, so a line only shows them when it is the
    /// only one that earned anything.
    pub fn shared_with(&self, sent: &[Reading], credited: Option<&HashMap<String, u64>>, more: f64) {
        let alone = credited.is_some_and(|credited| credited.values().sum::<u64>() == 1);
        let mut of_kind: HashMap<&str, u64> = HashMap::new();
        for reading in sent {
            *of_kind.entry(reading.kind.as_str()).or_default() += 1;
        }
        let lines: Vec<Line> = sent
            .iter()
            .map(|reading| {
                let points = credited.and_then(|credited| match credited.get(&reading.kind).copied().unwrap_or(0) {
                    0 => Some(0.0),
                    _ if more > 0.0 && !alone => None,
                    all if all == of_kind[reading.kind.as_str()] => Some(crate::tally::tenths(&reading.kind) as f64 / 10.0 + more),
                    _ => None,
                });
                Line {
                    id: 0,
                    at: reading.at,
                    kind: reading.kind.clone(),
                    reference: reading.reference,
                    server: reading.server,
                    bytes: reading.body.len() * 3 / 4 - reading.body.bytes().rev().take_while(|byte| *byte == b'=').count(),
                    item: self.item_of(reading),
                    points,
                }
            })
            .collect();
        self.add(lines);
    }

    /// What the game said on its own has just been told (see `background`): how many
    /// characters met, and the points the time played has just earned.
    pub fn background(&self, server: u32, met: usize, points: f64) {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |since| since.as_secs_f64());
        let line = |kind: &str, reference: u64, points: Option<f64>| Line { id: 0, at, kind: kind.to_owned(), reference, server, bytes: 0, item: None, points };
        let mut lines = Vec::new();
        if met > 0 {
            lines.push(line("fond", met as u64, None));
        }
        if points > 0.0 {
            lines.push(line("heure", (points / 5.0).round().max(1.0) as u64, Some(points)));
        }
        self.add(lines);
    }

    /// A fight, or a whole passage through a dungeon holding `fights` of them, has just been
    /// sent to the player's account (see `fights`). `server` is 0 when it was not recognised.
    pub fn fights(&self, server: u32, run: bool, fights: u32, bytes: usize, waiting: bool) {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |since| since.as_secs_f64());
        // Waiting: the game has just been updated, and the site shows it once it reads the new version.
        let kind = match (run, waiting) {
            (false, false) => "perso-combat",
            (true, false) => "perso-donjon",
            (false, true) => "perso-combat-attente",
            (true, true) => "perso-donjon-attente",
        };
        self.add(vec![Line { id: 0, at, kind: kind.to_owned(), reference: u64::from(fights), server, bytes, item: None, points: None }]);
    }

    /// A question has just been asked. `reference` is the item or the category it is about,
    /// or how many of the player's listings it holds; `bytes` the size of what was sent.
    pub fn asked(&self, question: Question, server: u32, reference: u64, bytes: usize) {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        let item = (!matches!(question, Question::List | Question::Listings)).then_some(reference);
        self.add(vec![Line { id: 0, at, kind: question.code().to_owned(), reference, server, bytes, item, points: None }]);
    }

    /// Notes for the player's own tools have just been sent to their account.
    pub fn noted(&self, sent: &[Reading]) {
        self.shared(sent, None);
    }

    /// The last lines, newest first.
    pub fn latest(&self) -> Vec<Shown> {
        let kept = self.kept.lock().expect("journal");
        kept.lines.iter().rev().map(|line| self.shown(line)).collect()
    }

    /// What left since `from` (seconds since 1970, at most a day back), by kind of line.
    pub fn since(&self, from: f64) -> HashMap<String, Count> {
        let kept = self.kept.lock().expect("journal");
        let mut counts: HashMap<String, Count> = HashMap::new();
        for (_, kind, counted) in kept.day.iter().filter(|(at, ..)| *at >= from) {
            let count = counts.entry(kind.clone()).or_default();
            count.lines += 1;
            count.total += counted;
        }
        counts
    }

    /// The file, created if nothing was ever written, so that it can always be opened.
    pub fn file(&self) -> Option<PathBuf> {
        let file = self.file.clone()?;
        if !file.exists() {
            if let Some(folder) = file.parent() {
                let _ = fs::create_dir_all(folder);
            }
            let _ = fs::OpenOptions::new().create(true).append(true).open(&file);
        }
        Some(file)
    }

    /// The file the lines went to before the one being written, if there was one.
    pub fn earlier_file(&self) -> Option<PathBuf> {
        self.file.as_ref().map(earlier).filter(|file| file.exists())
    }

    /// Puts the file aside when it has lasted long enough, or grown too large: it takes the
    /// place of the earlier file, and the next line begins a new one.
    fn turn(&self, kept: &mut Kept) {
        let Some(file) = &self.file else {
            return;
        };
        let due = kept.began.is_some_and(|began| now() - began > FILE_LASTS) || kept.bytes > FILE_AT_MOST;
        if !due || kept.failed.is_some_and(|at| at.elapsed() < TRY_AGAIN) {
            return;
        }
        if fs::rename(file, earlier(file)).is_ok() {
            (kept.began, kept.bytes, kept.failed) = (None, 0, None);
        } else {
            kept.failed = Some(std::time::Instant::now());
        }
    }

    fn add(&self, lines: Vec<Line>) {
        if lines.is_empty() {
            return;
        }
        let added: Vec<Shown> = {
            let mut kept = self.kept.lock().expect("journal");
            self.turn(&mut kept);
            if let Some(mut file) = self.file().and_then(|file| fs::OpenOptions::new().append(true).open(file).ok()) {
                let text: String = lines.iter().map(written).collect();
                if file.write_all(text.as_bytes()).is_ok() {
                    kept.began.get_or_insert_with(now);
                    kept.bytes += text.len() as u64;
                }
            }
            let before = now() - DAY;
            while kept.day.front().is_some_and(|(at, ..)| *at < before) {
                kept.day.pop_front();
            }
            kept.day.extend(lines.iter().map(|line| (line.at, line.kind.clone(), line.reference)));
            lines.into_iter().map(|line| self.shown(kept.push(line))).collect()
        };
        if let Some(app) = self.app.get() {
            let _ = app.emit_to("main", "journal", &added);
        }
    }

    /// The kind of item a reading is about. A workshop reading is filed under the item itself
    /// (two items of a kind are two items): its kind is read from what was sent.
    fn item_of(&self, reading: &Reading) -> Option<u64> {
        match reading.kind.as_str() {
            "lots" | "cours" | "perso-achat" | "perso-vente" | "perso-annonce-posee" => Some(reading.reference),
            "atelier" | "clic" | "perso-atelier" | "perso-rune" => {
                let body = base64::engine::general_purpose::STANDARD.decode(&reading.body).ok()?;
                let found = self.definitions.recognise(Direction::In, &body)?;
                let item = found.content.get("slot").or_else(|| found.content.get("state"))?.get("item")?;
                item.get("type").and_then(Value::number)
            }
            _ => None,
        }
    }

    fn shown(&self, line: &Line) -> Shown {
        let about = match (line.kind.as_str(), line.item) {
            ("prix", _) => "Tous les objets".to_owned(),
            ("fond", _) if line.reference == 1 => "1 personnage croisé".to_owned(),
            ("fond", _) => format!("{} personnages croisés", grouped(line.reference)),
            ("heure", _) => format!("{} h de jeu", grouped(line.reference.max(1))),
            ("liste" | "question-liste", _) => format!("Catégorie n° {}", line.reference),
            ("perso-inventaire", _) => format!("Ton inventaire ({} objets)", grouped(line.reference)),
            ("perso-banque", _) => format!("Ta banque ({} objets)", grouped(line.reference)),
            ("perso-stock", _) => format!("Un stock ({} objets)", grouped(line.reference)),
            ("perso-fiche", _) => "Tes kamas".to_owned(),
            ("perso-combat" | "perso-combat-attente", _) => "Un combat".to_owned(),
            ("perso-donjon" | "perso-donjon-attente", _) if line.reference == 1 => "Un donjon (1 combat)".to_owned(),
            ("perso-donjon" | "perso-donjon-attente", _) => format!("Un donjon ({} combats)", line.reference),
            ("perso-ventes-absence", _) => format!("Ventes en ton absence ({})", line.reference),
            ("perso-annonce-changee" | "perso-annonce-retiree", _) => "Ton annonce".to_owned(),
            ("question-annonces" | "perso-annonces", _) if line.reference == 1 => "Ton annonce".to_owned(),
            ("perso-annonces", _) => format!("Tes {} annonces", grouped(line.reference)),
            ("question-annonces", _) => format!("Tes {} annonces", grouped(line.reference)),
            (_, Some(item)) => self.marks.name(item).unwrap_or_else(|| format!("Objet n° {item}")),
            _ => "Objet à l'atelier".to_owned(),
        };
        let server = self.definitions.servers.iter().find(|known| known.id == line.server).map_or_else(|| if line.server == 0 { "Serveur pas reconnu".to_owned() } else { format!("Serveur {}", line.server) }, |known| known.name.clone());
        Shown {
            id: line.id,
            at: line.at,
            kind: line.kind.clone(),
            about,
            label: label(&line.kind).unwrap_or("envoi"),
            question: line.kind.starts_with("question-"),
            personal: line.kind.starts_with("perso-"),
            server,
            points: line.points.filter(|points| *points > 0.0),
        }
    }
}

impl Kept {
    fn push(&mut self, mut line: Line) -> &Line {
        self.next += 1;
        line.id = self.next;
        if self.lines.len() >= KEPT {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
        self.lines.back().expect("just added")
    }
}

/// A whole number as the window writes them: every digit, in threes held together by thin
/// spaces that do not break. Never "k" for thousands, which is the kama in the game.
fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut said = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at) % 3 == 0 {
            said.push('\u{202f}');
        }
        said.push(digit);
    }
    said
}

fn written(line: &Line) -> String {
    let item = line.item.filter(|item| *item != line.reference).map(|item| format!(" item {item}")).unwrap_or_default();
    format!("{:.0} {} {} server {} {} bytes{item}\n", line.at, line.kind, line.reference, line.server, line.bytes)
}

fn parse(text: &str) -> Option<Line> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    let (at, kind, reference, server, bytes) = match parts.as_slice() {
        [at, kind, reference, "server", server, bytes, "bytes", ..] => (at.parse().ok()?, *kind, reference.parse().ok()?, server.parse().ok()?, bytes.parse().ok()?),
        _ => return None,
    };
    label(kind)?;
    let item = match parts.get(7..) {
        Some(["item", item]) => item.parse().ok(),
        _ => matches!(kind, "lots" | "cours" | "question-valeur" | "question-lignes" | "question-cours" | "question-exemplaires" | "perso-achat" | "perso-vente" | "perso-annonce-posee").then_some(reference),
    };
    Some(Line { id: 0, at, kind: kind.to_owned(), reference, server, bytes, item, points: None })
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |since| since.as_secs_f64())
}

/// Where the file written before `file` is kept: beside it, under a name that says so.
fn earlier(file: &PathBuf) -> PathBuf {
    file.with_extension("earlier.log")
}

/// When the first line of the file was written.
fn first(file: &PathBuf) -> Option<f64> {
    use std::io::BufRead;
    let mut line = String::new();
    std::io::BufReader::new(fs::File::open(file).ok()?).take(200).read_line(&mut line).ok()?;
    line.split_whitespace().next()?.parse().ok()
}

/// The end of the file, from the start of a line.
fn tail(file: &PathBuf) -> String {
    end(file, TAIL).0
}

/// The last `span` bytes of the file, from the start of a line, and whether that is all of it.
fn end(file: &PathBuf, span: u64) -> (String, bool) {
    let read = || -> std::io::Result<(String, bool)> {
        let mut file = fs::File::open(file)?;
        let size = file.metadata()?.len();
        file.seek(SeekFrom::Start(size.saturating_sub(span)))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Ok(if size > span { (text.split_once('\n').map(|(_, rest)| rest.to_owned()).unwrap_or_default(), false) } else { (text, true) })
    };
    read().unwrap_or_default()
}

/// The lines written since `from`: the end of the file is read back further and further
/// until it reaches an older line, the start of the file, or `DAY_AT_MOST`.
fn recent(file: &PathBuf, from: f64) -> Vec<Line> {
    let mut span = TAIL;
    loop {
        let (text, whole) = end(file, span);
        let lines: Vec<Line> = text.lines().filter_map(parse).collect();
        if whole || span >= DAY_AT_MOST || lines.first().is_some_and(|line| line.at < from) {
            return lines.into_iter().filter(|line| line.at >= from).collect();
        }
        span *= 4;
    }
}

/// The last lines of what left this machine, newest first.
#[tauri::command]
pub fn journal(journal: State<Journal>) -> Vec<Shown> {
    journal.latest()
}

/// What left since `since` (the start of the player's day, as the window's clock has it), by
/// kind of line.
#[tauri::command]
pub fn today(since: f64, journal: State<Journal>) -> HashMap<String, Count> {
    journal.since(since)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temporary(name: &str) -> PathBuf {
        let file = std::env::temp_dir().join(format!("journal-{name}-{}.log", std::process::id()));
        let _ = fs::remove_file(&file);
        file
    }

    #[test]
    fn what_leaves_is_written_and_found_again_with_its_name() {
        let file = temporary("lines");
        let marks = Marks::default();
        marks.learn_order(HashMap::from([(2438, (20, "Coiffe du Bouftou".to_owned(), 16))]));
        let journal = Journal::open(Some(file.clone()), marks.clone());
        assert!(journal.latest().is_empty());
        journal.shared(&[Reading::new(290, 1_797_080_072_000, "lots", 2438, "abc", &[8, 16, 24, 134, 19])], Some(&HashMap::from([("lots".to_owned(), 1)])));
        journal.asked(Question::Mine, 290, 2438, 24);
        journal.asked(Question::Listings, 290, 3, 120);
        let shown = journal.latest();
        assert_eq!(shown.iter().map(|line| line.about.as_str()).collect::<Vec<_>>(), vec!["Tes 3 annonces", "Coiffe du Bouftou", "Coiffe du Bouftou"]);
        assert_eq!((shown[2].label, shown[2].points, shown[2].server.as_str(), shown[2].question), ("annonces", Some(0.5), "Tal Kasha", false));
        assert!(shown[1].question && shown[1].points.is_none());
        let text = fs::read_to_string(&file).expect("journal file");
        assert_eq!(text.lines().next(), Some("1797080072 lots 2438 server 290 5 bytes"));
        assert!(text.lines().nth(1).is_some_and(|line| line.contains(" question-exemplaires 2438 server 290 24 bytes")));
        // A later session shows the same lines, points aside: the file does not keep them.
        let again = Journal::open(Some(file.clone()), marks).latest();
        assert_eq!(again.len(), 3);
        assert_eq!((again[2].about.as_str(), again[2].points), ("Coiffe du Bouftou", None));
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn points_are_only_shown_when_they_are_known_for_that_line() {
        let journal = Journal::open(None, Marks::default());
        let sent = [Reading::new(290, 1000, "lots", 1, "abc", &[1]), Reading::new(290, 2000, "lots", 2, "abc", &[2]), Reading::new(290, 3000, "cours", 2, "abc", &[3])];
        // One of two readings of a kind earned something: which one is not known.
        journal.shared(&sent, Some(&HashMap::from([("lots".to_owned(), 1), ("cours".to_owned(), 1)])));
        let shown = journal.latest();
        assert_eq!(shown.iter().map(|line| line.points).collect::<Vec<_>>(), vec![Some(1.0), None, None]);
        assert_eq!(shown[0].about, "Objet n° 2");
    }

    #[test]
    fn a_rune_outcome_is_named_after_the_kind_of_item_it_was_played_on() {
        let number = |field: u8, value: u8| vec![field << 3, value];
        let bytes = |field: u8, content: &[u8]| [vec![field << 3 | 2, content.len() as u8], content.to_vec()].concat();
        let item = [bytes(2, &[number(8, 126), number(2, 40)].concat()), number(4, 99), number(6, 77)].concat();
        let remainder = [vec![4 << 3 | 5], 3.5f32.to_le_bytes().to_vec()].concat();
        let body = [bytes(2, &[bytes(1, &item), remainder].concat()), number(3, 2)].concat();
        let file = temporary("rune");
        let marks = Marks::default();
        marks.learn_order(HashMap::from([(77, (20, "Anneau".to_owned(), 9))]));
        let journal = Journal::open(Some(file.clone()), marks.clone());
        journal.shared(&[Reading::new(290, 5_000_000, "clic", 99, "abc", &body)], None);
        assert_eq!(journal.latest()[0].about, "Anneau");
        assert_eq!(fs::read_to_string(&file).expect("journal file").trim(), format!("5000 clic 99 server 290 {} bytes item 77", body.len()));
        assert_eq!(Journal::open(Some(file.clone()), marks).latest()[0].about, "Anneau");
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn what_left_today_is_counted_whole_and_found_again() {
        let file = temporary("day");
        let at = (now() - 60.0) * 1000.0;
        // More lines than the window keeps, and one from two days ago.
        fs::write(&file, format!("{:.0} lots 1 server 290 5 bytes\n", now() - 2.0 * 86_400.0)).expect("journal file");
        let journal = Journal::open(Some(file.clone()), Marks::default());
        for item in 0..(KEPT as u64 + 50) {
            journal.shared(&[Reading::new(290, at as u64, "lots", item, "abc", &[1])], None);
        }
        journal.background(290, 12, 5.0);
        journal.background(290, 30, 0.0);
        journal.fights(290, true, 4, 100, false);
        let counted = |journal: &Journal| {
            let counts = journal.since(now() - 3600.0);
            (counts["lots"], counts["fond"], counts["heure"].lines, counts["perso-donjon"], counts.get("question-valeur").copied())
        };
        let expected = (Count { lines: KEPT as u64 + 50, total: (0..KEPT as u64 + 50).sum() }, Count { lines: 2, total: 42 }, 1, Count { lines: 1, total: 4 }, None);
        assert_eq!(counted(&journal), expected);
        // Nothing older than asked for, and a later session counts the same day from the file.
        assert_eq!(journal.since(now() + 60.0).len(), 0);
        assert_eq!(counted(&Journal::open(Some(file.clone()), Marks::default())), expected);
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn the_file_is_put_aside_after_thirty_days_and_only_one_earlier_file_is_kept() {
        let file = temporary("turn");
        let before = earlier(&file);
        let _ = fs::remove_file(&before);
        let _ = fs::remove_dir_all(&before);
        // A file begun forty days ago, and an earlier one from before that.
        let old = now() - 40.0 * 86_400.0;
        fs::write(&file, format!("{old:.0} lots 1 server 290 5 bytes\n{:.0} lots 2 server 290 5 bytes\n", now() - 120.0)).expect("journal file");
        fs::write(&before, "1 lots 9 server 290 5 bytes\n").expect("earlier file");
        let journal = Journal::open(Some(file.clone()), Marks::default());
        journal.asked(Question::Worth, 290, 3, 0);
        // The old file took the place of the earlier one, whole; the new line began a new file.
        assert!(fs::read_to_string(&before).expect("earlier file").starts_with(&format!("{old:.0} lots 1 ")));
        assert_eq!(fs::read_to_string(&file).expect("journal file").lines().count(), 1);
        assert_eq!(journal.earlier_file(), Some(before.clone()));
        // Nothing is lost to the window, nor to the count of the day, now or at the next start.
        journal.asked(Question::Worth, 290, 4, 0);
        assert_eq!(fs::read_to_string(&file).expect("journal file").lines().count(), 2);
        // (The window of this run still shows the line of the file that has just been let go.)
        for (journal, shown) in [(journal, 5), (Journal::open(Some(file.clone()), Marks::default()), 4)] {
            assert_eq!(journal.latest().len(), shown);
            assert_eq!((journal.since(now() - 3600.0)["lots"].lines, journal.since(now() - 3600.0)["question-valeur"].lines), (1, 2));
        }
        let _ = fs::remove_file(&file);
        let _ = fs::remove_file(&before);
    }

    #[test]
    fn a_file_that_cannot_be_put_aside_or_written_stops_nothing() {
        let file = temporary("held");
        let before = earlier(&file);
        let _ = fs::remove_file(&before);
        let _ = fs::remove_dir_all(&before);
        // Something stands where the earlier file would go and cannot be replaced.
        fs::create_dir_all(before.join("in the way")).expect("a folder in the way");
        fs::write(&file, format!("{:.0} lots 1 server 290 5 bytes\n", now() - 40.0 * 86_400.0)).expect("journal file");
        let journal = Journal::open(Some(file.clone()), Marks::default());
        journal.asked(Question::Worth, 290, 3, 0);
        journal.asked(Question::Worth, 290, 4, 0);
        // The lines went on to the same file, and it is not tried again at every line.
        assert_eq!(fs::read_to_string(&file).expect("journal file").lines().count(), 3);
        assert!(journal.kept.lock().expect("journal").failed.is_some());
        // A journal whose file cannot be created at all still shows what leaves.
        let nowhere = Journal::open(Some(before.join("in the way").join("no").join("such").join("..").join("\0bad:name?.log")), Marks::default());
        nowhere.asked(Question::Worth, 290, 5, 0);
        assert_eq!((nowhere.latest().len(), nowhere.since(now() - 60.0)["question-valeur"].lines), (1, 1));
        let _ = fs::remove_file(&file);
        let _ = fs::remove_dir_all(&before);
    }

    #[test]
    fn a_file_that_grew_too_large_is_put_aside_whatever_its_age() {
        let file = temporary("large");
        let _ = fs::remove_file(earlier(&file));
        let journal = Journal::open(Some(file.clone()), Marks::default());
        journal.asked(Question::Worth, 290, 1, 0);
        journal.kept.lock().expect("journal").bytes = FILE_AT_MOST + 1;
        journal.asked(Question::Worth, 290, 2, 0);
        assert_eq!((fs::read_to_string(earlier(&file)).expect("earlier file").lines().count(), fs::read_to_string(&file).expect("journal file").lines().count()), (1, 1));
        let _ = fs::remove_file(&file);
        let _ = fs::remove_file(earlier(&file));
    }

    #[test]
    fn large_numbers_are_written_whole_in_threes_that_do_not_break() {
        assert_eq!([0, 7, 999, 1000, 12_345, 1_234_567].map(grouped), ["0", "7", "999", "1\u{202f}000", "12\u{202f}345", "1\u{202f}234\u{202f}567"].map(str::to_owned));
        let journal = Journal::open(None, Marks::default());
        journal.background(290, 12_345, 0.0);
        assert_eq!(journal.latest()[0].about, "12\u{202f}345 personnages croisés");
    }

    #[test]
    fn only_the_last_lines_are_kept_in_memory() {
        let journal = Journal::open(None, Marks::default());
        for item in 0..(KEPT as u64 + 20) {
            journal.asked(Question::Worth, 290, item, 0);
        }
        let shown = journal.latest();
        assert_eq!((shown.len(), shown[0].about.as_str()), (KEPT, "Objet n° 219"));
    }
}
