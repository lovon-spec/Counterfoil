//! The consensus state machine of one party. Rule numbers in comments refer
//! to `docs/consensus.md`.

use crate::{Config, Fingerprint, Fingerprinter, Msg, Output, PartyId, Proposal, Round};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// Messages for rounds more than this far beyond the current round are
/// ignored. Without a limit, one Byzantine party could make a correct party
/// keep state for any number of rounds. The price: a correct party that
/// falls further behind than this loses messages it would need, and has to
/// catch up by state transfer, which does not exist yet.
const ROUND_WINDOW: Round = 4096;

/// Rounds kept below the delivered log. Everything older is forgotten; see
/// "Pruning" in `docs/consensus.md` for what that costs and why it is safe.
const RETAIN_ROUNDS: Round = 256;

/// Marks a timer as the leader's delayed proposal instead of the round
/// timeout. Round numbers never reach this bit.
const PROPOSE_TIMER: Round = 1 << 63;

const CONSENSUS_STATE_MAGIC: [u8; 4] = *b"ITLC";
const CONSENSUS_STATE_VERSION: u32 = 1;

#[derive(Default)]
struct RoundState {
    // --- reliable broadcast of the proposal ---
    /// Proposals this party holds for the round.
    known: Vec<Proposal>,
    /// `fps[i][k]`: fingerprint of `known[i]` shared with party `k`.
    fps: Vec<Vec<Fingerprint>>,
    init_seen: bool,
    my_echo: Option<usize>,
    my_ready: Option<usize>,
    /// First Echo and first Ready received from each party.
    echo: BTreeMap<PartyId, Fingerprint>,
    ready: BTreeMap<PartyId, Fingerprint>,
    pulled: BTreeSet<PartyId>,
    /// Pulled parties whose one answer has been received.
    answered: BTreeSet<PartyId>,
    served: BTreeSet<PartyId>,
    /// The proposal reliable broadcast delivered.
    proposal: Option<Proposal>,
    // --- reliable notification of the timeout flag ---
    raise_from: BTreeSet<PartyId>,
    accept_from: BTreeSet<PartyId>,
    sent_accept: bool,
    disabled: bool,
    // --- round logic ---
    commit_from: BTreeSet<PartyId>,
    committed: bool,
    safe: bool,
    voted: bool,
    raised: bool,
}

pub struct Node<F: Fingerprinter> {
    me: PartyId,
    cfg: Config,
    fp: F,
    curr: Round,
    rounds: BTreeMap<Round, RoundState>,
    /// The last round whose chain has been delivered; 0 is genesis.
    last_output: Round,
    /// Base round known to be committed and safe (0 at genesis, or the round
    /// of the latest installed checkpoint).
    checkpoint: Round,
    /// Rounds at or below this never emit safety-relevant messages (`Init`,
    /// `Echo`, `Ready`, `Commit`, `Raise`, `Accept`), preventing equivocation
    /// after a crash or restart.
    muted_through: Round,
    /// Highest round for which this node has ever emitted (or may have
    /// emitted before a restart) a safety-relevant message.
    max_acted: Round,
    /// Rounds above `last_output` whose proposal has been delivered. Only
    /// these can become safe or be delivered, so only these are scanned.
    open: BTreeSet<Round>,
    /// Blocks submitted here and not yet seen in the delivered log.
    pending: VecDeque<Vec<u8>>,
    /// Rounds whose broadcast or notification state changed.
    dirty: BTreeSet<Round>,
    out: Vec<Output>,
    consistent: bool,
    /// Rounds below this are pruned and their messages ignored.
    floor: Round,
    /// How long a leader with nothing to propose waits before proposing an
    /// empty block. Zero: not at all.
    idle_delay: u64,
}

fn encode(round: Round, proposal: &Proposal) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(26 + proposal.block.len());
    bytes.extend_from_slice(b"itl.rbc.v1");
    bytes.extend_from_slice(&round.to_le_bytes());
    bytes.extend_from_slice(&proposal.parent.to_le_bytes());
    bytes.extend_from_slice(&proposal.block);
    bytes
}

