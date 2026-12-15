//! Bounded request-line routing and streaming header completion, matching C.
use crate::wwvb::Schedule;

#[derive(Clone, Copy, Default)]
pub struct HttpFailures {
    pub accept: u64,
    pub request_timeout: u64,
    pub request_io: u64,
    pub health_format: u64,
    pub response_timeout: u64,
    pub response_io: u64,
}

impl HttpFailures {
    pub const ZERO: Self = Self {
        accept: 0,
        request_timeout: 0,
        request_io: 0,
        health_format: 0,
        response_timeout: 0,
        response_io: 0,
    };

    pub fn total(self) -> u64 {
        [
            self.accept,
            self.request_timeout,
            self.request_io,
            self.health_format,
            self.response_timeout,
            self.response_io,
        ]
        .into_iter()
        .fold(0, u64::saturating_add)
    }
}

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
    DashboardGzip = 6,
    PpsTrigger(bool) = 7,
    Constellations(u8) = 8,
    ClientSettings = 9,
    SaveClientSettings = 10,
    RtcType(u8) = 11,
    ResetL76kSettings = 12,
}

impl Route {
    pub const fn code(self) -> u8 {
        match self {
            Self::Dashboard | Self::DashboardGzip => 1,
            Self::Health => 2,
            Self::NotFound => 3,
            Self::BadRequest => 4,
            Self::Wwvb(_) => 5,
            Self::PpsTrigger(_) => 7,
            Self::Constellations(_) => 8,
            Self::ClientSettings => 9,
            Self::SaveClientSettings => 10,
            Self::RtcType(_) => 11,
            Self::ResetL76kSettings => 12,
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
    route: Route,
    header_too_long: bool,
    gzip_allowed: bool,
    gzip_denied: bool,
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
            route: Route::NotFound,
            header_too_long: false,
            gzip_allowed: false,
            gzip_denied: false,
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
                if self.tail & 0xffff == 0x0d0a {
                    self.line_done = true;
                    let line = &self.line[..self.line_len as usize];
                    self.route = if line.starts_with(b"GET /api/health ") {
                        Route::Health
                    } else if line.starts_with(b"GET / ") || line.starts_with(b"GET /index.html ") {
                        Route::Dashboard
                    } else if let Some(path) = line.strip_prefix(b"PUT /api/pps-trigger/") {
                        match path {
                            b"0 HTTP/1.0\r\n" | b"0 HTTP/1.1\r\n" => Route::PpsTrigger(false),
                            b"1 HTTP/1.0\r\n" | b"1 HTTP/1.1\r\n" => Route::PpsTrigger(true),
                            _ => Route::BadRequest,
                        }
                    } else if let Some(path) = line.strip_prefix(b"PUT /api/rtc-type/") {
                        match path {
                            b"0 HTTP/1.1\r\n" | b"0 HTTP/1.0\r\n" => Route::RtcType(0),
                            b"1 HTTP/1.1\r\n" | b"1 HTTP/1.0\r\n" => Route::RtcType(1),
                            b"2 HTTP/1.1\r\n" | b"2 HTTP/1.0\r\n" => Route::RtcType(2),
                            _ => Route::BadRequest,
                        }
                    } else if matches!(line,
                        b"PUT /api/l76k-settings/reset HTTP/1.1\r\n" |
                        b"PUT /api/l76k-settings/reset HTTP/1.0\r\n")
                    {
                        Route::ResetL76kSettings
                    } else if let Some(path) = line.strip_prefix(b"PUT /api/gnss/") {
                        constellation_mask(path).map_or(Route::BadRequest, Route::Constellations)
                    } else if self.wwvb_enabled && line.starts_with(b"PUT /api/wwvb/") {
                        Schedule::parse_request(line).map_or(Route::BadRequest, Route::Wwvb)
                    } else {
                        Route::NotFound
                    };
                    self.line_len = 0;
                } else if self.line_len as usize == LINE_CAPACITY {
                    self.result = Some(Route::BadRequest);
                    return self.result;
                }
            } else if self.route == Route::Dashboard {
                self.encoding_header_byte(byte);
            }
            // C rejects at >=4096, including a terminator ending at byte 4096.
            if self.bytes >= HEADER_LIMIT {
                self.result = Some(Route::BadRequest);
                return self.result;
            }
            if self.tail == 0x0d0a0d0a {
                let route =
                    if self.route == Route::Dashboard && self.gzip_allowed && !self.gzip_denied {
                        Route::DashboardGzip
                    } else {
                        self.route
                    };
                self.result = Some(route);
                return self.result;
            }
        }
        None
    }

    fn encoding_header_byte(&mut self, byte: u8) {
        if self.tail & 0xffff != 0x0d0a {
            if self.line_len as usize == LINE_CAPACITY {
                self.header_too_long = true;
            } else {
                self.line[self.line_len as usize] = byte;
                self.line_len += 1;
            }
            return;
        }

        // The buffer includes the CR, but not the LF.
        let line = &self.line[..self.line_len as usize];
        self.line_len = 0;
        let truncated = core::mem::take(&mut self.header_too_long);
        let Some(colon) = line.iter().position(|&b| b == b':') else {
            return;
        };
        if !line[..colon].eq_ignore_ascii_case(b"accept-encoding") {
            return;
        }
        if truncated {
            self.gzip_denied = true;
            return;
        }
        for entry in line[colon + 1..].split(|&b| b == b',') {
            let mut parts = entry.splitn(2, |&b| b == b';');
            let coding = parts.next().unwrap_or_default().trim_ascii();
            if coding.eq_ignore_ascii_case(b"gzip") {
                if parts.next().is_none_or(positive_gzip_quality) {
                    self.gzip_allowed = true;
                } else {
                    self.gzip_denied = true;
                }
            }
        }
    }
}

fn positive_gzip_quality(parameter: &[u8]) -> bool {
    let bytes = parameter.trim_ascii();
    if bytes.len() < 3 || !bytes[..2].eq_ignore_ascii_case(b"q=") {
        return false;
    }
    match &bytes[2..] {
        b"1" => true,
        [whole @ (b'0' | b'1'), b'.', digits @ ..]
            if digits.len() <= 3 && digits.iter().all(u8::is_ascii_digit) =>
        {
            if *whole == b'1' {
                digits.iter().all(|&digit| digit == b'0')
            } else {
                digits.iter().any(|&digit| digit != b'0')
            }
        }
        _ => false,
    }
}


fn constellation_mask(path: &[u8]) -> Option<u8> {
    let space = path.iter().position(|&byte| byte == b' ')?;
    let (digits, version) = (&path[..space], &path[space + 1..]);
    if digits.is_empty() || digits.len() > 3
        || !matches!(version, b"HTTP/1.0\r\n" | b"HTTP/1.1\r\n")
    {
        return None;
    }
    digits.iter().try_fold(0u8, |mask, digit| {
        if !digit.is_ascii_digit() {
            return None;
        }
        mask.checked_mul(10)?.checked_add(digit - b'0')
    })
}
