//! One reliable, ordered link to one peer, on top of a pad channel.
//!
//! The consensus protocol assumes that a message between two correct parties
//! is never lost for good. A TCP connection alone does not give that: when
//! it breaks, whatever was in flight is gone, and the pad channel treats
//! anything older than its newest frame as a replay. This layer closes the
//! gap.
//!
//! * Every message gets a number, counted per link and per direction. The
//!   number travels with the message (4 bytes).
//! * The receiver delivers messages in order, exactly once, and reports the
//!   next number it expects in a `SYNC` frame: at the start of every
//!   connection, after every 64 messages, and after 25 ms of quiet.
//! * The sender keeps a message until it is acknowledged. After a reconnect
//!   it sends again whatever was not, each under a fresh frame: a new mask
//!   and new pad, never a repeat of old ones. What was acknowledged is not
//!   sent again.
//! * The dialing side reconnects for as long as the link lives.
//!
//! A party that restarts loses its numbering, so each incarnation picks an
//! epoch. `SYNC` carries the sender's epoch and the peer's epoch as the
//! sender knows it; an acknowledgement counts only if it names the
//! receiver's current epoch. When a peer shows up with a new epoch, this side
//! starts both directions' numbering from zero and sends again what it still
//! holds.
//!
//! Frames are written by one thread per link, in the order they are sealed,
//! and read by another, so a slow peer cannot stall its own acknowledgements.
//!
//! This sits on the pad [`Channel`] directly, not on the blocking `Session`
//! of `itl_pad::transport`, which cannot read while it writes.

use crate::wire::MSG_SYNC;
use crate::PadUsage;
use itl_pad::channel::{Channel, ChannelError, Incoming, HEADER_LEN, TAG_LEN};
use itl_pad::pad::Inventory;
use itl_pad::store::FileStore;
use itl_pad::transport::{read_frame, write_frame};
use itl_pad::PadError;
use std::collections::{BTreeMap, VecDeque};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const RECONNECT_DELAY: Duration = Duration::from_millis(100);
const ACK_DELAY: Duration = Duration::from_millis(25);
const ACK_EVERY: u32 = 64;
/// Unacknowledged messages kept for a peer that is away. Beyond this the
/// oldest are given up; a peer gone that long needs state transfer anyway.
const OUTBOX_LIMIT: usize = 100_000;
const SYNC_LEN: usize = 32;

/// Called with `(message type, payload, was encrypted)` for each message, in
/// order.
pub type Deliver = Box<dyn Fn(u8, Vec<u8>, bool) + Send + Sync>;
/// Called with `(sender, receiver, frame)` for every frame this side seals.
pub type FrameObserver = Arc<dyn Fn(u32, u32, &[u8]) + Send + Sync>;

