//! Independent GPIO evidence for a rising edge, separate from PIO capture.
use crate::uncertainty::EdgeBracket;

#[derive(Default)]
pub struct RisingEdgeObserver {
    last_low: Option<u64>,
}

impl RisingEdgeObserver {
    /// `before` and `after` enclose one pad-level read. Keep low evidence
    /// across timeout/IRQ wakeups: a high read must consume it, never discard
    /// the edge just because the input changed between two loop iterations.
    pub fn observe(&mut self, before: u64, after: u64, high: bool) -> Option<EdgeBracket> {
        if after < before || self.last_low.is_some_and(|low| low > after) {
            self.last_low = None;
            return None;
        }
        if high {
            self.last_low.take().map(|low_ns| EdgeBracket {
                low_ns,
                high_ns: after.saturating_add(1000),
            })
        } else {
            // The monotonic timer has a 1 us quantum. The pad read happened
            // after `before`, so this is a conservative lower bound.
            self.last_low = Some(before.saturating_sub(1000));
            None
        }
    }
}
