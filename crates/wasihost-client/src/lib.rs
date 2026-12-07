//! The small client side of `wasihost` that a WebAssembly app bolts on: a state machine that speaks the protocol of
//! `wasihost-proto` over a WebSocket the embedding page owns. No I/O.
//!
//! The module also exports the `wh_*` functions that the host's `wasihost.js` calls; that file lists them.
#![no_std]

extern crate alloc;

mod client;

pub use client::{Client, Event, Fatal, MAX_BACKLOG};
pub use wasihost_proto as proto;
