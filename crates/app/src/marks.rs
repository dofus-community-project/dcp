//! Marking, in the game's own list, the items whose price is waiting for a look.
//!
//! What the marketplace can show is known from the network: every list the game was sent
//! since it opened, and which of their items are waiting. Where each item is on screen is
//! not: it depends on the game's sorting, the player's filters, a search and the scrolling,
//! and the game does not say which of the lists it was sent it is showing (it stops following
//! a category whose rows a search still shows, and shows again one it was sent earlier without
//! asking). So what a row is never depends on where it sits: every visible row is recognised
//! by its icon (see `locator::rows`), among everything the game was sent for the marketplace
//! open, and marked if what it shows is waiting.
//!
//! The icons' prints come from the price service, by item. Two items can share an icon: a row
//! is then marked only if every item it could be is waiting, with what the least of them
//! earns, so that a mark never lies. Its place in the list is not used to guess which: the
//! same row would be named one way in one sort and not at all in another. The
//! game's list also shows items nobody sells, which the network does not name: a row is
//! therefore compared with every icon there is, not only with those of the items on sale.
//!
//! That reference is sometimes wrong: the game does not always draw the icon its data says.
//! So the application also learns from what the player does. Opening an item is a click on its
//! row: the row under the mouse at that moment shows that item's true icon. Seen twice the
//! same, it replaces the reference for that item on this machine.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use base64::Engine;
use locator::{likeness, normalised, Located, Row, GRID, PRINT, ROW_LEFT, ROW_WIDTH};
use serde::Serialize;

/// Likeness above which a row is taken to show an icon.
const RECOGNISED: f32 = 0.90;
/// Items whose print is this close to the best one could be the row just as well.
const AS_GOOD: f32 = 0.02;
/// Likeness above which two readings of a row are the same icon.
const SAME_ICON: f32 = 0.95;
/// How much more alike a row must be to one icon learnt from the game than to another, for
/// the two to be told apart by it.
const ICONS_APART: f32 = 0.03;
/// How long after an item was opened the mouse is still taken to be on its row.
const CLICK: Duration = Duration::from_millis(450);
/// What an item's price and its price history earn, in tenths of a point (see `tally`).
const ITEM: u32 = 5;
const HISTORY: u32 = 10;
/// What a price or a price history earns on top when it was really missing: the service says
/// which ones. A missing price (2 points) is worth more than an ordinary item with its history.
const URGENT: u32 = 15;
/// Where "what opening the row earns" is written, from the row's top, at reference size.
const GAIN: (f32, f32) = (7.0, 29.0);

/// Prints of the icons, by icon, and the icon of each item.
#[derive(Default)]
pub struct Icons {
    prints: HashMap<u64, Vec<f32>>,
    of_item: HashMap<u64, u64>,
    items_of: HashMap<u64, Vec<u64>>,
}

impl Icons {
    /// Reads the reference served by the price service.
    pub fn parse(reference: &serde_json::Value) -> Option<Self> {
        let mut prints = HashMap::new();
        for (icon, encoded) in reference["icons"].as_object()? {
            let bytes = base64::engine::general_purpose::STANDARD.decode(encoded.as_str()?).ok()?;
            if bytes.len() == PRINT {
                prints.insert(icon.parse().ok()?, normalised(bytes.iter().map(|byte| f32::from(*byte as i8)).collect()));
            }
        }
        let of_item: HashMap<u64, u64> = reference["items"]
            .as_object()?
            .iter()
            .filter_map(|(item, icon)| Some((item.parse().ok()?, icon.as_u64()?)))
            .filter(|(_, icon)| prints.contains_key(icon))
            .collect();
        let mut items_of: HashMap<u64, Vec<u64>> = HashMap::new();
        for (item, icon) in &of_item {
            items_of.entry(*icon).or_default().push(*item);
        }
        Some(Self { prints, of_item, items_of })
    }
}

/// A mark to draw over the visible part of a row of the list, in pixels of the game's client
/// area.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Mark {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// Where to write what opening the row earns, when that part of the row is visible.
    pub gain_y: Option<i32>,
    /// What the row earns, in tenths of a point: its price, its price history, or both.
    pub gain: u32,
    /// The price of this row was really missing: it earns more, and its mark says so.
    pub urgent: bool,
    /// The items this row could be.
    #[serde(skip)]
    pub items: Vec<u64>,
}

#[derive(Default)]
struct Open {
    /// Every list the game was sent since the marketplace opened, by category, in the order
    /// they came: what its rows can show, whatever is ticked, searched or sorted.
    lists: Vec<(u64, Vec<u64>)>,
    /// Those whose price is waiting for a look.
    waiting: HashSet<u64>,
    /// Those, among the waiting ones, whose price was really missing: they earn more.
    urgent: HashSet<u64>,
    /// Those whose price history is waiting for a look.
    history: HashSet<u64>,
    /// Those, among them, whose price history was really missing.
    history_urgent: HashSet<u64>,
    /// The item the player has just opened, until its row has been looked at.
    clicked: Option<(u64, Instant)>,
    /// The same, until the overlay has been told that its point was earned.
    earned: Option<(u64, Instant)>,
}

impl Open {
    /// Every item on sale in the lists the player has open.
    fn items(&self) -> impl Iterator<Item = &u64> {
        self.lists.iter().flat_map(|(_, items)| items)
    }

    /// Forgets what was said to be waiting among `items`: they are about to be told again, or
    /// no list shows them any more.
    fn drop_states(&mut self, items: &HashSet<u64>) {
        for set in [&mut self.waiting, &mut self.urgent, &mut self.history, &mut self.history_urgent] {
            set.retain(|item| !items.contains(item));
        }
    }
}

/// What the player's own clicks have taught about the icons the game really draws.
#[derive(Default)]
struct Learnt {
    /// Confirmed prints, by item.
    prints: HashMap<u64, Vec<f32>>,
    /// Seen once, waiting to be seen again the same.
    once: HashMap<u64, Vec<f32>>,
    file: Option<PathBuf>,
}

