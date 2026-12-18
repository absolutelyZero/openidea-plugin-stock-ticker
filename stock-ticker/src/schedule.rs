//! Plugin-side refresh scheduling. Pure state and arithmetic, no host calls, so
//! every rule is unit-testable on the native target.
//!
//! The host timer (`host::schedule("refresh", ms)`) is one-shot: after each
//! fetch the plugin asks this state machine for the next delay and arms it
//! again. Failures back off exponentially, `Denied` pauses automatic refresh
//! until a user-triggered attempt succeeds, and hidden panels or an empty
//! watchlist never arm a timer.

pub const MIN_INTERVAL_SECS: u32 = 3;
pub const MAX_INTERVAL_SECS: u32 = 300;
pub const MAX_BACKOFF_MS: u32 = 60_000;
const MIN_TIMER_MS: u32 = 250;

pub fn clamp_interval(secs: u32) -> u32 {
    secs.clamp(MIN_INTERVAL_SECS, MAX_INTERVAL_SECS)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefreshSchedule {
    visible: bool,
    has_watch: bool,
    interval_secs: u32,
    failures: u32,
    denied: Option<String>,
    timer_armed: bool,
}

impl Default for RefreshSchedule {
    fn default() -> Self {
        Self::new(10)
    }
}

impl RefreshSchedule {
    pub fn new(interval_secs: u32) -> Self {
        Self {
            visible: false,
            has_watch: false,
            interval_secs: clamp_interval(interval_secs),
            failures: 0,
            denied: None,
            timer_armed: false,
        }
    }

    pub fn with_failures(mut self, failures: u32) -> Self {
        self.failures = failures;
        self
    }

    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn set_has_watch(&mut self, has_watch: bool) {
        self.has_watch = has_watch;
    }

    pub fn set_interval(&mut self, secs: u32) {
        self.interval_secs = clamp_interval(secs);
    }

    pub fn interval_secs(&self) -> u32 {
        self.interval_secs
    }

    #[cfg(test)]
    pub fn failures(&self) -> u32 {
        self.failures
    }

    pub fn denied(&self) -> Option<&str> {
        self.denied.as_deref()
    }

    #[cfg(test)]
    pub fn timer_armed(&self) -> bool {
        self.timer_armed
    }

    pub fn mark_armed(&mut self) {
        self.timer_armed = true;
    }

    pub fn clear_armed(&mut self) {
        self.timer_armed = false;
    }

    /// The timer fired or was cancelled; there is no pending timer any more.
    pub fn timer_fired(&mut self) {
        self.timer_armed = false;
    }

    pub fn record_success(&mut self) {
        self.failures = 0;
        self.denied = None;
    }

    /// A transient failure (network, HTTP, parse). A non-denied error means the
    /// capability gate was passed, so any previous denial is cleared.
    pub fn record_transient_failure(&mut self) {
        self.failures = self.failures.saturating_add(1);
        self.denied = None;
    }

    pub fn record_denied(&mut self, capability: impl Into<String>) {
        self.denied = Some(capability.into());
        self.timer_armed = false;
    }

    /// Ignore a cancelled fetch: neither the failure count nor the denial state
    /// changes; the caller still reschedules normally.
    pub fn record_cancelled(&mut self) {}

    /// Automatic refresh is allowed only while visible, non-empty and not
    /// paused by a permission denial. A user-triggered refresh is never gated
    /// by this method.
    pub fn auto_allowed(&self) -> bool {
        self.visible && self.has_watch && self.denied.is_none()
    }

    /// Delay until the next automatic refresh, or `None` when no timer should
    /// be armed.
    ///
    /// - success / no failures: the configured interval;
    /// - `n >= 1` consecutive temporary failures: `interval * 2^n`, capped at
    ///   60 seconds (so 10 s gives 20, 40, 60; 5 s gives 10, 20, 40, 60);
    /// - hidden, empty watchlist, or denied: no timer.
    pub fn next_delay_ms(&self) -> Option<u32> {
        if !self.auto_allowed() {
            return None;
        }
        let base = self.interval_secs.saturating_mul(1_000);
        let delay = if self.failures == 0 {
            base
        } else {
            let shift = self.failures.min(31);
            let factor = 1u32.checked_shl(shift).unwrap_or(u32::MAX);
            base.saturating_mul(factor).min(MAX_BACKOFF_MS)
        };
        Some(delay.max(MIN_TIMER_MS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn visible_with_watch(interval_secs: u32) -> RefreshSchedule {
        let mut s = RefreshSchedule::new(interval_secs);
        s.set_has_watch(true);
        s.set_visible(true);
        s
    }

    #[test]
    fn success_uses_the_configured_interval() {
        let s = visible_with_watch(10);
        assert_eq!(s.next_delay_ms(), Some(10_000));
    }

    #[test]
    fn failures_back_off_exponentially_and_cap_at_sixty_seconds() {
        let mut s = visible_with_watch(10);
        s.record_transient_failure();
        assert_eq!(s.next_delay_ms(), Some(20_000));
        s.record_transient_failure();
        assert_eq!(s.next_delay_ms(), Some(40_000));
        s.record_transient_failure();
        assert_eq!(s.next_delay_ms(), Some(60_000));
        s.record_transient_failure();
        assert_eq!(s.next_delay_ms(), Some(60_000));
    }

    #[test]
    fn backoff_with_a_five_second_interval() {
        let mut s = visible_with_watch(5);
        s.record_transient_failure();
        assert_eq!(s.next_delay_ms(), Some(10_000));
        s.record_transient_failure();
        assert_eq!(s.next_delay_ms(), Some(20_000));
        s.record_transient_failure();
        assert_eq!(s.next_delay_ms(), Some(40_000));
        s.record_transient_failure();
        assert_eq!(s.next_delay_ms(), Some(60_000));
    }

    #[test]
    fn success_resets_backoff_and_clears_denial() {
        let mut s = visible_with_watch(10);
        s.record_denied("net:qt.gtimg.cn");
        assert!(s.next_delay_ms().is_none());
        s.record_success();
        assert_eq!(s.denied(), None);
        assert_eq!(s.failures(), 0);
        assert_eq!(s.next_delay_ms(), Some(10_000));
    }

    #[test]
    fn transient_failure_clears_a_previous_denial() {
        let mut s = visible_with_watch(10);
        s.record_denied("net:qt.gtimg.cn");
        s.record_transient_failure();
        assert_eq!(s.denied(), None);
        assert_eq!(s.failures(), 1);
        assert_eq!(s.next_delay_ms(), Some(20_000));
    }

    #[test]
    fn hidden_empty_or_denied_never_arm_a_timer() {
        let mut s = visible_with_watch(10);
        s.set_visible(false);
        assert_eq!(s.next_delay_ms(), None);
        s.set_visible(true);
        s.set_has_watch(false);
        assert_eq!(s.next_delay_ms(), None);
        s.set_has_watch(true);
        s.record_denied("net:qt.gtimg.cn");
        assert_eq!(s.next_delay_ms(), None);
        assert_eq!(s.denied(), Some("net:qt.gtimg.cn"));
        assert!(!s.auto_allowed());
    }

    #[test]
    fn interval_is_clamped_on_construction_and_updates() {
        assert_eq!(clamp_interval(0), 3);
        assert_eq!(clamp_interval(1), 3);
        assert_eq!(clamp_interval(3), 3);
        assert_eq!(clamp_interval(300), 300);
        assert_eq!(clamp_interval(9999), 300);
        let mut s = RefreshSchedule::new(1);
        assert_eq!(s.interval_secs(), 3);
        s.set_interval(9999);
        assert_eq!(s.interval_secs(), 300);
        assert_eq!(s.next_delay_ms(), None, "hidden by default");
    }

    #[test]
    fn carrying_persisted_failures_into_a_new_schedule_keeps_the_backoff() {
        let mut s = RefreshSchedule::new(10).with_failures(2);
        s.set_has_watch(true);
        s.set_visible(true);
        assert_eq!(s.next_delay_ms(), Some(40_000));
    }
}
