use crate::epoch;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fix {
    pub epoch: i64,
    pub lat_e7: i32,
    pub lon_e7: i32,
    pub position_valid: bool,
    pub satellites: u8,
    pub accuracy_ns: u32,
}

fn number(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() {
        return None;
    }
    bytes.iter().try_fold(0u32, |n, &c| {
        if c.is_ascii_digit() {
            n.checked_mul(10)?.checked_add((c - b'0') as u32)
        } else {
            None
        }
    })
}
fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'A'..=b'F' => Some(c - b'A' + 10),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}
fn coordinate(bytes: &[u8], hemi: &[u8], lat: bool) -> Option<i32> {
    let s = core::str::from_utf8(bytes).ok()?;
    let raw = s.parse::<f64>().ok()?;
    if !raw.is_finite() || raw < 0. {
        return None;
    }
    let deg = libm::floor(raw / 100.);
    let minutes = raw - deg * 100.;
    if minutes >= 60. {
        return None;
    }
    let value = deg + minutes / 60.;
    let sign = match (hemi, lat) {
        (b"N", true) | (b"E", false) => 1.,
        (b"S", true) | (b"W", false) => -1.,
        _ => return None,
    };
    if value > if lat { 90. } else { 180. } {
        return None;
    }
    Some(libm::round(value * sign * 1e7) as i32)
}

pub fn checksum_valid(line: &[u8]) -> bool {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if line.first() != Some(&b'$') {
        return false;
    }
    let Some(star) = line.iter().position(|&b| b == b'*') else {
        return false;
    };
    if star + 3 != line.len() {
        return false;
    }
    let sum = line[1..star].iter().fold(0, |a, b| a ^ b);
    hex(line[star + 1])
        .zip(hex(line[star + 2]))
        .is_some_and(|(hi, lo)| sum == (hi << 4 | lo))
}

fn fields(line: &[u8]) -> Option<[&[u8]; 20]> {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if !checksum_valid(line) {
        return None;
    }
    let star = line.iter().position(|&b| b == b'*')?;
    let mut fields = [&b""[..]; 20];
    for (i, f) in line[1..star].split(|&b| b == b',').enumerate() {
        if i >= fields.len() {
            // As in C's bounded splitter, retain the fields we consume. NMEA
            // 4 GSV can append a signal ID after all four satellite blocks.
            break;
        }
        fields[i] = f;
    }
    Some(fields)
}

pub fn rmc(line: &[u8]) -> Option<Fix> {
    match rmc_status(line)? {
        Rmc::Valid(fix) => Some(fix),
        Rmc::Void => None,
    }
}

pub enum Rmc {
    Valid(Fix),
    Void,
}

/// Separate a receiver's explicit invalid-time report from damaged UART data
/// and unrelated sentences. Only a complete RMC can update fix diagnostics.
pub fn rmc_status(line: &[u8]) -> Option<Rmc> {
    let fields = fields(line)?;
    if fields[0].len() != 5
        || &fields[0][2..] != b"RMC"
        || fields[1].len() < 6
        || fields[9].len() != 6
    {
        return None;
    }
    if fields[1].len() > 6
        && (fields[1][6] != b'.'
            || (fields[1].len() == 7 || fields[1][7..].iter().any(|b| !b.is_ascii_digit())))
    {
        return None;
    }
    let t = fields[1];
    let d = fields[9];
    let utc = epoch(
        (2000 + number(&d[4..6])?) as u16,
        number(&d[2..4])? as u8,
        number(&d[..2])? as u8,
        number(&t[..2])? as u8,
        number(&t[2..4])? as u8,
        number(&t[4..6])? as u8,
    )?;
    if fields[2] != b"A" {
        return Some(Rmc::Void);
    }
    let lat = coordinate(fields[3], fields[4], true);
    let lon = coordinate(fields[5], fields[6], false);
    Some(Rmc::Valid(Fix {
        epoch: utc,
        position_valid: lat.is_some() && lon.is_some(),
        lat_e7: lat.unwrap_or(0),
        lon_e7: lon.unwrap_or(0),
        satellites: 0,
        accuracy_ns: 100_000,
    }))
}