/// What is known about the open list, shared between the side that reads the game, the side
/// that asks the service, and the side that looks at the screen.
#[derive(Clone, Default)]
pub struct Marks {
    icons: Arc<RwLock<Icons>>,
    open: Arc<Mutex<Open>>,
    learnt: Arc<Mutex<Learnt>>,
    panel: Arc<Mutex<Panel>>,
    /// What the player has read lately. The service only knows of a reading once it has been
    /// sent: until then its word that something is waiting is out of date.
    read: Arc<Mutex<Read>>,
    /// Level, name and category of every item: the order the game lists them in, and which
    /// items a list can show at all. The names are the French game's: the game's windows are
    /// only recognised on screen in French (see `locator`), so the list follows that order.
    order: Arc<RwLock<HashMap<u64, (u32, String, u32)>>>,
    /// The items' names in the language the application speaks, when it is not French: what the
    /// player reads in the window. Ordering never uses them.
    names: Arc<RwLock<HashMap<u64, String>>>,
    /// The items the game has an average price for, as it said when the character came in;
    /// not known before. The game offers an item's price history only beside its average
    /// price: without one ("-----" in the list, "Prix moyen : 0" in its panel) there is no
    /// button to read it, and nothing to point at or promise.
    averaged: Arc<RwLock<Option<HashSet<u64>>>>,
    /// What the rows recognised for sure wrote, to tell apart items that share an icon.
    writing: Arc<Mutex<crate::writing::Writing>>,
    /// The prints a row may show (see `universe`), and the version of what they were
    /// gathered from.
    universe: Arc<Mutex<Option<(u64, Arc<Vec<(Vec<u64>, Vec<f32>, bool)>>)>>>,
    version: Arc<std::sync::atomic::AtomicU64>,
    /// While set, nothing more is learnt of the rows' writing (the bench compares several
    /// orders of the same rows as of one moment).
    #[cfg(test)]
    frozen: Arc<std::sync::atomic::AtomicBool>,
}

/// How long the player's own readings overrule the service's word. The quickest rhythm the
/// service asks for is an hour.
const READ_LATELY: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
struct Read {
    prices: HashMap<u64, Instant>,
    histories: HashMap<u64, Instant>,
    /// Items whose panel showed no button for their price history, as seen on screen.
    no_button: HashMap<u64, Instant>,
}

impl Read {
    fn lately(read: &HashMap<u64, Instant>, item: &u64) -> bool {
        read.get(item).is_some_and(|at| at.elapsed() < READ_LATELY)
    }
}

/// The item whose panel the player has open, and whether its price history is waiting for a
/// look.
#[derive(Default)]
struct Panel {
    item: Option<u64>,
    history_waiting: bool,
    /// That history was really missing: reading it earns more.
    history_urgent: bool,
    /// The player has read the history since the panel opened.
    history_read: bool,
    /// The same, until the overlay has been told that its point was earned.
    earned: Option<Instant>,
}

impl Marks {
    /// The player opened an item's panel.
    pub fn item_opened(&self, item: u64) {
        // Its list may already have said that its price history is waiting: the button is
        // pointed at as soon as it shows, without waiting for the service to say it again.
        let (due, urgent) = {
            let open = self.open.lock().expect("open list");
            (open.history.contains(&item), open.history_urgent.contains(&item))
        };
        let mut panel = self.panel.lock().expect("panel");
        if panel.item != Some(item) {
            *panel = Panel { item: Some(item), history_waiting: due, history_urgent: urgent, ..Panel::default() };
        }
    }

    /// The item whose price history button is to be pointed at, if any.
    pub fn history_item(&self) -> Option<u64> {
        let panel = self.panel.lock().expect("panel");
        panel.item.filter(|_| panel.history_waiting)
    }

    /// The service said the price history of `item` is not waiting after all.
    pub fn history_not_waiting(&self, item: u64) {
        let mut panel = self.panel.lock().expect("panel");
        if panel.item == Some(item) {
            panel.history_waiting = false;
        }
    }

    /// The panel of `item` shows no button for its price history (looked for long enough on
    /// screen): nothing to point at, nor to promise on its row, for a while.
    pub fn history_absent(&self, item: u64) {
        self.read.lock().expect("read").no_button.insert(item, Instant::now());
        {
            let mut open = self.open.lock().expect("open list");
            open.history.remove(&item);
            open.history_urgent.remove(&item);
        }
        let mut panel = self.panel.lock().expect("panel");
        if panel.item == Some(item) {
            panel.history_waiting = false;
        }
    }

    /// The player closed an item's panel.
    pub fn item_closed(&self, item: u64) {
        let mut panel = self.panel.lock().expect("panel");
        if panel.item == Some(item) {
            *panel = Panel::default();
        }
    }

    /// The game said which items have an average price (see `averaged`).
    pub fn learn_averages(&self, items: impl IntoIterator<Item = u64>) {
        *self.averaged.write().expect("averages") = Some(items.into_iter().collect());
    }

    /// Whether the game offers the price history of `item`: only beside an average price, as
    /// far as is known.
    fn history_offered(&self, item: u64) -> bool {
        self.averaged.read().expect("averages").as_ref().map_or(true, |averaged| averaged.contains(&item)) && !Read::lately(&self.read.lock().expect("read").no_button, &item)
    }

    /// The service said the price history of `item` is waiting, and whether it was really missing.
    pub fn history_waiting(&self, item: u64, urgent: bool) {
        let read_lately = Read::lately(&self.read.lock().expect("read").histories, &item);
        if read_lately || !self.history_offered(item) {
            return;
        }
        let mut panel = self.panel.lock().expect("panel");
        if panel.item == Some(item) && !panel.history_read {
            panel.history_waiting = true;
            panel.history_urgent = urgent;
        }
    }

    /// The player read the price history of `item`.
    pub fn history_read(&self, item: u64) {
        self.read.lock().expect("read").histories.insert(item, Instant::now());
        {
            let mut open = self.open.lock().expect("open list");
            open.history_urgent.remove(&item);
            if open.history.remove(&item) {
                open.earned = Some((item, Instant::now()));
            }
        }
        let mut panel = self.panel.lock().expect("panel");
        if panel.item == Some(item) {
            if panel.history_waiting {
                panel.earned = Some(Instant::now());
            }
            panel.history_waiting = false;
            panel.history_read = true;
        }
    }

    /// What reading the open item's price history earns, in tenths of a point.
    pub fn history_gain(&self) -> u32 {
        HISTORY + URGENT * u32::from(self.panel.lock().expect("panel").history_urgent)
    }

    /// Whether the button of the price history is to be pointed at.
    pub fn history_wanted(&self) -> bool {
        self.panel.lock().expect("panel").history_waiting
    }

    /// True once after the player read a history that was waiting: its point was earned.
    pub fn take_history_earned(&self) -> bool {
        self.panel.lock().expect("panel").earned.take().is_some_and(|at| at.elapsed() <= Duration::from_secs(2))
    }

    pub fn learn_order(&self, order: HashMap<u64, (u32, String, u32)>) {
        *self.order.write().expect("order") = order;
        self.changed();
    }

    /// The items' names in the language the application speaks; none when it is French.
    /// The level and name of `item` as the reference of items says, for the bench.
    #[cfg(test)]
    pub fn name_of(&self, item: u64) -> Option<(u32, String)> {
        self.order.read().expect("order").get(&item).map(|(level, name, _)| (*level, name.clone()))
    }

    pub fn learn_names(&self, names: HashMap<u64, String>) {
        *self.names.write().expect("names") = names;
    }