impl<F: Fingerprinter> Node<F> {
    pub fn new(me: PartyId, cfg: Config, fp: F) -> Self {
        assert!(cfg.n >= 3 * cfg.f + 1, "consensus needs n >= 3f + 1");
        assert!(cfg.n > 1, "a committee of one has nobody to agree with");
        assert!((me as usize) < cfg.n);
        Self {
            me,
            cfg,
            fp,
            curr: 0,
            rounds: BTreeMap::new(),
            last_output: 0,
            checkpoint: 0,
            muted_through: 0,
            max_acted: 0,
            open: BTreeSet::new(),
            pending: VecDeque::new(),
            dirty: BTreeSet::new(),
            out: Vec::new(),
            consistent: true,
            floor: 0,
            idle_delay: 0,
        }
    }

    pub fn current_round(&self) -> Round {
        self.curr
    }

    /// The highest round on the committed chain delivered so far (0 at genesis).
    pub fn last_delivered_round(&self) -> Round {
        self.last_output
    }

    /// Highest round for which this party has emitted a safety-relevant message.
    pub fn max_acted_round(&self) -> Round {
        self.max_acted
    }

    /// Rounds at or below this never emit safety-relevant messages.
    pub fn muted_through(&self) -> Round {
        self.muted_through
    }

    /// Prevent this party from emitting any safety-relevant message (`Init`,
    /// `Echo`, `Ready`, `Commit`, `Raise`, `Accept`) for rounds `<= round`.
    /// Call on startup with the durable round fence so a crash can never cause
    /// equivocation.
    pub fn set_muted_through(&mut self, round: Round) {
        self.muted_through = self.muted_through.max(round);
        self.max_acted = self.max_acted.max(round);
    }

    /// Jump the committed prefix forward to `round` after verifying a
    /// checkpoint from `f + 1` peers (or loading persisted state on startup).
    ///
    /// Rounds at or below `round` are discarded; any buffered messages for
    /// rounds above `round` are retained and re-evaluated against the new safe
    /// base. Has no effect if this party has already delivered `round`.
    pub fn install_checkpoint(&mut self, round: Round) -> Vec<Output> {
        if round <= self.last_output {
            return Vec::new();
        }
        self.checkpoint = round;
        self.last_output = round;
        self.consistent = true;
        self.floor = self.floor.max(round + 1);
        self.rounds = self.rounds.split_off(&(round + 1));
        self.open = self.rounds.iter().filter_map(|(&r, rs)| rs.proposal.is_some().then_some(r)).collect();
        self.dirty.clear();
        self.dirty.extend(self.rounds.keys().copied());
        if self.curr > 0 {
            if self.curr <= round {
                self.enter(round + 1);
            }
            self.progress();
        }
        std::mem::take(&mut self.out)
    }

    /// False if this party ever saw a committed round that does not extend
    /// its delivered log. That cannot happen with at most `f` Byzantine
    /// parties; if it does, the party stops delivering.
    pub fn is_consistent(&self) -> bool {
        self.consistent
    }

    /// Number of rounds this party holds state for.
    pub fn tracked_rounds(&self) -> usize {
        self.rounds.len()
    }

    /// Number of proposals this party holds for `round`.
    pub fn known_proposals(&self, round: Round) -> usize {
        self.rounds.get(&round).map_or(0, |rs| rs.known.len())
    }

    /// Queue a block to propose when this party next leads a round.
    pub fn submit(&mut self, block: Vec<u8>) {
        if !block.is_empty() {
            self.pending.push_back(block);
        }
    }

    /// Replace everything queued with one block: what this party will
    /// propose the next time it leads. An application that builds its block
    /// from current state calls this whenever that state changes.
    /// Make a leader that has nothing to propose wait `delay` time units
    /// before proposing an empty block, so that an idle committee does not
    /// run rounds, and spend pad, as fast as the network allows. The round
    /// timeout must exceed the delay plus seven message delays.
    pub fn set_idle_delay(&mut self, delay: u64) {
        self.idle_delay = delay;
    }

    /// The lowest round this party still holds state for.
    pub fn pruned_below(&self) -> Round {
        self.floor
    }

    pub fn set_proposal(&mut self, block: Vec<u8>) {
        self.pending.clear();
        self.submit(block);
    }

