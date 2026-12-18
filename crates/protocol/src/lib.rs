//! Recognises the game's messages from definitions that are data, not code.
//!
//! The game scrambles the names of its messages and changes them with every update, so a
//! message is recognised by its structure: which fields it has, of which kind, how many times,
//! and what they contain. Those structures are described in a definitions file that the
//! application downloads, so that a game update is followed without reinstalling anything.
//!
//! A definition also names the fields worth keeping. Matching a message against it yields a
//! [`Value`] tree with those names.

mod definitions;
mod matcher;

pub use definitions::{Definitions, Direction, Server};
pub use matcher::{with_zero, without_field, Recognised, Value};

/// The definitions shipped with this build, used until newer ones are downloaded.
pub const BUNDLED: &str = include_str!("../../../definitions/messages.json");
