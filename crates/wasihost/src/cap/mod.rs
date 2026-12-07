//! The capabilities the host ships: one capability, one module.

mod fsread;
mod tcp;

pub use fsread::{FsRead, LIST, READ, STAT};
pub use tcp::TcpConnect;
