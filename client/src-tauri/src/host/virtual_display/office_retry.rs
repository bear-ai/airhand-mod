use std::time::{Duration, Instant};
#[derive(Default)]
pub(super) struct Retry {
    until: Option<Instant>,
    failures: u32,
}
impl Retry {
    pub(super) fn ready(&mut self, eligible: bool, now: Instant) -> bool {
        if !eligible {
            self.success();
            return false;
        }
        self.until.is_none_or(|deadline| now >= deadline)
    }
    pub(super) fn failed(&mut self, now: Instant) {
        self.failures = (self.failures + 1).min(4);
        self.until = Some(now + Duration::from_secs(5 << self.failures));
    }
    pub(super) fn success(&mut self) {
        *self = Self::default();
    }
}
pub(super) fn drift((w, h, s): (u32, u32, u16), (x, y, z): (u32, u32, u16)) -> bool {
    (w, h) != (x, y) || (s > 1 && s != z)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restore_after_timeout() {
        let mut r = Retry::default();
        let now = Instant::now();
        r.failed(now);
        assert!(!r.ready(true, now));
        assert!(r.ready(true, now + Duration::from_secs(10)));
        r.failed(now);
        assert!(!r.ready(false, now));
        assert!(r.ready(true, now));
    }
    #[test]
    fn restore_5k() {
        let want = (5120, 2880, 200);
        assert!(drift(want, (5120, 2554, 200)));
        assert!(drift(want, (5120, 2880, 150)));
        assert!(!drift(want, want));
        assert!(!drift((5120, 2880, 1), want));
    }
}
