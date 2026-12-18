//! Broadcaster settings and their versioned EEPROM record.
use crate::timezone;
use core::{fmt::Write, net::Ipv4Addr};
use heapless::String;

pub const BODY_LIMIT: usize = 216;
const RTC_OFFSET: usize = SERVER_OFFSET - 1;
pub const MAX_SERVERS: usize = 3;
const SERVER_OFFSET: usize = RECORD - 4 - MAX_SERVERS * 4;
pub type Servers = heapless::Vec<Ipv4Addr, MAX_SERVERS>;
pub const RECORD: usize = 192;

#[derive(Clone, PartialEq, Eq)]
pub struct Wifi {
    pub ssid: String<32>,
    pub password: String<64>,
    pub auth: &'static str,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RtcInput {
    #[default]
    Sqw,
    Clock32k,
}

impl RtcInput {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sqw => "sqw",
            Self::Clock32k => "32k",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Settings {
    pub wifi: Wifi,
    pub zone: u16,
    pub servers: Servers,
    pub rtc_input: RtcInput,
}

impl Settings {
    pub fn parse(bytes: &[u8], existing: Option<&Self>) -> Option<Self> {
        let mut fields = core::str::from_utf8(bytes).ok()?.split('\n');
        let ssid = fields.next()?;
        let auth = match fields.next()? {
            "OPEN" => "OPEN",
            "WPA2_AES" => "WPA2_AES",
            "WPA3" => "WPA3",
            "WPA2_WPA3" => "WPA2_WPA3",
            _ => return None,
        };
        let entered = fields.next()?;
        let password = if entered.is_empty() && auth != "OPEN" {
            let old = existing.filter(|s| s.wifi.ssid.as_str() == ssid && s.wifi.auth == auth)?;
            old.wifi.password.as_str()
        } else {
            entered
        };
        let zone = timezone::id_from_name(fields.next()?)?;
        let mut servers = Servers::new();
        for entry in fields.next()?.split(',') {
            let server: Ipv4Addr = entry.trim().parse().ok()?;
            if server.is_unspecified()
                || server.is_multicast()
                || server.is_broadcast()
                || server.is_loopback()
                || server.octets()[0] == 0
                || servers.contains(&server)
            {
                return None;
            }
            servers.push(server).ok()?;
        }
        let rtc_input = match fields.next() {
            Some("sqw") => RtcInput::Sqw,
            Some("32k") => RtcInput::Clock32k,
            None => existing.map_or_else(RtcInput::default, |settings| settings.rtc_input),
            _ => return None,
        };
        if fields.next().is_some()
            || ssid.is_empty()
            || ssid.chars().any(char::is_control)
            || password.chars().any(char::is_control)
            || if auth == "OPEN" {
                !password.is_empty()
            } else {
                !(8..=63).contains(&password.len())
            }
        {
            return None;
        }
        Some(Self {
            wifi: Wifi {
                ssid: String::try_from(ssid).ok()?,
                password: String::try_from(password).ok()?,
                auth,
            },
            zone,
            servers,
            rtc_input,
        })
    }

    pub fn public(&self, out: &mut impl Write) -> core::fmt::Result {
        write!(
            out,
            "{}\n{}\n{}\n",
            self.wifi.ssid,
            self.wifi.auth,
            timezone::name(self.zone)
        )?;
        for (index, server) in self.servers.iter().enumerate() {
            if index != 0 {
                out.write_char(',')?;
            }
            write!(out, "{server}")?;
        }
        write!(out, "\n{}", self.rtc_input.name())
    }
}

fn crc(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}

pub fn encode(sequence: u32, value: &Settings) -> Option<[u8; RECORD]> {
    let mut bytes = [0; RECORD];
    let mut body = String::<BODY_LIMIT>::new();
    write!(
        body,
        "{}\n{}\n{}\n{}\n",
        value.wifi.ssid,
        value.wifi.auth,
        value.wifi.password,
        timezone::name(value.zone)
    )
    .ok()?;
    if body.len() > RTC_OFFSET - 9 || value.servers.is_empty() {
        return None;
    }
    bytes[..4].copy_from_slice(b"WWC3");
    bytes[RTC_OFFSET] = u8::from(value.rtc_input == RtcInput::Clock32k);
    bytes[4..8].copy_from_slice(&sequence.to_le_bytes());
    bytes[8] = body.len() as u8;
    bytes[9..9 + body.len()].copy_from_slice(body.as_bytes());
    for (entry, server) in bytes[SERVER_OFFSET..RECORD - 4]
        .chunks_exact_mut(4)
        .zip(&value.servers)
    {
        entry.copy_from_slice(&server.octets());
    }
    let check = crc(&bytes[..RECORD - 4]);
    bytes[RECORD - 4..].copy_from_slice(&check.to_le_bytes());
    Some(bytes)
}

pub fn decode(bytes: &[u8; RECORD]) -> Option<(u32, Settings)> {
    if crc(&bytes[..RECORD - 4]) != u32::from_le_bytes(bytes[RECORD - 4..].try_into().ok()?) {
        return None;
    }
    let end = 9 + usize::from(bytes[8]);
    let settings = match &bytes[..4] {
        b"WWC1" if end <= RECORD - 4 => Settings::parse(&bytes[9..end], None)?,
        b"WWC2" | b"WWC3" if end <= SERVER_OFFSET => {
            let mut body =
                String::<BODY_LIMIT>::try_from(core::str::from_utf8(&bytes[9..end]).ok()?).ok()?;
            for (index, entry) in bytes[SERVER_OFFSET..RECORD - 4]
                .chunks_exact(4)
                .take_while(|entry| *entry != [0; 4])
                .enumerate()
            {
                if index != 0 {
                    body.write_char(',').ok()?;
                }
                let address = Ipv4Addr::from(<[u8; 4]>::try_from(entry).ok()?);
                write!(body, "{address}").ok()?;
            }
            let mut settings = Settings::parse(body.as_bytes(), None)?;
            if &bytes[..4] == b"WWC3" {
                settings.rtc_input = match bytes[RTC_OFFSET] {
                    0 if end <= RTC_OFFSET => RtcInput::Sqw,
                    1 if end <= RTC_OFFSET => RtcInput::Clock32k,
                    _ => return None,
                };
            }
            settings
        }
        _ => return None,
    };
    Some((u32::from_le_bytes(bytes[4..8].try_into().ok()?), settings))
}
