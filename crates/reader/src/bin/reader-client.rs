//! Diagnostic: reads from the service as the application would, without elevation.
//!   reader-client <seconds>

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use reader::channel::{connect, read_record};
use reader::wire::typed_payload;

fn main() {
    let seconds: u64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(20);
    let mut pipe = match connect() {
        Ok(pipe) => pipe,
        Err(error) => {
            println!("service unreachable: {error}");
            return;
        }
    };
    let started = Instant::now();
    let (mut incoming, mut outgoing, mut untyped) = (0u32, 0u32, 0u32);
    let mut kinds = BTreeSet::new();
    let mut servers = BTreeSet::new();
    while started.elapsed() < Duration::from_secs(seconds) {
        match read_record(&mut pipe) {
            Ok(record) => {
                if record.incoming { incoming += 1 } else { outgoing += 1 }
                servers.insert(record.server.to_string());
                match typed_payload(&record.bytes) {
                    Some((name, _)) => { kinds.insert(name); }
                    None => untyped += 1,
                }
            }
            Err(error) => {
                println!("channel closed: {error}");
                break;
            }
        }
    }
    println!("from_server {incoming} to_server {outgoing} untyped {untyped} kinds {} servers {servers:?}", kinds.len());
}
