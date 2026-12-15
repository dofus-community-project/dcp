//! The rune workshop: the item on the bench, as the game server describes it, and the chances
//! of each rune on it.

use std::collections::HashMap;

use forge::{odds, Effects, Line};
use protocol::Value;
use serde::Serialize;

/// What an item naturally is: its level and the range of each of its lines.
#[derive(Debug, Clone, PartialEq)]
pub struct Template {
    pub level: u32,
    pub lines: Vec<TemplateLine>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TemplateLine {
    pub effect: u64,
    pub label: String,
    pub negative: bool,
    pub low: i32,
    pub high: i32,
    pub weight: f64,
}

impl Template {
    /// Reads the template from the price service's description of an item.
    ///
    /// Runes are items too, with one line: the service describes them the same way. They are
    /// what is played on the bench, never what is being worked on.
    pub fn from_sheet(sheet: &serde_json::Value) -> Option<Self> {
        if sheet["type"].as_str().is_some_and(|kind| kind.starts_with("Rune")) {
            return None;
        }
        let lines = sheet["lines"]
            .as_array()?
            .iter()
            .filter_map(|line| {
                Some(TemplateLine {
                    effect: line["code"].as_u64()?,
                    label: line["label"].as_str()?.to_owned(),
                    negative: line["sign"].as_str() == Some("-"),
                    low: line["low"].as_i64()? as i32,
                    high: line["high"].as_i64()? as i32,
                    weight: line["weight"].as_f64()?,
                })
            })
            .collect::<Vec<_>>();
        (!lines.is_empty()).then_some(Self { level: sheet["level"].as_u64()? as u32, lines })
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Item {
    kind: u64,
    instance: u64,
    effects: Vec<(u64, i32)>,
    remainder: f64,
}

/// One rune played, for the player's own history: everything needed to replay it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Click {
    /// When the outcome arrived, in seconds since 1970, and the game server it came from.
    pub at: f64,
    pub server: Option<u32>,
    /// Kind of item and this very item.
    pub item: u64,
    pub instance: u64,
    /// The rune, as (kind of item, effect, power): the last thing put on the bench before the
    /// outcome that is not the item itself. Unknown when nothing of the sort was seen.
    pub rune: Option<(u64, u64, i32)>,
    /// The item's lines as (effect, value) and its remainder, before and after.
    pub before: Option<(Vec<(u64, i32)>, f64)>,
    pub after: (Vec<(u64, i32)>, f64),
    /// The game's own verdict: the rune passed or not.
    pub passed: bool,
}

/// What the overlay shows for the item on the bench.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct View {
    /// The game's identifier of this very item: two items of the same kind are two items.
    pub instance: u64,
    pub remainder: f64,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub label: String,
    pub value: i32,
    pub max: i32,
    /// One cell per rune size, smallest first.
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Cell {
    pub power: i32,
    /// Chance that the rune passes, in percent.
    pub passing: f64,
    /// Chance that it passes without any loss, in percent.
    pub critical: f64,
}

pub struct Workshop {
    effects: Effects,
    /// Templates by kind of item; `None` for kinds that are not equipment (runes…).
    templates: HashMap<u64, Option<Template>>,
    /// Last thing put on the bench whose kind is not known yet.
    pending: Option<Item>,
    item: Option<Item>,
    /// Last thing put on the bench, whatever it is. The game shows the rune there just before
    /// the outcome of playing it.
    last_placed: Option<Item>,
}

fn read_item(item: &Value, remainder: Option<f32>) -> Option<Item> {
    let effects = item
        .get("effects")
        .map(|effects| {
            effects
                .list()
                .iter()
                .filter_map(|effect| Some((effect.get("effect")?.number()?, effect.get("value").and_then(Value::number).unwrap_or(0) as i32)))
                .collect()
        })
        .unwrap_or_default();
    Some(Item {
        kind: item.get("type")?.number()?,
        instance: item.get("instance")?.number()?,
        effects,
        remainder: (f64::from(remainder.unwrap_or(0.0)) * 100.0).round() / 100.0,
    })
}

impl Workshop {
    pub fn new(effects: Effects) -> Self {
        Self { effects, templates: HashMap::new(), pending: None, item: None, last_placed: None }
    }

    /// Another game has come to the front: what was on this bench is not on its bench. What
    /// is known of the kinds of items stays.
    pub fn forget(&mut self) {
        (self.pending, self.item, self.last_placed) = (None, None, None);
    }

    /// Something was put on a bench. Returns the kind of item whose template is needed, if any.
    pub fn placed(&mut self, content: &Value) -> Option<u64> {
        // Without a remainder this is not the rune workshop (the crusher places items the same
        // way). The definitions already leave such a message out; this holds whatever comes.
        let remainder = content.get("remainder")?.float()?;
        let item = read_item(content.get("slot")?.get("item")?, Some(remainder))?;
        self.last_placed = Some(item.clone());
        self.take(item)
    }

