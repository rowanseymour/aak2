//! Where requests from [MCP](super::mcp) wait their turn, and what the
//! screen says is told to its clients. [`super::requests`] says what's
//! asked and answered.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use bevy::prelude::*;

/// A request from a client and where its reply goes.
pub type Asked = (String, Sender<String>);

/// The requests clients have sent, waiting their turn, and the
/// clients to tell what's heard.
#[derive(Resource)]
pub struct Remote {
    lines: Mutex<Receiver<Asked>>,
    /// A request [`Remote::wait`] took early, for the next [`Remote::take`].
    early: Mutex<Option<Asked>>,
    /// Where requests are sent from.
    asking: Sender<Asked>,
    /// Where each client's lines go.
    clients: Mutex<Vec<Sender<String>>>,
}

impl Remote {
    pub fn new() -> Remote {
        let (asking, rx) = channel();
        Remote {
            lines: Mutex::new(rx),
            early: Mutex::new(None),
            asking,
            clients: Mutex::new(Vec::new()),
        }
    }

    /// Where a client sends its requests from, and hears what the screen
    /// says.
    pub fn client(&self) -> (Sender<Asked>, Receiver<String>) {
        let (out, heard) = channel();
        self.clients.lock().expect("not poisoned").push(out);
        (self.asking.clone(), heard)
    }

    /// The requests sent since last asked.
    pub fn take(&self) -> Vec<Asked> {
        let early = self.early.lock().expect("not poisoned").take();
        let rx = self.lines.lock().expect("not poisoned");
        early.into_iter().chain(rx.try_iter()).collect()
    }

    /// Waits up to `most` for a request, returning as soon as one's there.
    pub fn wait(&self, most: Duration) {
        let mut early = self.early.lock().expect("not poisoned");
        if early.is_none() {
            let rx = self.lines.lock().expect("not poisoned");
            *early = rx.recv_timeout(most).ok();
        }
    }

    /// Sends every client a line, forgetting those that have gone.
    pub fn tell(&self, line: &str) {
        let mut clients = self.clients.lock().expect("not poisoned");
        clients.retain(|out| out.send(line.to_string()).is_ok());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_is_told_what_is_heard_until_it_goes() {
        let remote = Remote::new();
        let (_, heard) = remote.client();
        remote.tell("heard");
        assert_eq!(heard.try_recv().unwrap(), "heard");
        drop(heard);
        remote.tell("again");
        assert!(remote.clients.lock().unwrap().is_empty());
    }

    #[test]
    fn waiting_ends_with_a_request_that_take_then_gives() {
        let remote = Remote::new();
        let (asking, _) = remote.client();
        let started = std::time::Instant::now();
        remote.wait(Duration::from_millis(20));
        assert!(started.elapsed() >= Duration::from_millis(20));
        let (out, _) = channel();
        asking.send(("{}".into(), out)).unwrap();
        let started = std::time::Instant::now();
        remote.wait(Duration::from_secs(10));
        assert!(started.elapsed() < Duration::from_secs(10));
        let taken = remote.take();
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].0, "{}");
        assert!(remote.take().is_empty());
    }
}
