//! Links to other machines, over QUIC: each a connection with one stream
//! either way, carrying a message as its length, a little-endian `u32`,
//! and then its bytes. A length of [`STILL_HERE`] alone, sent when there's
//! been nothing else to send for a while, says only that the end is there;
//! it's sent only once the other end has said something, so an older
//! build, which can't read it, hears why it's refused first.
//!
//! What crosses is encrypted, but nothing vouches for the host: it makes
//! itself a certificate as it starts, and a client takes whatever it's
//! shown. The connections are kept by threads of their own, so that
//! neither end of a link ever waits, and so that a link goes on being
//! heard however long its program goes without sending; those threads
//! last as long as any link or listener using them.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use quinn::crypto::rustls::{QuicClientConfig, QuicServerConfig};
use quinn::{Connection, Endpoint, RecvStream, SendStream};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls12_signature, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use tokio::runtime::Runtime;
use tokio::sync::Semaphore;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;

use tghost::{Link, Lost};

/// What both ends say they speak as they connect.
const SPEAKS: &[u8] = b"match";

/// The longest message carried, in bytes. A longer one coming is taken as
/// the link being lost.
const LONGEST: usize = 1 << 20;

/// The most messages that have come over a link and not yet been taken
/// that it holds.
const HELD: usize = 256;

/// The most connections a listener keeps that have yet to say anything.
const UNHEARD: usize = 64;

/// How long an end waits to connect.
const CONNECTING: Duration = Duration::from_secs(10);

/// How often an end with nothing to say says so, and how long without a
/// word from the other before the link is taken as lost.
const KEPT_ALIVE: Duration = Duration::from_secs(2);
const SILENT: Duration = Duration::from_secs(10);

/// What's sent in place of a message's length when there's been nothing to
/// send for [`STILL_THERE`]: often enough that the other end, which may
/// count a link quiet for a few seconds as lost, hears it all the while.
const STILL_HERE: u32 = u32::MAX;
const STILL_THERE: Duration = Duration::from_millis(100);

/// How long an end that's done with a link waits for what it sent to get
/// there.
const PARTING: Duration = Duration::from_secs(5);

/// An end of a link to another machine.
pub struct Remote {
    carried: Carried,
    keeper: Arc<Keeper>,
}

/// What keeps connections, shared by a listener and the links it hands
/// out, or held by a link that connected alone.
struct Keeper {
    runtime: Runtime,
    /// What's sending for links that have been dropped.
    parting: Mutex<Vec<JoinHandle<()>>>,
}

impl Drop for Keeper {
    /// Waits, though not for long, for what was sent over links that have
    /// been dropped to get there: so the last of a listener and its links
    /// mustn't be dropped by anything asynchronous.
    fn drop(&mut self) {
        let parting = std::mem::take(self.parting.get_mut().unwrap_or_else(|e| e.into_inner()));
        self.runtime.block_on(async {
            let parted = async {
                for task in parting {
                    let _ = task.await;
                }
            };
            let _ = tokio::time::timeout(PARTING, parted).await;
        });
    }
}

/// What a link's connection is carried by, as the threads keeping it make
/// it, before it's handed out.
struct Carried {
    /// `None` only as it's dropped.
    to: Option<UnboundedSender<Vec<u8>>>,
    from: tokio::sync::mpsc::Receiver<Vec<u8>>,
    /// Whether nothing more will come, and so nothing more is sent.
    lost: Arc<AtomicBool>,
    /// When anything last came from the other end, once anything has.
    heard: Arc<Mutex<Option<Instant>>>,
    /// What's sending for it; `None` only as it's dropped.
    sending: Option<JoinHandle<()>>,
    connection: Connection,
}

impl Link for Remote {
    fn send(&mut self, message: Vec<u8>) -> Result<(), Lost> {
        let carried = &self.carried;
        let to = (carried.to.as_ref()).filter(|_| !carried.lost.load(Ordering::Relaxed));
        to.ok_or(Lost)?.send(message).map_err(|_| Lost)
    }

