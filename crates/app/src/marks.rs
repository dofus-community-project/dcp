//! Marking, in the game's own list, the items whose price is waiting for a look.
//!
//! The list the player has open is known from the network, and so is which of its items are
//! waiting. Where each item is on screen is not: it depends on the game's sorting, the
//! player's filters and the scrolling. So every visible row is recognised by its icon (see
//! `locator::rows`) and marked if what it shows is waiting.
//!
//! The icons' prints come from the price service, by item. Two items can share an icon: a row
//! is then marked only if every item it could be is waiting, so that a mark never lies. The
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
    /// Items of the list the player has open.
    items: Vec<u64>,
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
}

/// How long the player's own readings overrule the service's word. The quickest rhythm the
/// service asks for is an hour.
const READ_LATELY: Duration = Duration::from_secs(30 * 60);

#[derive(Default)]
struct Read {
    prices: HashMap<u64, Instant>,
    histories: HashMap<u64, Instant>,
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
        let mut panel = self.panel.lock().expect("panel");
        if panel.item != Some(item) {
            *panel = Panel { item: Some(item), ..Panel::default() };
        }
    }

    /// The player closed an item's panel.
    pub fn item_closed(&self, item: u64) {
        let mut panel = self.panel.lock().expect("panel");
        if panel.item == Some(item) {
            *panel = Panel::default();
        }
    }

    /// The service said the price history of `item` is waiting, and whether it was really missing.
    pub fn history_waiting(&self, item: u64, urgent: bool) {
        if Read::lately(&self.read.lock().expect("read").histories, &item) {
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
    }

    /// The items' names in the language the application speaks; none when it is French.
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
    }

    /// Brings back what earlier sessions learnt, kept in `file`.
    pub fn remember(&self, file: Option<PathBuf>) {
        let prints: HashMap<u64, Vec<f32>> =
            file.as_ref().and_then(|file| fs::read_to_string(file).ok()).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        *self.learnt.lock().expect("learnt") = Learnt { prints, once: HashMap::new(), file };
    }

    /// Another game has come to the front: the list and the item that were open are not its own.
    pub fn forget(&self) {
        *self.open.lock().expect("open list") = Open::default();
        *self.panel.lock().expect("panel") = Panel::default();
    }

    /// The player opened a list: nothing is known to be waiting until the service answers.
    pub fn opened(&self, items: Vec<u64>) {
        *self.open.lock().expect("open list") = Open { items, ..Open::default() };
    }

    /// Every item the open list can show on a row: those on sale, which the game names, and
    /// the others of the same kinds, which it lists all the same with nothing to buy. Their
    /// prices are worth a look too: "nobody sells it here" is something the others do not
    /// know yet. Without the reference of items, only those on sale are known.
    pub fn showable(&self) -> Vec<u64> {
        let order = self.order.read().expect("order");
        let open = self.open.lock().expect("open list");
        let kinds: HashSet<u32> = open.items.iter().filter_map(|item| order.get(item).map(|entry| entry.2)).collect();
        let mut all: Vec<u64> = open.items.clone();
        let listed: HashSet<u64> = all.iter().copied().collect();
        let mut others: Vec<u64> = order.iter().filter(|(item, entry)| kinds.contains(&entry.2) && !listed.contains(item)).map(|(item, _)| *item).collect();
        others.sort_unstable();
        all.extend(others);
        all
    }

    /// The service said which items of the open list are waiting.
    pub fn waiting(&self, items: impl IntoIterator<Item = u64>) {
        let shown: HashSet<u64> = self.showable().into_iter().collect();
        let mut open = self.open.lock().expect("open list");
        let read = self.read.lock().expect("read");
        open.waiting = items.into_iter().filter(|item| shown.contains(item) && !Read::lately(&read.prices, item)).collect();
    }

    /// The service said which of the waiting items were really missing. Call after `waiting`.
    pub fn urgent(&self, items: impl IntoIterator<Item = u64>) {
        let mut open = self.open.lock().expect("open list");
        open.urgent = items.into_iter().filter(|item| open.waiting.contains(item)).collect();
    }

    /// The service said which of the waiting price histories were really missing. Call after
    /// `histories`.
    pub fn urgent_histories(&self, items: impl IntoIterator<Item = u64>) {
        let mut open = self.open.lock().expect("open list");
        open.history_urgent = items.into_iter().filter(|item| open.history.contains(item)).collect();
    }

    /// The service said which items of the open list have their price history waiting.
    pub fn histories(&self, items: impl IntoIterator<Item = u64>) {
        let shown: HashSet<u64> = self.showable().into_iter().collect();
        let mut open = self.open.lock().expect("open list");
        let read = self.read.lock().expect("read");
        open.history = items.into_iter().filter(|item| shown.contains(item) && !Read::lately(&read.histories, item)).collect();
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

    /// The items a row could be: the one whose icon it shows, and any other of the list that
    /// looks the same. Empty when the row is not recognised.
    pub fn could_be(&self, row: &Row) -> Vec<u64> {
        // A list shows one kind of item, or a few: only items of the categories on sale in it
        // can be on a row, sold or not.
        let order = self.order.read().expect("order");
        let (listed, kinds): (HashSet<u64>, HashSet<u32>) = {
            let open = self.open.lock().expect("open list");
            (open.items.iter().copied().collect(), open.items.iter().filter_map(|item| order.get(item).map(|entry| entry.2)).collect())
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

    /// Tells look-alike items apart by where their row sits in the list. `rows` holds, top to
    /// bottom, the items each visible row could be (none when it was not recognised).
    ///
    /// The game sorts its list; rows that can only be one item show how. A row that could be
    /// several is the one whose level and name fit between its neighbours, when one alone
    /// does, whichever way the list may be sorted.
    ///
    /// When that is not enough (no sure row on one side, or a row that was not recognised at
    /// all), rows are counted: unless the player
    /// filters it, the list shows every item of its categories, so a row sits exactly as many
    /// places after a sure one as its item does in the sorted category. That is only trusted
    /// when the sure rows themselves sit exactly where it says.
    pub fn tell_apart(&self, rows: &mut [Vec<u64>]) {
        if rows.iter().all(|items| items.len() == 1) {
            return;
        }
        let order = self.order.read().expect("order");
        let key = |item: &u64| order.get(item).map(|(level, name, _)| (*level, name.as_str()));
        // The ways a list can be sorted: by level then name, by name, each both ways.
        let before = |way: usize, a: (u32, &str), b: (u32, &str)| match way {
            0 => a < b,
            1 => (std::cmp::Reverse(a.0), a.1) < (std::cmp::Reverse(b.0), b.1),
            2 => a.1 < b.1,
            3 => a.1 > b.1,
            _ => a > b,
        };
        let sure: Vec<(usize, (u32, &str))> =
            rows.iter().enumerate().filter(|(_, items)| items.len() == 1).filter_map(|(at, items)| Some((at, key(&items[0])?))).collect();
        if sure.len() < 2 {
            return;
        }
        let ways: Vec<usize> = (0..5).filter(|way| sure.windows(2).all(|pair| before(*way, pair[0].1, pair[1].1))).collect();
        if ways.is_empty() {
            return; // sorted some other way (by price), or a row was taken for another item
        }
        let mut told: Vec<(usize, u64)> = Vec::new();
        for (at, items) in rows.iter().enumerate().filter(|(_, items)| items.len() > 1) {
            let Some(keys) = items.iter().map(|item| key(item)).collect::<Option<Vec<_>>>() else {
                continue;
            };
            let above = sure.iter().rev().find(|(place, _)| *place < at).map(|(_, key)| *key);
            let below = sure.iter().find(|(place, _)| *place > at).map(|(_, key)| *key);
            let fitting = |way: usize| -> Vec<u64> {
                let fits = |key: (u32, &str)| above.map_or(true, |above| before(way, above, key)) && below.map_or(true, |below| before(way, key, below));
                items.iter().zip(&keys).filter(|(_, key)| fits(**key)).map(|(item, _)| *item).collect()
            };
            let first = fitting(ways[0]);
            if first.len() == 1 && ways.iter().all(|way| fitting(*way) == first) {
                told.push((at, first[0]));
            }
        }
        // By count. The whole category, sorted each way the list may be.
        let kinds: HashSet<u32> = sure.iter().filter_map(|(at, _)| order.get(&rows[*at][0]).map(|entry| entry.2)).collect();
        let listed: HashSet<u64> = self.open.lock().expect("open list").items.iter().copied().collect();
        let shows_unsold = sure.iter().any(|(at, _)| !listed.contains(&rows[*at][0]));
        let mut by_count: Vec<Vec<Option<u64>>> = Vec::new();
        for way in &ways {
            let mut category: Vec<(u64, (u32, &str))> =
                order.iter().filter(|(_, entry)| kinds.contains(&entry.2)).map(|(item, (level, name, _))| (*item, (*level, name.as_str()))).collect();
            category.sort_by(|a, b| if before(*way, a.1, b.1) { std::cmp::Ordering::Less } else if before(*way, b.1, a.1) { std::cmp::Ordering::Greater } else { a.0.cmp(&b.0) });
            let place: HashMap<u64, i64> = category.iter().enumerate().map(|(place, (item, _))| (*item, place as i64)).collect();
            let placed: Vec<(i64, i64)> = sure.iter().filter_map(|(at, _)| Some((*at as i64, *place.get(&rows[*at][0])?))).collect();
            // The sure rows must be exactly as far apart on screen as in the category.
            if placed.len() < 3 || !placed.windows(2).all(|pair| pair[1].0 - pair[0].0 == pair[1].1 - pair[0].1) {
                continue;
            }
            let (row, rank) = placed[0];
            by_count.push(
                rows.iter()
                    .enumerate()
                    .map(|(at, items)| {
                        // The item that sits there in the category: it names a row that was
                        // not recognised, and picks among those a row could be.
                        let there = usize::try_from(rank + at as i64 - row).ok().and_then(|place| category.get(place)).map(|(item, _)| *item)?;
                        // With the game's "on sale only" filter the list skips what nobody
                        // sells: a row that was not recognised is only named when the item is
                        // on sale, or when the screen shows that unsold items are listed.
                        let nameable = if items.is_empty() { shows_unsold || listed.contains(&there) } else { items.contains(&there) };
                        (items.len() != 1 && nameable).then_some(there)
                    })
                    .collect(),
            );
        }
        // Every way of sorting that counts right must name the same item.
        if let Some((first, others)) = by_count.split_first() {
            told.extend(first.iter().enumerate().filter_map(|(at, item)| Some((at, (*item)?))).filter(|(at, item)| others.iter().all(|other| other[*at] == Some(*item))));
        }
        for (at, item) in told {
            rows[at] = vec![item];
        }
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
        let place = (row.top + at(GAIN.0), row.top + at(GAIN.1));
        Some(Mark {
            x: window.x + at(ROW_LEFT),
            y: row.visible.0,
            width: at(ROW_WIDTH),
            height: row.visible.1 - row.visible.0 + 1,
            gain_y: (place.0 >= row.visible.0 && place.1 <= row.visible.1).then_some(place.0),
            gain,
            urgent: items.iter().all(|item| open.urgent.contains(item) || open.history_urgent.contains(item)),
            items: items.to_vec(),
        })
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
        Located { window: GameWindow::Market, x: 100, y: 50, width: 1045, scale: 1.0, title_scale: 1.0, score: 1.0 }
    }

    fn row(top: i32, seed: u32) -> Row {
        Row { top, visible: (top, top + 93), print: print(seed), read: (0, GRID) }
    }

    fn rows() -> Vec<Row> {
        vec![row(237, 1), row(338, 2), row(439, 3), row(540, 99)]
    }

    #[test]
    fn marks_the_rows_that_show_a_waiting_item_and_follows_what_the_player_does() {
        let marks = marks();
        marks.opened(vec![10, 11, 20, 30]);
        assert!(marks.for_rows(&window(), &rows()).is_empty());
        marks.waiting([20, 30, 999]);
        let found = marks.for_rows(&window(), &rows());
        assert_eq!(found.iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![338, 439]);
        assert_eq!((found[0].x, found[0].width, found[0].height, found[0].gain_y), (465, 652, 94, Some(345)));
        // A row cut at the top of the list: marked on what shows, without its figure.
        let cut = Row { top: 220, visible: (250, 313), print: print(2), read: (4, GRID) };
        let partly = marks.for_rows(&window(), &[cut]);
        assert_eq!((partly[0].y, partly[0].height, partly[0].gain_y), (250, 64, None));
        marks.looked_at(20);
        assert_eq!(marks.for_rows(&window(), &rows()).iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![439]);
    }

    #[test]
    fn a_price_that_was_really_missing_earns_more_and_its_mark_says_so() {
        let marks = marks();
        marks.opened(vec![10, 11, 20, 30]);
        marks.waiting([20, 30]);
        marks.urgent([30, 999]);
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
        marks.opened(vec![20, 30]);
        marks.waiting([30]);
        let shown = vec![row(237, 2), row(338, 77)];
        assert!(marks.for_rows(&window(), &shown).is_empty());
        // The player opens item 30 with the mouse on the second row, twice.
        for _ in 0..2 {
            marks.looked_at(30);
            marks.learn_from_click(&shown, 380);
        }
        // (Long enough later for the price to be due again.)
        marks.read.lock().expect("read").prices.clear();
        marks.waiting([30]);
        assert_eq!(marks.for_rows(&window(), &shown).iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![338]);
        // A click with the mouse outside any row teaches nothing.
        marks.looked_at(20);
        marks.learn_from_click(&shown, 900);
        marks.read.lock().expect("read").prices.clear();
        marks.waiting([20]);
        assert_eq!(marks.for_rows(&window(), &shown).iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![237]);
    }

    #[test]
    fn a_row_that_could_be_two_items_is_marked_only_if_both_are_waiting() {
        let marks = marks();
        marks.opened(vec![10, 11, 20]);
        marks.waiting([10]);
        assert!(marks.for_rows(&window(), &rows()).is_empty());
        marks.waiting([10, 11]);
        assert_eq!(marks.for_rows(&window(), &rows()).iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![237]);
    }

    #[test]
    fn a_row_says_what_its_price_and_its_history_earn_together() {
        let marks = marks();
        marks.opened(vec![20, 30]);
        marks.waiting([20]);
        marks.histories([20, 30]);
        let gains = |marks: &Marks| marks.for_rows(&window(), &rows()).iter().map(|mark| (mark.y, mark.gain)).collect::<Vec<_>>();
        assert_eq!(gains(&marks), vec![(338, 15), (439, 10)]);
        marks.looked_at(20); // the item is open: its history is still to read
        assert_eq!(gains(&marks), vec![(338, 10), (439, 10)]);
        marks.history_read(20);
        assert_eq!(gains(&marks), vec![(439, 10)]);
    }

    #[test]
    fn look_alike_items_are_told_apart_by_their_place_in_the_list() {
        let marks = marks();
        let named = |level: u32, name: &str| (level, name.to_owned(), 1);
        marks.learn_order(HashMap::from([(10, named(31, "Holy")), (11, named(51, "Oly")), (20, named(20, "Zed")), (30, named(40, "Beta")), (40, named(60, "Gamma"))]));
        // Three sure rows show a list sorted by level: between levels 20 and 40 the
        // look-alike can only be item 10, between 40 and 60 only item 11.
        let mut rows = vec![vec![20], vec![10, 11], vec![30], vec![], vec![40]];
        marks.tell_apart(&mut rows);
        assert_eq!(rows[1], vec![10]);
        let mut rows = vec![vec![20], vec![30], vec![10, 11], vec![40]];
        marks.tell_apart(&mut rows);
        assert_eq!(rows[2], vec![11]);
        // Two sure rows could be sorted by level or by name: nothing is decided.
        let mut rows = vec![vec![20], vec![10, 11], vec![30]];
        marks.tell_apart(&mut rows);
        assert_eq!(rows[1], vec![10, 11]);
        // A list sorted some other way teaches nothing.
        let mut rows = vec![vec![30], vec![20], vec![40], vec![10, 11]];
        marks.tell_apart(&mut rows);
        assert_eq!(rows[3], vec![10, 11]);
    }

    #[test]
    fn a_look_alike_at_the_end_of_the_list_is_told_by_counting_rows() {
        let marks = marks();
        let named = |level: u32, name: &str| (level, name.to_owned(), 1);
        // The whole category, by level: 20, 30, 40, 10 (level 42), 50, 11 (level 60).
        marks.learn_order(HashMap::from([(20, named(20, "A")), (30, named(30, "B")), (40, named(40, "C")), (10, named(42, "D")), (50, named(50, "E")), (11, named(60, "F"))]));
        // Nothing sure below the last row: both look-alikes come after level 40, but only
        // item 10 is the very next item of the category.
        let mut rows = vec![vec![20], vec![30], vec![40], vec![10, 11], vec![]];
        marks.tell_apart(&mut rows);
        assert_eq!(rows[3], vec![10]);
        assert_eq!(rows[4], vec![50]); // the row that was not recognised is named by its place
        // Unless the list may be skipping unsold items and nobody sells that one.
        marks.opened(vec![20, 30, 40, 10]);
        let mut rows = vec![vec![20], vec![30], vec![40], vec![10], vec![]];
        marks.tell_apart(&mut rows);
        assert!(rows[4].is_empty());
        marks.opened(Vec::new());
        // Two rows further down it can only be item 11.
        let mut rows = vec![vec![20], vec![30], vec![40], vec![], vec![], vec![10, 11]];
        marks.tell_apart(&mut rows);
        assert_eq!(rows[5], vec![11]);
        // A filtered list (level 30 is missing from the screen) cannot be counted.
        let mut rows = vec![vec![20], vec![40], vec![50], vec![10, 11]];
        marks.tell_apart(&mut rows);
        assert_eq!(rows[3], vec![11]); // still told by its neighbours: only level 60 comes after 50
        let mut rows = vec![vec![20], vec![40], vec![10, 11], vec![]];
        marks.tell_apart(&mut rows);
        assert_eq!(rows[2], vec![10, 11]);
    }

    #[test]
    fn a_look_alike_of_another_category_does_not_blur_a_row() {
        // Items 10 and 11 look the same, but 11 is not of the kind this list shows.
        let marks = marks();
        marks.learn_order(HashMap::from([(10, (1, "Ten".to_owned(), 1)), (11, (1, "Eleven".to_owned(), 2)), (20, (1, "Twenty".to_owned(), 1))]));
        marks.opened(vec![10, 20]);
        marks.waiting([10, 20]);
        assert_eq!(marks.for_rows(&window(), &rows()).iter().map(|mark| mark.y).collect::<Vec<_>>(), vec![237, 338]);
    }

    #[test]
    fn what_the_player_has_just_read_is_not_asked_for_again() {
        // The list is opened again before the reading has reached the service, which still
        // says that the item is waiting.
        let marks = marks();
        marks.opened(vec![20, 30]);
        marks.waiting([20, 30]);
        marks.histories([20]);
        marks.looked_at(20);
        marks.item_opened(20);
        marks.history_read(20);
        marks.opened(vec![20, 30]);
        marks.waiting([20, 30]);
        marks.histories([20]);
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
        marks.opened(vec![20]);
        // Asked about: what is on sale first, then the others of its kind, and no other kind.
        assert_eq!(marks.showable(), vec![20, 10, 30]);
        marks.waiting([20, 30, 40]);
        marks.urgent([30]);
        marks.histories([30, 40]);
        marks.urgent_histories([30]);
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
        marks.opened(vec![10, 20]);
        marks.waiting([10, 20]);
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
}
