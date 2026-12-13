//! Diagnostic: runs the definitions over recorded traffic.
//!   protocol-probe <file.jsonl>...
//! Each line of a recording is `{"t": seconds, "in": bool, "type": name, "raw": hex frame}`.
//! Prints `line direction name reference` for every recognised message.
//!
//!   protocol-probe --described <file.jsonl>...
//! Adds two columns: the body as the game sent it and the body with only the fields the
//! definitions describe, in hexadecimal. The second is all that may ever leave the machine.

use protocol::{Definitions, Direction, BUNDLED};
use reader::wire::typed_payload;

fn main() {
    let definitions = Definitions::parse(BUNDLED).expect("bundled definitions are valid");
    let described = std::env::args().any(|argument| argument == "--described");
    let hex = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    for path in std::env::args().skip(1).filter(|argument| argument != "--described") {
        let text = std::fs::read_to_string(&path).expect("readable recording");
        for (index, line) in text.lines().enumerate() {
            let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else {
                continue;
            };
            let (Some(incoming), Some(raw)) = (entry["in"].as_bool(), entry["raw"].as_str()) else {
                continue;
            };
            let frame: Vec<u8> = (0..raw.len() / 2).filter_map(|i| u8::from_str_radix(&raw[2 * i..2 * i + 2], 16).ok()).collect();
            let Some((_, body)) = typed_payload(&frame) else {
                continue;
            };
            let direction = if incoming { Direction::In } else { Direction::Out };
            if let Some(found) = definitions.recognise(direction, body) {
                let (way, about) = (if incoming { "in" } else { "out" }, found.reference.map_or("-".into(), |r| r.to_string()));
                match definitions.described(direction, body).filter(|_| described) {
                    Some(kept) => println!("{index} {way} {} {about} {} {}", found.name, hex(body), hex(&kept)),
                    None => println!("{index} {way} {} {about}", found.name),
                }
            }
        }
    }
}
