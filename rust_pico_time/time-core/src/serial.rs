//! Timestamped UART ingress policy. Byte times are captured by the RX ISR,
//! never replaced by queue-consumption times. Any gap/error purges the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StampedByte {
    pub at_ns: u64,
    pub generation: u32,
    pub byte: u8,
}
#[derive(Clone, Copy, Debug)]
pub struct Statistics {
    pub bytes: u64,
    pub hardware_errors: u64,
    pub queue_overflows: u64,
    pub generation: u32,
    pub last_lag_ns: u64,
    pub maximum_lag_ns: u64,
    pub receiving: bool,
    pub receive_started_ns: u64,
    pub startup_discarded_bytes: u64,
    pub startup_error_flags: u8,
}
impl Statistics {
    pub const fn new() -> Self {
        Self {
            bytes: 0,
            hardware_errors: 0,
            queue_overflows: 0,
            generation: 0,
            last_lag_ns: 0,
            maximum_lag_ns: 0,
            receiving: false,
            receive_started_ns: 0,
            startup_discarded_bytes: 0,
            startup_error_flags: 0,
        }
    }
}
impl Default for Statistics {
    fn default() -> Self {
        Self::new()
    }
}
pub struct Ingress {
    pub statistics: Statistics,
    pub dropping: bool,
}
impl Default for Ingress {
    fn default() -> Self {
        Self::new()
    }
}
impl Ingress {
    pub const fn new() -> Self {
        Self {
            statistics: Statistics {
                receiving: true,
                ..Statistics::new()
            },
            dropping: false,
        }
    }
    pub const fn configuring() -> Self {
        Self {
            statistics: Statistics::new(),
            dropping: false,
        }
    }
    /// RX is still masked: discard setup traffic and retain its PL011 flags.
    pub fn startup_word(&mut self, word: u16) {
        self.statistics.startup_discarded_bytes =
            self.statistics.startup_discarded_bytes.saturating_add(1);
        self.startup_flags((word >> 8) as u8);
    }
    pub fn startup_flags(&mut self, flags: u8) {
        self.statistics.startup_error_flags |= flags & 15;
    }
    /// Caller purges hardware/queue state before enabling the RX interrupt.
    /// Never resets operational error or overflow counters.
    pub fn start_receive(&mut self, at: u64) -> bool {
        if self.statistics.receiving {
            return false;
        }
        self.statistics.receiving = true;
        self.statistics.receive_started_ns = at;
        self.statistics.generation = self.statistics.generation.wrapping_add(1);
        self.dropping = false;
        true
    }
    fn gap(&mut self) {
        if !self.dropping {
            self.statistics.generation = self.statistics.generation.wrapping_add(1);
        }
        self.dropping = true;
    }
    pub fn hardware_error(&mut self) {
        self.statistics.hardware_errors = self.statistics.hardware_errors.saturating_add(1);
        self.gap();
    }
    pub fn overflow(&mut self) {
        self.statistics.queue_overflows = self.statistics.queue_overflows.saturating_add(1);
        self.gap();
    }
    pub fn word(&mut self, word: u16, at_ns: u64) -> Option<StampedByte> {
        if !self.statistics.receiving {
            self.startup_word(word);
            return None;
        }
        self.statistics.bytes = self.statistics.bytes.saturating_add(1);
        if word & 0x0f00 != 0 {
            self.hardware_error();
            return None;
        }
        if self.dropping {
            return None;
        }
        Some(StampedByte {
            at_ns,
            generation: self.statistics.generation,
            byte: word as u8,
        })
    }
    /// Caller atomically empties the transport queue before acknowledging.
    pub fn recovered(&mut self) {
        self.dropping = false;
    }
    pub fn consumed(&mut self, byte: StampedByte, now: u64) {
        let lag = now.saturating_sub(byte.at_ns);
        self.statistics.last_lag_ns = lag;
        self.statistics.maximum_lag_ns = self.statistics.maximum_lag_ns.max(lag);
    }
}
