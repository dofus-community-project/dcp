//! What each of the game's effects is for the workshop: its weight and the runes that give it.
//!
//! The table is data, shipped with the application and replaceable without reinstalling it.

use std::collections::HashMap;

use serde::Deserialize;

/// The table shipped with this build.
pub const BUNDLED_EFFECTS: &str = include_str!("../../../definitions/effects.json");

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Effect {
    /// The game's identifier of the effect.
    pub effect: u64,
    /// Name of the characteristic, shared by an effect and its negative counterpart.
    pub stat: String,
    /// The effect lowers the characteristic.
    pub negative: bool,
    /// Weight of one point.
    pub weight: f64,
    /// Power of the runes that give it, smallest first.
    pub runes: Vec<i32>,
    pub heavy: bool,
    pub action_or_movement: bool,
}

#[derive(Debug, Default)]
pub struct Effects(HashMap<u64, Effect>);

impl Effects {
    pub fn parse(text: &str) -> Result<Self, String> {
        let rows: Vec<Effect> = serde_json::from_str(text).map_err(|error| error.to_string())?;
        Ok(Self(rows.into_iter().map(|row| (row.effect, row)).collect()))
    }

    pub fn get(&self, effect: u64) -> Option<&Effect> {
        self.0.get(&effect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_table_knows_the_common_runes() {
        let effects = Effects::parse(BUNDLED_EFFECTS).expect("bundled table is valid");
        let vitality = effects.get(125).expect("vitality");
        assert_eq!((vitality.weight, vitality.runes.as_slice(), vitality.negative), (0.2, &[5, 15, 50][..], false));
        assert!(effects.get(111).expect("action points").heavy);
        assert!(effects.get(153).expect("negative vitality").negative);
    }
}
