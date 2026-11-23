use crate::{clock::Clock, timing::SelectedTime, uncertainty};

fn timestamp(time: SelectedTime) -> [u8; 8] {
    let sec = (time.unix_sec + 2_208_988_800) as u32;
    let mut out = [0; 8];
    out[..4].copy_from_slice(&sec.to_be_bytes());
    out[4..].copy_from_slice(&time.fraction.to_be_bytes());
    out
}

pub fn valid_request(request: &[u8]) -> bool {
    request.len() >= 48 && request[0] & 7 == 3 && [3, 4].contains(&((request[0] >> 3) & 7))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Admission {
    Accepted,
    Malformed,
    Limited,
}

/// Match the C fixed one-second global window. Malformed packets do not
/// consume the quota or increment the accepted-request counter.
pub struct RequestGate {
    start_ns: Option<u64>,
    count: u32,
    maximum: u32,
}
impl RequestGate {
    pub const fn new(maximum: u32) -> Self {
        Self {
            start_ns: None,
            count: 0,
            maximum,
        }
    }
    pub fn admit(&mut self, request: &[u8], now: u64) -> Admission {
        if !valid_request(request) {
            return Admission::Malformed;
        }
        if self
            .start_ns
            .is_none_or(|start| now < start || now - start >= 1_000_000_000)
        {
            self.start_ns = Some(now);
            self.count = 0;
        }
        if self.count >= self.maximum {
            return Admission::Limited;
        }
        self.count += 1;
        Admission::Accepted
    }
}

pub fn reply(request: &[u8], clock: &Clock, received: u64, transmitted: u64) -> Option<[u8; 48]> {
    if !valid_request(request) {
        return None;
    }
    let mut out = [0; 48];
    out[24..32].copy_from_slice(&request[40..48]);
    let rx = clock.selected(received);
    let tx = clock.selected(transmitted);
    if rx.valid {
        out[32..40].copy_from_slice(&timestamp(rx));
    }
    if tx.valid {
        out[40..48].copy_from_slice(&timestamp(tx));
    }
    if rx.valid {
        if let Some(reference) = clock.reference_epoch(rx.quality) {
            out[16..20].copy_from_slice(&((reference + 2_208_988_800) as u32).to_be_bytes());
        }
    }
    uncertainty::response_header(
        &mut out,
        rx.quality,
        tx.quality,
        rx.valid,
        tx.valid,
        clock.uncertainty_ns(received),
        clock.uncertainty_ns(transmitted),
    );
    Some(out)
}