    fn receive(&mut self) -> Result<Option<Vec<u8>>, Lost> {
        use tokio::sync::mpsc::error::TryRecvError;
        match self.carried.from.try_recv() {
            Ok(message) => Ok(Some(message)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(Lost),
        }
    }

    fn round_trip(&self) -> Option<Duration> {
        Some(self.carried.connection.rtt())
    }

    fn loss(&self) -> Option<f32> {
        let path = self.carried.connection.stats().path;
        (path.sent_packets > 0).then_some(path.lost_packets as f32 / path.sent_packets as f32)
    }

    fn address(&self) -> Option<SocketAddr> {
        Some(self.carried.connection.remote_address())
    }

    fn silent(&self) -> Option<Duration> {
        let heard = self.carried.heard.lock().unwrap_or_else(|e| e.into_inner());
        heard.map(|heard| heard.elapsed())
    }
}

impl Drop for Remote {
    /// Leaves what it sent to get there without waiting for it, which
    /// what keeps its connection does as that goes.
    fn drop(&mut self) {
        self.carried.to = None;
        if let Some(sending) = self.carried.sending.take() {
            let mut parting = self
                .keeper
                .parting
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            parting.retain(|task| !task.is_finished());
            parting.push(sending);
        }
    }
}

/// Carries messages over `connection`'s streams, on the runtime this is
/// called in, until the end it makes is dropped and what it sent has got
/// there.
fn carry(connection: Connection, send: SendStream, recv: RecvStream) -> Carried {
    let (to, outgoing) = unbounded_channel();
    let (incoming, from) = tokio::sync::mpsc::channel(HELD);
    let lost = Arc::new(AtomicBool::new(false));
    let ended = lost.clone();
    let heard = Arc::new(Mutex::new(None));
    let hearing = heard.clone();
    let answering = heard.clone();
    tokio::spawn(async move {
        receiving(recv, incoming, &hearing).await;
        ended.store(true, Ordering::Relaxed);
    });
    let sending = tokio::spawn(sending(connection.clone(), send, outgoing, answering));
    Carried {
        to: Some(to),
        from,
        lost,
        heard,
        sending: Some(sending),
        connection,
    }
}

/// Passes on each message that comes until the stream ends, the other
/// end sends what isn't one, or nobody's left to pass them to. With
/// [`HELD`] waiting to be taken it reads no more, and the other end finds
/// it can send no more.
async fn receiving(
    mut recv: RecvStream,
    incoming: tokio::sync::mpsc::Sender<Vec<u8>>,
    heard: &Mutex<Option<Instant>>,
) {
    loop {
        let mut length = [0; 4];
        if recv.read_exact(&mut length).await.is_err() {
            return;
        }
        *heard.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        let length = u32::from_le_bytes(length);
        if length == STILL_HERE {
            continue;
        }
        let length = length as usize;
        if length > LONGEST {
            return;
        }
        let mut message = vec![0; length];
        if recv.read_exact(&mut message).await.is_err() || incoming.send(message).await.is_err() {
            return;
        }
    }
}

/// Sends each message given until there are no more to come, saying it's
/// still there whenever none has been for a while once the other end has
/// been `heard`, then closes the connection once they've got there.
async fn sending(
    connection: Connection,
    mut send: SendStream,
    mut outgoing: UnboundedReceiver<Vec<u8>>,
    heard: Arc<Mutex<Option<Instant>>>,
) {
    loop {
        let message = match tokio::time::timeout(STILL_THERE, outgoing.recv()).await {
            Ok(Some(message)) => message,
            Ok(None) => break,
            Err(_) => {
                let answered = heard.lock().unwrap_or_else(|e| e.into_inner()).is_some();
                if answered && send.write_all(&STILL_HERE.to_le_bytes()).await.is_err() {
                    break;
                }
                continue;
            }
        };
        let Ok(length) = u32::try_from(message.len()) else {
            break;
        };
        let sent = async {
            send.write_all(&length.to_le_bytes()).await?;
            send.write_all(&message).await
        };
        if sent.await.is_err() {
            break;
        }
    }
    if send.finish().is_ok() {
        let _ = tokio::time::timeout(PARTING, send.stopped()).await;
    }
    connection.close(0u32.into(), b"done");
}

/// How both ends keep a connection: saying so when there's nothing to
/// say, and giving up on an end that's gone quiet.
fn transport() -> Arc<quinn::TransportConfig> {
    let mut transport = quinn::TransportConfig::default();
    transport.keep_alive_interval(Some(KEPT_ALIVE));
    transport.max_idle_timeout(SILENT.try_into().ok());
    Arc::new(transport)
}

// Post-quantum key exchange would need aws-lc-rs and its C build, which
// matches on a LAN don't warrant.
#[allow(deprecated)]
fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn keeper() -> Result<Arc<Keeper>, String> {
    let mut builder = tokio::runtime::Builder::new_multi_thread();
    let runtime = builder.worker_threads(1).enable_all().build();
    let runtime = runtime.map_err(|e| format!("no thread to keep connections: {e}"))?;
    let parting = Mutex::new(Vec::new());
    Ok(Arc::new(Keeper { runtime, parting }))
}

/// Where clients connect to a host.
pub struct Listener {
    /// What keeps its connections, shared with the links it hands out.
    keeper: Arc<Keeper>,
    endpoint: Endpoint,
    /// Behind a lock only so that it can be shared between threads.
    joined: Mutex<Receiver<Carried>>,
    accepting: JoinHandle<()>,
}

/// Starts taking connections at `at`.
pub fn listen(at: SocketAddr) -> Result<Listener, String> {
    let made = rcgen::generate_simple_self_signed(vec!["host".to_string()]);
    let made = made.map_err(|e| format!("no certificate: {e}"))?;
    let certificate = CertificateDer::from(made.cert);
    let key = PrivatePkcs8KeyDer::from(made.signing_key.serialize_der());
    let tls = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .and_then(|b| {
            b.with_no_client_auth()
                .with_single_cert(vec![certificate], key.into())
        });
    let mut tls = tls.map_err(|e| format!("no certificate: {e}"))?;
    tls.alpn_protocols = vec![SPEAKS.to_vec()];
    let tls = QuicServerConfig::try_from(tls).map_err(|e| format!("no certificate: {e}"))?;
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(tls));
    config.transport_config(transport());

