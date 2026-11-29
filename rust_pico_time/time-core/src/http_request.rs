//! Bounded request-line routing and streaming header completion, matching C.
use crate::wwvb::Schedule;

pub const HEADER_LIMIT: u16 = 4096;
pub const LINE_CAPACITY: usize = 159; // C's 160-byte string, excluding NUL.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Route {
    Dashboard = 1,
    Health = 2,
    NotFound = 3,
    BadRequest = 4,
    Wwvb(Schedule) = 5,
}

impl Route {
    pub const fn code(self) -> u8 {
        match self {
            Self::Dashboard => 1,
            Self::Health => 2,
            Self::NotFound => 3,
            Self::BadRequest => 4,
            Self::Wwvb(_) => 5,
        }
    }
}

pub struct Decoder {
    wwvb_enabled: bool,
    line: [u8; LINE_CAPACITY],
    line_len: u8,
    line_done: bool,
    bytes: u16,
    tail: u32,
    result: Option<Route>,
}
impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}
impl Decoder {
    pub const fn new() -> Self {
        Self::with_wwvb(false)
    }
    pub const fn with_wwvb(wwvb_enabled: bool) -> Self {
        Self {
            wwvb_enabled,
            line: [0; LINE_CAPACITY],
            line_len: 0,
            line_done: false,
            bytes: 0,
            tail: 0,
            result: None,
        }
    }
    pub fn feed(&mut self, chunk: &[u8]) -> Option<Route> {
        if self.result.is_some() {
            return self.result;
        }
        for &byte in chunk {
            self.bytes += 1;
            self.tail = (self.tail << 8) | byte as u32;
            if !self.line_done {
                if byte == 0 {
                    self.result = Some(Route::BadRequest);
                    return self.result;
                }
                self.line[self.line_len as usize] = byte;
                self.line_len += 1;
                self.line_done = self.tail & 0xffff == 0x0d0a;
                if !self.line_done && self.line_len as usize == LINE_CAPACITY {
                    self.result = Some(Route::BadRequest);
                    return self.result;
                }
            }
            // C rejects at >=4096, including a terminator ending at byte 4096.
            if self.bytes >= HEADER_LIMIT {
                self.result = Some(Route::BadRequest);
                return self.result;
            }
            if self.tail == 0x0d0a0d0a {
                let line = &self.line[..self.line_len as usize];
                self.result = Some(if line.starts_with(b"GET /api/health ") {
                    Route::Health
                } else if line.starts_with(b"GET / ") || line.starts_with(b"GET /index.html ") {
                    Route::Dashboard
                } else if self.wwvb_enabled && line.starts_with(b"PUT /api/wwvb/") {
                    Schedule::parse_request(line).map_or(Route::BadRequest, Route::Wwvb)
                } else {
                    Route::NotFound
                });
                return self.result;
            }
        }
        None
    }
}
