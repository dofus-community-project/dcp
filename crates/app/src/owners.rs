//! Which program a connection of the game belongs to.
//!
//! Several games can run at once, each in its own window and with its own connection. What
//! the game's server says on one connection is about the window of the program that holds
//! it: Windows tells, for every connection of the machine, the program it belongs to, and when
//! a program started. That is all that is asked of it, and nothing is read from the program
//! itself.

use std::net::Ipv4Addr;

use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, FILETIME, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_CONNECTIONS};
use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

/// The state of a connection that is open both ways, as Windows numbers them. One that is
/// closing, or lingers after its end, is listed for a while yet: it does not count.
const ESTABLISHED: u32 = 5;
/// IPv4, as Windows numbers address families.
const IPV4: u32 = 2;

/// One connection of the machine, as Windows lists it: where it leaves from, where it goes,
/// and the program that holds it (its process identifier).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Held {
    pub local_port: u16,
    pub remote: Ipv4Addr,
    pub remote_port: u16,
    pub program: u32,
}

/// Every open connection Windows lists at this instant. `None` when the list could not be read:
/// that says nothing about any connection, and is never taken for "it has ended".
pub fn connections() -> Option<Vec<Held>> {
    let mut size = 0u32;
    // The first call only says how much room the list needs.
    let asked = unsafe { GetExtendedTcpTable(None, &mut size, false, IPV4, TCP_TABLE_OWNER_PID_CONNECTIONS, 0) };
    if asked != ERROR_INSUFFICIENT_BUFFER.0 || size == 0 {
        return None;
    }
    // Room to spare: connections may have opened between the two calls. Aligned as the list is.
    let mut buffer = vec![0u32; size as usize / 4 + 256];
    let mut size = (buffer.len() * 4) as u32;
    if unsafe { GetExtendedTcpTable(Some(buffer.as_mut_ptr().cast()), &mut size, false, IPV4, TCP_TABLE_OWNER_PID_CONNECTIONS, 0) } != NO_ERROR.0 {
        return None;
    }
    let table = buffer.as_ptr().cast::<MIB_TCPTABLE_OWNER_PID>();
    let rows = unsafe { std::slice::from_raw_parts((*table).table.as_ptr(), (*table).dwNumEntries as usize) };
    Some(rows.iter().filter(|row| row.dwState == ESTABLISHED).map(held).collect())
}

/// The program that holds the connection leaving from `local_port` towards `remote`, as its
/// process identifier. `None` when Windows does not list it (it has just closed, or the
/// list could not be read).
#[cfg(test)]
pub fn owner(local_port: u16, remote: Ipv4Addr, remote_port: u16) -> Option<u32> {
    connections()?.iter().find(|held| (held.local_port, held.remote, held.remote_port) == (local_port, remote, remote_port)).map(|held| held.program)
}

/// When the program numbered `program` started, in milliseconds since 1970, as Windows tells.
/// `None` when it does not (the program has ended, or may not be asked).
pub fn started(program: u32) -> Option<u64> {
    let (mut created, mut ended, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, program).ok()?;
        let told = GetProcessTimes(process, &mut created, &mut ended, &mut kernel, &mut user);
        let _ = CloseHandle(process);
        told.ok()?;
    }
    unix_ms(created)
}

/// Windows counts time in tenths of microseconds since 1601.
fn unix_ms(time: FILETIME) -> Option<u64> {
    const FROM_1601: u64 = 116_444_736_000_000_000;
    ((u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)).checked_sub(FROM_1601)).map(|tenths| tenths / 10_000)
}

/// Windows keeps addresses and ports as they travel: most significant byte first.
fn held(row: &MIB_TCPROW_OWNER_PID) -> Held {
    Held { local_port: u16::from_be(row.dwLocalPort as u16), remote: Ipv4Addr::from(u32::from_be(row.dwRemoteAddr)), remote_port: u16::from_be(row.dwRemotePort as u16), program: row.dwOwningPid }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    #[test]
    fn a_connection_of_this_program_is_found_to_be_its_own() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("listening");
        let target = listener.local_addr().expect("address");
        let stream = TcpStream::connect(target).expect("connected");
        let local = stream.local_addr().expect("address").port();
        assert_eq!(owner(local, Ipv4Addr::LOCALHOST, target.port()), Some(std::process::id()));
        // Eight connections at once: each is told apart by the port it leaves from.
        let more: Vec<TcpStream> = (0..8).map(|_| TcpStream::connect(target).expect("connected")).collect();
        for one in &more {
            assert_eq!(owner(one.local_addr().expect("address").port(), Ipv4Addr::LOCALHOST, target.port()), Some(std::process::id()));
        }
        assert_eq!(owner(local, Ipv4Addr::new(192, 0, 2, 1), target.port()), None);
        // Once closed, Windows lists it no more: that is how an ended connection is known.
        drop(stream);
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(owner(local, Ipv4Addr::LOCALHOST, target.port()), None);
    }

    #[test]
    fn a_program_is_told_to_have_started_before_now() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("clock").as_millis() as u64;
        let this = started(std::process::id()).expect("this program");
        assert!(this <= now && now - this < 24 * 3600 * 1000);
        // The first second of 1970, as Windows writes it, and a time before 1970.
        assert_eq!(unix_ms(FILETIME { dwLowDateTime: (116_444_736_010_000_000u64 & 0xffff_ffff) as u32, dwHighDateTime: (116_444_736_010_000_000u64 >> 32) as u32 }), Some(1_000));
        assert_eq!(unix_ms(FILETIME::default()), None);
    }

    #[test]
    fn rows_are_read_in_the_order_bytes_travel() {
        let row = MIB_TCPROW_OWNER_PID { dwState: 5, dwLocalAddr: 0, dwLocalPort: u32::from(50_123u16.to_be()), dwRemoteAddr: u32::from(Ipv4Addr::new(10, 1, 2, 3)).to_be(), dwRemotePort: u32::from(5555u16.to_be()), dwOwningPid: 42 };
        assert_eq!(held(&row), Held { local_port: 50_123, remote: Ipv4Addr::new(10, 1, 2, 3), remote_port: 5555, program: 42 });
    }
}
