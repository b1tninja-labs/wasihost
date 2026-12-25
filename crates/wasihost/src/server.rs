//! The server: what a program builds, starts and waits on.

use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use crate::capability::Capability;
use crate::gate;
use crate::proto::{Message, Offer, VERSION};

/// The most admitted connections served at once, pages and sockets together: those whose request showed the run's token.
pub const MAX_CONNECTIONS: usize = 32;

/// The most connections held that have not been admitted. A newer one ends the oldest, or one already refused.
pub const MAX_PENDING: usize = 32;

/// The glue script, served as `wasihost.js`.
pub(crate) const GLUE: &str = include_str!("../js/wasihost.js");

pub(crate) struct File {
    pub(crate) name: String,
    pub(crate) content_type: &'static str,
    pub(crate) body: Vec<u8>,
}

/// What every connection reads.
pub(crate) struct Shared {
    pub(crate) token: String,
    pub(crate) port: u16,
    pub(crate) static_dir: Option<PathBuf>,
    pub(crate) files: Vec<File>,
    pub(crate) capabilities: Vec<Box<dyn Capability>>,
    /// The encoded `Welcome`, made by [`Host::start`].
    pub(crate) welcome: Vec<u8>,
}

/// A host being set up. Nothing is granted but what is added here.
pub struct Host {
    shared: Shared,
}

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Host({} capabilities, token redacted)",
            self.shared.capabilities.len()
        )
    }
}

impl Host {
    /// A host whose URL token is `token`, which must be fresh secure random octets for each run.
    #[must_use]
    pub fn new(token: [u8; 16]) -> Self {
        use std::fmt::Write as _;
        let token = token.iter().fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        });
        Self {
            shared: Shared {
                token,
                port: 0,
                static_dir: None,
                files: Vec::new(),
                capabilities: Vec::new(),
                welcome: Vec::new(),
            },
        }
    }

    /// Serves the files under `dir` (`index.html` for the root).
    #[must_use]
    pub fn static_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.shared.static_dir = Some(dir.into());
        self
    }

    /// Serves `body` from memory as `name`, before the static directory is looked at.
    #[must_use]
    pub fn file(mut self, name: &str, content_type: &'static str, body: Vec<u8>) -> Self {
        self.shared.files.push(File {
            name: name.into(),
            content_type,
            body,
        });
        self
    }

    /// Offers a capability.
    #[must_use]
    pub fn capability(mut self, capability: impl Capability + 'static) -> Self {
        self.shared.capabilities.push(Box::new(capability));
        self
    }

    /// Listens on `127.0.0.1:port` (0 for any free port) and serves on threads of its own.
    ///
    /// # Errors
    /// The listener's, or [`io::ErrorKind::InvalidInput`] when what the capabilities offer does not fit in a `Welcome`:
    /// more than 255 capabilities or grants of one, or a message over [`crate::proto::MAX_MESSAGE`] octets.
    pub fn start(mut self, port: u16) -> io::Result<Running> {
        let offers = self
            .shared
            .capabilities
            .iter()
            .map(|c| Offer {
                name: c.name().into(),
                version: c.version(),
                grants: c.grants(),
            })
            .collect();
        self.shared.welcome = Message::Welcome {
            version: VERSION,
            offers,
        }
        .encode()
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "the capabilities and grants do not fit in a welcome",
            )
        })?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let addr = listener.local_addr()?;
        self.shared.port = addr.port();
        let shared = Arc::new(self.shared);
        let stop = Arc::new(AtomicBool::new(false));
        let listener = Arc::new(listener);
        let accept = {
            let (listener, shared, stop) = (
                Arc::clone(&listener),
                Arc::clone(&shared),
                Arc::clone(&stop),
            );
            thread::spawn(move || gate::run(&listener, &shared, &stop))
        };
        Ok(Running {
            addr,
            shared,
            stop,
            accept: Some(accept),
            _listener: listener,
        })
    }
}

/// A running host. Dropping it stops accepting and ends the connections that are not admitted; admitted ones end when
/// their peers do.
pub struct Running {
    addr: SocketAddr,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
    /// Held so that the port stays open until the wake-up connect in `drop` has reached it.
    _listener: Arc<TcpListener>,
}

impl std::fmt::Debug for Running {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Running({}, token redacted)", self.addr)
    }
}

impl Running {
    /// The listening address.
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The URL token. As private as everything the capabilities reach.
    #[must_use]
    pub fn token(&self) -> &str {
        &self.shared.token
    }

    /// The URL to open.
    #[must_use]
    pub fn url(&self) -> String {
        std::format!("http://{}/{}/", self.addr, self.shared.token)
    }

    /// Serves until the process ends.
    pub fn wait(mut self) {
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(t) = self.accept.take() {
            self.stop.store(true, Ordering::SeqCst);
            // Wakes the blocked accept. Where that fails (no local port left, say), joining would wait for some other
            // connection, so the thread is left to stop at the next one.
            if TcpStream::connect(self.addr).is_ok() {
                let _ = t.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dropping wakes the accept thread with a connection. Were the listener the thread's alone, a thread that saw
    /// `stop` while polling would close it first, and on Windows a connect to a closed port takes seconds to fail.
    #[test]
    fn the_listener_outlives_the_accept_thread() {
        let mut running = Host::new([0; 16]).start(0).unwrap();
        running.stop.store(true, Ordering::SeqCst);
        let _wake = TcpStream::connect(running.addr).unwrap();
        running.accept.take().unwrap().join().unwrap();
        TcpStream::connect(running.addr).expect("the listener was closed with the thread");
    }
}
