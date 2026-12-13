//! The channel between the capture service and the application.
//!
//! The service is the only elevated part. It hands the game's messages to the application
//! through a local named pipe, as a sequence of records:
//!
//! ```text
//! kind (1) | incoming (1) | server address (4) | server port (2) | game port (2) | unix ms (8) | length (4) | bytes
//! ```
//!
//! The first record is of kind `HELLO` and carries the version of this format, so that an
//! application never misreads a service installed by an older release. A record of kind
//! `KEEPALIVE` carries no message; it lets the service notice that the application has gone,
//! so that it stops listening.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::{Duration, Instant};

/// Name of the pipe.
pub const PIPE_PATH: &str = r"\\.\pipe\dcp-reader";

pub const KEEPALIVE: u8 = 0;
pub const MESSAGE: u8 = 1;
pub const HELLO: u8 = 2;
/// Version of the record format.
pub const VERSION: u16 = 2;
const HEADER: usize = 22;
const MAX_LENGTH: usize = 4_000_000;

/// A game message as delivered to the application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub incoming: bool,
    pub server: SocketAddrV4,
    /// Local port of the game's connection.
    pub client: u16,
    pub unix_ms: u64,
    pub bytes: Vec<u8>,
}

/// Announces the format; the service writes this first.
pub fn write_hello(out: &mut impl Write) -> io::Result<()> {
    let mut header = [0u8; HEADER];
    header[0] = HELLO;
    header[18..22].copy_from_slice(&2u32.to_le_bytes());
    out.write_all(&header)?;
    out.write_all(&VERSION.to_le_bytes())
}

pub fn write_keepalive(out: &mut impl Write) -> io::Result<()> {
    let mut header = [0u8; HEADER];
    header[0] = KEEPALIVE;
    out.write_all(&header)
}

pub fn write_record(out: &mut impl Write, record: &Record) -> io::Result<()> {
    let mut header = [0u8; HEADER];
    header[0] = MESSAGE;
    header[1] = u8::from(record.incoming);
    header[2..6].copy_from_slice(&record.server.ip().octets());
    header[6..8].copy_from_slice(&record.server.port().to_le_bytes());
    header[8..10].copy_from_slice(&record.client.to_le_bytes());
    header[10..18].copy_from_slice(&record.unix_ms.to_le_bytes());
    header[18..22].copy_from_slice(&(record.bytes.len() as u32).to_le_bytes());
    out.write_all(&header)?;
    out.write_all(&record.bytes)
}

/// Reads the next message, skipping keepalives.
pub fn read_record(input: &mut impl Read) -> io::Result<Record> {
    loop {
        let mut header = [0u8; HEADER];
        input.read_exact(&mut header)?;
        let length = u32::from_le_bytes([header[18], header[19], header[20], header[21]]) as usize;
        if length > MAX_LENGTH {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "record too large"));
        }
        let mut bytes = vec![0u8; length];
        input.read_exact(&mut bytes)?;
        if header[0] != MESSAGE {
            continue;
        }
        let address = Ipv4Addr::new(header[2], header[3], header[4], header[5]);
        return Ok(Record {
            incoming: header[1] != 0,
            server: SocketAddrV4::new(address, u16::from_le_bytes([header[6], header[7]])),
            client: u16::from_le_bytes([header[8], header[9]]),
            unix_ms: u64::from_le_bytes(header[10..18].try_into().expect("eight bytes")),
            bytes,
        });
    }
}

const PIPE_BUSY: i32 = 231;
const BUSY_RETRY: Duration = Duration::from_millis(250);
const BUSY_PATIENCE: Duration = Duration::from_secs(6);

/// Connects to the service. Fails when it is not installed or not running.
///
/// The service serves one application at a time and takes a couple of seconds to notice
/// that the previous one has gone, so a busy pipe is retried for a short while.
///
/// Fails with `InvalidData` when the service installed on this machine speaks another version
/// of the format: it then has to be reinstalled.
pub fn connect() -> io::Result<File> {
    let started = Instant::now();
    let mut pipe = loop {
        match OpenOptions::new().read(true).open(PIPE_PATH) {
            Err(error) if error.raw_os_error() == Some(PIPE_BUSY) && started.elapsed() < BUSY_PATIENCE => {
                std::thread::sleep(BUSY_RETRY);
            }
            outcome => break outcome?,
        }
    };
    read_hello(&mut pipe)?;
    Ok(pipe)
}

fn read_hello(input: &mut impl Read) -> io::Result<()> {
    let outdated = || io::Error::new(io::ErrorKind::InvalidData, "capture service of another version");
    // An older service starts with a shorter header: read only what both versions have.
    let mut start = [0u8; 20];
    input.read_exact(&mut start)?;
    if start[0] != HELLO {
        return Err(outdated());
    }
    let mut rest = [0u8; HEADER - 20 + 2];
    input.read_exact(&mut rest)?;
    if u16::from_le_bytes([rest[2], rest[3]]) != VERSION {
        return Err(outdated());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_survive_the_round_trip_and_keepalives_are_skipped() {
        let record = Record {
            incoming: true,
            server: SocketAddrV4::new(Ipv4Addr::new(52, 31, 96, 105), 5555),
            client: 61_234,
            unix_ms: 1_796_000_000_123,
            bytes: vec![1, 2, 3],
        };
        let mut wire = Vec::new();
        write_keepalive(&mut wire).unwrap();
        write_record(&mut wire, &record).unwrap();
        assert_eq!(read_record(&mut wire.as_slice()).unwrap(), record);
    }

    #[test]
    fn a_service_of_another_version_is_recognised_as_such() {
        let mut current = Vec::new();
        write_hello(&mut current).unwrap();
        assert!(read_hello(&mut current.as_slice()).is_ok());
        // What the first release sent: a keepalive with a 20-byte header.
        let older = [0u8; 40];
        assert_eq!(read_hello(&mut older.as_slice()).unwrap_err().kind(), io::ErrorKind::InvalidData);
    }
}