    pub fn start(&mut self) -> Vec<Output> {
        if self.curr == 0 {
            self.enter(self.checkpoint + 1);
            self.progress();
        } else {
            // Resuming from a clean persisted state: re-broadcast our already-
            // decided statements for uncommitted rounds above `last_output`
            // (identical messages, never equivocating) and re-arm the current
            // round's timer so even a full-committee restart stays live.
            let active: Vec<Round> = self.rounds.keys().copied().filter(|&r| r > self.last_output).collect();
            for round in active {
                if round <= self.muted_through {
                    continue;
                }
                let (init, echo, ready, voted, raised, sent_accept) = {
                    let rs = &self.rounds[&round];
                    let init = (rs.init_seen && self.cfg.leader(round) == self.me)
                        .then(|| rs.known.first().cloned())
                        .flatten();
                    let echo = rs.my_echo.map(|i| rs.fps[i].clone());
                    let ready = rs.my_ready.map(|i| rs.fps[i].clone());
                    (init, echo, ready, rs.voted, rs.raised, rs.sent_accept)
                };
                if let Some(proposal) = init {
                    self.broadcast(Msg::Init { round, proposal });
                }
                if let Some(fps) = echo {
                    for to in self.others() {
                        self.out.push(Output::Send { to, msg: Msg::Echo { round, fp: fps[to as usize] } });
                    }
                }
                if let Some(fps) = ready {
                    for to in self.others() {
                        self.out.push(Output::Send { to, msg: Msg::Ready { round, fp: fps[to as usize] } });
                    }
                }
                if voted {
                    self.broadcast(Msg::Commit { round });
                }
                if raised {
                    self.broadcast(Msg::Raise { round });
                }
                if sent_accept {
                    self.broadcast(Msg::Accept { round });
                }
            }
            if self.curr > self.muted_through {
                self.out.push(Output::SetTimer { round: self.curr, after: self.cfg.round_timeout });
                if self.cfg.leader(self.curr) == self.me && !self.rounds.entry(self.curr).or_default().init_seen {
                    if self.idle_delay > 0 && self.pending.is_empty() {
                        self.out.push(Output::SetTimer { round: self.curr | PROPOSE_TIMER, after: self.idle_delay });
                    } else {
                        self.propose(self.curr);
                    }
                }
            }
            self.progress();
        }
        std::mem::take(&mut self.out)
    }

