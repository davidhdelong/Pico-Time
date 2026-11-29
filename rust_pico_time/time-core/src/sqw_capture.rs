//! Preserve GPIO IRQ edge time/polarity across async task scheduling.
use heapless::Deque;

pub const FALL: u32 = 4;
pub const RISE: u32 = 8;
pub const MAX_AGE_NS: u64 = 100_000_000;

pub struct EdgeRegister {
    pub group: usize,
    pub shift: usize,
    pub mask: u32,
}

impl EdgeRegister {
    pub const fn for_pin(pin: usize) -> Self {
        let shift = (pin % 8) * 4;
        Self {
            group: pin / 8,
            shift,
            mask: (FALL | RISE) << shift,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edge {
    pub at_ns: u64,
    pub high: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Ambiguous,
    Overflow,
    Stale,
}
#[derive(Clone, Copy, Default)]
pub struct Statistics {
    pub edges: u64,
    pub ambiguous: u64,
    pub overflows: u64,
    pub stale: u64,
    pub maximum_lag_ns: u64,
    pub last_edge_ns: u64,
}
impl Statistics {
    pub const fn new() -> Self {
        Self {
            edges: 0,
            ambiguous: 0,
            overflows: 0,
            stale: 0,
            maximum_lag_ns: 0,
            last_edge_ns: 0,
        }
    }
}
pub struct Ingress {
    queue: Deque<Edge, 8>,
    fault: Option<Fault>,
    pub statistics: Statistics,
}
impl Default for Ingress {
    fn default() -> Self {
        Self::new()
    }
}
impl Ingress {
    pub const fn new() -> Self {
        Self {
            queue: Deque::new(),
            fault: None,
            statistics: Statistics::new(),
        }
    }
    pub fn capture(&mut self, at_ns: u64, events: u32) {
        if events == 0 {
            return;
        }
        self.statistics.last_edge_ns = at_ns;
        self.statistics.edges = self.statistics.edges.saturating_add(1);
        if events != FALL && events != RISE {
            self.statistics.ambiguous = self.statistics.ambiguous.saturating_add(1);
            self.fault = Some(Fault::Ambiguous);
            self.queue.clear();
        } else if self.fault.is_none()
            && self
                .queue
                .push_back(Edge {
                    at_ns,
                    high: events == RISE,
                })
                .is_err()
        {
            self.statistics.overflows = self.statistics.overflows.saturating_add(1);
            self.fault = Some(Fault::Overflow);
            self.queue.clear();
        }
    }
    pub fn take(&mut self, now: u64) -> Result<Option<Edge>, Fault> {
        if let Some(fault) = self.fault.take() {
            return Err(fault);
        }
        let Some(edge) = self.queue.pop_front() else {
            return Ok(None);
        };
        let age = now.checked_sub(edge.at_ns);
        if let Some(age) = age {
            self.statistics.maximum_lag_ns = self.statistics.maximum_lag_ns.max(age);
        }
        if age.is_none_or(|age| age > MAX_AGE_NS) {
            self.statistics.stale = self.statistics.stale.saturating_add(1);
            self.queue.clear();
            return Err(Fault::Stale);
        }
        Ok(Some(edge))
    }
}
