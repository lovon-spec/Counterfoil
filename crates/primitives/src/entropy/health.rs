//! Continuous health tests for a raw noise source, following NIST SP 800-90B
//! section 4.4: the repetition count test and the adaptive proportion test.
//!
//! Both tests run on raw samples, before conditioning. A failure is latched:
//! the source returns errors from then on.

use super::{EntropyError, RawSource};

/// Window size of the adaptive proportion test for non-binary samples.
const APT_WINDOW: u32 = 512;
/// Samples consumed by the startup test before any output is released.
const STARTUP_SAMPLES: u32 = 1024;
/// False-positive probability per test is 2^-ALPHA_LOG2.
const ALPHA_LOG2: i32 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HealthFailure {
    /// One sample value repeated too many times in a row.
    RepetitionCount,
    /// One sample value was too frequent within a window.
    AdaptiveProportion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HealthConfig {
    /// Fail when a value occurs this many times consecutively.
    pub rct_cutoff: u32,
    pub apt_window: u32,
    /// Fail when the first value of a window occurs this many times in it.
    pub apt_cutoff: u32,
}

impl HealthConfig {
    /// Cutoffs for a source assessed at `millibits` thousandths of a bit of
    /// min-entropy per 8-bit sample, at a false-positive rate of 2^-20.
    ///
    /// Panics unless `millibits` is in `1..=8000`.
    pub fn for_min_entropy(millibits: u32) -> Self {
        assert!((1..=8000).contains(&millibits), "min-entropy per sample must be in (0, 8] bits");
        Self {
            rct_cutoff: 1 + (ALPHA_LOG2 as u32 * 1000).div_ceil(millibits),
            apt_window: APT_WINDOW,
            apt_cutoff: apt_cutoff(APT_WINDOW, millibits),
        }
    }
}

/// `1 + CRITBINOM(window, 2^-H, 1 - alpha)`: one more than the smallest count
/// `c` for which a Binomial(window, 2^-H) variable exceeds `c` with
/// probability at most alpha.
///
/// This is configuration arithmetic, done once at startup. It uses floating
/// point, which is kept out of every protocol state transition.
pub(crate) fn apt_cutoff(window: u32, millibits: u32) -> u32 {
    let h = millibits as f64 / 1000.0;
    let ln_p = -h * core::f64::consts::LN_2;
    let ln_q = (1.0 - ln_p.exp()).ln();
    let alpha = 2f64.powi(-ALPHA_LOG2);
    let w = window as f64;

    // Sum the upper tail from k = window downwards, in log space.
    let mut ln_choose = 0.0f64;
    let mut tail = 0.0f64;
    let mut k = window;
    loop {
        let kf = k as f64;
        let pmf = (ln_choose + kf * ln_p + (w - kf) * ln_q).exp();
        if tail + pmf > alpha || k == 0 {
            return 1 + k;
        }
        tail += pmf;
        // C(w, k-1) = C(w, k) * k / (w - k + 1)
        ln_choose += kf.ln() - (w - kf + 1.0).ln();
        k -= 1;
    }
}

/// The two continuous tests as a state machine over raw samples.
#[derive(Debug, Clone)]
pub struct HealthMonitor {
    cfg: HealthConfig,
    rct_value: Option<u8>,
    rct_run: u32,
    apt_value: u8,
    apt_count: u32,
    apt_seen: u32,
    failed: Option<HealthFailure>,
}

impl HealthMonitor {
    pub fn new(cfg: HealthConfig) -> Self {
        Self { cfg, rct_value: None, rct_run: 0, apt_value: 0, apt_count: 0, apt_seen: 0, failed: None }
    }

    pub fn failure(&self) -> Option<HealthFailure> {
        self.failed
    }

    /// Feed one raw sample. Once a test has failed every call fails.
    pub fn feed(&mut self, sample: u8) -> Result<(), HealthFailure> {
        if let Some(f) = self.failed {
            return Err(f);
        }

        // Repetition count test.
        if self.rct_value == Some(sample) {
            self.rct_run += 1;
            if self.rct_run >= self.cfg.rct_cutoff {
                return self.fail(HealthFailure::RepetitionCount);
            }
        } else {
            self.rct_value = Some(sample);
            self.rct_run = 1;
        }

        // Adaptive proportion test.
        if self.apt_seen == 0 {
            self.apt_value = sample;
            self.apt_count = 1;
        } else if sample == self.apt_value {
            self.apt_count += 1;
            if self.apt_count >= self.cfg.apt_cutoff {
                return self.fail(HealthFailure::AdaptiveProportion);
            }
        }
        self.apt_seen += 1;
        if self.apt_seen == self.cfg.apt_window {
            self.apt_seen = 0;
        }
        Ok(())
    }

    fn fail(&mut self, f: HealthFailure) -> Result<(), HealthFailure> {
        self.failed = Some(f);
        Err(f)
    }
}

/// A raw source with continuous health tests attached.
pub struct HealthTested<S: RawSource> {
    source: S,
    monitor: HealthMonitor,
    millibits: u32,
}

impl<S: RawSource> HealthTested<S> {
    /// Wrap `source`, assessed at `millibits` thousandths of a bit of
    /// min-entropy per sample, and run the startup test. The startup samples
    /// are discarded.
    pub fn new(source: S, millibits: u32) -> Result<Self, EntropyError> {
        let monitor = HealthMonitor::new(HealthConfig::for_min_entropy(millibits));
        let mut this = Self { source, monitor, millibits };
        for _ in 0..STARTUP_SAMPLES {
            this.next_sample()?;
        }
        Ok(this)
    }

    /// The assessed min-entropy per sample, in thousandths of a bit.
    pub fn min_entropy_millibits(&self) -> u32 {
        self.millibits
    }

    pub fn failure(&self) -> Option<HealthFailure> {
        self.monitor.failure()
    }
}

impl<S: RawSource> RawSource for HealthTested<S> {
    fn next_sample(&mut self) -> Result<u8, EntropyError> {
        if let Some(f) = self.monitor.failure() {
            return Err(EntropyError::Health(f));
        }
        let sample = self.source.next_sample()?;
        self.monitor.feed(sample).map_err(EntropyError::Health)?;
        Ok(sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cutoffs_match_exact_binomial_values() {
        // Reference values computed with exact rational arithmetic; they also
        // agree with the table in SP 800-90B section 4.4.2.
        assert_eq!(apt_cutoff(512, 1000), 311);
        assert_eq!(apt_cutoff(512, 2000), 177);
        assert_eq!(apt_cutoff(512, 4000), 62);
        assert_eq!(apt_cutoff(512, 8000), 13);
        assert_eq!(apt_cutoff(1024, 1000), 589);
        assert_eq!(apt_cutoff(1024, 2000), 325);

        let cfg = HealthConfig::for_min_entropy(8000);
        assert_eq!(cfg.rct_cutoff, 4); // 1 + ceil(20 / 8)
        assert_eq!(HealthConfig::for_min_entropy(1000).rct_cutoff, 21);
        assert_eq!(HealthConfig::for_min_entropy(3000).rct_cutoff, 8); // 1 + ceil(6.67)
    }

    #[test]
    fn repetition_count_trips_at_the_cutoff_and_latches() {
        let cfg = HealthConfig { rct_cutoff: 4, apt_window: 512, apt_cutoff: 500 };
        let mut m = HealthMonitor::new(cfg);
        for s in [1u8, 2, 2, 2, 3, 3, 3] {
            assert_eq!(m.feed(s), Ok(()));
        }
        assert_eq!(m.feed(3), Err(HealthFailure::RepetitionCount));
        assert_eq!(m.feed(9), Err(HealthFailure::RepetitionCount), "failure must latch");
    }

    #[test]
    fn adaptive_proportion_trips_on_a_dominant_value() {
        let cfg = HealthConfig { rct_cutoff: 1000, apt_window: 16, apt_cutoff: 6 };
        let mut m = HealthMonitor::new(cfg);
        // Window 1: value 7 appears five times, one short of the cutoff.
        for s in [7u8, 1, 7, 2, 7, 3, 7, 4, 7, 5, 6, 8, 9, 10, 11, 12] {
            assert_eq!(m.feed(s), Ok(()));
        }
        // Window 2: value 5 opens the window and reaches six occurrences.
        let mut result = Ok(());
        for s in [5u8, 1, 5, 2, 5, 3, 5, 4, 5, 6, 5] {
            result = m.feed(s);
        }
        assert_eq!(result, Err(HealthFailure::AdaptiveProportion));
    }
}
