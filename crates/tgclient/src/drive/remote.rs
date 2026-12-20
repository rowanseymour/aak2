//! Where requests from [MCP](super::mcp) wait their turn, and what the
//! screen says is told to its client. [`super::requests`] says what's
//! asked and answered.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use bevy::prelude::*;
use serde_json::Value;

use super::Refused;
use super::requests::Request;

/// What a request is answered with: what it found, or why it's refused.
pub(super) type Answer = Result<Value, Refused>;

/// A request from the client and where its answer goes.
pub(super) type Asked = (Request, Sender<Answer>);

/// The requests the client has sent, waiting their turn, and where what's
/// heard goes.
#[derive(Resource)]
pub struct Remote {
    asked: Mutex<Receiver<Asked>>,
    /// A request [`Remote::wait`] took early, for the next [`Remote::take`].
    early: Mutex<Option<Asked>>,
    heard: Sender<Value>,
}

/// The client's side of a [`Remote`]: where it sends its requests, and
/// hears what the screen says.
pub(crate) struct Client {
    pub(super) asking: Sender<Asked>,
    pub(super) heard: Receiver<Value>,
}

impl Remote {
    pub(crate) fn new() -> (Remote, Client) {
        let (asking, asked) = channel();
        let (heard, hearing) = channel();
        let remote = Remote {
            asked: Mutex::new(asked),
            early: Mutex::new(None),
            heard,
        };
        let client = Client {
            asking,
            heard: hearing,
        };
        (remote, client)
    }

    /// The requests sent since last asked.
    pub(super) fn take(&self) -> Vec<Asked> {
        let early = self.early.lock().expect("not poisoned").take();
        let rx = self.asked.lock().expect("not poisoned");
        early.into_iter().chain(rx.try_iter()).collect()
    }

    /// Waits up to `most` for a request, returning as soon as one's there.
    pub fn wait(&self, most: Duration) {
        let mut early = self.early.lock().expect("not poisoned");
        if early.is_none() {
            let rx = self.asked.lock().expect("not poisoned");
            *early = rx.recv_timeout(most).ok();
        }
    }

    /// Tells the client something heard, unless it's gone.
    pub(super) fn tell(&self, heard: Value) {
        let _ = self.heard.send(heard);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waiting_ends_with_a_request_that_take_then_gives() {
        let (remote, client) = Remote::new();
        let started = std::time::Instant::now();
        remote.wait(Duration::from_millis(20));
        assert!(started.elapsed() >= Duration::from_millis(20));
        let (out, _) = channel();
        client.asking.send((Request::Outcome {}, out)).unwrap();
        let started = std::time::Instant::now();
        remote.wait(Duration::from_secs(10));
        assert!(started.elapsed() < Duration::from_secs(10));
        let taken = remote.take();
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].0, Request::Outcome {});
        assert!(remote.take().is_empty());
    }
}
