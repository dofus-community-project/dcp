//! The marketplace's list as the overlay follows it: its rows read on screen, what each one
//! shows, and which to mark.
//!
//! Time and the mouse are given by the caller, so that a recorded visit is played again here
//! exactly as the game was followed (see the tests: `DCP_BENCH_VISIT`).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use locator::{Located, Row, RowWriting, Screen};
use serde::Serialize;

use crate::marks::{Mark, Marks};

/// How long the list must have been at rest before its marks are shown.
const SETTLED: Duration = Duration::from_millis(90);
/// How often a row of the list that was not recognised is tried again.
const RETRY: Duration = Duration::from_secs(3);
/// How alike a resting row's icon must stay to what it showed when it was recognised (or
/// tried) to still be that row. Measured on three recorded visits: the same item stays above
/// 0.90 (the mouse over it, the light of the list), another item under 0.80 unless it is drawn
/// alike. Under this, something else shows there: what the row is, is worked out again.
const SAME_LOOK: f32 = 0.85;

/// What the overlay must show on the marketplace's list.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ListMarks {
    /// The list is scrolling: marks leave at once, without ceremony.
    pub moving: bool,
    pub marks: Vec<Mark>,
    /// Marks that have just gone because the player opened their item: the point is theirs.
    pub earned: Vec<Mark>,
    /// The button of the open item's price history, when reading it is waiting.
    pub history: Option<Spot>,
    /// The same, just gone because the player read it.
    pub history_earned: Option<Spot>,
    /// What reading that history earns, in tenths of a point.
    pub history_gain: u32,
}

/// A square to point at, in pixels of the game's client area.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Spot {
    pub x: i32,
    pub y: i32,
    pub size: i32,
}

/// The marketplace's list as it is followed from one beat to the next.
pub struct List {
    pub rows: Vec<Row>,
    still_since: Instant,
    /// What each row was recognised as, for as long as the list has not moved and the row looks
    /// as it did: hovering a row changes what it looks like a little, not what it is.
    known: HashMap<i32, Vec<u64>>,
    /// What each row recognised or tried showed then (see `SAME_LOOK`).
    looks: HashMap<i32, Vec<f32>>,
    /// The tops of the rows seen in sight since the list last moved: a row hidden for a moment
    /// by another window and showing again is where it was, nothing has moved.
    tops: std::collections::HashSet<i32>,
    /// Rows that could not be recognised, and when they were last tried.
    tried: HashMap<i32, Instant>,
    /// The strip of the list and its edge as they were last read: nothing is worked out again
    /// while they stay the same.
    pub strip: Vec<u8>,
    pub edge: Vec<u8>,
    /// The rows' writing has been read since the list last moved (see `identify`).
    written: bool,
    /// What each visible row was taken for, as last written to the journal while debugging.
    told: Vec<(i32, Vec<u64>)>,
    pub shown: ListMarks,
}

impl List {
    pub fn new(now: Instant) -> Self {
        Self { rows: Vec::new(), still_since: now, known: HashMap::new(), looks: HashMap::new(), tops: Default::default(), tried: HashMap::new(), strip: Vec::new(), edge: Vec::new(), written: false, told: Vec::new(), shown: ListMarks::default() }
    }

    /// The rows just read on screen. When a row in sight is not where rows were, or no row is
    /// left, the list has moved: what each row was is worked out again once it rests. Rows
    /// hidden by another window, then in sight again, have not moved: their marks leave while
    /// they are hidden and come back at once.
    pub fn seen(&mut self, rows: Vec<Row>, now: Instant) {
        let in_sight: Vec<i32> = rows.iter().filter(|row| row.shown).map(|row| row.top).collect();
        if rows.is_empty() || in_sight.iter().any(|top| !self.tops.contains(top)) {
            self.still_since = now;
            self.known.clear();
            self.looks.clear();
            self.tried.clear();
            self.tops.clear();
            self.written = false;
        }
        self.tops.extend(in_sight);
        self.rows = rows;
    }

    /// Rows that no longer look as they did when they were recognised or tried: something
    /// else shows there (another window over the list, a list changed in place). What they
    /// are is worked out again.
    fn looked_again(&mut self) {
        let changed: Vec<i32> = self.rows.iter().filter(|row| self.looks.get(&row.top).is_some_and(|look| row.alike(look) < SAME_LOOK)).map(|row| row.top).collect();
        for top in changed {
            self.known.remove(&top);
            self.tried.remove(&top);
            self.looks.remove(&top);
            self.written = false;
        }
    }

    /// What the rows recognised or tried look like now, for those not noted yet.
    fn note_looks(&mut self) {
        for row in self.rows.iter().filter(|row| row.shown) {
            if (self.known.contains_key(&row.top) || self.tried.contains_key(&row.top)) && !self.looks.contains_key(&row.top) {
                self.looks.insert(row.top, row.print.clone());
            }
        }
    }

    /// What each visible row is taken for, as (top, items).
    pub fn taken(&self) -> Vec<(i32, Vec<u64>)> {
        self.rows.iter().map(|row| (row.top, self.known.get(&row.top).cloned().unwrap_or_default())).collect()
    }

    /// Writes to the journal what each visible row is taken for, when that has changed.
    pub fn tell_rows(&mut self) {
        let taken = self.taken();
        if taken != self.told {
            crate::debug::note("rows", &taken);
            self.told = taken;
        }
    }
}

/// The rows of the marketplace's list, read on the thin strip of the screen that holds their
/// left edge and their icons (`pixels`, as Windows gives them, blue first). `strip` is where
/// that strip is, as (left, top, width, height) in pixels of the game's client area, and so
/// are the rows.
pub fn rows(pixels: &[u8], strip: (i32, i32, u32, u32), market: &Located) -> Vec<Row> {
    let (left, top, width, height) = strip;
    let screen = Screen::new(pixels, width as usize, height as usize, 4);
    let in_strip = Located { x: market.x - left, y: market.y - top, ..*market };
    let mut rows = locator::market_rows(&screen, &in_strip, true);
    for row in &mut rows {
        row.top += top;
        row.visible = (row.visible.0 + top, row.visible.1 + top);
    }
    rows
}

/// Rows that do not show as rows on the column right of their prices (`locator::EDGE_COLUMN`,
/// read in `pixels`, where `strip` is) are not in sight: something lies over them there.
pub fn edge(rows: &mut [Row], pixels: &[u8], strip: (i32, i32, u32, u32), market: &Located) {
    let (left, top, width, height) = strip;
    let screen = Screen::new(pixels, width as usize, height as usize, 4);
    let in_strip = Located { x: market.x - left, y: market.y - top, ..*market };
    let moved: Vec<Row> = rows.iter().map(|row| Row { top: row.top - top, visible: (row.visible.0 - top, row.visible.1 - top), ..row.clone() }).collect();
    for (row, shows) in rows.iter_mut().zip(locator::edge_shows(&screen, &in_strip, &moved)) {
        row.shown &= shows;
    }
}

/// The marks for the marketplace's list as it was last seen, at `now`, with the mouse at
/// `mouse_y` in the game's client area when it is over the game.
/// What rows write (see `locator::row_text`), read on screen once per rest of the list: one
/// answer per row given, `None` where it could not be read.
pub type Texts<'a> = dyn FnMut(&[Row]) -> Vec<Option<RowWriting>> + 'a;

pub fn marks(market: &Located, marks: &Marks, list: &mut List, mouse_y: Option<i32>, now: Instant, texts: &mut Texts) -> ListMarks {
    if now.saturating_duration_since(list.still_since) < SETTLED {
        return ListMarks { moving: true, ..ListMarks::default() };
    }
    list.looked_again();
    if let Some(mouse_y) = mouse_y {
        // The row the player has just clicked is the item that opened, for as long as the
        // list rests: no need to recognise it. Never a row hidden by another window: the click
        // was on that window.
        let in_sight: Vec<Row> = list.rows.iter().filter(|row| row.shown).cloned().collect();
        if let Some((top, item)) = marks.learn_from_click(&in_sight, mouse_y) {
            list.known.insert(top, vec![item]);
            list.tried.clear();
            // What that row writes is that item's own: the surest measure there is, to tell
            // it from the items that share its icon wherever it shows next.
            if let Some(row) = list.rows.iter().find(|row| row.top == top) {
                if let Some(read) = texts(std::slice::from_ref(row)).into_iter().next().flatten() {
                    marks.saw_writing(&[(item, &read)]);
                }
            }
        }
    }
    if !marks.any_waiting() {
        list.known.clear(); // a new list, or nothing left to mark
        list.tried.clear();
        return ListMarks::default();
    }
    identify(marks, list, now, texts);
    list.note_looks();
    let known = &list.known;
    // Only over rows in sight: never over a window, a tooltip or a menu lying on the list.
    let seen = list.rows.iter().filter(|row| row.shown).filter_map(|row| marks.mark(market, row, known.get(&row.top)?)).collect();
    ListMarks { moving: false, marks: seen, ..ListMarks::default() }
}


/// Whether the icon of `row` and every line its name may take are in sight, the marketplace
/// drawn at `scale`.
fn name_shows(row: &Row, scale: f32) -> bool {
    let at = |offset: f32| row.top + (offset * scale).round() as i32;
    row.shown && row.read == (0, locator::GRID) && row.visible.0 <= at(locator::NAME_ROWS.0) && row.visible.1 >= at(locator::NAME_ROWS.1)
}

