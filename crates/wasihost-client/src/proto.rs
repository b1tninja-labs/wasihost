//! The protocol between a `wasihost` host and the page that uses it: message types, their encoding and the limits.
//! `docs/protocol.md` describes it. No I/O belongs in this module.

mod message;

pub use message::{
    Code, MAX_CHANNELS, MAX_DATA, MAX_MESSAGE, Malformed, Message, Offer, Reader, VERSION, WINDOW,
};