    let keeper = keeper()?;
    let runtime = &keeper.runtime;
    let mut endpoint = {
        let _entered = runtime.enter();
        Endpoint::server(config, at).map_err(|e| format!("{at}: {e}"))?
    };
    // It dials from where it listens, so the address others see it at is
    // one they can reach it at too.
    endpoint.set_default_client_config(dialling()?);
    let (joining, joined) = std::sync::mpsc::channel();
    let accepting = runtime.spawn(accepting(endpoint.clone(), joining));
    Ok(Listener {
        keeper,
        endpoint,
        joined: Mutex::new(joined),
        accepting,
    })
}

/// A connection being made to another machine from a [`Listener`].
pub struct Dialling {
    /// Behind a lock only so that it can be shared between threads.
    made: Mutex<Receiver<Result<Carried, String>>>,
    keeper: Arc<Keeper>,
    to: SocketAddr,
}

impl Dialling {
    /// Where it's connecting to.
    pub fn to(&self) -> SocketAddr {
        self.to
    }

    /// The link, once it's connected, or why it couldn't be.
    pub fn dialled(&mut self) -> Option<Result<Remote, String>> {
        let made = self.made.get_mut().unwrap_or_else(|e| e.into_inner());
        let carried = match made.try_recv() {
            Ok(carried) => carried,
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("gave up".to_string()),
        };
        let keeper = self.keeper.clone();
        Some(carried.map(|carried| Remote { carried, keeper }))
    }