    /// What a kind of item is called, once the list of items is known: in the language the
    /// application speaks when its names are known, in French otherwise.
    pub fn name(&self, item: u64) -> Option<String> {
        if let Some(name) = self.names.read().expect("names").get(&item) {
            return Some(name.clone());
        }
        self.order.read().expect("order").get(&item).map(|(_, name, _)| name.clone())
    }

    pub fn learn_icons(&self, icons: Icons) {
        *self.icons.write().expect("icons") = icons;
        self.changed();
    }

    /// Brings back what earlier sessions learnt of the rows' writing, kept in `file`.
    pub fn remember_writing(&self, file: Option<PathBuf>) {
        *self.writing.lock().expect("writing") = crate::writing::Writing::open(file);
    }

    /// Whether the writing of every row is worth measuring while little of it is known.
    pub fn writing_young(&self) -> bool {
        self.writing.lock().expect("writing").measured() < 300
    }

    /// What `items` write on a row, as the reference says, for those it knows.
    fn written(&self, items: &[u64]) -> Vec<(u64, String, u32, Option<bool>)> {
        let order = self.order.read().expect("order");
        let averaged = self.averaged.read().expect("averages");
        items.iter().filter_map(|item| order.get(item).map(|(level, name, _)| (*item, name.clone(), *level, averaged.as_ref().map(|averaged| averaged.contains(item))))).collect()
    }

    /// Rows recognised for sure wrote `texts`: what each item writes is learnt from them.
    pub fn saw_writing(&self, texts: &[(u64, &locator::RowWriting)]) {
        #[cfg(test)]
        if self.frozen.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let mut writing = self.writing.lock().expect("writing");
        for (item, read) in texts {
            if let Some((item, name, level, averaged)) = self.written(&[*item]).pop() {
                let written = crate::writing::Written { item, name: &name, level, averaged };
                writing.saw(&written, &read.text);
                writing.saw_letters(&written, read);
            }
        }
        let order = self.order.read().expect("order");
        writing.settle(|item| order.get(&item).map(|(level, name, _)| (name.clone(), *level)));
    }

    /// Adds what other recorded visits taught of the rows' writing, and keeps what this one
    /// teaches in `file`, for the bench.
    #[cfg(test)]
    pub fn bench_writing(&self, others: &[std::path::PathBuf], file: std::path::PathBuf) {
        let mut writing = self.writing.lock().expect("writing");
        for other in others {
            writing.merge(other);
        }
        writing.keep_in(file);
    }

    /// Stops or resumes learning the rows' writing, for the bench.
    #[cfg(test)]
    pub fn freeze_writing(&self, frozen: bool) {
        self.frozen.store(frozen, std::sync::atomic::Ordering::Relaxed);
    }

    /// What was learnt of the rows' writing, for the bench.
    #[cfg(test)]
    pub fn writing_state(&self, names: &[&str]) -> String {
        self.writing.lock().expect("writing").state(names)
    }

    /// What rows of `item` wrote when seen for sure, if any: (width of the name, lines).
    #[cfg(test)]
    pub fn measured_writing(&self, item: u64) -> Option<(f32, u8)> {
        self.writing.lock().expect("writing").measured_of(item)
    }

    /// Two rows that could each be either of the same two items, shown together: which is
    /// which by what they write, when that is sure (see `Writing::tell_pair`).
    pub fn tell_pair(&self, items: &[u64], texts: (&locator::RowText, &locator::RowText)) -> Option<(u64, u64)> {
        let written = self.written(items);
        let [(a, a_name, a_level, a_averaged), (b, b_name, b_level, b_averaged)] = &written[..] else {
            return None;
        };
        let a = crate::writing::Written { item: *a, name: a_name, level: *a_level, averaged: *a_averaged };
        let b = crate::writing::Written { item: *b, name: b_name, level: *b_level, averaged: *b_averaged };
        self.writing.lock().expect("writing").tell_pair((&a, &b), texts)
    }

    /// Which of `items`, that share a row's icon, the row is by the letters of its name, when
    /// they are all learnt and one name alone is clearly what the row writes.
    pub fn tell_by_letters(&self, items: &[u64], read: &locator::RowWriting) -> Option<u64> {
        #[cfg(test)]
        if std::env::var_os("DCP_BENCH_NO_LETTERS").is_some() {
            return None;
        }
        let written = self.written(items);
        if written.len() != items.len() {
            return None;
        }
        let candidates: Vec<crate::writing::Written> = written.iter().map(|(item, name, level, averaged)| crate::writing::Written { item: *item, name, level: *level, averaged: *averaged }).collect();
        self.writing.lock().expect("writing").tell_letters(&candidates, read)
    }

    /// Letters learnt at `scale` and read often enough to be used, for the bench.
    #[cfg(test)]
    pub fn letters_known(&self, scale: f32) -> usize {
        self.writing.lock().expect("writing").letters_known(scale)
    }

    /// Which of `items`, that share a row's icon, the row is by what it writes, when that is sure.
    pub fn tell_by_writing(&self, items: &[u64], read: &locator::RowWriting) -> Option<u64> {
        let written = self.written(items);
        if written.len() != items.len() {
            return None;
        }
        let candidates: Vec<crate::writing::Written> = written.iter().map(|(item, name, level, averaged)| crate::writing::Written { item: *item, name, level: *level, averaged: *averaged }).collect();
        self.writing.lock().expect("writing").tell(&candidates, &read.text, (read.scale * 100.0).round() as u32)
    }

    /// Rows recognised for sure by their icon wrote `texts`: whether the game's font draws them
    /// so (see `writing::Writing::check`).
    pub fn check_writing(&self, texts: &[(u64, &locator::RowWriting)]) {
        #[cfg(test)]
        if self.frozen.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let mut writing = self.writing.lock().expect("writing");
        for (item, read) in texts {
            if let Some((item, name, level, averaged)) = self.written(&[*item]).pop() {
                writing.check(&crate::writing::Written { item, name: &name, level, averaged }, read);
            }
        }
    }

