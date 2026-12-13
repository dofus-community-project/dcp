//! Read-only capture of the game's network traffic.
//!
//! Nothing is ever sent or altered: packets are observed as they pass, the game's TCP
//! streams are put back in order and cut into the messages the game exchanges with its server.

pub mod capture;
pub mod channel;
pub mod stream;
pub mod wire;

/// TCP port of the game connection.
pub const GAME_PORT: u16 = 5555;
