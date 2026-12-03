//! Network models. A network decides the fate of every message between two
//! distinct nodes. It cannot alter content or origin: that is what the
//! authenticated channel layer guarantees, and attacks on that layer are
//! tested against the channel itself.

use crate::{NodeId, Time};
use itl_testkit::TestRng;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fate {
    Deliver { delay: Time },
    Drop,
}

pub trait Network<M> {
    fn route(&mut self, now: Time, from: NodeId, to: NodeId, msg: &M, rng: &mut TestRng) -> Fate;
}

/// Any closure is a network: use it to script targeted schedules.
impl<M, F> Network<M> for F
where
    F: FnMut(Time, NodeId, NodeId, &M, &mut TestRng) -> Fate,
{
    fn route(&mut self, now: Time, from: NodeId, to: NodeId, msg: &M, rng: &mut TestRng) -> Fate {
        self(now, from, to, msg, rng)
    }
}

/// Partial synchrony with a global stabilization time.
///
/// Before `gst` the adversary delays each message by a random amount up to
/// `pre_gst_max_delay`, which reorders messages freely, and may drop it.
/// A message still in flight at `gst` arrives within `delta` of it. From
/// `gst` on, every message arrives within `delta` and none is dropped.
#[derive(Clone, Copy, Debug)]
pub struct PartialSynchrony {
    pub gst: Time,
    pub delta: Time,
    pub pre_gst_max_delay: Time,
    /// Probability, in thousandths, that a message sent before `gst` is lost.
    /// Protocols without retransmission are only live when this is zero.
    pub pre_gst_drop_per_mille: u64,
}

impl PartialSynchrony {
    /// A network that is synchronous from the start.
    pub fn synchronous(delta: Time) -> Self {
        Self { gst: 0, delta, pre_gst_max_delay: 1, pre_gst_drop_per_mille: 0 }
    }
}

impl<M> Network<M> for PartialSynchrony {
    fn route(&mut self, now: Time, _from: NodeId, _to: NodeId, _msg: &M, rng: &mut TestRng) -> Fate {
        if now >= self.gst {
            return Fate::Deliver { delay: rng.range(1, self.delta) };
        }
        if self.pre_gst_drop_per_mille > 0 && rng.chance(self.pre_gst_drop_per_mille, 1000) {
            return Fate::Drop;
        }
        let arrival = now + rng.range(1, self.pre_gst_max_delay);
        let latest = self.gst + rng.range(1, self.delta);
        Fate::Deliver { delay: arrival.min(latest) - now }
    }
}
