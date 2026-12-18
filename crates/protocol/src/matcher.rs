//! Matching a message body against the definitions.

use std::collections::BTreeMap;

use reader::wire::{fields, varint, Value as Field};

use crate::definitions::{Definitions, Direction, FieldRule, MessageRule, Shape, Text, Wire};

/// What a definition keeps of a message.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Number(u64),
    Text(String),
    Bytes(Vec<u8>),
    List(Vec<Value>),
    Record(BTreeMap<String, Value>),
}

/// A message a definition matched.
#[derive(Debug, Clone, PartialEq)]
pub struct Recognised {
    /// Name of the definition.
    pub name: String,
    /// What the message is about (an item, a category…), when the definition says so.
    pub reference: Option<u64>,
    pub content: Value,
}

impl Value {
    /// The named member of a record.
    pub fn get(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Record(members) => members.get(name),
            _ => None,
        }
    }

    pub fn number(&self) -> Option<u64> {
        match self {
            Value::Number(value) => Some(*value),
            _ => None,
        }
    }

    /// The value of a 32-bit field read as a decimal number.
    pub fn float(&self) -> Option<f32> {
        match self {
            Value::Bytes(bytes) => Some(f32::from_le_bytes(bytes.as_slice().try_into().ok()?)),
            _ => None,
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            Value::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn list(&self) -> &[Value] {
        match self {
            Value::List(items) => items,
            _ => &[],
        }
    }

    /// Every number kept under `name`, at any depth.
    fn collect(&self, name: &str, out: &mut Vec<u64>) {
        match self {
            Value::Record(members) => {
                for (key, value) in members {
                    match value {
                        Value::Number(number) if key == name => out.push(*number),
                        Value::List(items) if key == name => out.extend(items.iter().filter_map(Value::number)),
                        other => other.collect(name, out),
                    }
                }
            }
            Value::List(items) => items.iter().for_each(|item| item.collect(name, out)),
            _ => {}
        }
    }
}

impl Definitions {
    /// The first definition the body of a typed message matches, in the order of the file.
    pub fn recognise(&self, direction: Direction, body: &[u8]) -> Option<Recognised> {
        self.find(true, direction, body)
    }

    /// The first definition a frame without a typed envelope matches: those are the messages
    /// exchanged with the connection server.
    pub fn recognise_frame(&self, direction: Direction, frame: &[u8]) -> Option<Recognised> {
        self.find(false, direction, frame)
    }

    fn find(&self, envelope: bool, direction: Direction, body: &[u8]) -> Option<Recognised> {
        self.matching(envelope, direction, body).map(|(_, found)| found)
    }

    /// The first rule the bytes match, with what it keeps of them.
    fn matching(&self, envelope: bool, direction: Direction, body: &[u8]) -> Option<(&MessageRule, Recognised)> {
        let applies = |rule: &&MessageRule| rule.envelope == envelope && rule.direction == direction && body.len() >= rule.min_bytes;
        self.messages.iter().filter(applies).find_map(|rule| {
            let content = self.read(self.resolve(&rule.shape)?, body)?;
            let reference = match &rule.reference {
                None => None,
                Some(name) => {
                    let mut values = Vec::new();
                    content.collect(name, &mut values);
                    let first = *values.first()?;
                    if values.iter().any(|value| *value != first) {
                        return None;
                    }
                    Some(first)
                }
            };
            Some((rule, Recognised { name: rule.name.clone(), reference, content }))
        })
    }

    /// The body of a typed message with nothing left in it but the fields its definition
    /// names, at every depth: what the definitions do not describe is dropped, whatever it
    /// holds, and so is what they describe without a name, which only serves to tell the
    /// message from another, and what they mark as kept for this machine alone. A field they
    /// keep only beside some values of another (`only_with`) is dropped beside any other value.
    /// This is what may leave the machine. The game puts more in some messages than is
    /// described (an item's line can carry text, such as the name of whoever crafted it); a
    /// field only travels once the definitions file names it.
    ///
    /// `None` when no definition matches. Nothing is computed: what comes out is the game's
    /// own bytes for the fields kept, in the game's order.
    pub fn described(&self, direction: Direction, body: &[u8]) -> Option<Vec<u8>> {
        let (rule, _) = self.matching(true, direction, body)?;
        self.rewrite(self.resolve(&rule.shape)?, body)
    }

    fn rewrite(&self, shape: &Shape, body: &[u8]) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(body.len());
        let parsed = fields(body)?;
        for (number, field) in parsed.iter().cloned() {
            let Some(rule) = shape.fields.get(number.to_string().as_str()).filter(|rule| rule.name.is_some() && !rule.local && applies(rule, &parsed)) else {
                continue;
            };
            match field {
                Field::Varint(value) => {
                    put_varint(&mut out, number << 3);
                    put_varint(&mut out, value);
                }
                Field::Fixed(bytes) => {
                    put_varint(&mut out, number << 3 | if bytes.len() == 8 { 1 } else { 5 });
                    out.extend_from_slice(bytes);
                }
                Field::Bytes(bytes) => {
                    let inner = match &rule.message {
                        Some(inner) => self.rewrite(self.resolve(inner)?, bytes)?,
                        None => bytes.to_vec(),
                    };
                    put_varint(&mut out, number << 3 | 2);
                    put_varint(&mut out, inner.len() as u64);
                    out.extend_from_slice(&inner);
                }
            }
        }
        Some(out)
    }

    fn read(&self, shape: &Shape, body: &[u8]) -> Option<Value> {
        let parsed = fields(body)?;
        if parsed.len() < shape.min_fields {
            return None;
        }
        let mut kept: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for (number, field) in &parsed {
            let Some((key, rule)) = shape.fields.get_key_value(number.to_string().as_str()).filter(|(_, rule)| applies(rule, &parsed)) else {
                if shape.closed {
                    return None;
                }
                continue;
            };
            let value = self.read_field(rule, field)?;
            *counts.entry(key.as_str()).or_default() += 1;
            if let Some(name) = &rule.name {
                kept.entry(name.as_str()).or_default().push(value);
            }
        }
        let mut record = BTreeMap::new();
        for (key, rule) in &shape.fields {
            let count = counts.get(key.as_str()).copied().unwrap_or(0);
            if count < rule.min || rule.max.is_some_and(|max| count > max) {
                return None;
            }
            let Some(name) = &rule.name else {
                continue;
            };
            let mut values = kept.remove(name.as_str()).unwrap_or_default();
            if rule.max == Some(1) {
                if let Some(value) = values.pop() {
                    record.insert(name.clone(), value);
                }
            } else {
                record.insert(name.clone(), Value::List(values));
            }
        }
        Some(Value::Record(record))
    }

    fn read_field(&self, rule: &FieldRule, field: &Field<'_>) -> Option<Value> {
        match (rule.wire, field) {
            (Wire::Varint, Field::Varint(value)) => {
                (rule.equals.is_none() || rule.equals == Some(*value)).then_some(Value::Number(*value))
            }
            (Wire::Fixed32, Field::Fixed(bytes)) if bytes.len() == 4 => Some(Value::Bytes(bytes.to_vec())),
            (Wire::Fixed64, Field::Fixed(bytes)) if bytes.len() == 8 => Some(Value::Bytes(bytes.to_vec())),
            (Wire::Bytes, Field::Bytes(bytes)) => {
                if let Some(inner) = &rule.message {
                    self.read(self.resolve(inner)?, bytes)
                } else if let Some(packed) = &rule.packed {
                    let mut numbers = Vec::new();
                    let mut at = 0;
                    while at < bytes.len() {
                        let (number, next) = varint(bytes, at)?;
                        numbers.push(Value::Number(number));
                        at = next;
                    }
                    (numbers.len() >= packed.min && packed.max.map_or(true, |max| numbers.len() <= max)).then_some(Value::List(numbers))
                } else if let Some(form) = rule.text {
                    let text = std::str::from_utf8(bytes).ok().filter(|text| text.is_ascii())?;
                    let raw = text.as_bytes();
                    match form {
                        Text::Timestamp => (raw.len() >= 19 && raw[4] == b'-' && raw[10] == b'T').then(|| Value::Text(text[..19].to_owned())),
                        Text::Digits => (!raw.is_empty() && raw.len() <= 18 && raw.iter().all(u8::is_ascii_digit)).then(|| text.parse().ok().map(Value::Number)).flatten(),
                        Text::Host => {
                            let valid = raw.len() >= 4 && raw.contains(&b'.') && raw.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
                            valid.then(|| Value::Text(text.to_ascii_lowercase()))
                        }
                    }
                } else {
                    Some(Value::Bytes(bytes.to_vec()))
                }
            }
            _ => None,
        }
    }
}

