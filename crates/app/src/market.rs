//! What the game says at the marketplace, as it reaches the marks of the overlay and the
//! questions to the price service.
//!
//! Kept apart from the reading of the game so that a recording goes through exactly the same
//! path as the game itself (see the tests: `DCP_BENCH_TRACES`).

use protocol::Recognised;
use serde::Serialize;

use crate::contribute::Session;
use crate::marks::Marks;
use crate::service::Lookup;

/// The item the player has open at the marketplace, as the game server just described it.
#[derive(Debug, Clone, Serialize)]
pub struct OpenItem {
    pub item: u64,
    /// Each offer as (identifier of that very item, price for one).
    pub offers: Vec<(u64, u64)>,
    /// Lowest price for one unit, when anything is on sale by the unit.
    pub cheapest: Option<u64>,
    /// When nothing sells by the unit: the smallest lot on sale, as (how many, price).
    pub lot: Option<(u32, u64)>,
    /// The game gave one line with the best price of each lot size, as it does for what
    /// stacks: that is not a count of listings.
    pub summary: bool,
}

pub fn open_item(found: &Recognised) -> Option<OpenItem> {
    let told = found.content.get("offers")?.list();
    // Prices by lot size: 1, 10, 100, 1000.
    let sizes = |offer: &protocol::Value| -> Vec<(u32, u64)> {
        let prices = offer.get("prices").map(protocol::Value::list).unwrap_or_default();
        prices.iter().zip([1u32, 10, 100, 1000]).filter_map(|(price, size)| Some((size, price.number().filter(|price| *price > 0)?))).collect()
    };
    let priced: Vec<Vec<(u32, u64)>> = told.iter().map(sizes).collect();
    let summary = priced.len() == 1 && (priced[0].len() > 1 || priced[0].first().is_some_and(|(size, _)| *size > 1));
    let lot = priced.iter().filter_map(|sizes| sizes.first().copied()).filter(|(size, _)| *size > 1).min();
    let offers: Vec<(u64, u64)> = told
        .iter()
        .filter_map(|offer| Some((offer.get("offer").and_then(protocol::Value::number).unwrap_or(0), offer.get("prices")?.list().first()?.number()?)))
        .filter(|(_, price)| *price > 0)
        .collect();
    let cheapest = offers.iter().map(|(_, price)| *price).min();
    Some(OpenItem { item: found.reference?, lot: lot.filter(|_| cheapest.is_none()), summary, offers, cheapest })
}

/// The most items the service takes in one question about a list.
const WAITING_AT_MOST: usize = 5000;

/// The kind of window the game names when one closes, for the marketplace, a workshop, the
/// bank or a trade: only one of them is ever open at a time. The game words that like a list
/// of the category of that number with nothing in it, without having asked for it.
const EXCHANGE: u64 = 11;

