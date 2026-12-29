/// Tracks monotonic request IDs per tab so stale background directory-load
/// or search results never overwrite newer state or bleed into another tab.
#[derive(Debug, Default, Clone, Copy)]
pub struct RequestTracker {
    next_id: u64,
    active_id: u64,
}

impl RequestTracker {
    pub fn new() -> Self {
        Self { next_id: 0, active_id: 0 }
    }

    /// Allocates and marks a new request ID as the only currently valid request.
    pub fn begin(&mut self) -> u64 {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.active_id = self.next_id;
        self.active_id
    }

    /// Invalidates all in-flight requests (e.g. when clearing search or closing a tab).
    pub fn invalidate(&mut self) {
        self.active_id = 0;
    }

    /// Returns true only if `request_id` matches the latest active request.
    pub fn is_current(&self, request_id: u64) -> bool {
        request_id != 0 && self.active_id == request_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_stale_navigation_requests() {
        let mut t = RequestTracker::new();
        let r1 = t.begin();
        let r2 = t.begin();
        assert!(!t.is_current(r1));
        assert!(t.is_current(r2));
    }

    #[test]
    fn invalidation_blocks_in_flight_results() {
        let mut t = RequestTracker::new();
        let r1 = t.begin();
        t.invalidate();
        assert!(!t.is_current(r1));
    }

    #[test]
    fn concurrent_navigation_across_multiple_tabs_stays_isolated() {
        let mut tab_a = RequestTracker::new();
        let mut tab_b = RequestTracker::new();
        let mut tab_c = RequestTracker::new();

        let a1 = tab_a.begin();
        let b1 = tab_b.begin();
        let c1 = tab_c.begin();
        // Rapid navigation in tab B while A and C remain in flight
        let b2 = tab_b.begin();
        // Tab C closed before its request returned
        tab_c.invalidate();

        assert!(tab_a.is_current(a1));
        assert!(!tab_b.is_current(b1));
        assert!(tab_b.is_current(b2));
        assert!(!tab_c.is_current(c1));
    }
}
