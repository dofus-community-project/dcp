//! Chances of a rune passing.
//!
//! The formula is the community's reference model of the game's rune workshop: it is known to
//! fit high-level items and to be off on light low-level ones, which is why every outcome read
//! from the game is kept to refit it.
//!
//! A rune either passes without loss (critical success), passes while the item gives back
//! weight elsewhere (neutral success), or fails and the item still gives back weight.

mod effects;

pub use effects::{Effect, Effects, BUNDLED_EFFECTS};

/// One line of an item.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub value: i32,
    /// Lowest and highest natural roll; both zero for a line the item does not naturally have.
    pub min: i32,
    pub max: i32,
    /// Weight of one point.
    pub weight: f64,
    /// The item does not naturally have this line.
    pub exotic: bool,
    /// Exotic line with fixed odds (action points, movement points, range).
    pub heavy: bool,
    /// Action or movement points: once present as an exotic line, the item counts as full.
    pub action_or_movement: bool,
}

/// Chances of the three outcomes, each between 0 and 1, summing to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Odds {
    pub critical: f64,
    pub neutral: f64,
    pub failure: f64,
}

impl Odds {
    /// Chance that the rune passes, with or without loss.
    pub fn passing(&self) -> f64 {
        self.critical + self.neutral
    }
}

const EPSILON: f64 = 1e-9;

/// Chances of a rune of `power` on line `target` of an item of `level`.
pub fn odds(lines: &[Line], level: u32, target: usize, power: i32) -> Odds {
    let natural = |line: &Line| !line.exotic && line.max >= 0;
    let held = |line: &Line| f64::from(line.value.clamp(0, line.max.max(0)));
    let full = lines.iter().any(|line| line.exotic && line.action_or_movement && line.value > 0);
    let (mut current, mut highest) = (0.0, 0.0);
    for line in lines.iter().filter(|line| natural(line)) {
        current += line.weight * held(line);
        highest += line.weight * f64::from(line.max);
    }
    let line = &lines[target];
    let (weight, value, power_f) = (line.weight, f64::from(line.value), f64::from(power));
    let (own_current, own_highest) =
        if natural(line) { (weight * held(line), weight * f64::from(line.max)) } else { (0.0, 0.0) };
    let rest = highest - own_highest;
    // How full the other lines are: the fuller the item, the harder the rune.
    let mut filled = if rest > 0.0 { (current - own_current) / rest } else { 0.0 };

    let share = |critical: f64, neutral: f64| Odds {
        critical: critical / 100.0,
        neutral: neutral / 100.0,
        failure: (100.0 - critical - neutral) / 100.0,
    };

    if line.exotic {
        if line.heavy {
            return share(1.5, 0.0);
        }
        let added = (value + power_f) * weight;
        let mut base = if added <= 2.0 {
            57.0
        } else if added <= 15.0 {
            57.0 - (added - 2.0) * 38.0 / 13.0
        } else if added < 25.0 {
            19.0 - (added - 15.0) * 1.9
        } else {
            0.0
        };
        if level < 100 && added <= 50.0 {
            base = base.max(8.0 + (3.0 - 8.0) * (added - 25.0) / 25.0);
        }
        if base <= 0.0 {
            return share(1.0, 0.0);
        }
        let adjusted = (0.077 * base).max(1.0) + 0.923 * base;
        let ratio = adjusted / (100.0 - adjusted) * (1.2 * (0.85 - filled)).exp();
        let passing = (100.0 * ratio / (1.0 + ratio)).max(1.0);
        let critical = (0.077 * passing).max(1.0);
        return share(critical, passing - critical);
    }

    if full {
        filled = 1.0;
    }
    let after = line.value + power;
    let over = after > line.max;
    let mut difficulty = 5.0 + 4.0 * power_f * weight * (value / power_f - 14.0).max(0.0) + 60.0 * filled.powi(12);
    if over {
        difficulty += 65.0 + 4.0 * (f64::from(after - line.max) * weight).max(0.0);
    } else if line.max != line.min && f64::from(after - line.min) / f64::from(line.max - line.min) >= 0.8 - EPSILON {
        difficulty += 45.0;
    }
    if level < 170 {
        difficulty -= 20.0 * (1.1 - filled).max(0.0);
    }
    if level < 100 {
        difficulty -= 15.0;
    }
    let critical = ((100.0 - difficulty) / 2.0).max(2.0);
    let neutral = if over {
        (40.0 - 0.375 * (difficulty - 100.0)).max(5.0)
    } else if difficulty <= 100.0 {
        (100.0 - critical).min(50.0)
    } else {
        50.0 - 0.375 * (difficulty - 100.0)
    };
    share(critical, neutral.clamp(0.0, 100.0 - critical))
}
