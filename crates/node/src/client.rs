//! A client process: one account, a link to every validator, and a count of
//! matching notices.

use crate::deploy::{client_validator_dir, open_channel};
use crate::link::{FrameObserver, Link, Role};
use crate::wire::{decode_notice, encode_op, MSG_NOTICE, MSG_REQUEST};
use crate::{client_party, validator_party, NodeError, PadUsage};
use itl_ledger::{AccountId, Confirmations, Notice, Op};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub struct ClientConfig {
    pub account: AccountId,
    /// Byzantine validators tolerated. A notice is final after `f + 1`
    /// matching ones.
    pub f: usize,
    pub root: PathBuf,
    /// Where each validator listens, indexed by validator id.
    pub validators: Vec<SocketAddr>,
    pub observer: Option<FrameObserver>,
}

enum Event {
    Notice(u32, Vec<u8>, bool),
    Stop,
}

pub struct Client {
    account: AccountId,
    links: Vec<Arc<Link>>,
    events: mpsc::Sender<Event>,
    finals: mpsc::Receiver<Notice>,
    /// Final notices already taken off the queue, oldest first.
    seen: Vec<Notice>,
    confirmations: Arc<Mutex<Confirmations<Notice>>>,
    counter: Option<JoinHandle<()>>,
}

impl Client {
    /// Open the account's pads with every validator and start connecting.
    pub fn connect(cfg: ClientConfig) -> Result<Client, NodeError> {
        let (events, inbox) = mpsc::channel();
        let mut links = Vec::new();
        for (i, addr) in cfg.validators.iter().enumerate() {
            let i = i as u32;
            let dir = client_validator_dir(&cfg.root, cfg.account, i);
            let channel = open_channel(&dir, client_party(cfg.account), validator_party(i))?;
            let tx = events.clone();
            let deliver = Box::new(move |msg_type: u8, payload: Vec<u8>, encrypted: bool| {
                if msg_type == MSG_NOTICE {
                    let _ = tx.send(Event::Notice(i, payload, encrypted));
                }
            });
            links.push(Link::spawn(client_party(cfg.account), validator_party(i), channel, Role::Dial(*addr), deliver, cfg.observer.clone()));
        }
        let (final_tx, finals) = mpsc::channel();
        let confirmations = Arc::new(Mutex::new(Confirmations::new(cfg.f)));
        let counting = confirmations.clone();
        let counter = thread::spawn(move || {
            while let Ok(Event::Notice(validator, bytes, encrypted)) = inbox.recv() {
                // Notices are always encrypted; one in the clear is not from
                // an honest validator.
                let Some(notice) = decode_notice(&bytes).filter(|_| encrypted) else { continue };
                if counting.lock().unwrap_or_else(|e| e.into_inner()).record(validator, &notice) {
                    let _ = final_tx.send(notice);
                }
            }
        });
        Ok(Client { account: cfg.account, links, events, finals, seen: Vec::new(), confirmations, counter: Some(counter) })
    }

    pub fn account(&self) -> AccountId {
        self.account
    }

    /// Validators this client currently has a working link to.
    pub fn connected(&self) -> usize {
        self.links.iter().filter(|l| l.is_connected()).count()
    }

    /// Ask every validator for `op`. The request is kept and sent again
    /// until each validator has acknowledged it.
    pub fn submit(&self, op: Op) {
        debug_assert_eq!(op.sender(), self.account);
        for link in &self.links {
            link.send(MSG_REQUEST, encode_op(&op), true);
        }
    }

    /// Wait until a notice matching `wanted` is final, that is, until
    /// `f + 1` validators have sent the same one. Notices that became final
    /// earlier are considered too.
    pub fn wait_for(&mut self, timeout: Duration, wanted: impl Fn(&Notice) -> bool) -> Option<Notice> {
        if let Some(found) = self.seen.iter().find(|n| wanted(n)) {
            return Some(found.clone());
        }
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.finals.recv_timeout(left) {
                Ok(notice) => {
                    self.seen.push(notice.clone());
                    if wanted(&notice) {
                        return Some(notice);
                    }
                }
                Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    /// Every notice that is final so far.
    pub fn finals(&mut self) -> &[Notice] {
        while let Ok(notice) = self.finals.try_recv() {
            self.seen.push(notice);
        }
        &self.seen
    }

    /// How many validators have sent exactly this notice so far.
    pub fn matching(&self, notice: &Notice) -> usize {
        self.confirmations.lock().unwrap_or_else(|e| e.into_inner()).count(notice)
    }

    /// Pad this client has consumed by sending, over all its links.
    pub fn pad_usage(&self) -> PadUsage {
        self.links.iter().map(|l| l.pad_usage()).fold(PadUsage::default(), |a, b| a + b)
    }

    /// Stop the client. Returns the pad each link consumed by sending, by
    /// validator id, final now that nothing is sent.
    pub fn shutdown(mut self) -> Vec<(u32, PadUsage)> {
        let _ = self.events.send(Event::Stop);
        if let Some(t) = self.counter.take() {
            let _ = t.join();
        }
        for link in &self.links {
            link.shutdown();
        }
        self.links.iter().map(|l| (l.peer(), l.pad_usage())).collect()
    }
}