    /// A rune was played. Returns what happened, and the kind of item whose template is
    /// needed, if any.
    pub fn played(&mut self, content: &Value, at: f64, server: Option<u32>) -> (Option<Click>, Option<u64>) {
        let read = || {
            let state = content.get("state")?;
            let item = read_item(state.get("item")?, state.get("remainder").and_then(Value::float))?;
            Some((item, content.get("outcome")?.number()? == 2))
        };
        let Some((item, passed)) = read() else {
            return (None, None);
        };
        // Whatever was put on the bench last, if it is not the item being worked on, is the
        // rune. This does not wait for the item's template: the outcome names the item itself.
        let rune = self.last_placed.as_ref().filter(|placed| placed.instance != item.instance);
        let before = self.item.as_ref().filter(|known| known.instance == item.instance);
        let click = Click {
            at,
            server,
            item: item.kind,
            instance: item.instance,
            rune: rune.and_then(|rune| rune.effects.first().map(|(effect, power)| (rune.kind, *effect, *power))),
            before: before.map(|known| (known.effects.clone(), known.remainder)),
            after: (item.effects.clone(), item.remainder),
            passed,
        };
        (Some(click), self.take(item))
    }

    fn take(&mut self, item: Item) -> Option<u64> {
        match self.templates.get(&item.kind) {
            Some(Some(_)) => {
                self.item = Some(item);
                None
            }
            Some(None) => None, // a rune, or anything else that is not equipment
            None => {
                let kind = item.kind;
                self.pending = Some(item);
                Some(kind)
            }
        }
    }

    /// The template of a kind of item has arrived (`None`: it is not equipment).
    pub fn learn(&mut self, kind: u64, template: Option<Template>) {
        let equipment = template.is_some();
        self.templates.insert(kind, template);
        if let Some(pending) = self.pending.take_if(|item| item.kind == kind) {
            if equipment {
                self.item = Some(pending);
            }
        }
    }

