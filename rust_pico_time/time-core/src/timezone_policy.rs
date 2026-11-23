//! Display/dashboard selection only. This policy never disciplines UTC.
use crate::timezone;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Manual(u16),
    Utc,
}
impl Mode {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Auto => "AUTO",
            Self::Manual(_) => "MANUAL",
            Self::Utc => "UTC",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Config {
    pub mode: Mode,
    pub movement_km: u16,
    pub confirmations: u8,
}
impl Config {
    pub const DEFAULT: Self = Self {
        mode: Mode::Auto,
        movement_km: 15,
        confirmations: 3,
    };
}

#[derive(Clone, Copy, Debug)]
pub struct Position {
    pub latitude_e7: i32,
    pub longitude_e7: i32,
    /// Timestamp of the actual received navigation message, not task refresh.
    pub received_ns: u64,
}
impl Position {
    pub fn valid(self) -> bool {
        (-900_000_000..=900_000_000).contains(&self.latitude_e7)
            && (-1_800_000_000..=1_800_000_000).contains(&self.longitude_e7)
    }
    pub fn fresh(self, now_ns: u64) -> bool {
        self.valid() && now_ns >= self.received_ns && now_ns - self.received_ns <= 3_000_000_000
    }
}

#[derive(Clone, Copy, Debug)]
pub struct View {
    pub mode: Mode,
    pub zone: u16,
    pub valid: bool,
    pub source_gps: bool,
    pub candidate: u16,
    pub candidate_count: u8,
    pub last_lookup_utc: Option<i64>,
    pub last_lookup_ns: Option<u64>,
}

pub struct Policy {
    config: Config,
    view: View,
    last_lookup: Option<Position>,
    last_received_ns: Option<u64>,
}
impl Policy {
    pub const fn new(config: Config) -> Self {
        let (zone, valid) = match config.mode {
            Mode::Auto => (0, false),
            Mode::Manual(zone) => (zone, true),
            Mode::Utc => (0, true),
        };
        Self {
            config,
            view: View {
                mode: config.mode,
                zone,
                valid,
                source_gps: false,
                candidate: zone,
                candidate_count: 0,
                last_lookup_utc: None,
                last_lookup_ns: None,
            },
            last_lookup: None,
            last_received_ns: None,
        }
    }
    pub const fn view(&self) -> View {
        self.view
    }
    pub fn update(&mut self, position: Option<Position>, now_ns: u64, utc: Option<i64>) -> View {
        if self.config.mode != Mode::Auto {
            return self.view;
        }
        let Some(position) = position.filter(|p| p.fresh(now_ns)) else {
            return self.view;
        };
        // Re-rendering one retained GPS observation is not a confirmation.
        if self
            .last_received_ns
            .is_some_and(|t| position.received_ns <= t)
        {
            return self.view;
        }
        self.last_received_ns = Some(position.received_ns);
        let need_lookup = !self.view.valid
            || self.view.candidate_count > 0
            || self
                .last_lookup
                .is_none_or(|last| moved(last, position, self.config.movement_km));
        if !need_lookup {
            return self.view;
        }
        let zone = timezone::from_coordinates(position.latitude_e7, position.longitude_e7);
        if zone == self.view.zone {
            self.view.candidate = zone;
            self.view.candidate_count = 0;
        } else if zone == self.view.candidate {
            self.view.candidate_count = self.view.candidate_count.saturating_add(1);
        } else {
            self.view.candidate = zone;
            self.view.candidate_count = 1;
        }
        if !self.view.valid || self.view.candidate_count >= self.config.confirmations.max(1) {
            self.view.zone = zone;
            self.view.candidate_count = 0;
            self.view.valid = true;
        }
        self.last_lookup = Some(position);
        self.view.last_lookup_utc = utc;
        self.view.last_lookup_ns = Some(now_ns);
        self.view.source_gps = true;
        self.view
    }
}

fn moved(a: Position, b: Position, km: u16) -> bool {
    let dlat = b.latitude_e7 as i64 - a.latitude_e7 as i64;
    let mut dlon = b.longitude_e7 as i64 - a.longitude_e7 as i64;
    if dlon > 1_800_000_000 {
        dlon -= 3_600_000_000;
    } else if dlon < -1_800_000_000 {
        dlon += 3_600_000_000;
    }
    // 1 degree ~111 km; e7 units therefore require ~90090 units/km.
    // Longitude deliberately uses a conservative angular gate, as in C.
    let threshold = km as i64 * 90_090;
    (dlat * dlat + dlon * dlon) as i128 >= (threshold as i128) * (threshold as i128)
}
