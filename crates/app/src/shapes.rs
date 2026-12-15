//! A fight recognised by the shape of its messages, when the game has just been updated.
//!
//! At each update of the game the type names of its messages change, and the site only learns
//! the new ones from fights it is sent. Until then a fight is recognised here by the shape of
//! the message that opens it and of the one that closes it, whatever their names, and so are
//! the two messages of a change of map. Between the opening and the closing, every message the
//! game receives is held; what leaves of it is decided by `sendable`, and is only what the game
//! says during fights alone:
//!
//! - the opening and the closing message;
//! - the messages of a type never heard outside a fight since the application started, that
//!   carry no text with a space in it (what is written in a chat always has one somewhere);
//! - the movements and the placements of the fighters, which the game also sends outside fights:
//!   only those made of numbers alone that name a fighter;
//! - nothing of the last messages before the closing whose type is not met earlier in the fight:
//!   that is where the game says what the player won and gained.
//!
//! Nothing leaves before enough has been heard outside fights to know what the game says there
//! (`HEARD_FIRST` messages since the application started).

use std::collections::HashSet;

use reader::wire::{self, Value};

/// Messages heard outside fights since the application started before a fight recognised by
/// its shape may leave.
pub const HEARD_FIRST: u64 = 300;
/// Type names remembered as heard outside fights, at most.
pub const OUTSIDE_AT_MOST: usize = 5_000;

/// The fields of a message, or `None` when it is not one.
fn read(body: &[u8]) -> Option<Vec<(u64, Value<'_>)>> {
    wire::fields(body).filter(|fields| !fields.is_empty())
}

