//! Packet capture with what Windows provides, no third-party driver.
//!
//! A raw socket in "receive all" mode sees the machine's IPv4 traffic in both directions.
//! Windows only grants it to an elevated process, which is why capture runs in a small
//! dedicated service installed once.

use std::collections::HashMap;
use std::io::{self, Read};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::os::windows::io::AsRawSocket;
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};
use windows::Win32::Networking::WinSock::{WSAIoctl, SIO_RCVALL, SOCKET};

use crate::stream::Stream;

const RECEIVE_ALL_ON: u32 = 1;

/// A TCP segment of the game connection.
#[derive(Debug)]
pub struct Segment<'a> {
    pub source: SocketAddrV4,
    pub destination: SocketAddrV4,
    pub sequence: u32,
    pub payload: &'a [u8],
}

/// A complete game message, as cut from the stream.
#[derive(Debug)]
pub struct Frame {
    /// True when the message comes from the game server.
    pub incoming: bool,
    pub server: SocketAddrV4,
    /// Local port of the game's connection: tells apart several games running at once.
    pub client: u16,
    pub bytes: Vec<u8>,
}

/// Address of the network interface the machine reaches the internet with.
pub fn local_address() -> io::Result<Ipv4Addr> {
    let probe = UdpSocket::bind("0.0.0.0:0")?;
    probe.connect("192.0.2.1:9")?; // no packet is sent: this only selects the route
    match probe.local_addr()?.ip() {
        IpAddr::V4(address) => Ok(address),
        IpAddr::V6(_) => Err(io::Error::other("no IPv4 route")),
    }
}

/// Listens to one interface and rebuilds the game's messages.
pub struct Listener {
    socket: Socket,
    port: u16,
    streams: HashMap<(SocketAddrV4, SocketAddrV4), Stream>,
    buffer: Vec<u8>,
}

impl Listener {
    pub fn open(interface: Ipv4Addr, port: u16) -> io::Result<Self> {
        let socket = Socket::new(Domain::IPV4, Type::RAW, Some(Protocol::from(0)))?;
        socket.bind(&SocketAddr::from((interface, 0)).into())?;
        let mut returned = 0u32;
        let failed = unsafe {
            WSAIoctl(
                SOCKET(socket.as_raw_socket() as usize),
                SIO_RCVALL,
                Some(std::ptr::from_ref(&RECEIVE_ALL_ON).cast()),
                std::mem::size_of::<u32>() as u32,
                None,
                0,
                &mut returned,
                None,
                None,
            )
        };
        if failed != 0 {
            return Err(io::Error::last_os_error());
        }
        socket.set_read_timeout(Some(Duration::from_millis(500)))?;
        Ok(Self { socket, port, streams: HashMap::new(), buffer: vec![0; 65_536] })
    }

    /// Waits for the next packet (up to the read timeout) and returns the messages it completes.
    pub fn poll(&mut self) -> io::Result<Vec<Frame>> {
        let size = match (&self.socket).read(&mut self.buffer) {
            Ok(size) => size,
            Err(error) if matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => {
                return Ok(Vec::new())
            }
            Err(error) => return Err(error),
        };
        let Some(segment) = parse_segment(&self.buffer[..size], self.port) else {
            return Ok(Vec::new());
        };
        if segment.payload.is_empty() {
            return Ok(Vec::new());
        }
        let incoming = segment.source.port() == self.port;
        let (server, client) =
            if incoming { (segment.source, segment.destination.port()) } else { (segment.destination, segment.source.port()) };
        let stream = self.streams.entry((segment.source, segment.destination)).or_default();
        Ok(stream
            .feed(segment.sequence, segment.payload)
            .into_iter()
            .map(|bytes| Frame { incoming, server, client, bytes })
            .collect())
    }
}

/// Extracts the TCP segment of an IPv4 packet when one of its ports is the game's.
pub fn parse_segment(packet: &[u8], port: u16) -> Option<Segment<'_>> {
    if packet.len() < 40 || packet[0] >> 4 != 4 || packet[9] != 6 {
        return None;
    }
    let header = usize::from(packet[0] & 0x0f) * 4;
    let total = usize::from(u16::from_be_bytes([packet[2], packet[3]])).min(packet.len());
    let tcp = packet.get(header..total)?;
    if tcp.len() < 20 {
        return None;
    }
    let source_port = u16::from_be_bytes([tcp[0], tcp[1]]);
    let destination_port = u16::from_be_bytes([tcp[2], tcp[3]]);
    if source_port != port && destination_port != port {
        return None;
    }
    let offset = usize::from(tcp[12] >> 4) * 4;
    Some(Segment {
        source: SocketAddrV4::new(Ipv4Addr::new(packet[12], packet[13], packet[14], packet[15]), source_port),
        destination: SocketAddrV4::new(Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]), destination_port),
        sequence: u32::from_be_bytes([tcp[4], tcp[5], tcp[6], tcp[7]]),
        payload: tcp.get(offset..)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet(source_port: u16, destination_port: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; 40];
        out[0] = 0x45;
        out[9] = 6;
        out[12..16].copy_from_slice(&[10, 0, 0, 1]);
        out[16..20].copy_from_slice(&[10, 0, 0, 2]);
        out[20..22].copy_from_slice(&source_port.to_be_bytes());
        out[22..24].copy_from_slice(&destination_port.to_be_bytes());
        out[24..28].copy_from_slice(&7u32.to_be_bytes());
        out[32] = 5 << 4;
        out.extend_from_slice(payload);
        let total = out.len() as u16;
        out[2..4].copy_from_slice(&total.to_be_bytes());
        out
    }

    #[test]
    fn keeps_only_the_game_port() {
        let bytes = packet(5555, 60_000, &[1, 2, 3]);
        let segment = parse_segment(&bytes, 5555).expect("game segment");
        assert_eq!(segment.source, SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 1), 5555));
        assert_eq!((segment.sequence, segment.payload), (7, &[1u8, 2, 3][..]));
        assert!(parse_segment(&packet(443, 60_000, &[1]), 5555).is_none());
    }
}
