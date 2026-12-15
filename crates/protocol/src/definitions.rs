//! The definitions file.

use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct Definitions {
    /// Format of this file.
    pub version: u32,
    /// Game version the shapes were checked against.
    pub game: String,
    /// Game servers and their host names.
    #[serde(default)]
    pub servers: Vec<Server>,
    pub messages: Vec<MessageRule>,
    /// Shapes used in several places, referred to with `{ "$ref": name }`.
    #[serde(default)]
    pub shapes: BTreeMap<String, Shape>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Server {
    pub id: u32,
    pub name: String,
    /// The server's own host name: the addresses it answers from are the ones this name
    /// resolves to, and no two servers share one.
    pub host: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    /// From the game server.
    In,
    /// From the game.
    Out,
}

#[derive(Debug, Deserialize)]
pub struct MessageRule {
    pub name: String,
    pub direction: Direction,
    /// False for the messages exchanged with the connection server, which are not wrapped in
    /// a typed envelope: the rule then applies to the whole frame.
    #[serde(default = "enveloped")]
    pub envelope: bool,
    /// Smallest body worth examining.
    #[serde(default)]
    pub min_bytes: usize,
    /// Name of the kept value that says what the message is about. Every occurrence of that
    /// name in the message must carry the same value.
    #[serde(default)]
    pub reference: Option<String>,
    pub shape: ShapeRef,
}

fn enveloped() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum ShapeRef {
    Named {
        #[serde(rename = "$ref")]
        name: String,
    },
    Inline(Shape),
}

#[derive(Debug, Deserialize)]
pub struct Shape {
    /// When set, a field that is not described makes the message something else.
    #[serde(default)]
    pub closed: bool,
    /// Smallest number of fields, all counted.
    #[serde(default)]
    pub min_fields: usize,
    /// Field number → what that field must be.
    pub fields: BTreeMap<String, FieldRule>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Wire {
    Varint,
    Bytes,
    Fixed32,
    Fixed64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Text {
    /// `2026-12-09T13:24:35…`
    Timestamp,
    /// A host name: letters, digits, dots and hyphens.
    Host,
    /// A whole number written in digits, and nothing else: kept as a number. The game words
    /// some of what it tells the player as a numbered sentence with values to fill in; this
    /// only accepts a value that cannot be a name or any other text.
    Digits,
}

#[derive(Debug, Default, Deserialize)]
pub struct Packed {
    #[serde(default)]
    pub min: usize,
    #[serde(default)]
    pub max: Option<usize>,
}

#[derive(Debug, Deserialize)]
pub struct FieldRule {
    pub wire: Wire,
    /// Fewest occurrences.
    #[serde(default)]
    pub min: usize,
    /// Most occurrences; a field that can occur once at most is kept as a single value.
    #[serde(default)]
    pub max: Option<usize>,
    /// Name under which the field is kept; fields without a name are checked and dropped.
    #[serde(default, rename = "as")]
    pub name: Option<String>,
    /// Kept for the use of this machine alone: never part of what may leave it (see
    /// `Definitions::described`), whatever is done with the message.
    #[serde(default)]
    pub local: bool,
    /// For a varint: the only accepted value.
    #[serde(default)]
    pub equals: Option<u64>,
    /// For bytes: a nested message.
    #[serde(default)]
    pub message: Option<Box<ShapeRef>>,
    /// For bytes: a run of varints.
    #[serde(default)]
    pub packed: Option<Packed>,
    /// For bytes: text of a given form.
    #[serde(default)]
    pub text: Option<Text>,
    /// Kept only beside a given value of another field of the same message: anywhere else the
    /// field is taken as not described. The game uses one field for the details of several
    /// kinds of effect; this keeps the details of some kinds and none of the others.
    #[serde(default)]
    pub only_with: Option<OnlyWith>,
}

/// The field, a varint of the same message, and the values it must hold.
#[derive(Debug, Deserialize)]
pub struct OnlyWith {
    pub field: u64,
    pub values: Vec<u64>,
}

impl Definitions {
    pub fn parse(text: &str) -> Result<Self, String> {
        let parsed: Self = serde_json::from_str(text).map_err(|error| error.to_string())?;
        parsed.check()?;
        Ok(parsed)
    }

    pub(crate) fn resolve<'a>(&'a self, shape: &'a ShapeRef) -> Option<&'a Shape> {
        match shape {
            ShapeRef::Inline(shape) => Some(shape),
            ShapeRef::Named { name } => self.shapes.get(name),
        }
    }

    /// Rejects a file the matcher could not apply: a broken file must never replace a working one.
    fn check(&self) -> Result<(), String> {
        fn walk(all: &Definitions, shape: &ShapeRef, depth: u8) -> Result<(), String> {
            let shape = all.resolve(shape).ok_or("unknown shape reference")?;
            if depth > 8 {
                return Err("shapes nested too deep".into());
            }
            for (number, rule) in &shape.fields {
                number.parse::<u64>().map_err(|_| format!("field number expected, got {number:?}"))?;
                if rule.max.is_some_and(|max| max < rule.min) {
                    return Err(format!("field {number}: max below min"));
                }
                let payloads = usize::from(rule.message.is_some()) + usize::from(rule.packed.is_some()) + usize::from(rule.text.is_some());
                if payloads > 1 || (payloads == 1 && rule.wire != Wire::Bytes) {
                    return Err(format!("field {number}: one content rule at most, on bytes only"));
                }
                if let Some(with) = &rule.only_with {
                    let beside = shape.fields.get(&with.field.to_string());
                    if rule.min > 0 || with.values.is_empty() || !beside.is_some_and(|beside| beside.wire == Wire::Varint && beside.only_with.is_none()) {
                        return Err(format!("field {number}: kept beside field {}, which must be a varint of the same message, with values, and the field itself optional", with.field));
                    }
                }
                if let Some(inner) = &rule.message {
                    walk(all, inner, depth + 1)?;
                }
            }
            Ok(())
        }
        for message in &self.messages {
            walk(self, &message.shape, 0).map_err(|error| format!("{}: {error}", message.name))?;
        }
        Ok(())
    }
}