/// Works out what each visible row is, from what it shows alone, among everything the game was
/// sent for the marketplace open: recognised by its icon once per rest of the list, an
/// unrecognised row tried again now and then. A row whose icon several items share is told
/// by what it writes (`texts`, read once per rest), when that is sure; otherwise it stays so.
/// Its place in the list is never used to pick one (see `marks`). Rows hidden by something
/// lying over the list are left as they are.
pub fn identify(marks: &Marks, list: &mut List, now: Instant, texts: &mut Texts) {
    let (known, tried) = (&mut list.known, &mut list.tried);
    // The icons learnt change with time.
    for row in list.rows.iter().filter(|row| row.shown) {
        if known.contains_key(&row.top) || tried.get(&row.top).is_some_and(|at| now.saturating_duration_since(*at) < RETRY) {
            continue;
        }
        let items = marks.could_be(row);
        if items.is_empty() {
            tried.insert(row.top, now);
        } else {
            // A row in doubt that was not there when the rows' writing was read (it was hidden,
            // or showed something else): what they write is read again.
            list.written &= items.len() == 1;
            known.insert(row.top, items);
        }
    }
    let doubtful = list.rows.iter().any(|row| known.get(&row.top).is_some_and(|items| items.len() > 1));
    // A trial recording keeps what every resting list writes, for the bench.
    if list.written || !(doubtful || marks.writing_young() || crate::debug::recording()) {
        return;
    }
    list.written = true;
    // Only what a row writes with its icon and its name in sight: one whose name is cut by the
    // edge of the list shows part of it.
    let read: Vec<Option<RowWriting>> = texts(&list.rows).into_iter().zip(&list.rows).map(|(text, row)| text.filter(|text| name_shows(row, text.scale))).collect();
    // What the sure rows write first: it teaches how the others are written.
    let sure: Vec<(u64, &RowWriting)> = list.rows.iter().zip(&read).filter_map(|(row, text)| Some((known.get(&row.top).filter(|items| items.len() == 1)?[0], text.as_ref()?))).collect();
    marks.check_writing(&sure);
    marks.saw_writing(&sure);
    // Look-alikes whose icons, as the game draws them, have all been learnt: told by them.
    for row in &list.rows {
        if let Some(item) = known.get(&row.top).filter(|items| items.len() > 1).and_then(|items| marks.tell_by_icon(items, row)) {
            known.insert(row.top, vec![item]);
        }
    }
    // Two rows in doubt between the same two items, shown together: told apart by their two
    // writings first, which needs nothing learnt.
    let doubtful: Vec<(usize, Vec<u64>)> = list.rows.iter().enumerate().filter_map(|(at, row)| Some((at, known.get(&row.top).filter(|items| items.len() == 2)?.clone()))).collect();
    for (one, items) in &doubtful {
        let pair: Vec<usize> = doubtful.iter().filter(|(_, other)| other == items).map(|(at, _)| *at).collect();
        if pair.len() != 2 || pair[0] != *one {
            continue;
        }
        let (Some(first), Some(second)) = (read[pair[0]].as_ref(), read[pair[1]].as_ref()) else {
            continue;
        };
        if let Some((a, b)) = marks.tell_pair(items, (&first.text, &second.text)) {
            known.insert(list.rows[pair[0]].top, vec![a]);
            known.insert(list.rows[pair[1]].top, vec![b]);
            marks.learn_icon(a, &list.rows[pair[0]]);
            marks.learn_icon(b, &list.rows[pair[1]]);
            // Each is now known by its own writing, also when it shows alone.
            marks.saw_writing(&[(a, first), (b, second)]);
        }
    }
    for (row, read) in list.rows.iter().zip(&read) {
        let (Some(items), Some(read)) = (known.get(&row.top).filter(|items| items.len() > 1), read) else {
            continue;
        };
        // By the widths of its name first, then by its letters.
        if let Some(item) = marks.tell_by_writing(items, read).or_else(|| marks.tell_by_letters(items, read)) {
            known.insert(row.top, vec![item]);
            // Told for sure: what it writes is that item's own, as for a row its icon names,
            // and so is the icon the game draws for it.
            marks.saw_writing(&[(item, read)]);
            marks.learn_icon(item, row);
        }
    }
}

/// How often the price history button is looked for until it is found, then checked where it
/// was found.
const LOOK_FOR_BUTTON: Duration = Duration::from_millis(100);
const CHECK_BUTTON: Duration = Duration::from_millis(200);
/// How long the button of an item is looked for before it is taken as absent: the game draws
/// the panel some 250 to 400 ms after the item is opened, and leaves the button out when the
/// item has no average price.
const GIVE_UP: Duration = Duration::from_millis(1500);
/// Looks without the button, at least, before it is taken as absent.
const LOOKS_BEFORE_GIVING_UP: u32 = 5;

/// Looking for the price history button of the item whose panel is open.
#[derive(Default)]
pub struct Pointer {
    item: Option<u64>,
    since: Option<Instant>,
    last: Option<Instant>,
    looks: u32,
    found_once: bool,
}

impl Pointer {
    /// Whether to look now for the button of `item`: at once for an item just wanted, then
    /// every so often.
    pub fn due(&mut self, item: u64, now: Instant) -> bool {
        if self.item != Some(item) {
            *self = Pointer { item: Some(item), since: Some(now), ..Pointer::default() };
        }
        let every = if self.found_once { CHECK_BUTTON } else { LOOK_FOR_BUTTON };
        self.last.map_or(true, |last| now.saturating_duration_since(last) >= every)
    }

    /// What a look found. Returns true when the button is taken as absent: never seen, looked
    /// for long enough. A button seen once is there, even when something passes over it.
    pub fn looked(&mut self, found: bool, now: Instant) -> bool {
        self.last = Some(now);
        self.looks += 1;
        self.found_once |= found;
        !self.found_once && self.looks >= LOOKS_BEFORE_GIVING_UP && self.since.is_some_and(|since| now.saturating_duration_since(since) >= GIVE_UP)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contribute::Session;
    use locator::{likeness, normalised};
    use crate::service::Lookup;
    use protocol::{Definitions, Direction, BUNDLED};
    use reader::wire::typed_payload;
    use std::path::Path;

    /// What happened during a recorded visit, in order.
    enum Step {
        Message(bool, Vec<u8>),
        Answer(serde_json::Value),
        Mouse(Option<i32>),
        Market(Option<Located>),
        Strip(std::path::PathBuf, i32, i32),
        /// The column right of the rows' prices (see `edge`), recorded since it is read.
        Edge(std::path::PathBuf, i32, i32),
        /// What the recording copy showed: the tops of the rows it marked, when the list rested.
        Shown(Option<Vec<i32>>),
    }

    fn strip_pixels(path: &Path) -> (Vec<u8>, u32, u32) {
        let decoder = png::Decoder::new(std::fs::File::open(path).expect("picture"));
        let mut reader = decoder.read_info().expect("png header");
        let mut rgb = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut rgb).expect("png data");
        // Back to the way Windows gives them: blue first, four bytes a pixel.
        let bgra = rgb.chunks_exact(3).flat_map(|pixel| [pixel[2], pixel[1], pixel[0], 255]).collect();
        (bgra, info.width, info.height)
    }