    /// Waits no longer than `wait` for the link.
    pub fn wait(mut self, wait: Duration) -> Result<Remote, String> {
        let began = std::time::Instant::now();
        loop {
            if let Some(dialled) = self.dialled() {
                return dialled;
            }
            if began.elapsed() >= wait {
                return Err(format!("{}: no answer", self.to));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Hands on a link for each connection that comes, once its client has
/// said something: only so many are waited for at once, and none for
/// long.
async fn accepting(endpoint: Endpoint, joining: Sender<Carried>) {
    let unheard = Arc::new(Semaphore::new(UNHEARD));
    while let Some(incoming) = endpoint.accept().await {
        let Ok(waiting) = unheard.clone().try_acquire_owned() else {
            incoming.refuse();
            continue;
        };
        let joining = joining.clone();
        tokio::spawn(async move {
            let heard = tokio::time::timeout(CONNECTING, async {
                let connection = incoming.await.ok()?;
                let (send, recv) = connection.accept_bi().await.ok()?;
                Some((connection, send, recv))
            });
            let Ok(Some((connection, send, recv))) = heard.await else {
                return;
            };
            drop(waiting);
            // One nobody takes is closed as it's dropped.
            let _ = joining.send(carry(connection, send, recv));
        });
    }
}

impl Listener {
    /// Where it's taking connections, which says the port it was given
    /// if it asked for any.
    pub fn at(&self) -> Result<SocketAddr, String> {
        self.endpoint.local_addr().map_err(|e| e.to_string())
    }

    /// Starts connecting to the machine taking connections at `to`, from
    /// where this one takes them.
    pub fn dial(&self, to: SocketAddr) -> Dialling {
        let (made, taken) = std::sync::mpsc::channel();
        let endpoint = self.endpoint.clone();
        self.keeper.runtime.spawn(async move {
            let _ = made.send(open(&endpoint, to, CONNECTING).await);
        });
        Dialling {
            made: Mutex::new(taken),
            keeper: self.keeper.clone(),
            to,
        }
    }

    /// A link to the next client to have connected, if one has.
    pub fn accept(&mut self) -> Option<Remote> {
        let joined = self.joined.get_mut().unwrap_or_else(|e| e.into_inner());
        let carried = joined.try_recv().ok()?;
        let keeper = self.keeper.clone();
        Some(Remote { carried, keeper })
    }
}

impl Drop for Listener {
    /// Takes no more connections, leaving those it handed out to last as
    /// long as they're held.
    fn drop(&mut self) {
        self.endpoint.set_server_config(None);
        self.accepting.abort();
    }
}

/// Takes whatever certificate a host shows.
#[derive(Debug)]
struct AnyHost(Arc<CryptoProvider>);

impl ServerCertVerifier for AnyHost {
    fn verify_server_cert(
        &self,
        _: &CertificateDer,
        _: &[CertificateDer],
        _: &ServerName,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.0.signature_verification_algorithms;
        verify_tls12_signature(message, cert, dss, algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.0.signature_verification_algorithms;
        verify_tls13_signature(message, cert, dss, algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// A link to the host taking connections at `host`, once it's connected.
/// The host only hears of it when something's sent.
pub fn connect(host: SocketAddr) -> Result<Remote, String> {
    connect_within(host, CONNECTING)
}

/// As [`connect`], waiting no longer than `wait` to be connected.
fn connect_within(host: SocketAddr, wait: Duration) -> Result<Remote, String> {
    let from: SocketAddr = match host {
        SocketAddr::V4(_) => ([0, 0, 0, 0], 0).into(),
        SocketAddr::V6(_) => ([0u16; 8], 0).into(),
    };
    let config = dialling()?;
    let keeper = keeper()?;
    let connected = keeper.runtime.block_on(async {
        let mut endpoint = Endpoint::client(from).map_err(|e| e.to_string())?;
        endpoint.set_default_client_config(config);
        open(&endpoint, host, wait).await
    });
    let carried = connected.map_err(|e| format!("{host}: {e}"))?;
    Ok(Remote { carried, keeper })
}

/// How an end connects to another, taking whatever certificate it shows.
fn dialling() -> Result<quinn::ClientConfig, String> {
    let provider = provider();
    let tls = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|e| e.to_string())?;
    let verifier = Arc::new(AnyHost(provider));
    let mut tls = (tls.dangerous())
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    tls.alpn_protocols = vec![SPEAKS.to_vec()];
    let tls = QuicClientConfig::try_from(tls).map_err(|e| e.to_string())?;
    let mut config = quinn::ClientConfig::new(Arc::new(tls));
    config.transport_config(transport());
    Ok(config)
}

/// Connects from `endpoint` to the end taking connections at `to`,
/// waiting no longer than `wait`.
async fn open(endpoint: &Endpoint, to: SocketAddr, wait: Duration) -> Result<Carried, String> {
    let connecting = endpoint.connect(to, "host").map_err(|e| e.to_string())?;
    let connected = tokio::time::timeout(wait, async {
        let connection = connecting.await.map_err(|e| e.to_string())?;
        let (send, recv) = connection.open_bi().await.map_err(|e| e.to_string())?;
        Ok::<_, String>(carry(connection, send, recv))
    });
    connected.await.map_err(|_| "no answer".to_string())?
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// What comes next over `link`, waiting a while for it.
    fn next(link: &mut Remote) -> Result<Vec<u8>, Lost> {
        let began = Instant::now();
        loop {
            if let Some(message) = link.receive()? {
                return Ok(message);
            }
            assert!(began.elapsed() < Duration::from_secs(20), "nothing came");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn messages_cross_between_a_host_and_those_that_connect_to_it() {
        let mut listener = listen(([127, 0, 0, 1], 0).into()).unwrap();
        let at = listener.at().unwrap();
        let mut client = connect(at).unwrap();
        assert!(listener.accept().is_none());
        client.send(b"hello".to_vec()).unwrap();
        client.send(Vec::new()).unwrap();
        let big = vec![7; 300_000];
        client.send(big.clone()).unwrap();
        let began = Instant::now();
        let mut host = loop {
            if let Some(link) = listener.accept() {
                break link;
            }
            assert!(began.elapsed() < Duration::from_secs(20), "nobody came");
            std::thread::sleep(Duration::from_millis(5));
        };
        // Links last as long as they're held, whatever becomes of the
        // listener that handed them out.
        drop(listener);
        assert!(connect_within(at, Duration::from_millis(300)).is_err());
        assert_eq!(next(&mut host), Ok(b"hello".to_vec()));
        assert_eq!(next(&mut host), Ok(Vec::new()));
        assert_eq!(next(&mut host), Ok(big));
        // More than is held for an end that isn't taking them: none lost.
        for i in 0..4 * HELD as u32 {
            client.send(i.to_le_bytes().to_vec()).unwrap();
        }
        for i in 0..4 * HELD as u32 {
            assert_eq!(next(&mut host), Ok(i.to_le_bytes().to_vec()));
        }
        host.send(b"welcome".to_vec()).unwrap();
        assert_eq!(next(&mut client), Ok(b"welcome".to_vec()));
        // What an end sent before it went still gets there.
        host.send(b"goodbye".to_vec()).unwrap();
        drop(host);
        assert_eq!(next(&mut client), Ok(b"goodbye".to_vec()));
        assert_eq!(next(&mut client), Err(Lost));
        assert_eq!(client.send(b"too late".to_vec()), Err(Lost));
    }

    #[test]
    fn a_listener_dials_from_where_it_listens() {
        let mut host = listen(([127, 0, 0, 1], 0).into()).unwrap();
        let mut other = listen(([127, 0, 0, 1], 0).into()).unwrap();
        let mut dialled = other
            .dial(host.at().unwrap())
            .wait(Duration::from_secs(20))
            .unwrap();
        dialled.send(b"hello".to_vec()).unwrap();
        let began = Instant::now();
        let mut heard = loop {
            if let Some(link) = host.accept() {
                break link;
            }
            assert!(began.elapsed() < Duration::from_secs(20), "nobody came");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(next(&mut heard), Ok(b"hello".to_vec()));
        // Where the host hears it from is where it can be reached.
        let back = heard.address().unwrap();
        assert_eq!(back, other.at().unwrap());
        let mut reached = host.dial(back).wait(Duration::from_secs(20)).unwrap();
        reached.send(b"back".to_vec()).unwrap();
        let began = Instant::now();
        let mut found = loop {
            if let Some(link) = other.accept() {
                break link;
            }
            assert!(began.elapsed() < Duration::from_secs(20), "nobody came");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(next(&mut found), Ok(b"back".to_vec()));
    }

    #[test]
    fn an_end_that_sends_nothing_is_still_heard() {
        let mut listener = listen(([127, 0, 0, 1], 0).into()).unwrap();
        let mut client = connect(listener.at().unwrap()).unwrap();
        client.send(b"hello".to_vec()).unwrap();
        let began = Instant::now();
        let mut host = loop {
            if let Some(link) = listener.accept() {
                break link;
            }
            assert!(began.elapsed() < Duration::from_secs(20), "nobody came");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(next(&mut host), Ok(b"hello".to_vec()));
        // Neither end's program says anything for a while, as one busy
        // with a long frame wouldn't, but each still hears the other.
        std::thread::sleep(Duration::from_secs(1));
        for link in [&host, &client] {
            assert!(link.silent().unwrap() < Duration::from_millis(500));
        }
        // Nothing comes of it but that.
        assert_eq!(host.receive(), Ok(None));
        assert_eq!(client.receive(), Ok(None));
    }

    #[test]
    fn connecting_to_nobody_fails() {
        // A port nothing's listening at, having just been let go.
        let at = listen(([127, 0, 0, 1], 0).into()).unwrap().at().unwrap();
        assert!(connect_within(at, Duration::from_millis(300)).is_err());
    }
}