pub enum Role {
    /// Connect to the peer, and reconnect whenever the connection is lost.
    Dial(SocketAddr),
    /// Wait for the peer's connections, handed over with [`Link::offer`].
    Accept,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkStats {
    pub connections: u64,
    pub sent: u64,
    /// Messages sent again after a reconnect.
    pub resent: u64,
    pub received: u64,
    pub duplicates: u64,
    /// Frames the pad channel refused.
    pub dropped_frames: u64,
    /// Messages given up because the peer was away too long.
    pub abandoned: u64,
}

struct Out {
    msg_type: u8,
    payload: Vec<u8>,
    encrypt: bool,
}

struct State {
    channel: Channel<FileStore>,
    /// The socket of the established connection, for writing.
    conn: Option<Arc<TcpStream>>,
    /// The socket of a connection still in its handshake, so it can be closed.
    handshaking: Option<TcpStream>,
    generation: u64,
    /// The peer has acknowledged this incarnation on this connection.
    synced: bool,
    sync_owed: bool,
    rotation_requested: bool,
    /// Sealed frames to write as they are (hello answers).
    raw: VecDeque<Vec<u8>>,
    /// Unacknowledged messages. The front has number `base`.
    outbox: VecDeque<Out>,
    base: u64,
    /// The next number to send on this connection.
    cursor: u64,
    /// One past the highest number ever sent.
    high_water: u64,
    /// The next number expected from the peer.
    recv_next: u64,
    acks_owed: u32,
    ack_since: Option<Instant>,
    peer_epoch: Option<u64>,
    stats: LinkStats,
    start: Inventory,
    exhausted: bool,
    shutdown: bool,
}

pub struct Link {
    local: u32,
    peer: u32,
    epoch: u64,
    max_frame: usize,
    state: Mutex<State>,
    wake: Condvar,
    deliver: Deliver,
    observer: Option<FrameObserver>,
    offers: Mutex<mpsc::Sender<(TcpStream, Vec<u8>)>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

/// Errors after which the frame is dropped and the connection kept.
fn droppable(e: &ChannelError) -> bool {
    matches!(
        e,
        ChannelError::BadTag
            | ChannelError::Replay
            | ChannelError::Malformed
            | ChannelError::WrongChannel
            | ChannelError::UnsupportedVersion
            | ChannelError::BodyTooLarge
            | ChannelError::Pad(PadError::BadEpoch | PadError::OutOfRange | PadError::BadEncRange)
    )
}

impl Link {
    /// Start a link between party `local` and party `peer` over `channel`.
    pub fn spawn(
        local: u32,
        peer: u32,
        channel: Channel<FileStore>,
        role: Role,
        deliver: Deliver,
        observer: Option<FrameObserver>,
    ) -> Arc<Link> {
        let (offer_tx, offer_rx) = mpsc::channel();
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
        let start = channel.tx_inventory();
        let link = Arc::new(Link {
            local,
            peer,
            epoch: nanos | 1,
            max_frame: HEADER_LEN + channel.max_body() + TAG_LEN,
            state: Mutex::new(State {
                channel,
                conn: None,
                handshaking: None,
                generation: 0,
                synced: false,
                sync_owed: false,
                rotation_requested: false,
                raw: VecDeque::new(),
                outbox: VecDeque::new(),
                base: 0,
                cursor: 0,
                high_water: 0,
                recv_next: 0,
                acks_owed: 0,
                ack_since: None,
                peer_epoch: None,
                stats: LinkStats::default(),
                start,
                exhausted: false,
                shutdown: false,
            }),
            wake: Condvar::new(),
            deliver,
            observer,
            offers: Mutex::new(offer_tx),
            threads: Mutex::new(Vec::new()),
        });
        let reader = {
            let link = link.clone();
            thread::spawn(move || link.connection_loop(role, offer_rx))
        };
        let writer = {
            let link = link.clone();
            thread::spawn(move || link.writer_loop())
        };
        link.threads.lock().unwrap().extend([reader, writer]);
        link
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn peer(&self) -> u32 {
        self.peer
    }

    /// Queue a message. It is sent now if the link is up, and kept until
    /// the peer acknowledges it either way.
    pub fn send(&self, msg_type: u8, payload: Vec<u8>, encrypt: bool) {
        let mut st = self.lock();
        st.outbox.push_back(Out { msg_type, payload, encrypt });
        if st.outbox.len() > OUTBOX_LIMIT {
            st.outbox.pop_front();
            st.base += 1;
            st.cursor = st.cursor.max(st.base);
            st.stats.abandoned += 1;
        }
        drop(st);
        self.wake.notify_all();
    }

    /// Hand over a connection the peer opened, with the first frame already
    /// read from it.
    pub fn offer(&self, stream: TcpStream, first_frame: Vec<u8>) {
        let _ = self.offers.lock().unwrap().send((stream, first_frame));
    }

    pub fn is_connected(&self) -> bool {
        let st = self.lock();
        st.conn.is_some() && st.synced
    }

    pub fn stats(&self) -> LinkStats {
        self.lock().stats
    }

    /// Messages queued and not yet acknowledged.
    pub fn backlog(&self) -> usize {
        self.lock().outbox.len()
    }

    /// While the peer is disconnected, drop obsolete messages from the front
    /// of the outbox (for example consensus rounds already pruned locally).
    /// When the peer reconnects, `SYNC` carries the new `base`, so it skips
    /// past them cleanly instead of wasting pad re-sending dead history.
    pub fn prune_disconnected_front(&self, mut drop_msg: impl FnMut(u8, &[u8]) -> bool) {
        let mut st = self.lock();
        if st.conn.is_some() {
            return;
        }
        while let Some(front) = st.outbox.front() {
            if !drop_msg(front.msg_type, &front.payload) {
                break;
            }
            st.outbox.pop_front();
            st.base += 1;
            st.cursor = st.cursor.max(st.base);
            st.stats.abandoned += 1;
        }
    }

    /// Pad this side has consumed by sending since the link started.
    pub fn pad_usage(&self) -> PadUsage {
        let st = self.lock();
        let now = st.channel.tx_inventory();
        PadUsage {
            mask_bytes: (st.start.masks_left - now.masks_left) * TAG_LEN as u64,
            enc_bytes: st.start.enc_bytes_left - now.enc_bytes_left,
        }
    }

    /// What is left to send with.
    pub fn pad_inventory(&self) -> Inventory {
        self.lock().channel.tx_inventory()
    }

    /// True once the pad for sending is used up. The link is then dead until
    /// the relationship is re-keyed.
    pub fn is_exhausted(&self) -> bool {
        self.lock().exhausted
    }

    /// Cut the current connection, as a network fault would.
    pub fn sever(&self) {
        let generation = self.lock().generation;
        self.disconnect(generation);
        if let Some(s) = self.lock().handshaking.take() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    /// Stop the link, close its connection and make its erasures durable.
    pub fn shutdown(&self) {
        self.lock().shutdown = true;
        self.sever();
        self.wake.notify_all();
        let threads: Vec<JoinHandle<()>> = self.threads.lock().unwrap().drain(..).collect();
        for t in threads {
            let _ = t.join();
        }
        let _ = self.lock().channel.flush();
    }

    fn observe(&self, frame: &[u8]) {
        if let Some(observer) = &self.observer {
            observer(self.local, self.peer, frame);
        }
    }

    fn disconnect(&self, generation: u64) {
        let mut st = self.lock();
        if st.generation == generation {
            if let Some(conn) = st.conn.take() {
                let _ = conn.shutdown(Shutdown::Both);
            }
            st.synced = false;
        }
        drop(st);
        self.wake.notify_all();
    }

    fn is_shut_down(&self) -> bool {
        self.lock().shutdown
    }

    // ------------------------------------------------------------------
    // Reading side: connect, shake hands, read until the connection ends.
    // ------------------------------------------------------------------

    fn connection_loop(&self, role: Role, offers: mpsc::Receiver<(TcpStream, Vec<u8>)>) {
        while !self.is_shut_down() {
            let (mut stream, first) = match &role {
                Role::Dial(addr) => match TcpStream::connect_timeout(addr, Duration::from_secs(1)) {
                    Ok(stream) => (stream, None),
                    Err(_) => {
                        thread::sleep(RECONNECT_DELAY);
                        continue;
                    }
                },
                Role::Accept => match offers.recv_timeout(RECONNECT_DELAY) {
                    Ok((stream, first)) => (stream, Some(first)),
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => return,
                },
            };
            let _ = stream.set_nodelay(true);
            let _ = stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
            let _ = stream.set_write_timeout(Some(WRITE_TIMEOUT));
            self.lock().handshaking = stream.try_clone().ok();
            let established = self.handshake(&mut stream, first).is_ok();
            self.lock().handshaking = None;
            let Some(writer) = established.then(|| stream.try_clone().ok()).flatten() else {
                let _ = stream.shutdown(Shutdown::Both);
                thread::sleep(RECONNECT_DELAY);
                continue;
            };
            let _ = stream.set_read_timeout(None);

            let generation = {
                let mut st = self.lock();
                st.generation += 1;
                st.conn = Some(Arc::new(writer));
                st.synced = false;
                st.sync_owed = true;
                st.raw.clear();
                st.acks_owed = 0;
                st.ack_since = None;
                st.cursor = st.base;
                st.stats.connections += 1;
                st.generation
            };
            self.wake.notify_all();

            while let Ok(frame) = read_frame(&mut stream, self.max_frame) {
                if self.on_frame(&frame).is_err() {
                    break;
                }
            }
            self.disconnect(generation);
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    /// The channel's connection establishment: send the opening hello, and
    /// read until a hello from the peer has been accepted.
    fn handshake(&self, stream: &mut TcpStream, first: Option<Vec<u8>>) -> Result<(), ()> {
        let hello = self.lock().channel.connect().map_err(|_| ())?;
        self.observe(&hello);
        write_frame(stream, &hello).map_err(|_| ())?;
        let mut pending = first;
        loop {
            let frame = match pending.take() {
                Some(frame) => frame,
                None => read_frame(stream, self.max_frame).map_err(|_| ())?,
            };
            let mut st = self.lock();
            match st.channel.open(&frame) {
                Ok(Incoming::Hello) => {
                    if let Some(answer) = st.channel.hello_reply().map_err(|_| ())? {
                        self.observe(&answer);
                        write_frame(stream, &answer).map_err(|_| ())?;
                    }
                }
                // The peer sends data only after this side's SYNC, which
                // follows the handshake.
                Ok(Incoming::Data { .. }) => return Err(()),
                Err(e) if droppable(&e) => st.stats.dropped_frames += 1,
                Err(_) => return Err(()),
            }
            if st.channel.is_established() {
                return Ok(());
            }
        }
    }

    /// Process one frame of an established connection. An error ends the
    /// connection, and the next one starts from the acknowledged state.
    fn on_frame(&self, frame: &[u8]) -> Result<(), ()> {
        let mut st = self.lock();
        let (msg_type, body, encrypted) = match st.channel.open(frame) {
            Ok(Incoming::Hello) => {
                if let Ok(Some(answer)) = st.channel.hello_reply() {
                    self.observe(&answer);
                    st.raw.push_back(answer);
                    drop(st);
                    self.wake.notify_all();
                }
                return Ok(());
            }
            Ok(Incoming::Data { msg_type, body, encrypted }) => (msg_type, body, encrypted),
            Err(e) if droppable(&e) => {
                st.stats.dropped_frames += 1;
                // Under sustained forgery, ask for a fresh hash key.
                if st.channel.needs_key_rotation() && !st.rotation_requested {
                    st.rotation_requested = true;
                    if let Ok(hello) = st.channel.hello() {
                        self.observe(&hello);
                        st.raw.push_back(hello);
                    }
                }
                return Ok(());
            }
            Err(_) => return Err(()),
        };

        if msg_type == MSG_SYNC {
            if body.len() != SYNC_LEN {
                return Err(());
            }
            let field = |i: usize| u64::from_le_bytes(body[8 * i..8 * i + 8].try_into().expect("8 bytes"));
            self.on_sync(&mut st, field(0), field(1), field(2), field(3));
            drop(st);
            self.wake.notify_all();
            return Ok(());
        }

        if body.len() < 4 || st.peer_epoch.is_none() {
            return Err(());
        }
        let number = u32::from_le_bytes(body[..4].try_into().expect("4 bytes"));
        let behind = (st.recv_next as u32).wrapping_sub(number) as i32;
        if behind < 0 {
            // A message is missing in between. Start over from what was
            // acknowledged.
            return Err(());
        }
        st.acks_owed += 1;
        st.ack_since.get_or_insert_with(Instant::now);
        if behind > 0 {
            st.stats.duplicates += 1;
            drop(st);
            self.wake.notify_all();
            return Ok(());
        }
        st.recv_next += 1;
        st.stats.received += 1;
        drop(st);
        self.wake.notify_all();
        (self.deliver)(msg_type, body[4..].to_vec(), encrypted);
        Ok(())
    }

    /// The peer says: "I am `their_epoch`, I know you as `known_epoch`, I
    /// expect your message `ack` next, and the oldest message I still hold
    /// for you is `their_base`."
    fn on_sync(&self, st: &mut State, their_epoch: u64, known_epoch: u64, ack: u64, their_base: u64) {
        if st.peer_epoch != Some(their_epoch) {
            if st.peer_epoch.is_some() {
                // The peer restarted. It has forgotten what it received and
                // numbers its own messages from zero again.
                st.recv_next = 0;
                st.base = 0;
                st.cursor = 0;
                st.high_water = 0;
            }
            st.peer_epoch = Some(their_epoch);
            // Answer, now that this side can name the peer's epoch.
            st.sync_owed = true;
        }
        // Unless the peer knows this incarnation, its numbers refer to an
        // earlier one and mean nothing now. It will say them again once it
        // has seen this side's epoch.
        if known_epoch != self.epoch {
            return;
        }
        // Messages the peer gave up on will never come.
        st.recv_next = st.recv_next.max(their_base);
        let acked = ack.saturating_sub(st.base).min(st.outbox.len() as u64);
        st.outbox.drain(..acked as usize);
        st.base += acked;
        if !st.synced {
            st.synced = true;
            st.cursor = st.base;
        }
        st.cursor = st.cursor.max(st.base);
    }

    // ------------------------------------------------------------------
    // Writing side: one thread seals and writes, in that order.
    // ------------------------------------------------------------------

    fn writer_loop(&self) {
        loop {
            let mut st = self.lock();
            let ack_due = loop {
                if st.shutdown {
                    return;
                }
                if st.conn.is_some() && !st.exhausted {
                    let data_ready = st.synced && st.cursor < st.base + st.outbox.len() as u64;
                    if !st.raw.is_empty() || st.sync_owed || data_ready {
                        break false;
                    }
                    if st.acks_owed > 0 {
                        let waited = st.ack_since.map_or(ACK_DELAY, |t| t.elapsed());
                        if st.acks_owed >= ACK_EVERY || waited >= ACK_DELAY {
                            break true;
                        }
                        st = self.wake.wait_timeout(st, ACK_DELAY - waited).unwrap_or_else(|e| e.into_inner()).0;
                        continue;
                    }
                }
                st = self.wake.wait_timeout(st, Duration::from_millis(200)).unwrap_or_else(|e| e.into_inner()).0;
            };

            let conn = st.conn.clone().expect("checked above");
            let generation = st.generation;
            let sealed = if let Some(frame) = st.raw.pop_front() {
                Ok(frame)
            } else if st.sync_owed || ack_due {
                st.sync_owed = false;
                st.acks_owed = 0;
                st.ack_since = None;
                let mut body = Vec::with_capacity(SYNC_LEN);
                for v in [self.epoch, st.peer_epoch.unwrap_or(0), st.recv_next, st.base] {
                    body.extend_from_slice(&v.to_le_bytes());
                }
                st.channel.seal(MSG_SYNC, &body, false)
            } else {
                let State { channel, outbox, base, cursor, high_water, stats, .. } = &mut *st;
                let out = &outbox[(*cursor - *base) as usize];
                let mut body = Vec::with_capacity(4 + out.payload.len());
                body.extend_from_slice(&(*cursor as u32).to_le_bytes());
                body.extend_from_slice(&out.payload);
                let sealed = channel.seal(out.msg_type, &body, out.encrypt);
                if sealed.is_ok() {
                    if *cursor < *high_water {
                        stats.resent += 1;
                    }
                    stats.sent += 1;
                    *cursor += 1;
                    *high_water = (*high_water).max(*cursor);
                }
                sealed
            };
            match sealed {
                Ok(frame) => {
                    self.observe(&frame);
                    drop(st);
                    if write_frame(&mut &*conn, &frame).is_err() {
                        self.disconnect(generation);
                    }
                }
                Err(e) => {
                    // No pad left, or the store failed. Nothing more can be
                    // sent on this relationship.
                    st.exhausted = matches!(e, ChannelError::Pad(PadError::Exhausted));
                    drop(st);
                    self.disconnect(generation);
                    thread::sleep(RECONNECT_DELAY);
                }
            }
        }
    }
}

/// Accept connections on `listener` until `stop` is set, handing each to the
/// link of the party it claims to come from. The claim is the sender field
/// of the first frame; the link's handshake then checks it against that
/// party's pad, so a false claim gets nowhere.
pub fn serve(listener: TcpListener, links: BTreeMap<u32, Arc<Link>>, stop: Arc<AtomicBool>) {
    let _ = listener.set_nonblocking(true);
    let links = Arc::new(links);
    while !stop.load(Ordering::SeqCst) {
        let Ok((mut stream, _)) = listener.accept() else {
            thread::sleep(Duration::from_millis(10));
            continue;
        };
        let links = links.clone();
        // Reading the first frame can take as long as the peer likes, so it
        // gets its own short-lived thread.
        thread::spawn(move || {
            let _ = stream.set_nonblocking(false);
            let _ = stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
            let Ok(first) = read_frame(&mut stream, 1 << 16) else { return };
            if first.len() < 8 {
                return;
            }
            let sender = u32::from_le_bytes(first[4..8].try_into().expect("4 bytes"));
            if let Some(link) = links.get(&sender) {
                link.offer(stream, first);
            }
        });
    }
}
