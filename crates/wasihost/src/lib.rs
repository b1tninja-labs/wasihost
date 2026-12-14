//! The native side of `wasihost`: a process on loopback that serves an application and offers it named, versioned,
//! explicitly granted capabilities over one WebSocket.
//!
//! ```no_run
//! use wasihost::{Host, TcpConnect};
//!
//! # fn entropy() -> [u8; 16] { unimplemented!() }
//! let running = Host::new(entropy()) // 16 octets from the operating system's secure generator
//!     .static_dir("web")
//!     .capability(TcpConnect::new(vec!["127.0.0.1:3389".into()]))
//!     .start(0)?;
//! println!("{}", running.url());
//! running.wait();
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! The token comes from the caller because `std` has no secure generator and this crate takes no third-party
//! dependency. The page's glue script (`js/wasihost.js`) is built in and served as `wasihost.js`. `DESIGN.md` has the
//! trust model and how a capability is added; `docs/protocol.md` the wire format.

mod cap;
mod capability;
mod gate;
mod http;
pub mod safepath;
mod server;
mod session;
mod sha1;
pub mod ws;

pub use cap::{FsRead, LIST, READ, STAT, TcpConnect};
pub use capability::{Capability, Channel, Fault, Sink};
pub use server::{Host, MAX_CONNECTIONS, MAX_PENDING, Running};
pub use wasihost_proto as proto;
