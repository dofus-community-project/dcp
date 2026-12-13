//! The formula must give the same chances as the reference implementation it was written
//! from: `odds_vectors.json` holds 400 random items with the chances that implementation gives.

use forge::{odds, Line};

#[test]
fn agrees_with_the_reference_implementation() {
    let cases: serde_json::Value = serde_json::from_str(include_str!("odds_vectors.json")).expect("vectors");
    let cases = cases.as_array().expect("list of cases");
    assert_eq!(cases.len(), 400);
    for (index, case) in cases.iter().enumerate() {
        let lines: Vec<Line> = case["lines"]
            .as_array()
            .expect("lines")
            .iter()
            .map(|line| Line {
                value: line[0].as_i64().unwrap() as i32,
                min: line[1].as_i64().unwrap() as i32,
                max: line[2].as_i64().unwrap() as i32,
                weight: line[3].as_f64().unwrap(),
                exotic: line[4] == 1,
                heavy: line[5] == 1,
                action_or_movement: line[6] == 1,
            })
            .collect();
        let found = odds(&lines, case["level"].as_u64().unwrap() as u32, case["target"].as_u64().unwrap() as usize, case["power"].as_i64().unwrap() as i32);
        let expected: Vec<f64> = case["odds"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        for (got, wanted) in [found.critical, found.neutral, found.failure].iter().zip(&expected) {
            assert!((got - wanted).abs() < 1e-6, "case {index}: {found:?} instead of {expected:?}");
        }
    }
}