    /// Encode this node's active consensus state (`last_output` and every
    /// uncommitted round strictly above it) for clean-shutdown persistence.
    pub fn encode_active_state(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&CONSENSUS_STATE_MAGIC);
        out.extend_from_slice(&CONSENSUS_STATE_VERSION.to_le_bytes());
        for v in [self.curr, self.last_output, self.checkpoint, self.muted_through, self.max_acted, self.floor] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        let active: Vec<(&Round, &RoundState)> = self.rounds.iter().filter(|(&r, _)| r > self.last_output).collect();
        out.extend_from_slice(&(active.len() as u32).to_le_bytes());
        let put_opt_idx = |out: &mut Vec<u8>, v: Option<usize>| match v {
            Some(i) => {
                out.push(1);
                out.extend_from_slice(&(i as u32).to_le_bytes());
            }
            None => out.push(0),
        };
        let put_fp_map = |out: &mut Vec<u8>, m: &BTreeMap<PartyId, Fingerprint>| {
            out.extend_from_slice(&(m.len() as u32).to_le_bytes());
            for (&p, fp) in m {
                out.extend_from_slice(&p.to_le_bytes());
                out.extend_from_slice(fp);
            }
        };
        let put_set = |out: &mut Vec<u8>, s: &BTreeSet<PartyId>| {
            out.extend_from_slice(&(s.len() as u32).to_le_bytes());
            for &p in s {
                out.extend_from_slice(&p.to_le_bytes());
            }
        };
        let put_prop = |out: &mut Vec<u8>, p: &Proposal| {
            out.extend_from_slice(&p.parent.to_le_bytes());
            out.extend_from_slice(&(p.block.len() as u32).to_le_bytes());
            out.extend_from_slice(&p.block);
        };
        for (&round, rs) in active {
            out.extend_from_slice(&round.to_le_bytes());
            out.extend_from_slice(&(rs.known.len() as u32).to_le_bytes());
            for p in &rs.known {
                put_prop(&mut out, p);
            }
            let flags: u8 = u8::from(rs.init_seen)
                | (u8::from(rs.sent_accept) << 1)
                | (u8::from(rs.disabled) << 2)
                | (u8::from(rs.committed) << 3)
                | (u8::from(rs.safe) << 4)
                | (u8::from(rs.voted) << 5)
                | (u8::from(rs.raised) << 6);
            out.push(flags);
            put_opt_idx(&mut out, rs.my_echo);
            put_opt_idx(&mut out, rs.my_ready);
            put_fp_map(&mut out, &rs.echo);
            put_fp_map(&mut out, &rs.ready);
            put_set(&mut out, &rs.pulled);
            put_set(&mut out, &rs.answered);
            put_set(&mut out, &rs.served);
            match &rs.proposal {
                Some(p) => {
                    out.push(1);
                    put_prop(&mut out, p);
                }
                None => out.push(0),
            }
            put_set(&mut out, &rs.raise_from);
            put_set(&mut out, &rs.accept_from);
            put_set(&mut out, &rs.commit_from);
        }
        out
    }

    /// Restore a node from bytes produced by [`Self::encode_active_state`].
    pub fn from_active_state(me: PartyId, cfg: Config, fp: F, bytes: &[u8]) -> Option<Self> {
        let mut at = 0usize;
        let take = |at: &mut usize, n: usize| -> Option<&[u8]> {
            let end = at.checked_add(n)?;
            let chunk = bytes.get(*at..end)?;
            *at = end;
            Some(chunk)
        };
        let read_u8 = |at: &mut usize| -> Option<u8> { Some(take(at, 1)?[0]) };
        let read_u32 = |at: &mut usize| -> Option<u32> { Some(u32::from_le_bytes(take(at, 4)?.try_into().ok()?)) };
        let read_u64 = |at: &mut usize| -> Option<u64> { Some(u64::from_le_bytes(take(at, 8)?.try_into().ok()?)) };

        if take(&mut at, 4)? != CONSENSUS_STATE_MAGIC || read_u32(&mut at)? != CONSENSUS_STATE_VERSION {
            return None;
        }
        let curr = read_u64(&mut at)?;
        let last_output = read_u64(&mut at)?;
        let checkpoint = read_u64(&mut at)?;
        let muted_through = read_u64(&mut at)?;
        let max_acted = read_u64(&mut at)?;
        let floor = read_u64(&mut at)?;
        if checkpoint > last_output {
            return None;
        }
        let mut node = Self::new(me, cfg, fp);
        node.curr = curr;
        node.last_output = last_output;
        // Everything at or below `last_output` is already committed and safe.
        node.checkpoint = last_output;
        node.muted_through = muted_through;
        node.max_acted = max_acted;
        node.floor = floor.max(if last_output > 0 { last_output + 1 } else { 0 });

        let read_prop = |at: &mut usize| -> Option<Proposal> {
            let parent = read_u64(at)?;
            let len = read_u32(at)? as usize;
            let block = take(at, len)?.to_vec();
            Some(Proposal { parent, block })
        };
        let read_opt_idx = |at: &mut usize, bound: usize| -> Option<Option<usize>> {
            match read_u8(at)? {
                0 => Some(None),
                1 => {
                    let i = read_u32(at)? as usize;
                    (i < bound).then_some(Some(i))
                }
                _ => None,
            }
        };
        let read_fp_map = |at: &mut usize| -> Option<BTreeMap<PartyId, Fingerprint>> {
            let count = read_u32(at)? as usize;
            let mut m = BTreeMap::new();
            for _ in 0..count {
                let p = read_u32(at)?;
                if p as usize >= cfg.n {
                    return None;
                }
                let f: Fingerprint = take(at, 16)?.try_into().ok()?;
                m.insert(p, f);
            }
            Some(m)
        };
        let read_set = |at: &mut usize| -> Option<BTreeSet<PartyId>> {
            let count = read_u32(at)? as usize;
            let mut s = BTreeSet::new();
            for _ in 0..count {
                let p = read_u32(at)?;
                if p as usize >= cfg.n {
                    return None;
                }
                s.insert(p);
            }
            Some(s)
        };

        let round_count = read_u32(&mut at)? as usize;
        for _ in 0..round_count {
            let round = read_u64(&mut at)?;
            if round <= last_output {
                return None;
            }
            let known_count = read_u32(&mut at)? as usize;
            let mut known = Vec::with_capacity(known_count);
            let mut fps = Vec::with_capacity(known_count);
            for _ in 0..known_count {
                let p = read_prop(&mut at)?;
                let encoded = encode(round, &p);
                let row = (0..cfg.n as PartyId)
                    .map(|k| if k == me { [0u8; 16] } else { node.fp.fingerprint(k, &encoded) })
                    .collect();
                known.push(p);
                fps.push(row);
            }
            let flags = read_u8(&mut at)?;
            let my_echo = read_opt_idx(&mut at, known.len())?;
            let my_ready = read_opt_idx(&mut at, known.len())?;
            let echo = read_fp_map(&mut at)?;
            let ready = read_fp_map(&mut at)?;
            let pulled = read_set(&mut at)?;
            let answered = read_set(&mut at)?;
            let served = read_set(&mut at)?;
            let proposal = match read_u8(&mut at)? {
                0 => None,
                1 => Some(read_prop(&mut at)?),
                _ => return None,
            };
            let raise_from = read_set(&mut at)?;
            let accept_from = read_set(&mut at)?;
            let commit_from = read_set(&mut at)?;
            if proposal.is_some() {
                node.open.insert(round);
            }
            node.rounds.insert(
                round,
                RoundState {
                    known,
                    fps,
                    init_seen: flags & 1 != 0,
                    my_echo,
                    my_ready,
                    echo,
                    ready,
                    pulled,
                    answered,
                    served,
                    proposal,
                    raise_from,
                    accept_from,
                    sent_accept: flags & (1 << 1) != 0,
                    disabled: flags & (1 << 2) != 0,
                    commit_from,
                    committed: flags & (1 << 3) != 0,
                    safe: flags & (1 << 4) != 0,
                    voted: flags & (1 << 5) != 0,
                    raised: flags & (1 << 6) != 0,
                },
            );
        }
        if at != bytes.len() {
            return None;
        }
        Some(node)
    }

    pub fn on_timer(&mut self, round: Round) -> Vec<Output> {
        if round & PROPOSE_TIMER != 0 {
            // The idle delay has passed: propose whatever there is by now.
            let round = round & !PROPOSE_TIMER;
            if round == self.curr && round > self.muted_through && self.cfg.leader(round) == self.me {
                self.propose(round);
                self.progress();
            }
            return std::mem::take(&mut self.out);
        }
        // Rule 5: time out the current round unless already voted or muted.
        if round == self.curr && round > self.muted_through {
            let rs = self.rounds.entry(round).or_default();
            if !rs.voted && !rs.raised {
                rs.raised = true;
                rs.raise_from.insert(self.me);
                self.max_acted = self.max_acted.max(round);
                self.broadcast(Msg::Raise { round });
                self.dirty.insert(round);
                self.progress();
            }
        }
        std::mem::take(&mut self.out)
    }

    pub fn on_message(&mut self, from: PartyId, msg: Msg) -> Vec<Output> {
        let round = msg.round();
        if from as usize >= self.cfg.n || from == self.me || round == 0 {
            return Vec::new();
        }
        if round < self.floor || round > self.curr.saturating_add(ROUND_WINDOW) {
            return Vec::new();
        }
        let leader = self.cfg.leader(round);
        match msg {
            Msg::Init { proposal, .. } => {
                // RBC rule 2: echo the first Init from the round's leader.
                let seen = self.rounds.entry(round).or_default().init_seen;
                if from == leader && !seen {
                    self.rounds.entry(round).or_default().init_seen = true;
                    if let Some(idx) = self.add_known(round, proposal) {
                        self.send_echo(round, idx);
                    }
                }
            }
            Msg::Echo { fp, .. } => {
                self.rounds.entry(round).or_default().echo.entry(from).or_insert(fp);
            }
            Msg::Ready { fp, .. } => {
                self.rounds.entry(round).or_default().ready.entry(from).or_insert(fp);
            }
            Msg::Pull { .. } => {
                // RBC rule 6: hand over the proposal we sent Ready for.
                let rs = self.rounds.entry(round).or_default();
                if let Some(idx) = rs.my_ready {
                    if rs.served.insert(from) {
                        let proposal = rs.known[idx].clone();
                        self.out.push(Output::Send { to: from, msg: Msg::Content { round, proposal } });
                    }
                }
            }
            Msg::Content { proposal, .. } => {
                // RBC rule 7: accept content only if it is what the sender's
                // own Ready vouched for, and only one answer per pull. The
                // sender knows the pair's key and could otherwise supply any
                // number of contents under one fingerprint.
                let rs = self.rounds.entry(round).or_default();
                if rs.pulled.contains(&from) && rs.answered.insert(from) && proposal.parent < round {
                    if let Some(&claimed) = rs.ready.get(&from) {
                        if self.fp.fingerprint(from, &encode(round, &proposal)) == claimed {
                            self.add_known(round, proposal);
                        }
                    }
                }
            }
            Msg::Commit { .. } => {
                self.rounds.entry(round).or_default().commit_from.insert(from);
            }
            Msg::Raise { .. } => {
                self.rounds.entry(round).or_default().raise_from.insert(from);
            }
            Msg::Accept { .. } => {
                self.rounds.entry(round).or_default().accept_from.insert(from);
            }
        }
        self.dirty.insert(round);
        self.progress();
        std::mem::take(&mut self.out)
    }

    fn others(&self) -> impl Iterator<Item = PartyId> {
        let me = self.me;
        (0..self.cfg.n as PartyId).filter(move |&k| k != me)
    }

    fn broadcast(&mut self, msg: Msg) {
        for to in self.others() {
            self.out.push(Output::Send { to, msg: msg.clone() });
        }
    }

    /// Record a proposal for `round` and compute its fingerprint with every
    /// peer. Returns its index, or `None` if it is malformed.
    fn add_known(&mut self, round: Round, proposal: Proposal) -> Option<usize> {
        if proposal.parent >= round {
            return None;
        }
        let rs = self.rounds.entry(round).or_default();
        if let Some(idx) = rs.known.iter().position(|p| *p == proposal) {
            return Some(idx);
        }
        let bytes = encode(round, &proposal);
        let me = self.me;
        let fps = (0..self.cfg.n as PartyId)
            .map(|k| if k == me { [0u8; 16] } else { self.fp.fingerprint(k, &bytes) })
            .collect();
        rs.known.push(proposal);
        rs.fps.push(fps);
        Some(rs.known.len() - 1)
    }

    fn send_echo(&mut self, round: Round, idx: usize) {
        if round <= self.muted_through {
            return;
        }
        self.max_acted = self.max_acted.max(round);
        let rs = self.rounds.get_mut(&round).expect("round exists");
        rs.my_echo = Some(idx);
        for to in (0..self.cfg.n as PartyId).filter(|&k| k != self.me) {
            let fp = rs.fps[idx][to as usize];
            self.out.push(Output::Send { to, msg: Msg::Echo { round, fp } });
        }
    }

    /// Reliable broadcast rules 3, 4 and 5 for one round.
    fn broadcast_progress(&mut self, round: Round) {
        let (cfg, me, muted) = (self.cfg, self.me, round <= self.muted_through);
        let Some(rs) = self.rounds.get_mut(&round) else { return };
        let support = |votes: &BTreeMap<PartyId, Fingerprint>, fps: &[Fingerprint]| {
            votes.iter().filter(|(k, fp)| fps[**k as usize] == **fp).count()
        };
        let mut delivered_now = false;
        for idx in 0..rs.known.len() {
            let echoes = support(&rs.echo, &rs.fps[idx]) + usize::from(rs.my_echo == Some(idx));
            let readies = support(&rs.ready, &rs.fps[idx]) + usize::from(rs.my_ready == Some(idx));
            if !muted && rs.my_ready.is_none() && (echoes >= cfg.echo_quorum() || readies >= cfg.f + 1) {
                rs.my_ready = Some(idx);
                self.max_acted = self.max_acted.max(round);
                for to in (0..cfg.n as PartyId).filter(|&k| k != me) {
                    let fp = rs.fps[idx][to as usize];
                    self.out.push(Output::Send { to, msg: Msg::Ready { round, fp } });
                }
            }
            let readies = support(&rs.ready, &rs.fps[idx]) + usize::from(rs.my_ready == Some(idx));
            if rs.proposal.is_none() && readies >= 2 * cfg.f + 1 {
                rs.proposal = Some(rs.known[idx].clone());
                delivered_now = true;
            }
        }
        if rs.proposal.is_none() {
            let unmatched: Vec<PartyId> = rs
                .ready
                .iter()
                .filter(|(k, fp)| !rs.fps.iter().any(|fps| fps[**k as usize] == **fp))
                .map(|(k, _)| *k)
                .collect();
            // Any f + 1 senders include a correct one, and all correct
            // parties send Ready for the same content, so f + 1 pulls suffice.
            if unmatched.len() >= cfg.f + 1 {
                for to in unmatched {
                    if rs.pulled.len() > cfg.f {
                        break;
                    }
                    if rs.pulled.insert(to) {
                        self.out.push(Output::Send { to, msg: Msg::Pull { round } });
                    }
                }
            }
        }
        if delivered_now && round > self.last_output {
            self.open.insert(round);
        }
    }

    /// Reliable notification rules 2 to 4 and round rule 7 for one round.
    fn notification_progress(&mut self, round: Round) {
        let (cfg, me, muted) = (self.cfg, self.me, round <= self.muted_through);
        let Some(rs) = self.rounds.get_mut(&round) else { return };
        if !muted && !rs.sent_accept && (rs.raise_from.len() >= cfg.quorum() || rs.accept_from.len() >= cfg.f + 1) {
            rs.sent_accept = true;
            rs.accept_from.insert(me);
            self.max_acted = self.max_acted.max(round);
            self.broadcast(Msg::Accept { round });
        }
        let rs = self.rounds.get_mut(&round).expect("round exists");
        if rs.accept_from.len() >= 2 * cfg.f + 1 {
            rs.disabled = true;
        }
        if rs.commit_from.len() >= cfg.quorum() {
            rs.committed = true;
        }
    }

    fn is_safe(&self, round: Round) -> bool {
        round == self.checkpoint || self.rounds.get(&round).is_some_and(|rs| rs.safe)
    }

    fn is_disabled(&self, round: Round) -> bool {
        self.rounds.get(&round).is_some_and(|rs| rs.disabled)
    }

    fn safe_parent(&self, round: Round, parent: Round) -> bool {
        parent < round && self.is_safe(parent) && (parent + 1..round).all(|x| self.is_disabled(x))
    }

    /// Run every enabled rule until nothing changes.
    fn progress(&mut self) {
        loop {
            while let Some(round) = self.dirty.pop_first() {
                self.broadcast_progress(round);
                self.notification_progress(round);
            }
            let mut changed = false;

            // Rule 3: mark rounds safe. Rounds at or below the delivered
            // log cannot matter any more.
            let candidates: Vec<(Round, Round)> = self
                .open
                .iter()
                .filter_map(|r| {
                    let rs = self.rounds.get(r).filter(|rs| !rs.safe)?;
                    rs.proposal.as_ref().map(|p| (*r, p.parent))
                })
                .collect();
            for (round, parent) in candidates {
                if self.safe_parent(round, parent) {
                    self.rounds.get_mut(&round).expect("round exists").safe = true;
                    changed = true;
                }
            }

            // Rule 4: vote to commit the current round.
            let curr = self.curr;
            let muted = curr <= self.muted_through;
            let rs = self.rounds.entry(curr).or_default();
            if !muted && rs.safe && !rs.raised && !rs.voted {
                rs.voted = true;
                rs.commit_from.insert(self.me);
                self.max_acted = self.max_acted.max(curr);
                self.broadcast(Msg::Commit { round: curr });
                self.dirty.insert(curr);
                changed = true;
            }

            // Rule 9: move to the next round.
            let rs = self.rounds.entry(curr).or_default();
            if (rs.safe && (rs.voted || rs.raised || muted)) || rs.disabled {
                self.enter(curr + 1);
                changed = true;
            }

            self.deliver();
            if !changed && self.dirty.is_empty() {
                break;
            }
        }
    }

    /// Rule 1, and rule 2 if this party leads the round.
    fn enter(&mut self, round: Round) {
        self.curr = round;
        self.rounds.entry(round).or_default();
        if round <= self.muted_through {
            return;
        }
        self.out.push(Output::SetTimer { round, after: self.cfg.round_timeout });
        if self.cfg.leader(round) != self.me {
            return;
        }
        if self.idle_delay > 0 && self.pending.is_empty() {
            self.out.push(Output::SetTimer { round: round | PROPOSE_TIMER, after: self.idle_delay });
            return;
        }
        self.propose(round);
    }

    /// Rule 2: propose for the round this party leads.
    fn propose(&mut self, round: Round) {
        if round <= self.muted_through || self.rounds.entry(round).or_default().init_seen {
            return;
        }
        // The highest safe parent. Every round below `round` was left
        // through rule 9, so each is safe or disabled and the scan ends.
        let mut parent = round - 1;
        while !self.is_safe(parent) {
            if parent == self.checkpoint || !self.is_disabled(parent) {
                return;
            }
            parent -= 1;
        }
        // Propose the first pending block that this party has not already
        // proposed on the chain it is extending. Only its own proposals
        // count: the same bytes from another leader are another statement.
        // In the ledger, two leaders vouching for one operation produce
        // identical blocks, and each vouch has to be made.
        let mut on_chain: Vec<&[u8]> = Vec::new();
        let mut at = parent;
        while at > self.last_output {
            let Some(p) = self.rounds.get(&at).and_then(|rs| rs.proposal.as_ref()) else { break };
            if self.cfg.leader(at) == self.me {
                on_chain.push(&p.block);
            }
            at = p.parent;
        }
        let block = self.pending.iter().find(|b| !on_chain.contains(&b.as_slice())).cloned().unwrap_or_default();

        let proposal = Proposal { parent, block };
        self.rounds.entry(round).or_default().init_seen = true;
        if let Some(idx) = self.add_known(round, proposal.clone()) {
            self.max_acted = self.max_acted.max(round);
            self.broadcast(Msg::Init { round, proposal });
            self.send_echo(round, idx);
            self.dirty.insert(round);
        }
    }

    /// Rule 8: deliver the chain of the highest committed, safe round.
    fn deliver(&mut self) {
        if !self.consistent {
            return;
        }
        let ready = |r: &Round| self.rounds.get(r).is_some_and(|rs| rs.committed && rs.safe);
        let Some(tip) = self.open.iter().rev().copied().find(ready) else {
            return;
        };
        let mut chain = Vec::new();
        let mut at = tip;
        while at > self.last_output {
            let p = self.rounds[&at].proposal.as_ref().expect("safe rounds have a proposal");
            chain.push((at, p.block.clone()));
            at = p.parent;
        }
        if at != self.last_output {
            // A committed round that bypasses the delivered log.
            self.consistent = false;
            return;
        }
        for (round, block) in chain.into_iter().rev() {
            if !block.is_empty() {
                // Its own delivered block need not be proposed again.
                if self.cfg.leader(round) == self.me {
                    self.pending.retain(|b| *b != block);
                }
                self.out.push(Output::Deliver { round, block });
            }
            self.out.push(Output::Committed { round });
        }
        self.last_output = tip;
        self.open = self.open.split_off(&(tip + 1));
        // Forget rounds far below the delivered log.
        let min_floor = if self.checkpoint > 0 { self.checkpoint + 1 } else { 0 };
        let floor = self.last_output.min(self.curr).saturating_sub(RETAIN_ROUNDS).max(min_floor);
        if floor > self.floor {
            self.floor = floor;
            self.rounds = self.rounds.split_off(&floor);
        }
    }
}
