//! Diagnostic: listens for a few seconds and reports what was read.
//!   reader-probe <seconds> <report file>
//! Must run elevated.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use reader::capture::{local_address, Listener};
use reader::wire::typed_payload;
use reader::GAME_PORT;

fn main() {
    let mut args = std::env::args().skip(1);
    let seconds: u64 = args.next().and_then(|a| a.parse().ok()).unwrap_or(20);
    let report_path = args.next().unwrap_or_else(|| "reader-probe.txt".into());
    let report = run(seconds).unwrap_or_else(|error| format!("error: {error}\n"));
    let _ = std::fs::write(report_path, report);
}

fn run(seconds: u64) -> std::io::Result<String> {
    let interface = local_address()?;
    let mut listener = Listener::open(interface, GAME_PORT)?;
    let started = Instant::now();
    let mut counts: BTreeMap<(bool, String), (u32, usize)> = BTreeMap::new();
    let (mut frames, mut untyped) = ([0u32; 2], [0u32; 2]);
    let mut servers: BTreeMap<String, u32> = BTreeMap::new();
    while started.elapsed() < Duration::from_secs(seconds) {
        for frame in listener.poll()? {
            let side = usize::from(frame.incoming);
            frames[side] += 1;
            *servers.entry(frame.server.to_string()).or_default() += 1;
            match typed_payload(&frame.bytes) {
                Some((name, body)) => {
                    let entry = counts.entry((frame.incoming, name)).or_default();
                    entry.0 += 1;
                    entry.1 += body.len();
                }
                None => untyped[side] += 1,
            }
        }
    }
    let mut out = String::new();
    let _ = writeln!(out, "interface {interface} seconds {seconds}");
    let _ = writeln!(out, "from_server frames {} untyped {}", frames[1], untyped[1]);
    let _ = writeln!(out, "to_server frames {} untyped {}", frames[0], untyped[0]);
    for (server, count) in &servers {
        let _ = writeln!(out, "server {server} frames {count}");
    }
    for ((incoming, name), (count, bytes)) in &counts {
        let _ = writeln!(out, "{} {name} count {count} bytes {bytes}", if *incoming { "in " } else { "out" });
    }
    Ok(out)
}
