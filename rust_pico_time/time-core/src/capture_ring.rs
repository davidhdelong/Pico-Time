//! Transport validation for the 16-word PPS DMA ring. No peripheral access.
pub const WORDS: usize = 16;
pub const BYTES: usize = WORDS * 4;
pub const SERVICE_TIMEOUT_NS: u64 = 1_500_000_000;
// embassy-rp 0.10.0 shares IRQ wakers across PIO blocks. Wi-Fi owns slot 0.
pub const PPS_IRQ_INDEX: usize = 1;

pub fn start_anchor(before: u64, after: u64) -> Option<u64> {
    let width = after.checked_sub(before)?;
    if width > 10_000 {
        None
    } else {
        Some(before + width / 2)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultKind {
    Address,
    ServiceGap,
    FifoStall,
    DmaStopped,
    DmaBus,
    Backlog,
    Sequence,
}
impl FaultKind {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Address => "DMA_ADDRESS",
            Self::ServiceGap => "SERVICE_GAP",
            Self::FifoStall => "FIFO_STALL",
            Self::DmaStopped => "DMA_STOPPED",
            Self::DmaBus => "DMA_BUS",
            Self::Backlog => "DMA_BACKLOG",
            Self::Sequence => "SEQUENCE",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub kind: FaultKind,
    pub backlog: bool,
}
impl Fault {
    fn new(kind: FaultKind, backlog: bool) -> Self {
        Self { kind, backlog }
    }
}

pub struct Status {
    pub write_address: u32,
    pub busy: bool,
    pub bus_error: bool,
    pub fifo_stalled: bool,
}

#[derive(Default)]
pub struct Consumer {
    next: u8,
    last_poll: Option<u64>,
    claimed: bool,
}
impl Consumer {
    fn producer(base: u32, address: u32) -> Option<u8> {
        let offset = address.checked_sub(base)?;
        if !base.is_multiple_of(BYTES as u32) || offset >= BYTES as u32 || !offset.is_multiple_of(4)
        {
            None
        } else {
            Some((offset / 4) as u8)
        }
    }
    /// Return a slot only when there is exactly one outstanding sample.
    /// At the supported 1 Hz input rate, the 1.5 s service guard also detects
    /// a complete ring wrap even when producer and consumer indices match.
    pub fn inspect(&mut self, now: u64, base: u32, status: Status) -> Result<Option<u8>, Fault> {
        self.claimed = false;
        let producer = Self::producer(base, status.write_address)
            .ok_or(Fault::new(FaultKind::Address, false))?;
        let pending = producer.wrapping_sub(self.next) & (WORDS as u8 - 1);
        let backlog = pending > 1;
        let late = self
            .last_poll
            .is_some_and(|last| now < last || now - last > SERVICE_TIMEOUT_NS);
        self.last_poll = Some(now);
        let fault = if late {
            Some(FaultKind::ServiceGap)
        } else if status.fifo_stalled {
            Some(FaultKind::FifoStall)
        } else if status.bus_error {
            Some(FaultKind::DmaBus)
        } else if !status.busy {
            Some(FaultKind::DmaStopped)
        } else if backlog {
            Some(FaultKind::Backlog)
        } else {
            None
        };
        if let Some(kind) = fault {
            return Err(Fault::new(kind, backlog));
        }
        self.claimed = pending == 1;
        Ok(if self.claimed { Some(self.next) } else { None })
    }
    /// Re-read the producer after the volatile slot read. If it advanced
    /// while reading, don't publish a possibly overwritten/backlogged word.
    pub fn commit(&mut self, now: u64, base: u32, write_address: u32) -> Result<(), Fault> {
        if !self.claimed {
            return Err(Fault::new(FaultKind::Sequence, false));
        }
        self.claimed = false;
        let producer =
            Self::producer(base, write_address).ok_or(Fault::new(FaultKind::Address, false))?;
        if self
            .last_poll
            .is_none_or(|last| now < last || now - last > SERVICE_TIMEOUT_NS)
        {
            return Err(Fault::new(FaultKind::ServiceGap, false));
        }
        let expected = (self.next + 1) & (WORDS as u8 - 1);
        if producer != expected {
            return Err(Fault::new(FaultKind::Backlog, true));
        }
        self.next = expected;
        Ok(())
    }
}