    pub fn view(&self) -> Option<View> {
        let item = self.item.as_ref()?;
        let template = self.templates.get(&item.kind)?.as_ref()?;
        let value_of = |effect: u64| item.effects.iter().find(|(code, _)| *code == effect).map_or(0, |(_, value)| *value);
        // The item's natural lines first, in the template's order, then the lines it gained.
        let mut lines = Vec::new();
        let mut shown = Vec::new();
        for line in &template.lines {
            let sign = if line.negative { -1 } else { 1 };
            let (min, max) = if line.negative { (-line.high, -line.low) } else { (line.low, line.high) };
            lines.push(Line { value: sign * value_of(line.effect), min, max, weight: line.weight, exotic: false, heavy: false, action_or_movement: false });
            shown.push((line.label.clone(), line.effect, !line.negative));
        }
        for (effect, value) in &item.effects {
            let Some(known) = self.effects.get(*effect) else {
                continue;
            };
            if known.negative || template.lines.iter().any(|line| line.effect == *effect) {
                continue;
            }
            lines.push(Line { value: *value, min: 0, max: 0, weight: known.weight, exotic: true, heavy: known.heavy, action_or_movement: known.action_or_movement });
            shown.push((known.stat.clone(), *effect, true));
        }
        let rows = shown
            .iter()
            .enumerate()
            .map(|(index, (label, effect, playable))| {
                let runes = if *playable { self.effects.get(*effect).map_or(&[][..], |known| known.runes.as_slice()) } else { &[] };
                let cells = runes
                    .iter()
                    .map(|&power| {
                        let chances = odds(&lines, template.level, index, power);
                        Cell { power, passing: (chances.passing() * 1000.0).round() / 10.0, critical: (chances.critical * 1000.0).round() / 10.0 }
                    })
                    .collect();
                Row { label: label.clone(), value: lines[index].value, max: lines[index].max, cells }
            })
            .collect();
        Some(View { instance: item.instance, remainder: item.remainder, rows })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use forge::BUNDLED_EFFECTS;
    use std::collections::BTreeMap;

    fn record(members: Vec<(&str, Value)>) -> Value {
        Value::Record(members.into_iter().map(|(name, value)| (name.to_owned(), value)).collect::<BTreeMap<_, _>>())
    }

    fn item(kind: u64, effects: &[(u64, u64)]) -> Value {
        let effects = effects.iter().map(|(effect, value)| record(vec![("effect", Value::Number(*effect)), ("value", Value::Number(*value))])).collect();
        record(vec![("type", Value::Number(kind)), ("instance", Value::Number(777)), ("effects", Value::List(effects))])
    }

    fn placed(kind: u64, effects: &[(u64, u64)]) -> Value {
        record(vec![("remainder", Value::Bytes(9.2f32.to_le_bytes().to_vec())), ("slot", record(vec![("item", item(kind, effects))]))])
    }

    fn rune(kind: u64, instance: u64, effect: u64, power: u64) -> Value {
        let effects = Value::List(vec![record(vec![("effect", Value::Number(effect)), ("value", Value::Number(power))])]);
        let item = record(vec![("type", Value::Number(kind)), ("instance", Value::Number(instance)), ("effects", effects)]);
        record(vec![("remainder", Value::Bytes(0f32.to_le_bytes().to_vec())), ("slot", record(vec![("item", item)]))])
    }

    fn hat() -> Template {
        let sheet = serde_json::json!({"level": 20, "lines": [
            {"code": 118, "label": "Force", "sign": "+", "low": 16, "high": 20, "weight": 1},
            {"code": 126, "label": "Intelligence", "sign": "+", "low": 16, "high": 20, "weight": 1}]});
        Template::from_sheet(&sheet).expect("template")
    }

    #[test]
    fn shows_the_item_once_its_template_is_known_and_ignores_runes() {
        let mut workshop = Workshop::new(Effects::parse(BUNDLED_EFFECTS).unwrap());
        assert_eq!(workshop.placed(&placed(2411, &[(118, 20), (126, 16)])), Some(2411));
        assert_eq!(workshop.view(), None);
        workshop.learn(2411, Some(hat()));
        let view = workshop.view().expect("item on the bench");
        assert_eq!((view.instance, view.remainder, view.rows.len()), (777, 9.2, 2));
        assert_eq!((view.rows[1].label.as_str(), view.rows[1].value, view.rows[1].max), ("Intelligence", 16, 20));
        assert_eq!(view.rows[1].cells.iter().map(|cell| cell.power).collect::<Vec<_>>(), vec![1, 3, 10]);
        // The rune then put next to it is not the item.
        assert_eq!(workshop.placed(&placed(1557, &[(126, 1)])), Some(1557));
        workshop.learn(1557, None);
        assert_eq!(workshop.view().map(|view| view.instance), Some(777));
    }

    #[test]
    fn a_played_rune_updates_the_item_and_its_chances() {
        let mut workshop = Workshop::new(Effects::parse(BUNDLED_EFFECTS).unwrap());
        workshop.placed(&placed(2411, &[(118, 20), (126, 16)]));
        workshop.learn(2411, Some(hat()));
        let before = workshop.view().unwrap().rows[1].cells[0].clone();
        let after = record(vec![("state", record(vec![("item", item(2411, &[(118, 19), (126, 17)])), ("remainder", Value::Bytes(0f32.to_le_bytes().to_vec()))])), ("outcome", Value::Number(2))]);
        // The game shows the rune on the bench, then sends the outcome. The rune is of a kind
        // never seen before: its nature is still being asked when the outcome arrives.
        assert_eq!(workshop.placed(&rune(1519, 901, 126, 1)), Some(1519));
        let (click, needed) = workshop.played(&after, 1000.5, Some(290));
        assert_eq!(needed, None);
        let click = click.expect("a rune was played");
        assert_eq!((click.instance, click.rune, click.passed, click.at, click.server), (777, Some((1519, 126, 1)), true, 1000.5, Some(290)));
        assert_eq!(click.before, Some((vec![(118, 20), (126, 16)], 9.2)));
        assert_eq!(click.after, (vec![(118, 19), (126, 17)], 0.0));
        workshop.learn(1519, None);
        // The player switches to another new kind of rune: the click is credited to that one.
        workshop.placed(&rune(1523, 902, 118, 1));
        assert_eq!(workshop.played(&after, 1001.0, Some(290)).0.unwrap().rune, Some((1523, 118, 1)));
        let view = workshop.view().unwrap();
        assert_eq!((view.rows[0].value, view.rows[1].value, view.remainder), (19, 17, 0.0));
        assert_ne!(view.rows[1].cells[0], before);
    }

    #[test]
    fn a_rune_described_by_the_service_is_still_not_the_item() {
        let rune = serde_json::json!({"level": 100, "type": "Rune de forgemagie", "lines": [
            {"code": 111, "label": "PA", "sign": "+", "low": 1, "high": 1, "weight": 100}]});
        assert_eq!(Template::from_sheet(&rune), None);
    }

    #[test]
    fn something_placed_without_a_remainder_is_not_the_workshop() {
        let mut workshop = Workshop::new(Effects::parse(BUNDLED_EFFECTS).unwrap());
        let crusher = record(vec![("slot", record(vec![("item", item(2411, &[(118, 20)]))]))]);
        assert_eq!(workshop.placed(&crusher), None);
    }
}