fn numbers(field: &[(u64, Value<'_>)], number: u64) -> Vec<u64> {
    field.iter().filter(|(at, _)| *at == number).filter_map(|(_, value)| if let Value::Varint(value) = value { Some(*value) } else { None }).collect()
}

/// The one number of a field present once, as a number.
fn number(field: &[(u64, Value<'_>)], at: u64) -> Option<u64> {
    let found: Vec<&Value> = field.iter().filter(|(number, _)| *number == at).map(|(_, value)| value).collect();
    match found.as_slice() {
        [Value::Varint(value)] => Some(*value),
        _ => None,
    }
}

/// A list of numbers written as one block.
fn packed(bytes: &[u8]) -> Option<Vec<u64>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let (value, next) = wire::varint(bytes, at)?;
        out.push(value);
        at = next;
    }
    Some(out)
}

/// The number the game gives a fighter: a character's is large, a monster's is negative.
fn fighter(value: u64) -> bool {
    value >= 1 << 32
}

/// The message that opens a fight: the monsters (a list of numbers), whether one is a boss, the
/// player's fighter and its team, the kind of fight and its number on the map. Nothing else.
pub fn is_start(body: &[u8]) -> bool {
    let Some(found) = read(body) else {
        return false;
    };
    let mut seen = HashSet::new();
    for (at, value) in &found {
        let fits = match (at, value) {
            (1, Value::Bytes(list)) => !list.is_empty() && packed(list).is_some(),
            (2..=6, Value::Varint(_)) => true,
            _ => false,
        };
        if !fits || !seen.insert(*at) {
            return false;
        }
    }
    let kind = number(&found, 5);
    let serial = number(&found, 6);
    kind.is_some_and(|kind| kind <= 100)
        && serial.is_some_and(|serial| serial > 0 && serial < 1 << 31)
        && number(&found, 2).unwrap_or(0) <= 1
        && seen.contains(&3) == seen.contains(&4)
}

/// The message that closes a fight: a result for each fighter, with its number, and how long
/// the game server counted for the fight, in milliseconds.
pub fn is_end(body: &[u8]) -> bool {
    let Some(found) = read(body) else {
        return false;
    };
    let mut results = 0;
    let mut seen = HashSet::new();
    for (at, value) in &found {
        match (at, value) {
            (3, Value::Bytes(_)) => {}
            (4, Value::Bytes(result)) => {
                let who = read(result).and_then(|result| {
                    result.iter().find_map(|(at, value)| match (at, value) {
                        (4, Value::Bytes(who)) => read(who).and_then(|who| number(&who, 5)),
                        _ => None,
                    })
                });
                if who.is_none() {
                    return false;
                }
                results += 1;
            }
            (1 | 2 | 5 | 6 | 7, Value::Varint(_)) if seen.insert(*at) => {}
            _ => return false,
        }
    }
    results > 0 && number(&found, 6).is_some_and(|length| length > 0 && length < 86_400_000)
}

/// The clock of the game server: a time zone and the time in milliseconds, close to this
/// machine's (`at`, in milliseconds).
pub fn is_clock(body: &[u8], at: u64) -> bool {
    let Some(found) = read(body) else {
        return false;
    };
    let mut seen = HashSet::new();
    found.iter().all(|(number, value)| matches!(value, Value::Varint(_)) && (*number == 1 || *number == 2) && seen.insert(*number))
        && number(&found, 2).is_some_and(|stamp| stamp.abs_diff(at) < 2 * 86_400_000)
}

/// The arrival on a map: its number, alone.
pub fn is_place(body: &[u8]) -> bool {
    read(body).is_some_and(|found| found.len() == 1 && number(&found, 1).is_some())
}

/// Whether a list of fields holds text with a space in it, at any depth.
fn spaced(body: &[u8], depth: u8) -> bool {
    let Some(found) = wire::fields(body) else {
        return false;
    };
    found.iter().any(|(_, value)| match value {
        Value::Bytes(bytes) if !bytes.is_empty() => {
            std::str::from_utf8(bytes).is_ok_and(|text| text.chars().count() >= 3 && text.contains(' ') && !text.chars().any(char::is_control)) || (depth < 4 && spaced(bytes, depth + 1))
        }
        _ => false,
    })
}

/// A movement: a fighter's number and a list of cells, and other numbers. Nothing else.
fn movement(body: &[u8]) -> bool {
    let Some(found) = read(body) else {
        return false;
    };
    let lists: Vec<&[u8]> = found.iter().filter_map(|(_, value)| if let Value::Bytes(bytes) = value { Some(*bytes) } else { None }).collect();
    found.len() <= 8
        && found.iter().all(|(_, value)| matches!(value, Value::Varint(_) | Value::Bytes(_)))
        && lists.len() == 1
        && packed(lists[0]).is_some_and(|cells| !cells.is_empty() && cells.iter().all(|cell| *cell < 2000))
        && found.iter().any(|(_, value)| matches!(value, Value::Varint(value) if fighter(*value)))
}

/// The placement of fighters: one field, each entry made of numbers alone, naming a fighter.
fn placement(body: &[u8]) -> bool {
    let Some(found) = read(body) else {
        return false;
    };
    found.iter().all(|(at, value)| {
        *at == found[0].0
            && matches!(value, Value::Bytes(entry) if read(entry).is_some_and(|entry| entry.iter().all(|(_, value)| matches!(value, Value::Varint(_))) && entry.iter().any(|(at, _)| numbers(&entry, *at).iter().any(|value| fighter(*value)))))
    })
}

/// One message held, as `sendable` sees it: its type name and its body.
pub trait Held {
    fn kind(&self) -> &str;
    fn body(&self) -> &[u8];
}

/// Which of the messages of one fight, from its opening to its closing, may leave: see the
/// head of this file. `outside` holds the type names heard outside fights.
pub fn sendable<T: Held>(fight: &[T], outside: &HashSet<String>) -> Vec<bool> {
    let last = fight.len().saturating_sub(1);
    // The last messages before the closing whose type is not met earlier in the fight.
    let mut tail = last;
    while tail > 1 && !fight[1..tail - 1].iter().any(|frame| frame.kind() == fight[tail - 1].kind()) {
        tail -= 1;
    }
    fight
        .iter()
        .enumerate()
        .map(|(at, frame)| {
            at == 0
                || at == last
                || (at < tail && ((!outside.contains(frame.kind()) && !spaced(frame.body(), 0)) || movement(frame.body()) || placement(frame.body())))
        })
        .collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn varint(mut value: u64) -> Vec<u8> {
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

    pub fn number(at: u64, value: u64) -> Vec<u8> {
        [varint(at << 3), varint(value)].concat()
    }

    pub fn chunk(at: u64, body: &[u8]) -> Vec<u8> {
        [varint(at << 3 | 2), varint(body.len() as u64), body.to_vec()].concat()
    }

    pub const ME: u64 = 923_000_000_000;
    pub const MONSTER: u64 = u64::MAX - 2;

    /// The opening of a fight against two monsters, as the game shapes it.
    pub fn start() -> Vec<u8> {
        [chunk(1, &[0xd7, 0x02, 0xd8, 0x02]), number(3, ME), number(4, u64::MAX - 19_999), number(5, 4), number(6, 177)].concat()
    }

    /// The closing: one result per fighter, and the length of the fight.
    pub fn end() -> Vec<u8> {
        let result = |who: u64| chunk(4, &[number(3, 2), chunk(4, &[number(2, 1), number(5, who)].concat())].concat());
        [number(2, u64::MAX), result(ME), result(MONSTER), number(6, 15_041)].concat()
    }

    struct Frame(&'static str, Vec<u8>);

    impl Held for Frame {
        fn kind(&self) -> &str {
            self.0
        }
        fn body(&self) -> &[u8] {
            &self.1
        }
    }

    #[test]
    fn the_opening_and_the_closing_of_a_fight_are_known_by_their_shape() {
        assert!(is_start(&start()) && is_end(&end()));
        // A kolizeum opens with its kind and number alone.
        assert!(is_start(&[number(5, 7), number(6, 11_165)].concat()));
        assert!(!is_start(&end()) && !is_end(&start()));
        // Close shapes that are not: a field twice, a text, a length beyond a day, no result.
        assert!(!is_start(&[start(), number(6, 2)].concat()));
        assert!(!is_start(&[number(5, 4), number(6, 1), chunk(7, b"Bonjour")].concat()));
        assert!(!is_end(&[number(2, 1), number(6, 90_000_000), chunk(4, &chunk(4, &number(5, ME)))].concat()));
        assert!(!is_end(&number(6, 15_041)));
        assert!(!is_start(&[]) && !is_end(&[0xff]));
    }

    #[test]
    fn a_change_of_map_is_known_by_the_clock_that_follows_it() {
        let now = 1_797_000_000_000;
        assert!(is_clock(&[number(1, 60), number(2, now + 5_000)].concat(), now));
        assert!(!is_clock(&[number(1, 60), number(2, now - 3 * 86_400_000)].concat(), now));
        assert!(!is_clock(&[number(1, 60), number(2, now), number(3, 1)].concat(), now));
        assert!(is_place(&number(1, 190_449_670)) && !is_place(&[number(1, 5), number(2, 6)].concat()));
    }

    #[test]
    fn only_what_the_game_says_during_fights_alone_may_leave() {
        let outside: HashSet<String> = ["chat", "walk", "sets", "kamas"].iter().map(|name| (*name).to_owned()).collect();
        let fight = vec![
            Frame("open", start()),
            Frame("hit", [number(9, ME), number(38, 300)].concat()),
            // The game's chat, heard outside fights too, and a first text of a type never heard outside.
            Frame("chat", [number(1, 0), chunk(2, b"on y va ?"), chunk(4, b"Kyuhei"), number(5, ME)].concat()),
            Frame("whisper", [chunk(2, b"tu viens apres"), chunk(4, b"Kyuhei")].concat()),
            // A movement and a placement, heard outside fights too, then the same shapes about nobody.
            Frame("walk", [number(3, ME), chunk(6, &[0x83, 0x01, 0x75])].concat()),
            Frame("sets", chunk(1, &[number(3, MONSTER), number(4, 300)].concat())),
            Frame("walk", [number(3, 12), chunk(6, &[0x83, 0x01])].concat()),
            Frame("sets", chunk(1, &[number(3, 4), number(4, 300)].concat())),
            Frame("hit", [number(9, MONSTER), number(38, 300)].concat()),
            // What the player won, just before the closing.
            Frame("gain", number(1, 5_000)),
            Frame("kamas", number(1, 1_469_000)),
            Frame("close", end()),
        ];
        let kept: Vec<&str> = fight.iter().zip(sendable(&fight, &outside)).filter(|(_, kept)| *kept).map(|(frame, _)| frame.0).collect();
        assert_eq!(kept, vec!["open", "hit", "walk", "sets", "hit", "close"]);
    }
}