    fn visit(folder: &Path) -> Vec<(u64, Step)> {
        let mut steps: Vec<(u64, Step)> = Vec::new();
        for line in std::fs::read_to_string(folder.join("trace.jsonl")).unwrap_or_default().lines() {
            let entry: serde_json::Value = serde_json::from_str(line).expect("trace line");
            let raw = entry["raw"].as_str().unwrap_or_default();
            let bytes = (0..raw.len() / 2).map(|at| u8::from_str_radix(&raw[2 * at..2 * at + 2], 16).expect("hex")).collect();
            steps.push(((entry["t"].as_f64().unwrap_or(0.0) * 1000.0).round() as u64, Step::Message(entry["in"].as_bool() == Some(true), bytes)));
        }
        for line in std::fs::read_to_string(folder.join("events.log")).unwrap_or_default().lines() {
            let mut parts = line.splitn(4, ' ');
            let (Some(at), Some(name), Some(_), Some(text)) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
                continue;
            };
            let (Ok(at), Ok(value)) = (at.parse::<u64>(), serde_json::from_str::<serde_json::Value>(text)) else {
                continue;
            };
            let step = match name {
                "answered" => Step::Answer(value),
                "mouse" => Step::Mouse(value.as_i64().map(|y| y as i32)),
                "layout" => Step::Market(value.as_array().into_iter().flatten().find(|placed| placed["kind"] == "market").map(|placed| Located {
                    window: locator::GameWindow::Market,
                    x: placed["x"].as_i64().unwrap_or(0) as i32,
                    y: placed["y"].as_i64().unwrap_or(0) as i32,
                    width: placed["width"].as_u64().unwrap_or(0) as u32,
                    scale: placed["scale"].as_f64().unwrap_or(1.0) as f32,
                    title_scale: 1.0,
                    score: 1.0,
                    shown: None,
                })),
                "marks" => Step::Shown((value["moving"] != true).then(|| value["marks"].as_array().into_iter().flatten().filter_map(|mark| Some(mark["y"].as_i64()? as i32)).collect())),
                _ => continue,
            };
            steps.push((at, step));
        }
        for entry in std::fs::read_dir(folder.join("pictures")).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().trim_end_matches(".png").to_owned();
            let parts: Vec<&str> = name.split('-').collect();
            match parts[..] {
                [at, "strip", left, top] => steps.push((at.parse().expect("time"), Step::Strip(entry.path(), left.parse().expect("left"), top.parse().expect("top")))),
                [at, "edge", left, top] => steps.push((at.parse().expect("time"), Step::Edge(entry.path(), left.parse().expect("left"), top.parse().expect("top")))),
                _ => {}
            }
        }
        // Stable: what was noted at the same millisecond keeps its order.
        steps.sort_by_key(|(at, _)| *at);
        steps
    }

    /// The reference of icons and items the recording copy had.
    fn reference(folder: &Path, marks: &Marks) {
        let read = |name: &str| std::fs::read_to_string(folder.join(name)).ok().and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        if let Some(icons) = read("icons.json").as_ref().and_then(crate::marks::Icons::parse) {
            marks.learn_icons(icons);
        }
        if let Some(items) = read("items.json") {
            let order = items["items"].as_object().into_iter().flatten().filter_map(|(item, entry)| Some((item.parse().ok()?, (entry[0].as_u64()? as u32, entry[1].as_str()?.to_owned(), entry[2].as_u64().unwrap_or(0) as u32)))).collect();
            marks.learn_order(order);
        }
        // What the copy had learnt when the visit began (`icons-learnt.json`, copied in by the
        // recording), never written over; or nothing (`DCP_BENCH_NO_ICONS`), for a player who
        // has never been there, so that what other players shared is not hidden by it.
        if std::env::var_os("DCP_BENCH_NO_ICONS").is_none() {
            marks.remember_as_it_was(&folder.join("icons-learnt.json"));
        }
    }

    /// A recorded visit played again through the same code as in the game, on its own clock.
    struct Replay {
        definitions: Definitions,
        marks: Marks,
        session: Session,
        list: List,
        market: Option<Located>,
        mouse: Option<i32>,
        start: Instant,
        first: u64,
        folder: std::path::PathBuf,
        /// The latest strip and edge of the list, as (pixels, left, top, width, height).
        strip: Option<(Vec<u8>, i32, i32, u32, u32)>,
        edge: Option<(Vec<u8>, i32, i32, u32, u32)>,
    }

    impl Replay {
        fn new(folder: &Path, first: u64) -> Self {
            let marks = Marks::default();
            reference(folder, &marks);
            let start = Instant::now();
            Self { definitions: Definitions::parse(BUNDLED).expect("bundled definitions are valid"), marks, session: Session::default(), list: List::new(start), market: None, mouse: None, start, first, folder: folder.to_path_buf(), strip: None, edge: None }
        }

        fn clock(&self, at: u64) -> Instant {
            self.start + Duration::from_millis(at.saturating_sub(self.first))
        }

        /// Plays one step; for what the copy showed, returns what the bench shows instead.
        fn play(&mut self, at: u64, step: &Step) -> Option<Vec<i32>> {
            let now = self.clock(at);
            match step {
                Step::Message(incoming, frame) => {
                    let (_, body) = typed_payload(frame)?;
                    if let Some(found) = self.definitions.recognise(if *incoming { Direction::In } else { Direction::Out }, body) {
                        let observed = self.session.observe(&found);
                        // The questions are not asked: their answers were recorded.
                        let _: Vec<Lookup> = crate::market::heard(&found, &self.session, observed, Some(0), &self.marks);
                    }
                }
                Step::Answer(answer) => {
                    let said = &answer["answer"];
                    let gids = |key: &str| said[key].as_array().into_iter().flatten().filter_map(|value| value.as_u64().or_else(|| value["gid"].as_u64())).collect::<Vec<u64>>();
                    if let Some(category) = answer["list"].as_u64() {
                        self.marks.waiting(category, gids("waiting"));
                        let urgent = said["waiting"].as_array().into_iter().flatten().filter(|item| item["urgent"] == true).filter_map(|item| item["gid"].as_u64()).collect::<Vec<_>>();
                        self.marks.urgent(category, urgent);
                        self.marks.histories(category, gids("history"));
                        self.marks.urgent_histories(category, gids("history_urgent"));
                    } else if let Some(item) = answer["history"].as_u64() {
                        if gids("history").contains(&item) {
                            self.marks.history_waiting(item, gids("history_urgent").contains(&item));
                        }
                    }
                }
                Step::Mouse(y) => self.mouse = *y,
                Step::Market(placed) => self.market = *placed,
                Step::Strip(path, left, top) | Step::Edge(path, left, top) => {
                    let (pixels, width, height) = strip_pixels(path);
                    let picture = Some((pixels, *left, *top, width, height));
                    if matches!(step, Step::Strip(..)) {
                        self.strip = picture;
                    } else {
                        self.edge = picture;
                    }
                    if let (Some(market), Some((pixels, left, top, width, height))) = (self.market, &self.strip) {
                        let mut found = rows(pixels, (*left, *top, *width, *height), &market);
                        if let Some((pixels, left, top, width, height)) = &self.edge {
                            edge(&mut found, pixels, (*left, *top, *width, *height), &market);
                        }
                        self.list.seen(found, now);
                    }
                }
                Step::Shown(None) => {}
                Step::Shown(Some(_)) => {
                    let market = self.market?;
                    // What the rows wrote, from a picture of the recording showing the same rows
                    // within two seconds, when there is one.
                    let folder = self.folder.clone();
                    let mut read = |rows: &[Row]| texts_for(&folder, rows, Some(&market), at);
                    return Some(super::marks(&market, &self.marks, &mut self.list, self.mouse, now, &mut read).marks.iter().map(|mark| mark.y).collect());
                }
            }
            None
        }
    }

    /// How a resting row's icon moves from one picture of the list to the next, on a recorded
    /// visit (`DCP_BENCH_LOOKS`): while it shows the same items (the mouse over it, the light of
    /// the list), and when another item shows at the same place. What `SAME_LOOK` stands on.
    #[test]
    fn how_a_resting_row_s_icon_moves() {
        let (Some(folder), Some(_)) = (bench_visit(), std::env::var_os("DCP_BENCH_LOOKS")) else {
            return;
        };
        let steps = visit(&folder);
        let mut replay = Replay::new(&folder, steps[0].0);
        let mut rest: HashMap<i32, (Row, Vec<u64>)> = HashMap::new();
        let mut last_tops: Vec<i32> = Vec::new();
        let (mut same, mut changed): (Vec<f32>, Vec<f32>) = (Vec::new(), Vec::new());
        for (at, step) in &steps {
            replay.play(*at, step);
            if !matches!(step, Step::Strip(..)) {
                continue;
            }
            let found = replay.list.rows.clone();
            let tops: Vec<i32> = found.iter().map(|row| row.top).collect();
            if tops != last_tops {
                rest = found.iter().map(|row| (row.top, (row.clone(), replay.marks.could_be(row)))).collect();
                last_tops = tops;
                continue;
            }
            for row in &found {
                if let Some((first, items)) = rest.get(&row.top) {
                    if first.read != row.read || items.is_empty() {
                        continue;
                    }
                    let alike = row.alike(&first.print);
                    if replay.marks.could_be(row) == *items { same.push(alike) } else { changed.push(alike) }
                }
            }
        }
        for (name, values) in [("same items", &mut same), ("other items", &mut changed)] {
            values.sort_by(f32::total_cmp);
            if values.is_empty() { continue; }
            let at = |share: f32| values[((values.len() - 1) as f32 * share) as usize];
            eprintln!("{name}: {} readings, least {:.3}, 1 % {:.3}, 5 % {:.3}, median {:.3}, 95 % {:.3}, most {:.3}", values.len(), values[0], at(0.01), at(0.05), at(0.5), at(0.95), values[values.len() - 1]);
        }
    }

    fn bench_visit() -> Option<std::path::PathBuf> {
        std::env::var_os("DCP_BENCH_VISIT").map(std::path::PathBuf::from)
    }

    /// A visit recorded by a trial copy (`DCP_RECORD`, see `debug`) holds what the player saw
    /// and did, so it is never committed. Point `DCP_BENCH_VISIT` at its folder to play it
    /// again: the game's messages, the service's answers, the mouse and the strips of the list
    /// go through the same code as in the game, on the recording's own clock. Each time the
    /// copy showed marks on a resting list, the bench shows which rows it marks instead: rows
    /// it adds and rows it leaves. Played with the code the copy ran, nothing may differ
    /// (`DCP_BENCH_SAME_CODE`); with another, the differences are what that code changes.
    /// Without a recording this passes without checking anything.
    #[test]
    fn a_recorded_visit_marks_the_same_rows_on_the_bench() {
        let Some(folder) = bench_visit() else {
            return;
        };
        let steps = visit(&folder);
        assert!(!steps.is_empty(), "nothing recorded in {}", folder.display());
        let mut replay = Replay::new(&folder, steps[0].0);
        let (mut same, mut differ) = (0, Vec::new());
        for (at, step) in &steps {
            if let (Some(bench), Step::Shown(Some(shown))) = (replay.play(*at, step), step) {
                if bench == *shown {
                    same += 1;
                } else {
                    differ.push((*at - steps[0].0, shown.clone(), bench));
                }
            }
        }
        eprintln!("{}: {same} resting lists marked alike, {} not", folder.display(), differ.len());
        // Each row the bench marks and the copy did not, and the other way round, once.
        let (mut added, mut left) = (std::collections::BTreeMap::<i32, usize>::new(), std::collections::BTreeMap::<i32, usize>::new());
        for (_, shown, bench) in &differ {
            bench.iter().filter(|y| !shown.contains(y)).for_each(|y| *added.entry(*y).or_default() += 1);
            shown.iter().filter(|y| !bench.contains(y)).for_each(|y| *left.entry(*y).or_default() += 1);
        }
        eprintln!("  rows the bench marks and the copy did not (row top: times): {added:?}");
        eprintln!("  rows the copy marked and the bench does not: {left:?}");
        for (at, shown, bench) in differ.iter().take(40) {
            eprintln!("  at {at} ms: the copy marked {shown:?}, the bench {bench:?}");
        }
        if std::env::var_os("DCP_BENCH_SAME_CODE").is_some() {
            assert!(differ.is_empty(), "the bench does not play the visit as it went");
        }
    }

    /// What the rows of a list are named, from scratch: each row by its picture among what
    /// the game sent for the open marketplace.
    fn named(marks: &Marks, rows: &[Row], texts: &[Option<RowWriting>]) -> Vec<Option<u64>> {
        let start = Instant::now();
        let mut list = List::new(start);
        list.seen(rows.to_vec(), start);
        let texts = texts.to_vec();
        identify(marks, &mut list, start + SETTLED, &mut |_: &[Row]| texts.clone());
        list.taken().into_iter().map(|(_, items)| (items.len() == 1).then(|| items[0])).collect()
    }

    /// The pictures of a recording that show what rows write, decoded once: (time, left, top,
    /// pixels, width, height).
    fn written_kept(folder: &Path) -> std::sync::Arc<Vec<(u64, i32, i32, Vec<u8>, u32, u32)>> {
        use std::sync::{Arc, Mutex, OnceLock};
        static KEPT: OnceLock<Mutex<HashMap<std::path::PathBuf, Arc<Vec<(u64, i32, i32, Vec<u8>, u32, u32)>>>>> = OnceLock::new();
        let mut kept = KEPT.get_or_init(Default::default).lock().expect("kept");
        kept.entry(folder.to_path_buf())
            .or_insert_with(|| {
                let mut pictures: Vec<(u64, i32, i32, Vec<u8>, u32, u32)> = std::fs::read_dir(folder.join("pictures"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|entry| {
                        let name = entry.file_name().to_string_lossy().trim_end_matches(".png").to_owned();
                        let (at, left, top) = match name.split('-').collect::<Vec<_>>()[..] {
                            [at, "rows" | "whole" | "shot", left, top] => (at.parse().ok()?, left.parse().ok()?, top.parse().ok()?),
                            _ => return None,
                        };
                        let (pixels, width, height) = strip_pixels(&entry.path());
                        Some((at, left, top, pixels, width, height))
                    })
                    .collect();
                pictures.sort_by_key(|picture| picture.0);
                Arc::new(pictures)
            })
            .clone()
    }

    /// How alike the icons of two pictures of the same rows are at least: the row under the
    /// mouse is drawn lighter when it is hovered or opened.
    const SAME_ROWS: f32 = 0.9;
    /// How alike the icons of every other row must be: lists of look-alikes resemble one
    /// another, a row further down the same list too.
    const SAME_ROW: f32 = 0.99;

    /// What `rows` write on a picture, when it shows the same rows.
    fn texts_on(rows: &[Row], market: &Located, (left, top, pixels, width, height): (i32, i32, &[u8], u32, u32)) -> Option<Vec<Option<RowWriting>>> {
        let shown = super::rows(pixels, (left, top, width, height), market);
        // Every row where it was and alike; one at most a little less, the row under the mouse.
        let alike: Vec<f32> = rows
            .iter()
            .map(|row| shown.iter().filter(|other| other.top == row.top && other.read == row.read).map(|other| likeness(&normalised(other.print.clone()), &normalised(row.print.clone()))).fold(f32::MIN, f32::max))
            .collect();
        let same = alike.iter().all(|score| *score > SAME_ROWS) && alike.iter().filter(|score| **score <= SAME_ROW).count() <= 1;
        if !same || rows.is_empty() {
            return None;
        }
        let screen = Screen::new(pixels, width as usize, height as usize, 4);
        let row_left = market.x + (locator::ROW_LEFT * market.scale).round() as i32;
        Some(rows.iter().map(|row| locator::row_writing(&screen, row_left - left, row.top - top, market.scale)).collect())
    }

    /// What `rows` write, read on a picture of the recording that shows the same rows (the
    /// column of the rows' writing, or the whole game), when there is one.
    fn texts_for(folder: &Path, rows: &[Row], market: Option<&Located>, at: u64) -> Vec<Option<RowWriting>> {
        let Some(market) = market else {
            return vec![None; rows.len()];
        };
        // Taken at that moment: lists of look-alikes resemble one another, and a picture of
        // another moment could show other rows at the same places.
        let kept = written_kept(folder);
        kept.iter()
            .filter(|picture| picture.0.abs_diff(at) <= NEAR)
            .find_map(|(_, left, top, pixels, width, height)| texts_on(rows, market, (*left, *top, pixels, *width, *height)))
            .unwrap_or_else(|| vec![None; rows.len()])
    }

    /// How far from a moment a picture of the recording may be taken to show it.
    const NEAR: u64 = 1_500;

    /// The rows of the recorded visit whose item is known for sure, written in `labels.json`
    /// beside the recording from what the screen showed (names read on screenshots taken at
    /// those moments, top to bottom). Every row must be named right or not named at all, in
    /// the order the game showed and in any other order or subset of the same rows (another
    /// sort, another filter): what a row is depends on its picture, not on its place.
    #[test]
    fn labelled_rows_are_named_right_whatever_the_sort_or_the_filter() {
        let Some(folder) = bench_visit() else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(folder.join("labels.json")) else {
            return;
        };
        let labels: serde_json::Value = serde_json::from_str(&text).expect("labels");
        // Either every row on screen, top to bottom (`items`), or some rows by where their name
        // starts (`rows`, as [y, item]: read on the screenshot by the system's text recognition
        // and matched with the reference's names).
        enum Truth {
            InOrder(Vec<u64>),
            ByPlace(Vec<(i32, u64)>),
        }
        let mut labels: Vec<(String, u64, Truth)> = labels
            .as_object()
            .expect("labels")
            .iter()
            .map(|(name, label)| {
                let truth = match label["rows"].as_array() {
                    Some(rows) => Truth::ByPlace(rows.iter().filter_map(|row| Some((row[0].as_i64()? as i32, row[1].as_u64()?))).collect()),
                    None => Truth::InOrder(label["items"].as_array().expect("items").iter().map(|item| item.as_u64().unwrap_or(0)).collect()),
                };
                (name.clone(), label["at"].as_u64().expect("at"), truth)
            })
            .collect();
        labels.sort_by_key(|(_, at, _)| *at);
        let steps = visit(&folder);
        let mut replay = Replay::new(&folder, steps[0].0);
        // What other visits taught (`DCP_BENCH_LEARNT`: their folders, separated by `;`), as a
        // player who has been to other marketplaces; what this one teaches is kept beside it.
        let others: Vec<std::path::PathBuf> = std::env::var("DCP_BENCH_LEARNT").map(|folders| folders.split(';').filter(|folder| !folder.is_empty()).map(|folder| Path::new(folder).join("writing-bench.json")).collect()).unwrap_or_default();
        replay.marks.bench_writing(&others, folder.join("writing-bench.json"));
        let mut steps = steps.iter().peekable();
        // (cases, named right, named wrong), as shown and rearranged; and what the picture
        // alone decides: one item, several, none.
        let (mut shown, mut moved) = ((0, 0, 0), (0, 0, 0));
        let (mut alone, mut several, mut none) = (0, 0, 0);
        let (mut wrong, mut moving) = (Vec::new(), Vec::new());
        let mut written = 0;
        type Counts = (usize, usize, usize);
        #[allow(clippy::too_many_arguments)]
        fn judge(marks: &Marks, name: &str, rows: &[Row], texts: &[Option<RowWriting>], expected: &[u64], (shown, moved): (&mut Counts, &mut Counts), (wrong, moving): (&mut Vec<String>, &mut Vec<String>), visit: &str) {
            let mut tally = |counts: &mut Counts, got: &[Option<u64>], truth: &[u64], how: &str| {
                for (got, truth) in got.iter().zip(truth).filter(|(_, truth)| **truth != 0) {
                    counts.0 += 1;
                    match got {
                        Some(item) if item == truth => counts.1 += 1,
                        Some(item) => {
                            counts.2 += 1;
                            wrong.push(format!("{name} {visit} {how}: {truth} named {item}"));
                        }
                        None => {}
                    }
                }
            };
            // What the rows teach as they rest is learnt first; then every order of them is
            // judged as of that same moment.
            let _ = named(marks, rows, texts);
            marks.freeze_writing(true);
            let got = named(marks, rows, texts);
            if std::env::var_os("DCP_BENCH_DETAIL").is_some() {
                for ((row, got), truth) in rows.iter().zip(&got).zip(expected).filter(|(_, truth)| **truth != 0) {
                    if got.is_none() {
                        eprintln!("  {visit}: {name} top {} ({truth}) not named (shows {:?}, icon read {:?}); writes {:?}; measured before {:?}", row.top, row.visible, row.read, texts[rows.iter().position(|other| other.top == row.top).unwrap_or(0)], marks.could_be(row).iter().map(|item| (*item, marks.measured_writing(*item))).collect::<Vec<_>>());
                        if std::env::var_os("DCP_BENCH_WHY").is_some() {
                            let names: Vec<String> = marks.could_be(row).iter().filter_map(|item| marks.name(*item)).collect();
                            eprintln!("    WHY {}", marks.writing_state(&names.iter().map(String::as_str).collect::<Vec<_>>()).split("; [").nth(1).unwrap_or(""));
                        }
                    }
                }
            }
            tally(shown, &got, expected, "as shown");
            // The same rows in other orders and subsets, each row at another place.
            let pitch = rows.get(1).map_or(101, |row| row.top - rows[0].top);
            let arrangements: Vec<Vec<usize>> = vec![
                (0..rows.len()).rev().collect(),
                (0..rows.len()).filter(|at| at % 2 == 0).chain((0..rows.len()).filter(|at| at % 2 == 1)).collect(),
                (0..rows.len()).filter(|at| at % 2 == 1).collect(),
                (0..rows.len()).map(|at| (at + 3) % rows.len()).collect(),
            ];
            for order in arrangements {
                let placed: Vec<Row> = order.iter().enumerate().map(|(place, at)| {
                    let mut row = rows[*at].clone();
                    let shift = rows[0].top + place as i32 * pitch - row.top;
                    row.top += shift;
                    row.visible = (row.visible.0 + shift, row.visible.1 + shift);
                    row
                }).collect();
                let truth: Vec<u64> = order.iter().map(|at| expected[*at]).collect();
                let moved_texts: Vec<Option<RowWriting>> = order.iter().map(|at| texts[*at].clone()).collect();
                let again = named(marks, &placed, &moved_texts);
                // Named, or not, exactly as where the game showed it, when every row is there.
                // Without some rows, a row may stay unnamed (the look-alike it was told from by
                // their two writings is gone), never be named otherwise.
                let every = order.len() == rows.len();
                for (place, at) in order.iter().enumerate() {
                    if again[place] != got[*at] && (every || again[place].is_some()) {
                        moving.push(format!("{name} {visit}: row {at} named {:?} as shown, {:?} at place {place}", got[*at], again[place]));
                    }
                }
                tally(moved, &again, &truth, "rearranged");
            }
            marks.freeze_writing(false);
        }
        let mut cases: Vec<(String, Vec<Row>, Vec<Option<RowWriting>>, Vec<u64>)> = Vec::new();
        let (mut rows_seen, mut letters_by_rows) = (0usize, Vec::<(usize, usize)>::new());
        for (name, at, truth) in &labels {
            while let Some((when, step)) = steps.next_if(|(when, _)| when <= at) {
                replay.play(*when, step);
            }
            let mut rows = replay.list.rows.clone();
            rows.sort_by_key(|row| row.top);
            let expected: Vec<u64> = match truth {
                Truth::InOrder(items) => items.clone(),
                Truth::ByPlace(places) => rows.iter().map(|row| places.iter().find(|(y, _)| (row.top..row.top + 70).contains(y)).map_or(0, |(_, item)| *item)).collect(),
            };
            let expected = &expected;
            if rows.len() != expected.len() {
                eprintln!("{name}: {} rows on screen for {} labels, left aside", rows.len(), expected.len());
                continue;
            }
            for (row, _) in rows.iter().zip(expected).filter(|(_, truth)| **truth != 0) {
                match replay.marks.could_be(row).len() {
                    1 => alone += 1,
                    0 => none += 1,
                    _ => several += 1,
                }
            }
            let texts = texts_for(&folder, &rows, replay.market.as_ref(), at + 300);
            written += texts.iter().filter(|text| text.is_some()).count();
            if std::env::var_os("DCP_BENCH_DETAIL").is_some() {
                for ((row, truth), text) in rows.iter().zip(expected).zip(&texts) {
                    eprintln!("ROW {name} {} {truth} {:?} {:?}", row.top, replay.marks.could_be(row), text.as_ref().map(|read| (read.text.name_width, read.text.name_lines, read.text.level_width, read.text.dashes)));
                }
            }
            judge(&replay.marks, name, &rows, &texts, expected, (&mut shown, &mut moved), (&mut wrong, &mut moving), "first visit");
            // What labelled rows write, as pixels, for measuring the game's font (`DCP_BENCH_LINES`).
            if let Some(file) = std::env::var_os("DCP_BENCH_LINES") {
                use std::io::Write;
                let mut out = std::fs::OpenOptions::new().create(true).append(true).open(file).expect("lines file");
                for ((row, truth), text) in rows.iter().zip(expected).zip(&texts) {
                    if let (Some(text), true) = (text, *truth != 0) {
                        let (level, written) = replay.marks.name_of(*truth).unwrap_or_default();
                        let lines: Vec<serde_json::Value> = text.lines.iter().map(|line| serde_json::json!({ "width": line.width, "height": line.height, "ink": line.ink })).collect();
                        let _ = writeln!(out, "{}", serde_json::json!({ "capture": name, "top": row.top, "item": truth, "name": written, "level": level, "candidates": replay.marks.could_be(row).iter().filter_map(|item| replay.marks.name_of(*item).map(|(level, name)| (item, level, name))).collect::<Vec<_>>(), "scale": text.scale, "name_width": text.text.name_width, "name_lines": text.text.name_lines, "name_rest": text.text.name_rest, "level_width": text.text.level_width, "lines": lines }));
                    }
                }
            }
            // The labels themselves (`DCP_BENCH_LABELS`): every row named as shown, set against
            // its label; a label the row's icon cannot be; a row named that has no label.
            if std::env::var_os("DCP_BENCH_LABELS").is_some() {
                replay.marks.freeze_writing(true);
                for ((row, truth), got) in rows.iter().zip(expected).zip(named(&replay.marks, &rows, &texts)) {
                    let could = replay.marks.could_be(row);
                    let kind = match (got, *truth) {
                        (Some(_), 0) => "named, no label",
                        (None, 0) => "not named, no label",
                        (Some(got), truth) if got == truth => "named as labelled",
                        (Some(_), _) => "named otherwise than labelled",
                        (None, truth) if !could.contains(&truth) => "label the icon cannot be",
                        (None, _) => "not named, labelled",
                    };
                    eprintln!("LABEL {name} {} {kind}: got {got:?}, label {truth}, icon {could:?}", row.top);
                }
                replay.marks.freeze_writing(false);
            }
            // How many letters are known as rows go by.
            rows_seen += rows.len();
            if let Some(scale) = replay.market.map(|market| market.scale) {
                letters_by_rows.push((rows_seen, replay.marks.letters_known(scale)));
            }
            if let (Some(_), Some(market)) = (std::env::var_os("DCP_BENCH_PLATES"), replay.market) {
                // What the overlay draws on these rows, for the plates.
                for (row, got) in rows.iter().zip(named(&replay.marks, &rows, &texts)) {
                    let items = got.map_or_else(|| replay.marks.could_be(row), |item| vec![item]);
                    let mark = replay.marks.mark(&market, row, &items).map(|mark| (mark.x, mark.width, mark.gain));
                    println!("PLATE {name} {} {} {} {:?} {:?} {:?}", row.top, row.visible.0, row.visible.1, got, replay.marks.could_be(row), mark);
                }
            }
            cases.push((name.clone(), rows, texts, expected.clone()));
        }
        // The same visit again, with what the first taught (kept on the player's machine from
        // one visit to the next): the look-alikes the player opened are known by their writing.
        for (when, step) in steps.by_ref() {
            replay.play(*when, step);
        }
        if std::env::var_os("DCP_BENCH_DETAIL").is_some() {
            eprintln!("WRITING {}", replay.marks.writing_state(&["Dragodinde Prune et", "Dragodinde Amande et", "Dragodinde Ivoire et", "Turquoise", "Muldo Ambre", "Muldo Ambre et Doré", "Dragodinde Dorée"]));
        }
        // What working out the rows costs, all learnt: every rest of the list once, as the
        // screen side does, frozen so that each costs what it would.
        replay.marks.freeze_writing(true);
        let (began, mut timed) = (Instant::now(), 0usize);
        for (_, rows, texts, _) in &cases {
            std::hint::black_box(named(&replay.marks, rows, texts));
            timed += rows.len();
        }
        eprintln!("cost: {:.3} ms a row ({timed} rows)", began.elapsed().as_secs_f64() * 1000.0 / timed.max(1) as f64);
        replay.marks.freeze_writing(false);
        let (mut again_shown, mut again_moved) = ((0, 0, 0), (0, 0, 0));
        for (name, rows, texts, expected) in &cases {
            judge(&replay.marks, name, rows, texts, expected, (&mut again_shown, &mut again_moved), (&mut wrong, &mut moving), "next visit");
        }
        eprintln!("picture alone: {alone} rows one item, {several} several, {none} none; {written} rows whose writing was recorded");
        let step = (letters_by_rows.len() / 8).max(1);
        eprintln!("letters known as rows go by: {:?}", letters_by_rows.iter().step_by(step).chain(letters_by_rows.last()).collect::<Vec<_>>());
        eprintln!("first visit, as shown: {} cases, {} named right, {} wrong", shown.0, shown.1, shown.2);
        eprintln!("first visit, rearranged: {} cases, {} named right, {} wrong", moved.0, moved.1, moved.2);
        eprintln!("next visit, as shown: {} cases, {} named right, {} wrong", again_shown.0, again_shown.1, again_shown.2);
        eprintln!("next visit, rearranged: {} cases, {} named right, {} wrong", again_moved.0, again_moved.1, again_moved.2);
        for line in wrong.iter().chain(&moving) {
            eprintln!("  {line}");
        }
        assert!(wrong.is_empty(), "rows named wrong");
        assert!(moving.is_empty(), "what a row is depends on where it sits, or on the rows left out");
        assert!(shown.0 + moved.0 >= 100, "fewer than 100 cases");
    }

    /// The price history button as the recorded copy looked for it (pictures `band`, taken
    /// every 200 ms while the button was wanted), looked for again by `Pointer`, only beside
    /// the marketplace. Every button the copy found is found, none is given up; the panel of
    /// "Anneau Raille" (8721, no average price, no button) is given up within two seconds of
    /// the first look instead of being looked for as long as it stayed open.
    #[test]
    fn the_history_button_is_looked_for_a_bounded_time() {
        let Some(folder) = bench_visit() else {
            return;
        };
        // Items opened, from the journal: (when, item); closed when told empty.
        let mut opened: Vec<(u64, Option<u64>)> = Vec::new();
        for line in std::fs::read_to_string(folder.join("events.log")).unwrap_or_default().lines() {
            let mut parts = line.splitn(4, ' ');
            if let (Some(at), Some("market"), Some(_), Some(text)) = (parts.next(), parts.next(), parts.next(), parts.next()) {
                // A line written over by another one at the same instant is let go.
                let (Ok(at), Ok(value)) = (at.parse::<u64>(), serde_json::from_str::<serde_json::Value>(text)) else {
                    continue;
                };
                let open = value["offers"].as_array().is_some_and(|offers| !offers.is_empty());
                opened.push((at, value["item"].as_u64().filter(|_| open)));
            }
        }
        // Written for the visit where the panel of Anneau Raille was opened, the marketplace where
        // it stood then: another visit has nothing of it to check.
        if !opened.iter().any(|(_, item)| *item == Some(8721)) {
            eprintln!("no panel of Anneau Raille in this visit: nothing to check");
            return;
        }
        let mut bands: Vec<(u64, std::path::PathBuf)> = std::fs::read_dir(folder.join("pictures"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().into_owned();
                let parts: Vec<&str> = name.trim_end_matches(".png").split('-').collect();
                (parts.get(1) == Some(&"band")).then(|| (parts[0].parse().expect("time"), entry.path()))
            })
            .collect();
        bands.sort();
        let market = Located { window: locator::GameWindow::Market, x: 790, y: 222, width: 1045, scale: 1.0, title_scale: 1.0, score: 1.0, shown: None };
        let start = Instant::now();
        // By item: (looks by the copy, found by the copy, looks now, found now after ms, given up after ms).
        let mut seen: std::collections::BTreeMap<u64, (u32, bool, u32, Option<u64>, Option<u64>)> = Default::default();
        let mut pointer = Pointer::default();
        for (at, path) in &bands {
            let Some(item) = opened.iter().rev().find(|(when, _)| when <= at).and_then(|(_, item)| *item) else {
                continue;
            };
            let first = opened.iter().rev().find(|(when, what)| when <= at && *what == Some(item)).map_or(*at, |(when, _)| *when);
            let (pixels, width, height) = strip_pixels(path);
            let whole = locator::history_button(&Screen::new(&pixels, width as usize, height as usize, 4), 1.0);
            let entry = seen.entry(item).or_default();
            entry.0 += 1;
            entry.1 |= whole.is_some();
            let now = start + Duration::from_millis(*at);
            if entry.4.is_some() || !pointer.due(item, now) {
                continue;
            }
            // Beside the marketplace only.
            let side = |from: u32, to: u32| -> Vec<u8> { (0..height).flat_map(|y| pixels[((y * width + from) * 4) as usize..((y * width + to) * 4) as usize].to_vec()).collect() };
            let found = [(0u32, market.x as u32), ((market.x + market.width as i32) as u32, width)].into_iter().any(|(from, to)| {
                locator::history_button(&Screen::new(&side(from, to), (to - from) as usize, height as usize, 4), 1.0).is_some()
            });
            entry.2 += 1;
            if found && entry.3.is_none() {
                entry.3 = Some(at - first);
            }
            if pointer.looked(found, now) {
                // Counted from the first look: the marketplace may not have been in sight
                // when the item opened.
                let looked_first = bands.iter().find(|(when, _)| *when >= first).map_or(first, |(when, _)| *when);
                entry.4 = Some(at - looked_first);
            }
        }
        for (item, (looks, found, now_looks, now_found, given_up)) in &seen {
            eprintln!("{item}: the copy looked {looks} times (found: {found}); now {now_looks} looks, found after {now_found:?} ms, given up after {given_up:?} ms");
        }
        for (item, (_, found, _, now_found, given_up)) in &seen {
            assert_eq!(*found, now_found.is_some(), "{item}: found by the copy but not beside the marketplace, or the other way round");
            assert!(!*found || given_up.is_none(), "{item}: a button that is there was given up");
        }
        let raille = seen.get(&8721).expect("the panel of Anneau Raille was recorded");
        assert!(raille.0 > 10 && raille.4.is_some_and(|after| after <= 2_000), "{raille:?}");
    }

    /// What the screen side costs, before (0.4.0) and now, on the recorded visit: time spent
    /// reading the list's rows, working out what they are, and looking for the price history
    /// button, pictures already in memory. Run in release (`DCP_BENCH_COST`): the times of a
    /// debug build say nothing. 0.4.0 worked out a row among the items of the last list
    /// received only, and searched the whole width of the band every 200 ms for as long as the
    /// button was wanted; now a row is worked out among every list received, its writing read
    /// once per rest when needed, and the button looked for beside the marketplace, for a
    /// bounded time.
    #[test]
    fn what_the_screen_costs_before_and_after() {
        let (Some(folder), Some(_)) = (bench_visit(), std::env::var_os("DCP_BENCH_COST")) else {
            return;
        };
        let steps = visit(&folder);
        let mut replay = Replay::new(&folder, steps[0].0);
        // 0.4.0's universe: the last list received alone.
        let last_only = Marks::default();
        reference(&folder, &last_only);
        let market = Located { window: locator::GameWindow::Market, x: 790, y: 222, width: 1045, scale: 1.0, title_scale: 1.0, score: 1.0, shown: None };
        let (mut strips, mut strip_time) = (0u32, Duration::ZERO);
        let (mut rests, mut before_time, mut now_time) = (0u32, Duration::ZERO, Duration::ZERO);
        let mut last_tops: Vec<i32> = Vec::new();
        for (at, step) in &steps {
            match step {
                Step::Strip(path, left, top) => {
                    let (pixels, width, height) = strip_pixels(path);
                    let began = Instant::now();
                    let rows = rows(&pixels, (*left, *top, width, height), &market);
                    strip_time += began.elapsed();
                    strips += 1;
                    replay.play(*at, step);
                    let _ = rows;
                }
                Step::Shown(Some(_)) => {
                    let tops: Vec<i32> = replay.list.rows.iter().map(|row| row.top).collect();
                    if tops != last_tops && !replay.list.rows.is_empty() {
                        // A new rest: every row worked out once, as the screen side does.
                        last_tops = tops;
                        rests += 1;
                        let categories = replay.marks.categories();
                        if let Some(last) = categories.last() {
                            last_only.forget();
                            last_only.opened(*last, replay.marks.showable_of(*last));
                        }
                        let began = Instant::now();
                        for row in &replay.list.rows {
                            std::hint::black_box(last_only.could_be_as_in_0_4_0(row));
                        }
                        before_time += began.elapsed();
                        let texts = texts_for(&folder, &replay.list.rows, Some(&market), *at);
                        let began = Instant::now();
                        std::hint::black_box(named(&replay.marks, &replay.list.rows, &texts));
                        now_time += began.elapsed();
                    }
                    replay.play(*at, step);
                }
                _ => {
                    replay.play(*at, step);
                }
            }
        }
        // The button: every band the copy searched, the whole width, against the two sides.
        let mut bands: Vec<std::path::PathBuf> = std::fs::read_dir(folder.join("pictures")).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.to_string_lossy().contains("-band-")).collect();
        bands.sort();
        let (mut whole_band, mut sides) = (Duration::ZERO, Duration::ZERO);
        for path in &bands {
            let (pixels, width, height) = strip_pixels(path);
            let began = Instant::now();
            std::hint::black_box(locator::history_button(&Screen::new(&pixels, width as usize, height as usize, 4), 1.0));
            whole_band += began.elapsed();
            let side = |from: u32, to: u32| -> Vec<u8> { (0..height).flat_map(|y| pixels[((y * width + from) * 4) as usize..((y * width + to) * 4) as usize].to_vec()).collect() };
            let parts = [side(0, 790), side(1835, width)];
            let began = Instant::now();
            for (part, part_width) in parts.iter().zip([790u32, width - 1835]) {
                std::hint::black_box(locator::history_button(&Screen::new(part, part_width as usize, height as usize, 4), 1.0));
            }
            sides += began.elapsed();
        }
        // Reading what the rows write, once per rest when needed: on the pictures of the whole
        // game the copy kept, the column cut out as the screen side reads it.
        let (mut columns, mut writing) = (0u32, Duration::ZERO);
        for entry in std::fs::read_dir(folder.join("pictures")).into_iter().flatten().flatten().filter(|entry| entry.file_name().to_string_lossy().contains("-whole-")) {
            let (pixels, width, _) = strip_pixels(&entry.path());
            let (left, top, column_width, column_height) = (1155u32, 408u32, 652u32, 830u32);
            let column: Vec<u8> = (top..top + column_height).flat_map(|y| pixels[((y * width + left) * 4) as usize..((y * width + left + column_width) * 4) as usize].to_vec()).collect();
            let began = Instant::now();
            let screen = Screen::new(&column, column_width as usize, column_height as usize, 4);
            for row in 0..8 {
                std::hint::black_box(locator::row_text(&screen, 0, row * 101, 1.0));
            }
            writing += began.elapsed();
            columns += 1;
        }
        let per = |total: Duration, count: u32| total.as_secs_f64() * 1000.0 / f64::from(count.max(1));
        eprintln!("what the rows write: {:.3} ms a column of 8 rows ({columns} columns)", per(writing, columns));
        eprintln!("rows of the list: {strips} strips, {:.3} ms each, the same before and now", per(strip_time, strips));
        eprintln!("what the rows are: {rests} rests, {:.3} ms each before, {:.3} ms now", per(before_time, rests), per(now_time, rests));
        eprintln!("history button: {:.2} ms a look across the whole band before, {:.2} ms beside the marketplace now ({} looks)", per(whole_band, bands.len() as u32), per(sides, bands.len() as u32), bands.len());
    }

    /// The pictures of the rows' writing a recording kept, in order: (time, left, top, path).
    fn written_pictures(folder: &Path) -> Vec<(u64, i32, i32, std::path::PathBuf)> {
        let mut pictures: Vec<(u64, i32, i32, std::path::PathBuf)> = std::fs::read_dir(folder.join("pictures"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().to_string_lossy().trim_end_matches(".png").to_owned();
                match name.split('-').collect::<Vec<_>>()[..] {
                    [at, "rows", left, top] => Some((at.parse().ok()?, left.parse().ok()?, top.parse().ok()?, entry.path())),
                    _ => None,
                }
            })
            .collect();
        pictures.sort_by_key(|(at, ..)| *at);
        pictures
    }

    /// Writes, for each picture of the rows' writing of a recording (`DCP_BENCH_DUMP`), every
    /// row: its top, the items its icon could be, and what it writes. To label a recording.
    #[test]
    fn dump_the_rows_of_a_recording() {
        let (Some(folder), Some(_)) = (bench_visit(), std::env::var_os("DCP_BENCH_DUMP")) else {
            return;
        };
        let steps = visit(&folder);
        let mut replay = Replay::new(&folder, steps[0].0);
        let mut steps = steps.iter().peekable();
        for (at, left, top, path) in written_pictures(&folder) {
            while let Some((when, step)) = steps.next_if(|(when, _)| *when <= at) {
                replay.play(*when, step);
            }
            let Some(market) = replay.market else {
                continue;
            };
            let (pixels, width, height) = strip_pixels(&path);
            let shown = super::rows(&pixels, (left, top, width, height), &market);
            let screen = Screen::new(&pixels, width as usize, height as usize, 4);
            let row_left = market.x + (locator::ROW_LEFT * market.scale).round() as i32;
            for row in shown {
                let text = locator::row_text(&screen, row_left - left, row.top - top, market.scale);
                println!("DUMP {at} {} {:?} {:?}", row.top, replay.marks.could_be(&row), text.map(|text| (text.name_width, text.name_lines, text.level_width, text.dashes)));
            }
        }
    }

    /// A game window lying over the list: the panel of an item opened at the creatures'
    /// marketplace (`panels` beside the recorded visit, its rows of offers drawn like the list's
    /// own), laid on whole pictures of the visit over the rows' left side, then lower, then over
    /// their right side only, then taken away. No mark is drawn over it; the marks of the rows
    /// it leaves in sight do not move nor leave (the list has not moved); all are back the
    /// moment it goes.
    #[test]
    fn a_window_over_the_list_hides_the_marks_under_it_and_only_those() {
        let Some(folder) = bench_visit() else {
            return;
        };
        let Ok(panels) = std::fs::read_dir(folder.join("panels")) else {
            return;
        };
        let panels: Vec<std::path::PathBuf> = panels.flatten().map(|entry| entry.path()).collect();
        let labels: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder.join("labels.json")).unwrap_or_default()).unwrap_or_default();
        let shots: Vec<(u64, std::path::PathBuf)> = std::fs::read_dir(folder.join("pictures")).into_iter().flatten().flatten().filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.contains("-shot-") { Some((name.split('-').next()?.parse().ok()?, entry.path())) } else { None }
        }).collect();
        let steps = visit(&folder);
        let mut replay = Replay::new(&folder, steps[0].0);
        let mut steps = steps.iter().peekable();
        // The panel as the game draws it, cut out of its capture.
        let (panel_box, panel_size) = ((168usize, 228usize), (594usize, 1064usize));
        let cut = |path: &Path| -> Vec<u8> {
            let (pixels, width, _) = strip_pixels(path);
            (0..panel_size.1).flat_map(|y| { let at = ((panel_box.1 + y) * width as usize + panel_box.0) * 4; pixels[at..at + panel_size.0 * 4].to_vec() }).collect()
        };
        let lay = |base: &[u8], width: usize, height: usize, panel: &[u8], (left, top): (i32, i32), part: (usize, usize)| -> Vec<u8> {
            let mut out = base.to_vec();
            for y in 0..panel_size.1 {
                for x in part.0..part.1 {
                    let (sx, sy) = (left + x as i32, top + y as i32);
                    if sx >= 0 && sy >= 0 && (sx as usize) < width && (sy as usize) < height {
                        let (to, from) = ((sy as usize * width + sx as usize) * 4, (y * panel_size.0 + x) * 4);
                        out[to..to + 4].copy_from_slice(&panel[from..from + 4]);
                    }
                }
            }
            out
        };
        let mut names: Vec<(&String, u64)> = labels.as_object().into_iter().flatten().filter_map(|(name, label)| Some((name, label["at"].as_u64()?))).collect();
        names.sort_by_key(|(_, at)| *at);
        let (mut cases, mut hidden_total) = (0, 0);
        for (name, at) in names.iter().filter(|(name, _)| name.ends_with("_0")) {
            while let Some((when, step)) = steps.next_if(|(when, _)| when <= at) {
                replay.play(*when, step);
            }
            let (Some(market), Some((_, shot))) = (replay.market, shots.iter().min_by_key(|(when, _)| when.abs_diff(at + 300))) else {
                continue;
            };
            // Every item of the open lists waiting: a mark on every row recognised.
            for category in replay.marks.categories() {
                replay.marks.waiting(category, replay.marks.showable_of(category));
            }
            let (base, width, height) = strip_pixels(shot);
            let (width, height) = (width as usize, height as usize);
            let at_ = |offset: f32| (offset * market.scale).round() as i32;
            let strip = (market.x + at_(locator::ROW_LEFT) - 2, market.y + at_(locator::LIST_TOP) - 2, at_(84.0) as u32, (at_(locator::LIST_BOTTOM - locator::LIST_TOP) + 5) as u32);
            let edge_strip = (market.x + at_(locator::EDGE_COLUMN) - 1, strip.1, 3u32, strip.3);
            let crop = |pixels: &[u8], (left, top, w, h): (i32, i32, u32, u32)| -> Vec<u8> {
                (0..h as i32).flat_map(|y| { let at = (((top + y) as usize) * width + left as usize) * 4; pixels[at..at + w as usize * 4].to_vec() }).collect()
            };
            let start = Instant::now();
            let mut list = List::new(start);
            let mut clock = start;
            // Each picture as the screen side takes it: the marks worked out at once (`rest`: a
            // beat later, once the list has rested).
            let mut frame = |list: &mut List, pixels: &[u8], marks: &Marks, rest: bool| -> ListMarks {
                let mut rows = rows(&crop(pixels, strip), strip, &market);
                edge(&mut rows, &crop(pixels, edge_strip), edge_strip, &market);
                clock += Duration::from_millis(200);
                list.seen(rows, clock);
                let mut texts = |rows: &[Row]| texts_on(rows, &market, (0, 0, pixels, width as u32, height as u32)).unwrap_or_else(|| vec![None; rows.len()]);
                super::marks(&market, marks, list, None, clock + if rest { SETTLED } else { Duration::ZERO }, &mut texts)
            };
            let before = frame(&mut list, &base, &replay.marks, true);
            if before.marks.is_empty() {
                continue;
            }
            let row_left = market.x + at_(locator::ROW_LEFT);
            // A plain window too, as light as the list's own rows: what lies over the rows'
            // column then runs them together.
            let plain: Vec<u8> = (0..panel_size.0 * panel_size.1).flat_map(|_| [88u8, 61, 58, 255]).collect();
            let windows: Vec<(String, Vec<u8>)> = panels.iter().map(|path| (path.display().to_string(), cut(path))).chain([("a plain window".to_owned(), plain)]).collect();
            for (panel_path, panel) in &windows {
                let panel = panel.clone();
                // Over the rows' left side, then lower down, then over their right side only.
                for (place, part) in [((row_left - 300, market.y + at_(300.0)), (0, panel_size.0)), ((row_left - 300, market.y + at_(locator::LIST_TOP)), (0, panel_size.0)), ((row_left - 300, market.y + at_(520.0)), (0, panel_size.0)), ((row_left + at_(560.0), market.y + at_(240.0)), (0, panel_size.0))] {
                    let covered = lay(&base, width, height, &panel, place, part);
                    let shown = frame(&mut list, &covered, &replay.marks, false);
                    cases += 1;
                    assert!(!shown.moving, "{name}: the list is taken as moving under a window");
                    let (left, top, right, bottom) = (place.0, place.1, place.0 + panel_size.0 as i32, place.1 + panel_size.1 as i32);
                    for mark in &shown.marks {
                        let bar = mark.x < right && mark.x + 5 > left;
                        let gain = mark.x + mark.width - 56 < right && mark.x + mark.width - 12 > left;
                        let rows_under = mark.y < bottom && mark.y + mark.height > top;
                        assert!(!(rows_under && (bar || gain)), "{name}, {panel_path}: a mark at {} drawn over the window {:?}", mark.y, (left, top, right, bottom));
                    }
                    // The rows it leaves wholly in sight keep their marks as they were.
                    for mark in before.marks.iter().filter(|mark| mark.y + mark.height <= top || mark.y >= bottom) {
                        assert!(shown.marks.contains(mark), "{name}, {panel_path}: the mark at {} left though its row is in sight", mark.y);
                    }
                    hidden_total += before.marks.len() - shown.marks.len();
                    // Taken away: every mark back at once.
                    let again = frame(&mut list, &base, &replay.marks, false);
                    assert!(!again.moving && again.marks == before.marks, "{name}: the marks did not all come back at once: {:?} then {:?}", before.marks.iter().map(|mark| (mark.y, mark.items.clone())).collect::<Vec<_>>(), again.marks.iter().map(|mark| (mark.y, mark.items.clone())).collect::<Vec<_>>());
                }
            }
        }
        eprintln!("{cases} windows laid over the list, {hidden_total} marks hidden under them");
        assert!(cases == 0 || hidden_total > 0);
    }

    /// Panels of items opened at the creatures' marketplace (mounts, pets), captured during
    /// the recorded visit (`panels` beside it): their price history button is found beside
    /// the marketplace like any other, wherever their level by level sheets put the rest.
    #[test]
    fn the_history_button_of_a_creature_s_panel_is_found_like_any_other() {
        let Some(folder) = bench_visit().map(|folder| folder.join("panels")) else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(&folder) else {
            return;
        };
        let market = Located { window: locator::GameWindow::Market, x: 790, y: 222, width: 1045, scale: 1.0, title_scale: 1.0, score: 1.0, shown: None };
        for path in entries.flatten().map(|entry| entry.path()) {
            let (pixels, width, height) = strip_pixels(&path);
            let screen = Screen::new(&pixels, width as usize, height as usize, 4);
            let found = locator::history_button(&screen, market.scale);
            eprintln!("{}: {found:?}", path.display());
            assert!(found.is_some_and(|(x, y)| x < market.x && (market.y..market.y + 330).contains(&y)), "{}: {found:?}", path.display());
        }
    }

    /// What a row shows at other sizes of the interface: the rows of captures of the recorded
    /// visit (`scaled` beside it, `<time>-<percent>.png`, made by resizing the captures at full
    /// size), read at each size and set against the same row read at full size. Its print (how
    /// alike it stays), the width of its name brought back to reference size (how far it
    /// moves), and what is named at each size with the font handed out at full size
    /// (`DCP_BENCH_FONT`), against the labels: never wrong.
    #[test]
    fn a_row_read_at_another_size_of_the_interface() {
        let Some(folder) = bench_visit().map(|folder| folder.join("scaled")) else {
            return;
        };
        let Ok(entries) = std::fs::read_dir(&folder) else {
            return;
        };
        let mut by_time: std::collections::BTreeMap<String, Vec<(u32, std::path::PathBuf)>> = Default::default();
        for path in entries.flatten().map(|entry| entry.path()) {
            let name = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or("").to_owned();
            if let Some((time, percent)) = name.split_once('-') {
                by_time.entry(time.to_owned()).or_default().push((percent.parse().unwrap_or(0), path.clone()));
            }
        }
        let read = |path: &Path, scale: f32| -> Vec<Row> {
            let (pixels, width, height) = strip_pixels(path);
            let market = Located { window: locator::GameWindow::Market, x: (790.0 * scale).round() as i32, y: (222.0 * scale).round() as i32, width: (1045.0 * scale).round() as u32, scale, title_scale: scale, score: 1.0, shown: None };
            rows(&pixels, (0, 0, width, height), &market).into_iter().filter(|row| row.read == (0, locator::GRID)).collect()
        };
        let mut likeness_by_size: std::collections::BTreeMap<u32, Vec<f32>> = Default::default();
        // And how alike each row stays to the website's reference print of its icon, for comparison.
        let icons: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder.parent().expect("visit").join("icons.json")).unwrap_or_default()).unwrap_or_default();
        let prints: Vec<Vec<f32>> = icons["icons"].as_object().into_iter().flatten().filter_map(|(_, encoded)| {
            use base64::Engine;
            let bytes = base64::engine::general_purpose::STANDARD.decode(encoded.as_str()?).ok()?;
            Some(normalised(bytes.iter().map(|byte| f32::from(*byte as i8)).collect()))
        }).collect();
        let reference_best = |row: &Row| prints.iter().map(|print| likeness(print, &normalised(row.print.clone()))).fold(f32::MIN, f32::max);
        let mut reference_by_size: std::collections::BTreeMap<u32, Vec<f32>> = Default::default();
        for sizes in by_time.values() {
            for (percent, path) in sizes {
                for row in read(path, *percent as f32 / 100.0).iter().take(4) {
                    reference_by_size.entry(*percent).or_default().push(reference_best(row));
                }
            }
        }
        for (percent, values) in &mut reference_by_size {
            values.sort_by(f32::total_cmp);
            eprintln!("size {percent} %: the website's print, least {:.3}, median {:.3}", values[0], values[values.len() / 2]);
        }
        for sizes in by_time.values() {
            let Some((_, full)) = sizes.iter().find(|(percent, _)| *percent == 100) else {
                continue;
            };
            let at_full = read(full, 1.0);
            for (percent, path) in sizes.iter().filter(|(percent, _)| *percent != 100) {
                let scale = *percent as f32 / 100.0;
                for row in read(path, scale) {
                    // The same row: where the full-size one is, scaled.
                    if let Some(same) = at_full.iter().find(|other| ((other.top as f32 * scale) - row.top as f32).abs() <= 2.0) {
                        likeness_by_size.entry(*percent).or_default().push(likeness(&normalised(row.print.clone()), &normalised(same.print.clone())));
                    }
                }
            }
        }
        for (percent, values) in &mut likeness_by_size {
            values.sort_by(f32::total_cmp);
            let below = values.iter().filter(|value| **value < 0.95).count();
            eprintln!("size {percent} %: {} rows, likeness least {:.3}, median {:.3}, {below} under 0.95", values.len(), values[0], values[values.len() / 2]);
        }
        // The writing, and what is named, size after size: full size first, as a player who
        // goes from one to the other.
        let visit = folder.parent().expect("visit").to_path_buf();
        let labels: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(visit.join("labels.json")).unwrap_or_default()).unwrap_or_default();
        let label_at = |time: u64| -> Vec<(i32, u64)> {
            labels.as_object().into_iter().flatten().map(|(_, label)| label).filter(|label| label["at"].as_u64().is_some_and(|at| at.abs_diff(time) <= 5_000)).min_by_key(|label| label["at"].as_u64().unwrap_or(0).abs_diff(time))
                .map(|label| label["rows"].as_array().into_iter().flatten().filter_map(|row| Some((row[0].as_i64()? as i32, row[1].as_u64()?))).collect()).unwrap_or_default()
        };
        let replay = Replay::new(&visit, 0);
        let mut widths_at_full: HashMap<(String, i32), (f32, u8)> = HashMap::new();
        let mut moved: std::collections::BTreeMap<u32, Vec<f32>> = Default::default();
        let mut named_by_size: std::collections::BTreeMap<u32, (usize, usize, usize)> = Default::default();
        let mut drawn_by_size: std::collections::BTreeMap<u32, Vec<f32>> = Default::default();
        let mut order: Vec<(u32, &String, &std::path::PathBuf)> = by_time.iter().flat_map(|(time, sizes)| sizes.iter().map(move |(percent, path)| (*percent, time, path))).collect();
        order.sort_by_key(|(percent, time, _)| (std::cmp::Reverse(*percent), (*time).clone()));
        // Only some sizes (`DCP_BENCH_SIZES`, as 85,70): a player who only plays at those.
        if let Ok(sizes) = std::env::var("DCP_BENCH_SIZES") {
            let sizes: Vec<u32> = sizes.split(',').filter_map(|size| size.trim().parse().ok()).collect();
            order.retain(|(percent, ..)| sizes.contains(percent));
        }
        for (percent, time, path) in order {
            let scale = percent as f32 / 100.0;
            let (pixels, width, height) = strip_pixels(path);
            let market = Located { window: locator::GameWindow::Market, x: (790.0 * scale).round() as i32, y: (222.0 * scale).round() as i32, width: (1045.0 * scale).round() as u32, scale, title_scale: scale, score: 1.0, shown: None };
            let mut rows = rows(&pixels, (0, 0, width, height), &market);
            rows.sort_by_key(|row| row.top);
            let texts = texts_on(&rows, &market, (0, 0, &pixels, width, height)).unwrap_or_else(|| vec![None; rows.len()]);
            let got = named(&replay.marks, &rows, &texts);
            let truth = label_at(time.parse().unwrap_or(0));
            for ((row, text), got) in rows.iter().zip(&texts).zip(&got) {
                // Where the row's name starts at full size.
                let full_top = (row.top as f32 / scale).round() as i32;
                if let Some(text) = text {
                    let key = (time.clone(), full_top / 20);
                    if percent == 100 {
                        widths_at_full.insert(key, (text.text.name_width, text.text.name_lines));
                    } else if let Some((full, lines)) = widths_at_full.get(&key).or_else(|| widths_at_full.get(&(time.clone(), full_top / 20 + 1))).or_else(|| widths_at_full.get(&(time.clone(), full_top / 20 - 1))) {
                        if *lines == 1 && text.text.name_lines == 1 {
                            moved.entry(percent).or_default().push(text.text.name_width - full);
                        }
                    }
                }
                let Some((_, item)) = truth.iter().find(|(y, _)| (full_top..full_top + 70).contains(y)) else {
                    continue;
                };
                // How alike the row's own name, drawn in the game's font, is to it.
                if let (Some(text), Some((_, name))) = (text.as_ref().filter(|text| text.lines.len() == 1 && text.text.name_lines == 1), replay.marks.name_of(*item)) {
                    if let Some(alike) = crate::writing::drawn_alike(&name, &text.lines[0], scale) {
                        drawn_by_size.entry(percent).or_default().push(alike);
                    }
                }
                let counts = named_by_size.entry(percent).or_default();
                match got {
                    Some(named) if named == item => counts.0 += 1,
                    Some(named) => {
                        counts.1 += 1;
                        let items = replay.marks.could_be(row);
                        eprintln!("  size {percent} %, {time} row {}: {item} named {named}; could be {items:?}, by icon {:?}, by writing {:?}, by letters {:?}, writes {:?}", row.top, replay.marks.tell_by_icon(&items, row), text.as_ref().and_then(|text| replay.marks.tell_by_writing(&items, text)), text.as_ref().and_then(|text| replay.marks.tell_by_letters(&items, text)), text.as_ref().map(|text| &text.text));
                    }
                    None => counts.2 += 1,
                }
            }
        }
        for (percent, gaps) in &mut moved {
            gaps.sort_by(f32::total_cmp);
            let mean = gaps.iter().sum::<f32>() / gaps.len() as f32;
            let within = |limit: f32| gaps.iter().filter(|gap| gap.abs() <= limit).count();
            eprintln!("size {percent} %: {} names on one line, width at reference size moved by {:.2} px on average, from {:.2} to {:.2}; {} within 1.5 px, {} within 2.5 px", gaps.len(), mean, gaps[0], gaps[gaps.len() - 1], within(1.5), within(2.5));
        }
        for (percent, values) in &mut drawn_by_size {
            values.sort_by(f32::total_cmp);
            eprintln!("size {percent} %: own name drawn in the game's font, {} rows, least {:.3}, a tenth under {:.3}, median {:.3}", values.len(), values[0], values[values.len() / 10], values[values.len() / 2]);
        }
        for (percent, (right, wrong, unnamed)) in &named_by_size {
            eprintln!("size {percent} %: {right} named right, {wrong} wrong, {unnamed} not named");
        }
        assert!(named_by_size.values().all(|(_, wrong, _)| *wrong == 0), "rows named wrong at another size");
    }
}
