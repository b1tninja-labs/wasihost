//! The protocol between a `wasihost` host and the page that uses it: message types, their encoding and the limits.
//! No I/O belongs in this crate.
#![no_std]

extern crate alloc;

mod message;

pub use message::{
    Code, MAX_CHANNELS, MAX_DATA, MAX_MESSAGE, Malformed, Message, Offer, Reader, VERSION, WINDOW,
};
