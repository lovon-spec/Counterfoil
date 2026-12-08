//! Client-side confirmation.

use crate::ValidatorId;
use std::collections::{BTreeMap, BTreeSet};

/// Counts matching statements from distinct validators.
///
/// A client treats a statement as final once `f + 1` validators have made it
/// over their authenticated channels: at least one of them is honest, and an
/// honest validator only reports what the agreed log contains. Notices are
/// MACs, not signatures, so this convinces the client and nobody else.
pub struct Confirmations<S: Ord + Clone> {
    threshold: usize,
    seen: BTreeMap<S, BTreeSet<ValidatorId>>,
}

impl<S: Ord + Clone> Confirmations<S> {
    /// For a committee tolerating `f` Byzantine validators.
    pub fn new(f: usize) -> Self {
        Self { threshold: f + 1, seen: BTreeMap::new() }
    }

    /// Record `statement` from `validator`. Returns true at the moment the
    /// statement becomes final.
    pub fn record(&mut self, validator: ValidatorId, statement: &S) -> bool {
        let votes = self.seen.entry(statement.clone()).or_default();
        votes.insert(validator) && votes.len() == self.threshold
    }

    /// How many distinct validators have made `statement` so far.
    pub fn count(&self, statement: &S) -> usize {
        self.seen.get(statement).map_or(0, |v| v.len())
    }

    pub fn is_final(&self, statement: &S) -> bool {
        self.seen.get(statement).is_some_and(|v| v.len() >= self.threshold)
    }
}