    /// Brings back what earlier sessions learnt, kept in `file`.
    pub fn remember(&self, file: Option<PathBuf>) {
        let prints: HashMap<u64, Vec<f32>> =
            file.as_ref().and_then(|file| fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        *self.learnt.lock().expect("learnt") = Learnt { prints, once: HashMap::new(), file };
        self.changed();
    }

    /// What a recorded copy had learnt when its visit began, read without ever being written
    /// over: a bench run must start where the copy started, not where the last run ended.
    #[cfg(test)]
    pub fn remember_as_it_was(&self, file: &std::path::Path) {
        self.remember(Some(file.to_path_buf()));
        self.learnt.lock().expect("learnt").file = None;
    }

    /// Another game has come to the front: the list and the item that were open are not its own.
    pub fn forget(&self) {
        *self.open.lock().expect("open list") = Open::default();
        self.changed();
        *self.panel.lock().expect("panel") = Panel::default();
    }

    /// The game was sent the list of a category, beside those it had or again: nothing is
    /// known to be waiting in it until the service answers.
    pub fn opened(&self, category: u64, items: Vec<u64>) {
        let before: HashSet<u64> = self.showable_of(category).into_iter().collect();
        let mut open = self.open.lock().expect("open list");
        open.drop_states(&before);
        match open.lists.iter_mut().find(|(open, _)| *open == category) {
            Some((_, listed)) => *listed = items,
            None => open.lists.push((category, items)),
        }
        drop(open);
        self.changed();
    }

    /// The categories whose lists are open, in the order they came.
    pub fn categories(&self) -> Vec<u64> {
        self.open.lock().expect("open list").lists.iter().map(|(category, _)| *category).collect()
    }

    /// Every item the open lists can show on a row (see `showable_of`).
    #[cfg(test)]
    pub fn showable(&self) -> Vec<u64> {
        let items: Vec<u64> = self.open.lock().expect("open list").items().copied().collect();
        self.showable_among(items)
    }

    /// Every item the list of `category` can show on a row: those on sale, which the game
    /// names, and the others of the same kinds, which it lists all the same with nothing to
    /// buy. Their prices are worth a look too: "nobody sells it here" is something the others
    /// do not know yet. Without the reference of items, only those on sale are known. Nothing
    /// when that list is not open.
    pub fn showable_of(&self, category: u64) -> Vec<u64> {
        let items = self.open.lock().expect("open list").lists.iter().find(|(open, _)| *open == category).map(|(_, items)| items.clone()).unwrap_or_default();
        self.showable_among(items)
    }

    fn showable_among(&self, mut all: Vec<u64>) -> Vec<u64> {
        let order = self.order.read().expect("order");
        let kinds: HashSet<u32> = all.iter().filter_map(|item| order.get(item).map(|entry| entry.2)).collect();
        let mut listed: HashSet<u64> = HashSet::new();
        all.retain(|item| listed.insert(*item));
        let mut others: Vec<u64> = order.iter().filter(|(item, entry)| kinds.contains(&entry.2) && !listed.contains(item)).map(|(item, _)| *item).collect();
        others.sort_unstable();
        all.extend(others);
        all
    }

    /// The service said which items of the list of `category` are waiting. What it says of
    /// that list replaces what it said of it before, and leaves the other lists as they are.
    pub fn waiting(&self, category: u64, items: impl IntoIterator<Item = u64>) {
        let shown: HashSet<u64> = self.showable_of(category).into_iter().collect();
        let mut open = self.open.lock().expect("open list");
        let read = self.read.lock().expect("read");
        open.waiting.retain(|item| !shown.contains(item));
        open.waiting.extend(items.into_iter().filter(|item| shown.contains(item) && !Read::lately(&read.prices, item)));
    }

    /// The service said which of the waiting items of that list were really missing. Call
    /// after `waiting`.
    pub fn urgent(&self, category: u64, items: impl IntoIterator<Item = u64>) {
        let shown: HashSet<u64> = self.showable_of(category).into_iter().collect();
        let mut open = self.open.lock().expect("open list");
        open.urgent.retain(|item| !shown.contains(item));
        let told: Vec<u64> = items.into_iter().filter(|item| shown.contains(item) && open.waiting.contains(item)).collect();
        open.urgent.extend(told);
    }

    /// The service said which of the waiting price histories of that list were really
    /// missing. Call after `histories`.
    pub fn urgent_histories(&self, category: u64, items: impl IntoIterator<Item = u64>) {
        let shown: HashSet<u64> = self.showable_of(category).into_iter().collect();
        let mut open = self.open.lock().expect("open list");
        open.history_urgent.retain(|item| !shown.contains(item));
        let told: Vec<u64> = items.into_iter().filter(|item| shown.contains(item) && open.history.contains(item)).collect();
        open.history_urgent.extend(told);
    }

    /// The service said which items of the list of `category` have their price history waiting.
    pub fn histories(&self, category: u64, items: impl IntoIterator<Item = u64>) {
        let shown: HashSet<u64> = self.showable_of(category).into_iter().filter(|item| self.history_offered(*item)).collect();
        let mut open = self.open.lock().expect("open list");
        let read = self.read.lock().expect("read");
        open.history.retain(|item| !shown.contains(item));
        open.history.extend(items.into_iter().filter(|item| shown.contains(item) && !Read::lately(&read.histories, item)));
    }

    /// The player looked at an item: it is not waiting any more, and the row under the mouse
    /// is the one that shows it, whether or not anybody sells it.
    pub fn looked_at(&self, item: u64) {
        self.read.lock().expect("read").prices.insert(item, Instant::now());
        let mut open = self.open.lock().expect("open list");
        open.clicked = Some((item, Instant::now()));
        open.urgent.remove(&item);
        if open.waiting.remove(&item) {
            open.earned = Some((item, Instant::now()));
        }
    }

    /// The item the player has just opened, once: its mark, if it had one, was earned.
    pub fn take_earned(&self) -> Option<u64> {
        self.open.lock().expect("open list").earned.take().filter(|(_, at)| at.elapsed() <= Duration::from_secs(2)).map(|(item, _)| item)
    }

    /// Learns the true icon of the item just opened from the row under the mouse. `mouse_y` is
    /// in pixels of the game's client area; call with the rows seen right after the click.
    /// Returns the top of that row and the item: whatever the row looked like, it is that item.
    pub fn learn_from_click(&self, rows: &[Row], mouse_y: i32) -> Option<(i32, u64)> {
        let (item, at) = self.open.lock().expect("open list").clicked.take()?;
        // Only a row whose icon shows entirely teaches anything.
        let under_mouse = |row: &&Row| (row.visible.0..=row.visible.1).contains(&mouse_y) && row.read == (0, GRID);
        let row = rows.iter().find(under_mouse).filter(|_| at.elapsed() <= CLICK)?;
        let print = normalised(row.print.clone());
        let mut learnt = self.learnt.lock().expect("learnt");
        // Twice the same before it counts: the mouse may already have left the row.
        match learnt.once.insert(item, print.clone()) {
            Some(before) if likeness(&before, &print) >= SAME_ICON => {
                learnt.prints.insert(item, print);
                self.changed();
                if let Some(file) = &learnt.file {
                    if let Some(folder) = file.parent() {
                        let _ = fs::create_dir_all(folder);
                    }
                    if let Ok(text) = serde_json::to_string(&learnt.prints) {
                        let _ = fs::write(file, text);
                    }
                }
            }
            _ => {}
        }
        Some((row.top, item))
    }

    /// A row that shows wholly was told for sure to be `item` (by what it writes): the icon
    /// it shows is that item's own, as the game draws it. The reference sometimes gives one
    /// icon to items the game draws apart (the colours of a mount's stripes): learnt from the
    /// game, the icons tell them apart afterwards.
    pub fn learn_icon(&self, item: u64, row: &Row) {
        if row.read != (0, GRID) {
            return;
        }
        let print = normalised(row.print.clone());
        let mut learnt = self.learnt.lock().expect("learnt");
        if learnt.prints.get(&item).is_some_and(|before| likeness(before, &print) >= SAME_ICON) {
            return;
        }
        learnt.prints.insert(item, print);
        if let Some(file) = &learnt.file {
            if let Ok(text) = serde_json::to_string(&learnt.prints) {
                let _ = fs::write(file, text);
            }
        }
        drop(learnt);
        self.changed();
    }

    /// Which of `items`, that the reference draws alike, a row is by its icon as the game draws
    /// each, when every one of them has been learnt from the game and one alone is alike.
    pub fn tell_by_icon(&self, items: &[u64], row: &Row) -> Option<u64> {
        if row.read != (0, GRID) {
            return None;
        }
        let learnt = self.learnt.lock().expect("learnt");
        let mine = normalised(row.print.clone());
        let mut scores: Vec<(f32, u64)> = items.iter().map(|item| learnt.prints.get(item).map(|print| (likeness(print, &mine), *item))).collect::<Option<Vec<_>>>()?;
        scores.sort_by(|a, b| b.0.total_cmp(&a.0));
        let (best, second) = (scores.first()?, scores.get(1)?);
        (best.0 >= SAME_ICON && best.0 - second.0 >= ICONS_APART).then_some(best.1)
    }

    /// The items a row could be: the one whose icon it shows, and any other of the list that
    /// looks the same. Empty when the row is not recognised.
    pub fn could_be(&self, row: &Row) -> Vec<u64> {
        let universe = self.universe();
        // The row is compared with every print there is to compare with: its own is prepared
        // once, and each comparison is a single pass (same result as `Row::alike`).
        let (from, to) = (row.read.0 * GRID * 3, row.read.1 * GRID * 3);
        let mine = normalised(row.print[from..to].to_vec());
        let count = (to - from).max(1) as f32;
        let compare = |print: &[f32]| -> f32 {
            let (mut both, mut sum, mut squares) = (0f32, 0f32, 0f32);
            for (a, b) in mine.iter().zip(&print[from..to]) {
                both += a * b;
                sum += b;
                squares += b * b;
            }
            both / (squares - sum * sum / count).max(1e-12).sqrt()
        };
        let scored: Vec<(f32, &Vec<u64>, bool)> = universe.iter().map(|(items, print, learnt)| (compare(print), items, *learnt)).collect();
        let best = scored.iter().map(|(score, ..)| *score).fold(f32::MIN, f32::max);
        if best < RECOGNISED {
            return Vec::new();
        }
        // What the reference draws alike stays among what the row could be, however close an
        // icon learnt from the game comes: an icon learnt adds an item, it never hides one (it
        // tells look-alikes apart only when all of theirs are learnt, see `tell_by_icon`).
        let best_reference = scored.iter().filter(|(_, _, learnt)| !learnt).map(|(score, ..)| *score).fold(f32::MIN, f32::max);
        // An item may be there twice, as the reference draws it and as it was learnt.
        let mut items: Vec<u64> = scored.into_iter().filter(|(score, _, learnt)| *score >= if *learnt { best - AS_GOOD } else { (best_reference - AS_GOOD).max(RECOGNISED - AS_GOOD) }).flat_map(|(_, items, _)| items.iter().copied()).collect();
        items.sort_unstable();
        items.dedup();
        items
    }

    /// Every print a row may show, with the items each stands for: worked out again only when
    /// the lists, the reference or what was learnt have changed, not for every row.
    fn universe(&self) -> Arc<Vec<(Vec<u64>, Vec<f32>, bool)>> {
        let version = self.version.load(std::sync::atomic::Ordering::Relaxed);
        if let Some((at, universe)) = self.universe.lock().expect("universe").as_ref() {
            if *at == version {
                return universe.clone();
            }
        }
        // A list shows one kind of item, or a few: only items of the categories on sale in the
        // lists the game was sent can be on a row, sold or not.
        let order = self.order.read().expect("order");
        let (listed, kinds): (HashSet<u64>, HashSet<u32>) = {
            let open = self.open.lock().expect("open list");
            (open.items().copied().collect(), open.items().filter_map(|item| order.get(item).map(|entry| entry.2)).collect())
        };
        let possible = |item: &u64| kinds.is_empty() || listed.contains(item) || order.get(item).is_some_and(|entry| kinds.contains(&entry.2));
        let icons = self.icons.read().expect("icons");
        let learnt = self.learnt.lock().expect("learnt");
        // What every item looks like: as the reference says, and as learnt from the player's
        // clicks. Items nobody sells are in the game's list too, so all are compared.
        let mut universe: Vec<(Vec<u64>, Vec<f32>, bool)> = Vec::new();
        for (icon, print) in &icons.prints {
            let items: Vec<u64> = icons.items_of.get(icon).into_iter().flatten().copied().filter(&possible).collect();
            if !items.is_empty() {
                universe.push((items, print.clone(), false));
            }
        }
        // What was learnt for an item holds for those the reference draws the same: they
        // cannot be told apart by their icon, whichever of them the player clicked.
        for (item, print) in learnt.prints.iter().filter(|(item, _)| possible(item)) {
            let twins = icons.of_item.get(item).and_then(|icon| icons.items_of.get(icon));
            let mut items = vec![*item];
            items.extend(twins.into_iter().flatten().copied().filter(|twin| possible(twin) && twin != item));
            universe.push((items, print.clone(), true));
        }
        let universe = Arc::new(universe);
        *self.universe.lock().expect("universe") = Some((version, universe.clone()));
        universe
    }

    /// Something a row may show has changed: the prints are gathered again.
    fn changed(&self) {
        self.version.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    /// How 0.4.0 worked out what a row could be, kept to measure what the change costs.
    #[cfg(test)]
    pub fn could_be_as_in_0_4_0(&self, row: &Row) -> Vec<u64> {
        // A list shows one kind of item, or a few: only items of the categories on sale in it
        // can be on a row, sold or not.
        let order = self.order.read().expect("order");
        let (listed, kinds): (HashSet<u64>, HashSet<u32>) = {
            let open = self.open.lock().expect("open list");
            (open.items().copied().collect(), open.items().filter_map(|item| order.get(item).map(|entry| entry.2)).collect())
        };
        let possible = |item: &u64| kinds.is_empty() || listed.contains(item) || order.get(item).is_some_and(|entry| kinds.contains(&entry.2));
        let icons = self.icons.read().expect("icons");
        let learnt = self.learnt.lock().expect("learnt");
        // What every item looks like: as learnt from the player's clicks, else as the
        // reference says. Items nobody sells are in the game's list too, so all are compared.
        // The row is compared with thousands of prints: its own is prepared once, and each
        // comparison is a single pass (same result as `Row::alike`).
        let (from, to) = (row.read.0 * GRID * 3, row.read.1 * GRID * 3);
        let mine = normalised(row.print[from..to].to_vec());
        let count = (to - from).max(1) as f32;
        let compare = |print: &Vec<f32>| -> f32 {
            let (mut both, mut sum, mut squares) = (0f32, 0f32, 0f32);
            for (a, b) in mine.iter().zip(&print[from..to]) {
                both += a * b;
                sum += b;
                squares += b * b;
            }
            both / (squares - sum * sum / count).max(1e-12).sqrt()
        };
        let mut alike: Vec<(u64, f32)> = Vec::new();
        for (icon, print) in &icons.prints {
            if !icons.items_of.get(icon).is_some_and(|items| items.iter().any(&possible)) {
                continue;
            }
            let score = compare(print);
            if score < RECOGNISED - AS_GOOD {
                continue;
            }
            alike.extend(icons.items_of.get(icon).into_iter().flatten().filter(|item| possible(item)).map(|item| (*item, score)));
        }
        // What was learnt for an item holds for those the reference draws the same: they
        // cannot be told apart by their icon, whichever of them the player clicked.
        for (item, print) in learnt.prints.iter().filter(|(item, _)| possible(item)) {
            let score = compare(print);
            alike.push((*item, score));
            let twins = icons.of_item.get(item).and_then(|icon| icons.items_of.get(icon));
            alike.extend(twins.into_iter().flatten().filter(|twin| possible(twin) && *twin != item).map(|twin| (*twin, score)));
        }
        let best = alike.iter().map(|(_, score)| *score).fold(f32::MIN, f32::max);
        if best < RECOGNISED {
            return Vec::new();
        }
        // An item may be there twice, as the reference draws it and as it was learnt.
        let mut items: Vec<u64> = alike.into_iter().filter(|(_, score)| *score >= best - AS_GOOD).map(|(item, _)| item).collect();
        items.sort_unstable();
        items.dedup();
        items
    }

    /// Whether anything of the open list is waiting at all.
    pub fn any_waiting(&self) -> bool {
        let open = self.open.lock().expect("open list");
        !open.waiting.is_empty() || !open.history.is_empty()
    }

    /// The mark for a row that could be `items`, if every one of them is waiting: a mark never
    /// lies.
    pub fn mark(&self, window: &Located, row: &Row, items: &[u64]) -> Option<Mark> {
        let open = self.open.lock().expect("open list");
        // What the row earns for sure: the least of what the items it could be would earn.
        let earns = |item: &u64| {
            ITEM * u32::from(open.waiting.contains(item))
                + HISTORY * u32::from(open.history.contains(item))
                + URGENT * (u32::from(open.urgent.contains(item)) + u32::from(open.history_urgent.contains(item)))
        };
        let gain = items.iter().map(earns).min().filter(|gain| *gain > 0)?;
        let at = |offset: f32| (offset * window.scale).round() as i32;
        // Only over what shows of the marketplace: never over the window that hides the rest.
        let (mut x, mut width) = (window.x + at(ROW_LEFT), at(ROW_WIDTH));
        if let Some((left, right)) = window.shown {
            let (from, to) = (x.max(left), (x + width - 1).min(right));
            if to - from + 1 < width / 3 {
                return None;
            }
            (x, width) = (from, to - from + 1);
        }
        let place = (row.top + at(GAIN.0), row.top + at(GAIN.1));
        Some(Mark {
            x,
            y: row.visible.0,
            width,
            height: row.visible.1 - row.visible.0 + 1,
            gain_y: (place.0 >= row.visible.0 && place.1 <= row.visible.1).then_some(place.0),
            gain,
            urgent: items.iter().all(|item| open.urgent.contains(item) || open.history_urgent.contains(item)),
            items: items.to_vec(),
        })
    }

    /// Whether the price of `item` is waiting for a look.
    #[cfg(test)]
    pub fn is_waiting(&self, item: u64) -> bool {
        self.open.lock().expect("open list").waiting.contains(&item)
    }

    /// The marks for the rows visible on screen, each row recognised afresh.
    #[cfg(test)]
    pub fn for_rows(&self, window: &Located, rows: &[Row]) -> Vec<Mark> {
        rows.iter().filter_map(|row| self.mark(window, row, &self.could_be(row))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use locator::GameWindow;

    fn print(seed: u32) -> Vec<f32> {
        let mut state = seed;
        normalised((0..PRINT).map(|_| { state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345); (state >> 16 & 255) as f32 }).collect())
    }

    fn encoded(print: &[f32]) -> String {
        let bytes: Vec<u8> = print.iter().map(|value| (value * 127.0 * 4.0).round().clamp(-127.0, 127.0) as i8 as u8).collect();
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    fn marks() -> Marks {
        // Icons 1, 2 and 3; items 10 and 11 share icon 1.
        let reference = serde_json::json!({
            "icons": { "1": encoded(&print(1)), "2": encoded(&print(2)), "3": encoded(&print(3)) },
            "items": { "10": 1, "11": 1, "20": 2, "30": 3 },
        });
        let marks = Marks::default();
        marks.learn_icons(Icons::parse(&reference).expect("reference"));
        marks
    }

    fn window() -> Located {
        Located { window: GameWindow::Market, x: 100, y: 50, width: 1045, scale: 1.0, title_scale: 1.0, score: 1.0, shown: None }
    }

    fn row(top: i32, seed: u32) -> Row {
        Row { top, visible: (top, top + 93), print: print(seed), read: (0, GRID), shown: true }
    }

    fn rows() -> Vec<Row> {
        vec![row(237, 1), row(338, 2), row(439, 3), row(540, 99)]
    }

    #[test]
    fn marks_the_rows_that_show_a_waiting_item_and_follows_what_the_player_does() {
        let marks = marks();
        marks.opened(1, vec![10, 11, 20, 30]);
        assert!(marks.for_rows(&window(), &rows()).is_empty());
        marks.waiting(1, [20, 30, 999]);
        let found = marks.for_rows(&window(), &rows());
        assert_eq!(found.iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![338, 439]);
        assert_eq!((found[0].x, found[0].width, found[0].height, found[0].gain_y), (465, 652, 94, Some(345)));
        // A row cut at the top of the list: marked on what shows, without its figure.
        let cut = Row { top: 220, visible: (250, 313), print: print(2), read: (4, GRID), shown: true };
        let partly = marks.for_rows(&window(), &[cut]);
        assert_eq!((partly[0].y, partly[0].height, partly[0].gain_y), (250, 64, None));
        marks.looked_at(20);
        assert_eq!(marks.for_rows(&window(), &rows()).iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![439]);
    }

    #[test]
    fn a_price_that_was_really_missing_earns_more_and_its_mark_says_so() {
        let marks = marks();
        marks.opened(1, vec![10, 11, 20, 30]);
        marks.waiting(1, [20, 30]);
        marks.urgent(1, [30, 999]);
        let found = marks.for_rows(&window(), &rows());
        assert_eq!(found.iter().map(|mark| (mark.gain, mark.urgent)).collect::<Vec<_>>(), vec![(ITEM, false), (ITEM + URGENT, true)]);
        assert!(ITEM + URGENT > ITEM + HISTORY, "a missing price is worth more than an ordinary item with its history");
        marks.looked_at(30);
        assert_eq!(marks.for_rows(&window(), &rows()).iter().map(|mark| mark.urgent).collect::<Vec<_>>(), vec![false]);
    }

    #[test]
    fn the_true_icon_of_an_item_is_learnt_from_two_clicks_on_its_row() {
        // The reference says item 30 looks like icon 3; the game draws something else for it.
        let marks = marks();
        marks.opened(1, vec![20, 30]);
        marks.waiting(1, [30]);
        let shown = vec![row(237, 2), row(338, 77)];
        assert!(marks.for_rows(&window(), &shown).is_empty());
        // The player opens item 30 with the mouse on the second row, twice.
        for _ in 0..2 {
            marks.looked_at(30);
            marks.learn_from_click(&shown, 380);
        }
        // (Long enough later for the price to be due again.)
        marks.read.lock().expect("read").prices.clear();
        marks.waiting(1, [30]);
        assert_eq!(marks.for_rows(&window(), &shown).iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![338]);
        // A click with the mouse outside any row teaches nothing.
        marks.looked_at(20);
        marks.learn_from_click(&shown, 900);
        marks.read.lock().expect("read").prices.clear();
        marks.waiting(1, [20]);
        assert_eq!(marks.for_rows(&window(), &shown).iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![237]);
    }

    #[test]
    fn a_row_that_could_be_two_items_is_marked_only_if_both_are_waiting() {
        let marks = marks();
        marks.opened(1, vec![10, 11, 20]);
        marks.waiting(1, [10]);
        assert!(marks.for_rows(&window(), &rows()).is_empty());
        marks.waiting(1, [10, 11]);
        assert_eq!(marks.for_rows(&window(), &rows()).iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![237]);
    }

    #[test]
    fn a_row_says_what_its_price_and_its_history_earn_together() {
        let marks = marks();
        marks.opened(1, vec![20, 30]);
        marks.waiting(1, [20]);
        marks.histories(1, [20, 30]);
        let gains = |marks: &Marks| marks.for_rows(&window(), &rows()).iter().map(|mark| (mark.y, mark.gain)).collect::<Vec<_>>();
        assert_eq!(gains(&marks), vec![(338, 15), (439, 10)]);
        marks.looked_at(20); // the item is open: its history is still to read
        assert_eq!(gains(&marks), vec![(338, 10), (439, 10)]);
        marks.history_read(20);
        assert_eq!(gains(&marks), vec![(439, 10)]);
    }

    #[test]
    fn a_look_alike_of_another_category_does_not_blur_a_row() {
        // Items 10 and 11 look the same, but 11 is not of the kind this list shows.
        let marks = marks();
        marks.learn_order(HashMap::from([(10, (1, "Ten".to_owned(), 1)), (11, (1, "Eleven".to_owned(), 2)), (20, (1, "Twenty".to_owned(), 1))]));
        marks.opened(1, vec![10, 20]);
        marks.waiting(1, [10, 20]);
        assert_eq!(marks.for_rows(&window(), &rows()).iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![237, 338]);
    }

    #[test]
    fn what_the_player_has_just_read_is_not_asked_for_again() {
        // The list is opened again before the reading has reached the service, which still
        // says that the item is waiting.
        let marks = marks();
        marks.opened(1, vec![20, 30]);
        marks.waiting(1, [20, 30]);
        marks.histories(1, [20]);
        marks.looked_at(20);
        marks.item_opened(20);
        marks.history_read(20);
        marks.opened(1, vec![20, 30]);
        marks.waiting(1, [20, 30]);
        marks.histories(1, [20]);
        marks.item_opened(30);
        marks.item_opened(20);
        marks.history_waiting(20, false);
        assert_eq!(marks.for_rows(&window(), &rows()).iter().map(|mark| (mark.y, mark.gain)).collect::<Vec<_>>(), vec![(439, 5)]);
        assert!(!marks.history_wanted());
    }

    #[test]
    fn an_item_nobody_sells_here_is_asked_about_and_marked_like_the_others() {
        // The list shows items 20 and 30, both of the same kind; only 20 is on sale on this
        // server. The price of 30 is wanted all the same, and really missing.
        let marks = marks();
        marks.learn_order(HashMap::from([(10, (1, "Ten".to_owned(), 1)), (20, (1, "Twenty".to_owned(), 1)), (30, (1, "Thirty".to_owned(), 1)), (40, (1, "Forty".to_owned(), 2))]));
        marks.opened(1, vec![20]);
        // Asked about: what is on sale first, then the others of its kind, and no other kind.
        assert_eq!(marks.showable(), vec![20, 10, 30]);
        marks.waiting(1, [20, 30, 40]);
        marks.urgent(1, [30]);
        marks.histories(1, [30, 40]);
        marks.urgent_histories(1, [30]);
        let found = marks.for_rows(&window(), &rows());
        assert_eq!(found.iter().map(|mark| (mark.y, mark.gain, mark.urgent)).collect::<Vec<_>>(), vec![(338, ITEM, false), (439, ITEM + HISTORY + 2 * URGENT, true)]);
        // Opened, it is no longer waiting, sold or not.
        marks.looked_at(30);
        marks.history_read(30);
        assert_eq!(marks.for_rows(&window(), &rows()).iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![338]);
    }

    #[test]
    fn a_row_that_could_be_an_item_nobody_sells_is_not_marked() {
        // Items 10 and 11 look the same; only 10 is on sale, and the row may well be 11.
        let marks = marks();
        marks.opened(1, vec![10, 20]);
        marks.waiting(1, [10, 20]);
        assert_eq!(marks.for_rows(&window(), &rows()).iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![338]);
    }

    #[test]
    fn the_price_history_is_pointed_at_until_the_player_reads_it() {
        let marks = marks();
        marks.history_waiting(20, false); // no panel open: nothing to point at
        assert!(!marks.history_wanted());
        marks.item_opened(20);
        marks.history_waiting(20, false);
        assert!(marks.history_wanted() && !marks.take_history_earned());
        marks.history_read(20);
        assert!(!marks.history_wanted() && marks.take_history_earned() && !marks.take_history_earned());
        // A late answer from the service does not bring the mark back.
        marks.history_waiting(20, false);
        assert!(!marks.history_wanted());
        // Another item, then its panel closed.
        marks.item_opened(30);
        marks.history_waiting(30, false);
        marks.item_closed(30);
        assert!(!marks.history_wanted());
    }

    #[test]
    fn every_list_shown_at_once_is_marked_whichever_answer_comes_last() {
        // Three categories ticked together (or a search across them): the game asks for the
        // three at the same instant and the three lists arrive before any answer of the service.
        let marks = marks();
        marks.learn_order(HashMap::from([(10, (1, "Ten".to_owned(), 1)), (11, (1, "Eleven".to_owned(), 1)), (20, (1, "Twenty".to_owned(), 2)), (30, (1, "Thirty".to_owned(), 3))]));
        marks.opened(1, vec![10, 11]);
        marks.opened(2, vec![20]);
        marks.opened(3, vec![30]);
        assert_eq!(marks.categories(), vec![1, 2, 3]);
        // One question per list, as before: each asks about its own items only.
        assert_eq!((marks.showable_of(1), marks.showable_of(2), marks.showable_of(3)), (vec![10, 11], vec![20], vec![30]));
        marks.waiting(1, [10, 11]);
        marks.waiting(2, [20]);
        marks.waiting(3, [30]);
        let shown = |marks: &Marks| marks.for_rows(&window(), &rows()).iter().map(|mark| mark.y).collect::<Vec<_>>();
        assert_eq!(shown(&marks), vec![237, 338, 439]);
        // A later answer about one list leaves the others as they were.
        marks.waiting(3, []);
        assert_eq!(shown(&marks), vec![237, 338]);
        // The marketplace closes: nothing of it is shown any more, and an answer that arrives
        // afterwards brings nothing back.
        marks.forget();
        marks.waiting(2, [20]);
        assert!(shown(&marks).is_empty() && marks.categories().is_empty());
    }

    #[test]
    fn what_a_row_is_does_not_depend_on_its_place_in_the_list() {
        // Items 10 and 11 share an icon; 20 and 30 have their own. The same four rows, sorted
        // one way, the other way, and filtered: each row is the same thing wherever it sits.
        let marks = marks();
        marks.learn_order(HashMap::from([(10, (31, "Holy".to_owned(), 1)), (11, (51, "Oly".to_owned(), 1)), (20, (20, "Zed".to_owned(), 1)), (30, (40, "Beta".to_owned(), 1))]));
        marks.opened(1, vec![10, 11, 20, 30]);
        marks.waiting(1, [10, 20, 30]);
        let at = |seed: u32, place: i32| row(237 + place * 101, seed);
        for order in [vec![2, 1, 3], vec![3, 1, 2], vec![1, 2, 3], vec![1, 3], vec![1]] {
            let shown: Vec<Row> = order.iter().enumerate().map(|(place, seed)| at(*seed, place as i32)).collect();
            let found: Vec<(u32, Vec<u64>)> = order.iter().zip(&shown).map(|(seed, row)| (*seed, marks.could_be(row))).collect();
            for (seed, items) in &found {
                assert_eq!(items, &match seed { 1 => vec![10, 11], 2 => vec![20], _ => vec![30] }, "order {order:?}");
            }
            // The look-alike row is not guessed: 11 is not waiting, so it is not marked,
            // wherever it is; the others are.
            let marked: Vec<i32> = marks.for_rows(&window(), &shown).iter().map(|mark| mark.y).collect();
            let expected: Vec<i32> = order.iter().enumerate().filter(|(_, seed)| **seed != 1).map(|(place, _)| 237 + place as i32 * 101).collect();
            assert_eq!(marked, expected, "order {order:?}");
        }
        // Once both look-alikes are waiting, the row is marked wherever it is, with what the
        // least of them earns.
        marks.waiting(1, [10, 11, 20, 30]);
        assert_eq!(marks.for_rows(&window(), &[at(1, 4)]).len(), 1);
    }

    #[test]
    fn no_history_is_promised_for_an_item_the_game_shows_without_an_average_price() {
        // As recorded on 2026-12-16: "Anneau Raille" (8721) is on sale, the service says its
        // price history is waiting, but the game shows "Prix moyen : 0" and no button to
        // read it. The ring was looked for in vain for as long as the panel stayed open.
        let marks = marks();
        marks.learn_averages([20, 30]);
        marks.item_opened(8721);
        marks.history_waiting(8721, true);
        assert!(!marks.history_wanted());
        // An item with an average price is pointed at as before.
        marks.item_opened(30);
        marks.history_waiting(30, false);
        assert!(marks.history_wanted());
        // Nor is it promised on its row: only its price earns there.
        marks.learn_averages([20]);
        marks.opened(1, vec![20, 30]);
        marks.waiting(1, [30]);
        marks.histories(1, [20, 30]);
        let gains: Vec<(i32, u32)> = marks.for_rows(&window(), &rows()).iter().map(|mark| (mark.y, mark.gain)).collect();
        assert_eq!(gains, vec![(338, HISTORY), (439, ITEM)]);
    }

    #[test]
    fn a_mark_is_never_drawn_over_the_window_that_hides_part_of_the_marketplace() {
        let marks = marks();
        marks.opened(1, vec![20, 30]);
        marks.waiting(1, [20, 30]);
        // The inventory over the marketplace's right side, from x = 900 on.
        let hidden = Located { shown: Some((100, 899)), ..window() };
        let found = marks.for_rows(&hidden, &rows());
        assert_eq!(found.iter().map(|mark| (mark.x, mark.x + mark.width - 1)).collect::<Vec<_>>(), vec![(465, 899), (465, 899)]);
        // Almost all of the rows hidden: no mark at all rather than a sliver.
        let hidden = Located { shown: Some((100, 600)), ..window() };
        assert!(marks.for_rows(&hidden, &rows()).is_empty());
    }

    #[test]
    fn look_alikes_are_told_apart_by_the_icons_learnt_from_the_game() {
        let reference = serde_json::json!({
            "icons": { "1": encoded(&print(1)) },
            "items": { "10": 1, "11": 1 },
        });
        let marks = Marks::default();
        marks.learn_icons(Icons::parse(&reference).expect("reference"));
        marks.opened(1, vec![10, 11]);
        // Only one of the two learnt from the game: nothing is decided by the icons.
        marks.learn_icon(11, &row(237, 77));
        assert_eq!(marks.tell_by_icon(&[10, 11], &row(237, 77)), None);
        // Both learnt: each is known by its own print.
        marks.learn_icon(10, &row(237, 5));
        assert_eq!(marks.tell_by_icon(&[10, 11], &row(237, 77)), Some(11));
        assert_eq!(marks.tell_by_icon(&[10, 11], &row(237, 5)), Some(10));
    }
}