/// Bounded streaming UBX parser. Unknown frames are checksummed then ignored.
pub struct Ubx {
    buf: [u8; 1032],
    len: usize,
    total: usize,
    a: u8,
    b: u8,
    checksum_errors: u64,
}
impl Default for Ubx {
    fn default() -> Self {
        Self::new()
    }
}
impl Ubx {
    pub const fn new() -> Self {
        Self {
            buf: [0; 1032],
            len: 0,
            total: 0,
            a: 0,
            b: 0,
            checksum_errors: 0,
        }
    }
    pub fn reset(&mut self) {
        self.len = 0;
        self.total = 0;
        self.a = 0;
        self.b = 0;
    }
    pub fn checksum_errors(&self) -> u64 {
        self.checksum_errors
    }
    pub fn started(&self) -> bool {
        self.len > 0
    }
    pub fn header_pending(&self) -> bool {
        self.len <= 1
    }
    pub fn feed(&mut self, c: u8) -> Option<Fix> {
        match self.feed_event(c)? {
            crate::ubx::Event::Pvt(pvt) => pvt.fix(),
            _ => None,
        }
    }
    pub fn feed_event(&mut self, c: u8) -> Option<crate::ubx::Event> {
        if self.len == 0 {
            if c == 0xb5 {
                self.buf[0] = c;
                self.len = 1;
            }
            return None;
        }
        if self.len == 1 && c != 0x62 {
            self.reset();
            if c == 0xb5 {
                self.buf[0] = c;
                self.len = 1;
            }
            return None;
        }
        if self.len >= self.buf.len() {
            self.reset();
            return None;
        }
        self.buf[self.len] = c;
        self.len += 1;
        if self.len == 6 {
            self.total = u16::from_le_bytes([self.buf[4], self.buf[5]]) as usize + 8;
            if self.total > self.buf.len() {
                self.reset();
                return None;
            }
        }
        if self.len >= 3 && (self.total == 0 || self.len <= self.total - 2) {
            self.a = self.a.wrapping_add(c);
            self.b = self.b.wrapping_add(self.a);
        }
        if self.total != 0 && self.len == self.total {
            let valid = self.buf[self.total - 2] == self.a && c == self.b;
            let result = if valid {
                Some(crate::ubx::decode(
                    self.buf[2],
                    self.buf[3],
                    &self.buf[6..self.total - 2],
                ))
            } else {
                self.checksum_errors = self.checksum_errors.saturating_add(1);
                None
            };
            self.reset();
            return result;
        }
        None
    }
}

pub fn nav_pvt(p: &[u8]) -> Option<Fix> {
    crate::ubx::NavPvt::decode(p)?.fix()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gga {
    pub fix_quality: u8,
    pub satellites: u8,
    pub hdop: f32,
    pub altitude_m: f32,
    pub position_valid: bool,
    pub lat_e7: i32,
    pub lon_e7: i32,
}
fn measurement(field: &[u8], minimum: f32) -> f32 {
    core::str::from_utf8(field)
        .ok()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= minimum)
        .unwrap_or(-1.)
}
pub fn gga(line: &[u8]) -> Option<Gga> {
    let f = fields(line)?;
    if f[0].len() != 5 || &f[0][2..] != b"GGA" || f[1].len() < 6 {
        return None;
    }
    let t = f[1];
    epoch(
        2000,
        1,
        1,
        number(&t[..2])? as u8,
        number(&t[2..4])? as u8,
        number(&t[4..6])? as u8,
    )?;
    let quality = number(f[6])?;
    let satellites = number(f[7])?;
    if quality > 8 || satellites > 99 {
        return None;
    }
    let lat = coordinate(f[2], f[3], true);
    let lon = coordinate(f[4], f[5], false);
    Some(Gga {
        fix_quality: quality as u8,
        satellites: satellites as u8,
        hdop: measurement(f[8], 0.),
        altitude_m: measurement(f[9], f32::MIN),
        position_valid: lat.is_some() && lon.is_some(),
        lat_e7: lat.unwrap_or(0),
        lon_e7: lon.unwrap_or(0),
    })
}

/// Constellation order: GPS, GLONASS, Galileo, BeiDou, QZSS, combined GN.
#[derive(Clone, Copy, Debug)]
pub struct Navigation {
    pub in_view: [u8; 6],
    pub used: [u8; 6],
    pub fix_type: [u8; 6],
    pub pdop: f32,
    pub hdop: f32,
    pub vdop: f32,
}
impl Default for Navigation {
    fn default() -> Self {
        Self::new()
    }
}
impl Navigation {
    pub const fn new() -> Self {
        Self {
            in_view: [0; 6],
            used: [0; 6],
            fix_type: [0; 6],
            pdop: -1.,
            hdop: -1.,
            vdop: -1.,
        }
    }
    pub fn apply(&mut self, line: &[u8]) -> bool {
        let Some(f) = fields(line) else {
            return false;
        };
        if f[0].len() != 5 {
            return false;
        }
        let talker = match &f[0][..2] {
            b"GP" => Some(0),
            b"GL" => Some(1),
            b"GA" => Some(2),
            b"GB" | b"BD" => Some(3),
            b"GQ" => Some(4),
            b"GN" => Some(5),
            _ => None,
        };
        let count = line.iter().filter(|&&b| b == b',').count() + 1;
        let count_value = |raw: &[u8]| number(raw).and_then(|v| u8::try_from(v).ok()).unwrap_or(0);
        match &f[0][2..] {
            b"GSV" if count >= 4 => {
                // C publishes per-constellation GSV, not the combined GN view.
                if let Some(i) = talker.filter(|&i| i < 5) {
                    self.in_view[i] = count_value(f[3]);
                }
            }
            b"GSA" if count >= 3 => {
                if let Some(i) = talker.filter(|&i| i != 4) {
                    self.fix_type[i] = count_value(f[2]);
                    self.used[i] = f[3..=14].iter().filter(|v| !v.is_empty()).count() as u8;
                }
                // Empty DOP fields retain the prior value; malformed nonempty
                // measurements use C's finite unavailable sentinel.
                for (out, raw) in [
                    (&mut self.pdop, f[15]),
                    (&mut self.hdop, f[16]),
                    (&mut self.vdop, f[17]),
                ] {
                    if !raw.is_empty() {
                        *out = measurement(raw, 0.);
                    }
                }
            }
            _ => return false,
        }
        true
    }
}