/// Whether a field's rule applies among the fields of its message: always, unless the rule
/// keeps the field only beside given values of another field.
fn applies(rule: &FieldRule, parsed: &[(u64, Field<'_>)]) -> bool {
    rule.only_with.as_ref().map_or(true, |with| parsed.iter().any(|(number, field)| *number == with.field && matches!(field, Field::Varint(value) if with.values.contains(value))))
}

/// A message without one of its top fields, the rest as it was. For a reading that one use
/// needs whole and another must not get all of.
pub fn without_field(body: &[u8], left_out: u64) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(body.len());
    for (number, field) in fields(body)? {
        if number == left_out {
            continue;
        }
        match field {
            Field::Varint(value) => {
                put_varint(&mut out, number << 3);
                put_varint(&mut out, value);
            }
            Field::Fixed(bytes) => {
                put_varint(&mut out, number << 3 | if bytes.len() == 8 { 1 } else { 5 });
                out.extend_from_slice(bytes);
            }
            Field::Bytes(bytes) => {
                put_varint(&mut out, number << 3 | 2);
                put_varint(&mut out, bytes.len() as u64);
                out.extend_from_slice(bytes);
            }
        }
    }
    Some(out)
}

/// A message with a zero written where the game left a number out, the rest as it was. The
/// game does not write a number that is zero: in a message that always comes whole, such as the
/// character's sheet or a whole stock, a total of kamas that is not there is a total of zero.
/// Written out, it cannot be taken for a total left out on purpose (see `without_field`).
/// `path`: the field numbers down to the number, each but the last a nested message that
/// occurs once; one that is not there is written too. `None` when the message cannot be read.
pub fn with_zero(body: &[u8], path: &[u64]) -> Option<Vec<u8>> {
    let (&number, rest) = path.split_first()?;
    let parsed = fields(body)?;
    if rest.is_empty() {
        if parsed.iter().any(|(found, _)| *found == number) {
            return Some(body.to_vec());
        }
        let mut out = body.to_vec();
        put_varint(&mut out, number << 3);
        put_varint(&mut out, 0);
        return Some(out);
    }
    let mut out = Vec::with_capacity(body.len() + 4);
    let mut written = false;
    for (found, field) in parsed {
        match field {
            Field::Varint(value) => {
                put_varint(&mut out, found << 3);
                put_varint(&mut out, value);
            }
            Field::Fixed(bytes) => {
                put_varint(&mut out, found << 3 | if bytes.len() == 8 { 1 } else { 5 });
                out.extend_from_slice(bytes);
            }
            Field::Bytes(bytes) => {
                let inner = if found == number && !written { with_zero(bytes, rest)? } else { bytes.to_vec() };
                written |= found == number;
                put_varint(&mut out, found << 3 | 2);
                put_varint(&mut out, inner.len() as u64);
                out.extend_from_slice(&inner);
            }
        }
    }
    if !written {
        let inner = with_zero(&[], rest)?;
        put_varint(&mut out, number << 3 | 2);
        put_varint(&mut out, inner.len() as u64);
        out.extend_from_slice(&inner);
    }
    Some(out)
}

fn put_varint(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BUNDLED;

    fn varint_bytes(value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        put_varint(&mut out, value);
        out
    }

    fn number(field: u64, value: u64) -> Vec<u8> {
        [varint_bytes(field << 3), varint_bytes(value)].concat()
    }

    fn bytes(field: u64, content: &[u8]) -> Vec<u8> {
        [varint_bytes(field << 3 | 2), varint_bytes(content.len() as u64), content.to_vec()].concat()
    }

    fn definitions() -> Definitions {
        Definitions::parse(BUNDLED).expect("bundled definitions are valid")
    }

    #[test]
    fn recognises_the_offers_of_an_item_and_keeps_their_rolls() {
        let effect = [number(2, 38), number(8, 126)].concat();
        let offer = [number(1, 9001), bytes(2, &[varint_bytes(125_000), vec![0, 0]].concat()), bytes(4, &effect), number(5, 2438)].concat();
        let body = [number(1, 16), bytes(2, &offer), number(3, 2438)].concat();
        let found = definitions().recognise(Direction::In, &body).expect("offers");
        assert_eq!((found.name.as_str(), found.reference), ("item_offers", Some(2438)));
        let offers = found.content.get("offers").expect("offers kept").list();
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0].get("prices").unwrap().list()[0].number(), Some(125_000));
        let effects = offers[0].get("effects").unwrap().list();
        assert_eq!((effects[0].get("effect").unwrap().number(), effects[0].get("value").unwrap().number()), (Some(126), Some(38)));
    }

    #[test]
    fn only_described_fields_are_left_in_what_may_be_sent() {
        let all = definitions();
        // An offer whose roll carries a line with text (who crafted the item) and a field the
        // definitions do not describe: neither may leave.
        let signed = [number(8, 988), bytes(7, b"Somebody")].concat();
        let effect = [number(2, 38), number(8, 126), number(11, 4)].concat();
        let offer = [number(1, 9001), bytes(2, &[varint_bytes(125_000), vec![0, 0]].concat()), number(3, 12), bytes(4, &effect), bytes(4, &signed), number(5, 2438)].concat();
        let body = [number(1, 16), bytes(2, &offer), number(3, 2438)].concat();
        let kept = all.described(Direction::In, &body).expect("offers");
        assert!(!kept.windows(8).any(|window| window == b"Somebody"));
        let plain_offer = [number(1, 9001), bytes(2, &[varint_bytes(125_000), vec![0, 0]].concat()), bytes(4, &[number(2, 38), number(8, 126)].concat()), bytes(4, &number(8, 988)), number(5, 2438)].concat();
        assert_eq!(kept, [number(1, 16), bytes(2, &plain_offer), number(3, 2438)].concat());
        // Nothing the definitions keep is lost, and a body already plain comes out as it went in.
        assert_eq!(all.recognise(Direction::In, &kept), all.recognise(Direction::In, &body));
        assert_eq!(all.described(Direction::In, &kept).as_deref(), Some(kept.as_slice()));
        assert_eq!(all.described(Direction::In, &[0xff]), None);
    }

    #[test]
    fn an_item_on_the_bench_leaves_without_what_is_not_described() {
        let all = definitions();
        let item = [bytes(1, &number(1, 7)), bytes(2, &[number(8, 126), number(2, 40), bytes(7, b"Somebody")].concat()), number(4, 555), number(6, 2438)].concat();
        let remainder = [vec![0x0d], 12.5f32.to_le_bytes().to_vec()].concat();
        let body = [remainder.clone(), bytes(4, &[number(1, 63), bytes(2, &item)].concat())].concat();
        let found = all.recognise(Direction::In, &body).expect("bench");
        assert_eq!(found.name, "workshop_placed");
        let kept = all.described(Direction::In, &body).expect("bench");
        let plain_item = [bytes(2, &[number(8, 126), number(2, 40)].concat()), number(4, 555), number(6, 2438)].concat();
        assert_eq!(kept, [remainder, bytes(4, &bytes(2, &plain_item))].concat());
        assert_eq!(all.recognise(Direction::In, &kept), Some(found));
    }

    #[test]
    fn the_level_of_a_pet_or_a_mount_travels_with_its_offer_and_no_other_detail_does() {
        let all = definitions();
        // A pet on sale: a bonus, its level (2821: level, kind of item), its experience
        // (2819: gained, next level), and its look (1175), whose details stay behind. The
        // game leaves out what is zero, and may one day add a detail: only 1, 2 and 4 leave.
        let level = [number(8, 2821), bytes(11, &[number(1, 42), number(3, 7), number(4, 18)].concat())].concat();
        let experience = [number(8, 2819), bytes(11, &[number(1, 5100), number(2, 6200)].concat())].concat();
        let look = [number(8, 1175), bytes(11, &[number(2, 1), number(4, 9999)].concat())].concat();
        let bonus = [number(2, 57), number(8, 176)].concat();
        let offer = [number(1, 9001), bytes(2, &[varint_bytes(480_000), vec![0, 0]].concat()), bytes(4, &bonus), bytes(4, &level), bytes(4, &experience), bytes(4, &look), number(5, 8000)].concat();
        let body = [number(1, 18), bytes(2, &offer), number(3, 8000)].concat();
        let found = all.recognise(Direction::In, &body).expect("offers of a pet");
        let effects = found.content.get("offers").unwrap().list()[0].get("effects").unwrap().list().to_vec();
        let growth = |at: usize, name: &str| effects[at].get("growth").and_then(|growth| growth.get(name)).and_then(Value::number);
        assert_eq!((growth(1, "reached"), growth(1, "category"), growth(2, "reached"), growth(2, "next")), (Some(42), Some(18), Some(5100), Some(6200)));
        assert!(effects[0].get("growth").is_none() && effects[3].get("growth").is_none());
        let kept = all.described(Direction::In, &body).expect("offers");
        let plain_level = [number(8, 2821), bytes(11, &[number(1, 42), number(4, 18)].concat())].concat();
        let plain_offer = [number(1, 9001), bytes(2, &[varint_bytes(480_000), vec![0, 0]].concat()), bytes(4, &bonus), bytes(4, &plain_level), bytes(4, &experience), bytes(4, &number(8, 1175)), number(5, 8000)].concat();
        assert_eq!(kept, [number(1, 18), bytes(2, &plain_offer), number(3, 8000)].concat());
        assert_eq!(all.recognise(Direction::In, &kept).map(|found| found.content), Some(found.content));
        // A detail beside another effect is left out the same way on equipment.
        let other = |effect: &[u8]| [number(1, 9001), bytes(2, &[varint_bytes(125_000), vec![0, 0]].concat()), bytes(4, effect), number(5, 2438)].concat();
        let scroll = other(&[number(8, 614), bytes(11, &[number(1, 50), number(2, 3)].concat())].concat());
        let kept = all.described(Direction::In, &[number(1, 16), bytes(2, &scroll), number(3, 2438)].concat());
        assert_eq!(kept, Some([number(1, 16), bytes(2, &other(&number(8, 614))), number(3, 2438)].concat()));
    }

    #[test]
    fn a_crafting_bench_and_the_crusher_are_not_the_rune_workshop() {
        let all = definitions();
        let zero = [vec![0x0d], 0f32.to_le_bytes().to_vec()].concat();
        // An ingredient put on a crafting bench: a remainder of zero, an item without effects.
        let ingredient = [number(4, 555), number(5, 3), number(6, 9100)].concat();
        let on_bench = [zero.clone(), bytes(4, &[number(1, 63), bytes(2, &ingredient)].concat())].concat();
        assert_eq!(all.recognise(Direction::In, &on_bench), None);
        // The same item on the crusher: no remainder at all.
        let item = [bytes(2, &[number(8, 126), number(2, 40)].concat()), number(4, 555), number(6, 2438)].concat();
        assert_eq!(all.recognise(Direction::In, &bytes(4, &[number(1, 63), bytes(2, &item)].concat())), None);
        // A rune, put on the rune workshop with a remainder of zero, is.
        let rune = [bytes(2, &[number(8, 126), number(2, 1)].concat()), number(4, 556), number(5, 1), number(6, 1519)].concat();
        let placed = all.recognise(Direction::In, &[zero, bytes(4, &[number(1, 63), bytes(2, &rune)].concat())].concat()).expect("rune");
        assert_eq!(placed.name, "workshop_placed");
        // What a craft gives: the item made, and nothing of a rune's outcome.
        let made = [bytes(2, &[number(2, 12), number(8, 118)].concat()), number(4, 557), number(5, 1), number(6, 9200)].concat();
        assert_eq!(all.recognise(Direction::In, &[bytes(2, &bytes(1, &made)), number(3, 2)].concat()), None);
        // A rune's outcome tells the item's remainder, even when it is zero, and a code the
        // definitions do not describe, which stays behind.
        let remainder = [vec![0x25], 0f32.to_le_bytes().to_vec()].concat();
        let outcome = [bytes(2, &[bytes(1, &item), number(2, 1), remainder.clone()].concat()), number(3, 2)].concat();
        let played = all.recognise(Direction::In, &outcome).expect("outcome");
        assert_eq!((played.name.as_str(), played.reference), ("forge_result", Some(555)));
        let kept = all.described(Direction::In, &outcome).expect("outcome");
        assert_eq!(kept, [bytes(2, &[bytes(1, &item), remainder].concat()), number(3, 2)].concat());
        // What leaves is still the rune workshop's: the service and the journal read it again.
        assert_eq!(all.recognise(Direction::In, &kept).map(|found| found.name), Some("forge_result".to_owned()));
        let placed_kept = all.described(Direction::In, &[[vec![0x0d], 0f32.to_le_bytes().to_vec()].concat(), bytes(4, &[number(1, 63), bytes(2, &rune)].concat())].concat()).expect("rune");
        assert_eq!(all.recognise(Direction::In, &placed_kept).map(|found| found.name), Some("workshop_placed".to_owned()));
    }

    #[test]
    fn an_offer_about_another_item_is_not_this_message() {
        let offer = [bytes(2, &varint_bytes(5)), number(5, 1)].concat();
        let body = [number(1, 16), bytes(2, &offer), number(3, 2438)].concat();
        assert_eq!(definitions().recognise(Direction::In, &body), None);
    }

    #[test]
    fn tells_a_category_listing_from_a_request_by_direction_and_content() {
        let all = definitions();
        let listing = [number(1, 9), bytes(2, &[varint_bytes(2411), varint_bytes(2438)].concat())].concat();
        let found = all.recognise(Direction::In, &listing).expect("listing");
        assert_eq!((found.name.as_str(), found.reference), ("category_items", Some(9)));
        assert_eq!(found.content.get("items").unwrap().list().len(), 2);
        let open = [number(1, 2438), number(2, 1)].concat();
        let asked = all.recognise(Direction::Out, &open).expect("request");
        assert_eq!((asked.name.as_str(), asked.reference), ("market_request", Some(2438)));
        assert_eq!(asked.content.get("follow").and_then(Value::number), Some(1));
        assert_eq!(all.recognise(Direction::Out, &[number(1, 2438), number(2, 7)].concat()), None);
    }

    #[test]
    fn recognises_a_sales_history_with_its_dates() {
        let point = |sold: u64| [number(1, sold), number(2, 4000), number(3, 2438), bytes(4, b"2026-12-09T13:00:00Z")].concat();
        let body = [bytes(3, &point(4)), bytes(2, &point(31))].concat();
        let found = definitions().recognise(Direction::In, &body).expect("sales");
        assert_eq!((found.name.as_str(), found.reference), ("sales_history", Some(2438)));
        assert_eq!(found.content.get("hours").unwrap().list()[0].get("at"), Some(&Value::Text("2026-12-09T13:00:00".into())));
    }

    #[test]
    fn reads_the_detail_of_the_players_sales_and_leaves_any_name_behind() {
        let all = definitions();
        // Four sales as the game listed them on 14 December 2026, in the detail of the sales
        // made while away (which holds the last thousand, oldest first): an item and its roll,
        // a lot of ten resources, two lots of ten with one effect each.
        let real = [
            "08a089ab02123908c96c20012a0510d802407d2a04104b407e2a041024407c2a05100f40a8032a05100e40f1052a051007409c032a041001406f2a04100140751a1b323032362d31322d30355431323a31343a32312e3239373538375a28ee09",
            "08ad09120508c613200a1a1b323032362d31322d31345431313a30333a32332e3832313832305a28ed09",
            "08c6ca09120c08b006200a2a05100140e3041a1b323032362d31322d31345431313a31373a31312e3836363636375a28ef09",
            "08b06d120d08a7d001200a2a05101e40c0171a1b323032362d31322d31345431313a34303a32342e3630323735395a28ef09",
        ];
        let sale = |hex: &str| -> Vec<u8> { (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("hex")).collect() };
        let body: Vec<u8> = real.iter().flat_map(|hex| bytes(1, &sale(hex))).collect();
        let found = all.recognise(Direction::In, &body).expect("the detail of the sales");
        assert_eq!(found.name, "own_sales");
        let sales = found.content.get("sales").expect("sales").list();
        let read = |sale: &Value| {
            let item = sale.get("item").expect("item");
            let number = |value: Option<&Value>| value.and_then(Value::number);
            (number(sale.get("kamas")), number(item.get("type")), number(item.get("quantity")), item.get("effects").map_or(0, |effects| effects.list().len()), sale.get("at").and_then(Value::text).map(str::to_owned))
        };
        assert_eq!(read(&sales[0]), (Some(4_900_000), Some(13897), Some(1), 8, Some("2026-12-05T12:14:21".to_owned())));
        assert_eq!(read(&sales[1]), (Some(1197), Some(2502), Some(10), 0, Some("2026-12-14T11:03:23".to_owned())));
        assert_eq!(read(&sales[3]), (Some(14_000), Some(26663), Some(10), 1, Some("2026-12-14T11:40:24".to_owned())));
        let roll = sales[0].get("item").and_then(|item| item.get("effects")).expect("roll").list();
        assert_eq!((roll[0].get("effect").and_then(Value::number), roll[0].get("value").and_then(Value::number)), (Some(125), Some(344)));
        // What may leave: each sale as the game wrote it, time included, without the number the
        // game puts last beside each one, which only tells the message apart.
        let plain: Vec<u8> = real.iter().map(|hex| sale(hex)).flat_map(|sale| bytes(1, &sale[..sale.len() - 3])).collect();
        assert_eq!(all.described(Direction::In, &body), Some(plain.clone()));
        assert_eq!(all.recognise(Direction::In, &plain).map(|found| found.content), Some(found.content.clone()));
        // An item changed by another player carries their name beside its roll: it stays behind.
        let sold = |changed_by: &[u8]| {
            let item = [number(1, 14937), number(4, 1), bytes(5, &[number(2, 10), number(8, 212)].concat()), bytes(5, &[changed_by.to_vec(), number(8, 985)].concat())].concat();
            [number(1, 3_440_000), bytes(2, &item), bytes(3, b"2026-12-08T20:22:58.528779Z")].concat()
        };
        let kept = all.described(Direction::In, &bytes(1, &[sold(&bytes(7, b"Somebody")), number(5, 1262)].concat())).expect("the detail of the sales");
        assert!(!kept.windows(8).any(|window| window == b"Somebody"));
        assert_eq!(kept, bytes(1, &sold(&[])));
        // The amounts told at login stay what they are; a sale without its time, or the same
        // bytes going out, are not this message.
        let amounts = [bytes(1, &number(1, 1197)), bytes(1, &number(1, 249))].concat();
        assert_eq!(all.recognise(Direction::In, &amounts).map(|found| found.name), Some("offline_sales".to_owned()));
        let untimed = bytes(1, &[number(1, 1197), bytes(2, &[number(1, 2502), number(4, 10)].concat()), number(5, 1261)].concat());
        assert_ne!(all.recognise(Direction::In, &untimed).map(|found| found.name), Some("own_sales".to_owned()));
        assert_eq!(all.recognise(Direction::Out, &body), None);
    }

    #[test]
    fn reads_the_server_chosen_at_login_and_nothing_else_as_such() {
        let all = definitions();
        // The frame the game sent on 9 December 2026 when its player picked server 290.
        let chosen = [0x0a, 0x08, 0x0a, 0x01, 0x31, 0x22, 0x03, 0x08, 0xa2, 0x02];
        let found = all.recognise_frame(Direction::Out, &chosen).expect("server choice");
        assert_eq!((found.name.as_str(), found.reference), ("server_choice", Some(290)));
        assert_eq!(all.recognise(Direction::Out, &chosen), None);
        assert_eq!(all.recognise_frame(Direction::In, &chosen), None);
        assert_eq!(all.recognise_frame(Direction::Out, &[number(1, 2438), number(2, 1)].concat()), None);
    }

    #[test]
    fn reads_the_host_name_the_login_answers_with() {
        let all = definitions();
        // Same structure as the real answer; the one-time ticket is made up.
        let server = [bytes(1, b"0123456789abcdef0123456789abcdef"), bytes(2, b"dofus2-ga-talkasha.ankama-games.com"), bytes(3, &[1, 2, 3, 4])].concat();
        let frame = bytes(2, &[bytes(1, b"1"), bytes(4, &bytes(1, &server))].concat());
        let found = all.recognise_frame(Direction::In, &frame).expect("login answer");
        let host = found.content.get("answer").and_then(|v| v.get("granted")).and_then(|v| v.get("server")).and_then(|v| v.get("host"));
        assert_eq!((found.name.as_str(), host.and_then(Value::text)), ("server_address", Some("dofus2-ga-talkasha.ankama-games.com")));
        assert_eq!(all.recognise_frame(Direction::Out, &frame), None);
    }

    #[test]
    fn reads_a_purchase_and_a_sale_and_nothing_worded_otherwise() {
        let all = definitions();
        let told = |notice: u64, values: &[&str]| [values.iter().map(|value| bytes(3, value.as_bytes())).collect::<Vec<_>>().concat(), number(4, notice)].concat();
        // Bought: kind of item, that very item, how many, price. Sold: kamas, kind of item (twice), how many.
        let bought = all.recognise(Direction::In, &told(252, &["2438", "4513377", "1", "8900"])).expect("purchase");
        assert_eq!(bought.name, "purchase_notice");
        assert_eq!(bought.content.get("values").unwrap().list().iter().filter_map(Value::number).collect::<Vec<_>>(), vec![2438, 4_513_377, 1, 8900]);
        let sold = all.recognise(Direction::In, &told(65, &["8900", "2438", "2438", "1"])).expect("sale");
        assert_eq!(sold.name, "sale_notice");
        // Another sentence of the game, or a value that is text, is not ours to read.
        assert_eq!(all.recognise(Direction::In, &told(66, &["8900", "2438", "2438", "1"])), None);
        assert_eq!(all.recognise(Direction::In, &told(65, &["8900", "Somebody", "2438", "1"])), None);
        assert_eq!(all.recognise(Direction::In, &told(252, &["2438", "4513377", "1"])), None);
        assert_eq!(all.recognise(Direction::Out, &told(252, &["2438", "4513377", "1", "8900"])), None);
    }

    #[test]
    fn reads_the_kamas_of_the_character_sheet_and_none_of_its_other_lines() {
        let all = definitions();
        let line = bytes(6, &[number(1, 11), number(2, 300)].concat());
        let sheet = [number(1, 7), number(3, 4_578_500), number(5, 2), line.repeat(60), bytes(8, b"anything")].concat();
        let found = all.recognise(Direction::In, &bytes(3, &sheet)).expect("sheet");
        assert_eq!(found.name, "character_sheet");
        assert_eq!(found.content.get("sheet").and_then(|sheet| sheet.get("kamas")).and_then(Value::number), Some(4_578_500));
        // Too few lines to be the sheet.
        assert_ne!(all.recognise(Direction::In, &bytes(3, &[number(3, 5), line.repeat(40), vec![0; 0]].concat())).map(|found| found.name), Some("character_sheet".to_owned()));
    }

    #[test]
    fn what_only_tells_a_message_apart_does_not_travel() {
        let all = definitions();
        let line = bytes(6, &[number(1, 11), number(2, 300)].concat());
        let sheet = bytes(3, &[number(1, 7), number(3, 4_578_500), line.repeat(60), bytes(8, b"anything")].concat());
        assert_eq!(all.described(Direction::In, &sheet), Some(bytes(3, &number(3, 4_578_500))));
        // The game's own words for a purchase travel as they are.
        let bought = [bytes(3, b"2438"), bytes(3, b"4513377"), bytes(3, b"1"), bytes(3, b"8900"), number(4, 252)].concat();
        assert_eq!(all.described(Direction::In, &bought), Some(bought.clone()));
        assert_eq!(without_field(&bought, 4), Some(bought[..bought.len() - 3].to_vec()));
        assert_eq!(without_field(&[0xff], 1), None);
    }

    #[test]
    fn a_sheet_or_a_stock_without_kamas_holds_zero_and_says_so() {
        let all = definitions();
        let line = bytes(6, &[number(1, 11), number(2, 300)].concat());
        // The game leaves a total of zero out: the sheet is still the sheet.
        let sheet = bytes(3, &[number(1, 7), number(5, 2), line.repeat(60)].concat());
        let found = all.recognise(Direction::In, &sheet).expect("sheet without kamas");
        assert_eq!(found.name, "character_sheet");
        assert_eq!(found.content.get("sheet").and_then(|sheet| sheet.get("kamas")), None);
        let kept = all.described(Direction::In, &sheet).expect("described");
        assert_eq!(kept, bytes(3, &[]));
        assert_eq!(with_zero(&kept, &[3, 3]), Some(bytes(3, &number(3, 0))));
        // A total that is there stays as it is; one level missing is written too.
        assert_eq!(with_zero(&bytes(3, &number(3, 4_578_500)), &[3, 3]), Some(bytes(3, &number(3, 4_578_500))));
        assert_eq!(with_zero(&[], &[3, 3]), Some(bytes(3, &number(3, 0))));
        // A whole stock: its slots as they came, then the zero.
        let slot = bytes(1, &[number(1, 63), bytes(2, &[number(6, 2438), number(4, 77)].concat())].concat());
        assert_eq!(with_zero(&slot, &[3]), Some([slot.clone(), number(3, 0)].concat()));
        assert_eq!(with_zero(&[slot.clone(), number(3, 9)].concat(), &[3]), Some([slot, number(3, 9)].concat()));
        assert_eq!(with_zero(&[0xff], &[3]), None);
        assert_eq!(with_zero(&[], &[]), None);
    }

    #[test]
    fn the_chosen_character_is_known_here_and_never_leaves() {
        let all = definitions();
        let about = [number(1, 200), bytes(2, b"Somebody"), bytes(5, &[7; 90])].concat();
        let chosen = bytes(1, &bytes(2, &[number(1, 123_456_789_012), bytes(2, &about)].concat()));
        let found = all.recognise(Direction::In, &chosen).expect("chosen character");
        assert_eq!(found.name, "character_chosen");
        assert_eq!(found.content.get("chosen").and_then(|chosen| chosen.get("character")).and_then(|character| character.get("identifier")).and_then(Value::number), Some(123_456_789_012));
        // Nothing of it may travel: neither the identifier nor what stands beside it.
        let kept = all.described(Direction::In, &chosen).expect("described");
        assert_eq!(kept, bytes(1, &bytes(2, &[])));
        assert_eq!(all.recognise(Direction::Out, &chosen), None);
    }

    #[test]
    fn every_listed_server_has_a_host_name() {
        let all = definitions();
        assert!(all.servers.len() >= 13);
        assert!(all.servers.iter().all(|server| server.host.ends_with(".ankama-games.com")));
        assert_eq!(all.servers.iter().find(|server| server.id == 290).map(|server| server.name.as_str()), Some("Tal Kasha"));
    }

    #[test]
    fn a_broken_definitions_file_is_refused() {
        assert!(Definitions::parse("{").is_err());
        let unknown = r#"{"version":1,"game":"x","messages":[{"name":"m","direction":"in","shape":{"$ref":"nowhere"}}]}"#;
        assert!(Definitions::parse(unknown).is_err());
        let beside = |rule: &str| format!(r#"{{"version":1,"game":"x","messages":[{{"name":"m","direction":"in","shape":{{"fields":{{"8":{{"wire":"varint"}},"9":{{"wire":"bytes"}},"11":{rule}}}}}}}]}}"#);
        assert!(Definitions::parse(&beside(r#"{"wire":"varint","as":"a","only_with":{"field":8,"values":[1]}}"#)).is_ok());
        for wrong in [r#"{"wire":"varint","only_with":{"field":9,"values":[1]}}"#, r#"{"wire":"varint","only_with":{"field":7,"values":[1]}}"#, r#"{"wire":"varint","only_with":{"field":8,"values":[]}}"#, r#"{"wire":"varint","min":1,"only_with":{"field":8,"values":[1]}}"#] {
            assert!(Definitions::parse(&beside(wrong)).is_err(), "{wrong}");
        }
    }
}
