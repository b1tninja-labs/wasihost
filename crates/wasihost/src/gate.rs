//! Which connections are held, and which of them get a thread.
//!
//! A connection whose request head has not yet shown the run's token has no thread: the accepting thread reads all of
//! them without blocking, and looks at each between one accept and the next. There are at most [`MAX_PENDING`]; a newer
//! one ends one that already has its refusal, or else the oldest. Once the token is shown the connection is admitted: it
//! gets a thread and one of [`MAX_CONNECTIONS`] places, and nothing without the token can end it or take its place.
//!
//! A thread for each unadmitted connection would not do: on Windows `shutdown` does not wake a blocked read, so one that
//! had been ended would keep its thread until its time ran out.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::http::{self, Head};
use crate::server::{MAX_CONNECTIONS, MAX_PENDING, Shared};

/// How long the accepting thread rests when nothing that is waiting has anything for it.
const POLL: Duration = Duration::from_millis(2);

enum State {
    /// What has arrived of the request head.
    Head(Vec<u8>),
    /// Answered with a refusal; unread input is being taken so that the close does not lose the reply.
    Refused,
}

/// A connection that is not admitted. Its stream does not block.
struct Pending {
    stream: TcpStream,
    deadline: Instant,
    state: State,
}

/// One of the places for admitted connections.
struct Place(Arc<AtomicUsize>);

impl Place {
    fn take(taken: &Arc<AtomicUsize>) -> Option<Self> {
        let full = taken.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS;
        let place = Self(Arc::clone(taken));
        (!full).then_some(place)
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Gate<'a> {
    shared: &'a Arc<Shared>,
    /// Oldest first.
    pending: VecDeque<Pending>,
    admitted: Arc<AtomicUsize>,
}

impl Gate<'_> {
    fn add(&mut self, stream: TcpStream) {
        if stream.set_nonblocking(true).is_err() {
            return;
        }
        if self.pending.len() >= MAX_PENDING {
            let refused = self
                .pending
                .iter()
                .position(|p| matches!(p.state, State::Refused));
            self.pending.remove(refused.unwrap_or(0));
        }
        self.pending.push_back(Pending {
            stream,
            deadline: Instant::now() + http::READ_BUDGET,
            state: State::Head(Vec::new()),
        });
    }

    /// Looks at every pending connection once. Whether any of them had something.
    fn step(&mut self) -> bool {
        let mut moved = false;
        for _ in 0..self.pending.len() {
            let Some(mut p) = self.pending.pop_front() else {
                break;
            };
            let head = match &mut p.state {
                State::Head(buf) => {
                    let before = buf.len();
                    let head = http::read_head(&mut p.stream, buf);
                    moved |= buf.len() != before || !matches!(head, Head::Partial);
                    head
                }
                State::Refused => {
                    let mut sink = [0u8; 1024];
                    let open = match p.stream.read(&mut sink) {
                        Ok(n) => {
                            moved = true;
                            n > 0
                        }
                        Err(e) => e.kind() == ErrorKind::WouldBlock,
                    };
                    if open && Instant::now() < p.deadline {
                        self.pending.push_back(p);
                    }
                    continue;
                }
            };
            match head {
                Head::Partial if Instant::now() < p.deadline => self.pending.push_back(p),
                Head::Partial => {
                    moved = true;
                    self.refuse(p, http::TIMED_OUT);
                }
                Head::Broken => {}
                Head::Refused(status) => self.refuse(p, status),
                Head::Whole(request, early) => match http::admit(self.shared, request) {
                    Ok(admitted) => self.serve(p, admitted, early),
                    Err(status) => self.refuse(p, status),
                },
            }
        }
        moved
    }

    /// Answers without blocking: nothing has been written to the connection, so a reply this small fits.
    fn refuse(&mut self, mut p: Pending, status: &'static str) {
        let _ = p
            .stream
            .write_all(&http::refusal_octets(self.shared.port, status));
        let _ = p.stream.shutdown(Shutdown::Write);
        p.deadline = Instant::now() + http::DRAIN_BUDGET;
        p.state = State::Refused;
        self.pending.push_back(p);
    }

    fn serve(&mut self, p: Pending, admitted: http::Admitted, early: Vec<u8>) {
        let Some(place) = Place::take(&self.admitted) else {
            return self.refuse(p, http::UNAVAILABLE);
        };
        if p.stream.set_nonblocking(false).is_err() {
            return;
        }
        let shared = Arc::clone(self.shared);
        thread::spawn(move || {
            let _place = place;
            http::serve(p.stream, &shared, &admitted, &early);
        });
    }
}

/// Accepts until `stop` is set and a connection arrives or is pending.
pub(crate) fn run(listener: &TcpListener, shared: &Arc<Shared>, stop: &AtomicBool) {
    let mut gate = Gate {
        shared,
        pending: VecDeque::new(),
        admitted: Arc::default(),
    };
    let mut blocking = true;
    while !stop.load(Ordering::SeqCst) {
        // Waits in `accept` only when there is no connection to look at.
        let idle = gate.pending.is_empty();
        if idle != blocking && listener.set_nonblocking(!idle).is_ok() {
            blocking = idle;
        }
        // One at a time, so that every pending connection is looked at before the next can end it.
        let accepted = match listener.accept() {
            Ok((stream, _)) => {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                gate.add(stream);
                true
            }
            Err(e) => {
                if e.kind() != ErrorKind::WouldBlock {
                    thread::sleep(Duration::from_millis(50));
                }
                false
            }
        };
        if !gate.step() && !accepted && !gate.pending.is_empty() {
            thread::sleep(POLL);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    /// Nothing that a test can see from outside tells a thread that rests from one that spins.
    #[test]
    fn a_step_says_it_moved_only_when_something_arrived() {
        let shared = Arc::new(Shared {
            token: String::new(),
            port: 0,
            static_dir: None,
            files: Vec::new(),
            capabilities: Vec::new(),
            welcome: Vec::new(),
        });
        let mut gate = Gate {
            shared: &shared,
            pending: VecDeque::new(),
            admitted: Arc::default(),
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        gate.add(listener.accept().unwrap().0);
        assert!(!gate.step(), "nothing has arrived");
        client.write_all(b"GET").unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while !gate.step() {
            assert!(Instant::now() < deadline, "what arrived was not seen");
            thread::sleep(POLL);
        }
        assert!(!gate.step(), "nothing more has arrived");
    }
}