/// Takes in a message of the marketplace: what the overlay marks follows, and the questions
/// the service is to be asked are returned. `session` has already observed the message, and
/// `observed` is what it made of it; `server` is the game server, when known.
pub fn heard(found: &Recognised, session: &Session, observed: Option<(&str, u64)>, server: Option<u32>, marks: &Marks) -> Vec<Lookup> {
    let mut asked = Vec::new();
    match found.name.as_str() {
        // The marketplace has closed (or another window of its kind): none of its lists is
        // shown any more, whatever the game asked to follow before.
        "category_items" if found.reference == Some(EXCHANGE) && found.content.get("items").is_none() && !session.just_opened(EXCHANGE) => marks.forget(),
        // The game was sent a list of items, beside the others or alone: which of them need a
        // look? It stays among what the marketplace can show until it closes, whatever the game
        // follows: a search still shows the rows of a category the game has stopped following.
        "category_items" => {
            let category = found.reference.unwrap_or(0);
            let sent = found.content.get("items").is_some_and(|items| !items.list().is_empty());
            if let (true, true, Some(server)) = (sent, session.just_asked(category), server) {
                let items: Vec<u64> = found.content.get("items").map(protocol::Value::list).unwrap_or_default().iter().filter_map(protocol::Value::number).collect();
                marks.opened(category, items);
                // Asked about every item the list can show, not only those on sale: the game
                // lists the others too, and their price is wanted as well.
                let mut items = marks.showable_of(category);
                items.truncate(WAITING_AT_MOST);
                asked.push(Lookup::Waiting { server, category, items });
            }
        }
        // What the game holds an average price for, told when the character comes in.
        "average_prices" => {
            let priced = found.content.get("prices").map(protocol::Value::list).unwrap_or_default();
            marks.learn_averages(priced.iter().filter(|entry| entry.get("price").and_then(protocol::Value::number).unwrap_or(0) > 0).filter_map(|entry| entry.get("item").and_then(protocol::Value::number)));
        }
        "sales_history" => {
            if let Some(item) = found.reference {
                marks.history_read(item);
            }
        }
        "item_offers" => {
            if let Some(item) = open_item(found) {
                // The same message, empty, also says that a panel was closed: only the one
                // that answers the player's request is an item being opened.
                if observed.is_some() {
                    marks.looked_at(item.item);
                    marks.item_opened(item.item);
                    if let Some(server) = server {
                        asked.push(Lookup::History { server, item: item.item });
                    }
                } else {
                    marks.item_closed(item.item);
                }
                // Prices only mean something on the server they were read on.
                if let Some(server) = server {
                    asked.push(Lookup::Worth { server, item: item.item });
                }
            }
        }
        _ => {}
    }
    asked
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::{Definitions, Direction, BUNDLED};
    use reader::wire::typed_payload;

    fn varint(mut value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            if value == 0 {
                out.push(byte);
                return out;
            }
            out.push(byte | 0x80);
        }
    }

    fn number(field: u64, value: u64) -> Vec<u8> {
        [varint(field << 3), varint(value)].concat()
    }

    fn bytes(field: u64, content: &[u8]) -> Vec<u8> {
        [varint(field << 3 | 2), varint(content.len() as u64), content.to_vec()].concat()
    }

    /// The offers of item 2438 as the game words them, each given by its prices by lot size.
    fn offers(entries: &[&[u64]]) -> OpenItem {
        let definitions = Definitions::parse(BUNDLED).expect("bundled definitions are valid");
        let told: Vec<u8> = entries
            .iter()
            .enumerate()
            .flat_map(|(at, prices)| bytes(2, &[number(1, 9000 + at as u64), bytes(2, &prices.iter().flat_map(|price| varint(*price)).collect::<Vec<_>>()), number(5, 2438)].concat()))
            .collect();
        let found = definitions.recognise(Direction::In, &[number(1, 16), told, number(3, 2438)].concat()).expect("offers");
        open_item(&found).expect("open item")
    }

    #[test]
    fn the_bar_says_the_cheapest_unit_and_counts_listings_of_single_items() {
        let open = offers(&[&[125_000, 0, 0, 0], &[98_000, 0, 0, 0]]);
        assert_eq!((open.cheapest, open.lot, open.summary, open.offers.len()), (Some(98_000), None, false, 2));
        let one = offers(&[&[125_000, 0, 0, 0]]);
        assert_eq!((one.cheapest, one.summary, one.offers.len()), (Some(125_000), false, 1));
    }

    #[test]
    fn what_stacks_is_not_counted_as_one_listing_nor_said_absent_when_sold_by_lots_only() {
        // One line with the best price of each lot size: not a count of listings.
        let stacked = offers(&[&[120, 1_100, 10_500, 0]]);
        assert_eq!((stacked.cheapest, stacked.lot, stacked.summary), (Some(120), None, true));
        // Nothing by the unit: the smallest lot is said, not "nothing on sale".
        let lots = offers(&[&[0, 1_100, 10_500, 0]]);
        assert_eq!((lots.cheapest, lots.lot, lots.summary), (None, Some((10, 1_100)), true));
        let none = offers(&[]);
        assert_eq!((none.cheapest, none.lot, none.summary), (None, None, false));
    }

    /// What the game asked for and was answered, as the game words it.
    fn follow(target: u64, on: bool) -> Vec<u8> {
        [number(1, target), if on { number(2, 1) } else { Vec::new() }].concat()
    }

    fn list(category: u64, items: &[u64]) -> Vec<u8> {
        [number(1, category), bytes(2, &items.iter().flat_map(|item| varint(*item)).collect::<Vec<_>>())].concat()
    }

    /// Plays messages through the same path as the game's, the service saying that every item
    /// it is asked about is waiting. Returns the questions asked.
    fn play(marks: &Marks, messages: &[(Direction, Vec<u8>)]) -> Vec<Lookup> {
        let definitions = Definitions::parse(BUNDLED).expect("bundled definitions are valid");
        let mut session = Session::default();
        let mut asked = Vec::new();
        for (direction, body) in messages {
            let found = definitions.recognise(*direction, body).expect("recognised");
            let observed = session.observe(&found);
            for lookup in heard(&found, &session, observed, Some(290), marks) {
                if let Lookup::Waiting { category, items, .. } = &lookup {
                    marks.waiting(*category, items.clone());
                }
                asked.push(lookup);
            }
        }
        asked
    }

    #[test]
    fn every_list_sent_stays_among_what_can_be_shown_until_the_marketplace_closes() {
        let marks = Marks::default();
        let asked = play(
            &marks,
            &[
                (Direction::Out, follow(1, true)),
                (Direction::Out, follow(11, true)),
                (Direction::In, list(1, &[100, 101])),
                (Direction::In, list(11, &[110])),
            ],
        );
        assert_eq!(marks.categories(), vec![1, 11]);
        let questions: Vec<(u64, Vec<u64>)> = asked.iter().filter_map(|lookup| if let Lookup::Waiting { category, items, .. } = lookup { Some((*category, items.clone())) } else { None }).collect();
        assert_eq!(questions, vec![(1, vec![100, 101]), (11, vec![110])]);
        // The game stops following one: a search may still show its rows (as recorded on
        // 2026-12-16, "mousse" across every category), so it stays.
        play(&marks, &[(Direction::Out, follow(11, false))]);
        assert_eq!(marks.categories(), vec![1, 11]);
        // The marketplace closes: nothing is shown any more, and the next marketplace starts
        // from its own lists.
        play(&marks, &[(Direction::In, number(1, EXCHANGE))]);
        assert!(marks.categories().is_empty());
        play(&marks, &[(Direction::Out, follow(78, true)), (Direction::In, list(78, &[1_545]))]);
        assert_eq!(marks.categories(), vec![78]);
    }

    #[test]
    fn the_boots_asked_for_and_sold_by_nobody_do_not_close_the_marketplace() {
        // Category 11 asked for on purpose: an answer without items is about that list.
        let marks = Marks::default();
        play(&marks, &[(Direction::Out, follow(1, true)), (Direction::In, list(1, &[100]))]);
        let definitions = Definitions::parse(BUNDLED).expect("bundled definitions are valid");
        let mut session = Session::default();
        for (direction, body) in [(Direction::Out, follow(EXCHANGE, true)), (Direction::In, number(1, EXCHANGE))] {
            let found = definitions.recognise(direction, &body).expect("recognised");
            let observed = session.observe(&found);
            heard(&found, &session, observed, Some(290), &marks);
        }
        assert_eq!(marks.categories(), vec![1]);
    }

    #[test]
    fn a_list_asked_and_let_go_at_once_is_still_among_what_can_be_shown() {
        // As recorded on 2026-12-09: the game asks for two categories and stops following
        // both in the same instant, then the server sends both lists all the same. The game
        // has them: its rows may show them.
        let marks = Marks::default();
        let asked = play(
            &marks,
            &[
                (Direction::Out, follow(211, true)),
                (Direction::Out, follow(78, true)),
                (Direction::Out, follow(78, false)),
                (Direction::Out, follow(211, false)),
                (Direction::In, list(211, &[20_608, 20_609])),
                (Direction::In, list(78, &[1_545])),
            ],
        );
        assert_eq!((marks.categories(), asked.len()), (vec![211, 78], 2));
        // A list nobody asked about (another message worded the same way) is not taken.
        play(&marks, &[(Direction::In, list(5, &[16, 923_953_266_978]))]);
        assert_eq!(marks.categories(), vec![211, 78]);
    }

    /// Recordings of the game (`trace.jsonl`, as written in study mode) hold what a player
    /// does, so they are never committed. Point `DCP_BENCH_TRACES` at a folder of them to play
    /// each through the marketplace's path. After every message, the lists open must be every
    /// one the game was sent since the marketplace last closed,
    /// and every item they can show must be marked as waiting when the service says so.
    /// Without it this passes without checking anything.
    #[test]
    fn recorded_visits_to_the_marketplace_keep_every_list_shown() {
        use std::collections::{BTreeSet, HashSet};
        let Some(folder) = std::env::var_os("DCP_BENCH_TRACES") else {
            return;
        };
        let definitions = Definitions::parse(BUNDLED).expect("bundled definitions are valid");
        let mut files: Vec<_> = std::fs::read_dir(&folder).expect("traces folder").map(|entry| entry.expect("entry").path()).filter(|path| path.extension().is_some_and(|e| e == "jsonl")).collect();
        files.sort();
        assert!(!files.is_empty(), "no recording in the folder");
        for file in files {
            let marks = Marks::default();
            let mut session = Session::default();
            // What the game shows, worked out from the messages alone: the categories it was
            // sent a list for and has not let go of, and the item whose panel is open.
            let (mut shown, mut panel): (BTreeSet<u64>, Option<u64>) = (BTreeSet::new(), None);
            // Items the player opened: read, so not waiting any more.
            let mut looked = HashSet::new();
            let mut shown_at_most = 0;
            for (at, line) in std::fs::read_to_string(&file).expect("recording").lines().enumerate() {
                let entry: serde_json::Value = serde_json::from_str(line).expect("recording line");
                let raw = entry["raw"].as_str().expect("raw");
                let frame: Vec<u8> = (0..raw.len() / 2).map(|at| u8::from_str_radix(&raw[2 * at..2 * at + 2], 16).expect("hex")).collect();
                let Some((_, body)) = typed_payload(&frame) else {
                    continue;
                };
                let direction = if entry["in"].as_bool() == Some(true) { Direction::In } else { Direction::Out };
                let Some(found) = definitions.recognise(direction, body) else {
                    continue;
                };
                let observed = session.observe(&found);
                let reference = found.reference.unwrap_or(0);
                match (found.name.as_str(), observed) {
                    ("category_items", _) if found.content.get("items").is_some_and(|items| !items.list().is_empty()) && session.just_asked(reference) => {
                        shown.insert(reference);
                    }
                    ("category_items", None) if reference == EXCHANGE && found.content.get("items").is_none() && !session.just_opened(EXCHANGE) => {
                        (shown, panel) = (BTreeSet::new(), None);
                    }
                    ("item_offers", Some(_)) => {
                        looked.insert(reference);
                        panel = Some(reference);
                    }
                    ("item_offers", None) if panel == Some(reference) => panel = None,
                    _ => {}
                }
                for lookup in heard(&found, &session, observed, Some(290), &marks) {
                    if let Lookup::Waiting { category, items, .. } = lookup {
                        marks.waiting(category, items);
                    }
                }
                let open: BTreeSet<u64> = marks.categories().into_iter().collect();
                assert_eq!(open, shown, "{}, line {}: the lists open are not those the game shows", file.display(), at + 1);
                shown_at_most = shown_at_most.max(open.len());
                for category in &open {
                    let items = marks.showable_of(*category);
                    assert!(items.iter().filter(|item| !looked.contains(*item)).all(|item| marks.is_waiting(*item)), "{}, line {}: the list of category {category} is not marked", file.display(), at + 1);
                }
            }
            eprintln!("{}: at most {shown_at_most} lists shown at once", file.display());
        }
    }
}
