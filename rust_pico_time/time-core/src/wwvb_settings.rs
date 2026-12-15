//! Broadcaster settings and their versioned EEPROM record.
use crate::timezone;
use core::{fmt::Write, net::Ipv4Addr};
use heapless::String;

pub const BODY_LIMIT: usize = 168;
pub const RECORD: usize = 192;

#[derive(Clone, PartialEq, Eq)]
pub struct Wifi {
    pub ssid: String<32>,
    pub password: String<64>,
    pub auth: &'static str,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Settings {
    pub wifi: Wifi,
    pub zone: u16,
    pub server: Ipv4Addr,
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
        let server: Ipv4Addr = fields.next()?.parse().ok()?;
        if fields.next().is_some()
            || ssid.is_empty()
            || ssid.chars().any(char::is_control)
            || password.chars().any(char::is_control)
            || server.is_unspecified()
            || server.is_multicast()
            || server.is_broadcast()
            || server.is_loopback()
            || server.octets()[0] == 0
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
            server,
        })
    }

    pub fn public(&self, out: &mut impl Write) -> core::fmt::Result {
        write!(
            out,
            "{}\n{}\n{}\n{}",
            self.wifi.ssid,
            self.wifi.auth,
            timezone::name(self.zone),
            self.server
        )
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
        "{}\n{}\n{}\n{}\n{}",
        value.wifi.ssid,
        value.wifi.auth,
        value.wifi.password,
        timezone::name(value.zone),
        value.server
    )
    .ok()?;
    bytes[..4].copy_from_slice(b"WWC1");
    bytes[4..8].copy_from_slice(&sequence.to_le_bytes());
    bytes[8] = body.len() as u8;
    bytes[9..9 + body.len()].copy_from_slice(body.as_bytes());
    let check = crc(&bytes[..RECORD - 4]);
    bytes[RECORD - 4..].copy_from_slice(&check.to_le_bytes());
    Some(bytes)
}

pub fn decode(bytes: &[u8; RECORD]) -> Option<(u32, Settings)> {
    if &bytes[..4] != b"WWC1"
        || usize::from(bytes[8]) > BODY_LIMIT
        || crc(&bytes[..RECORD - 4]) != u32::from_le_bytes(bytes[RECORD - 4..].try_into().ok()?)
    {
        return None;
    }
    Some((
        u32::from_le_bytes(bytes[4..8].try_into().ok()?),
        Settings::parse(&bytes[9..9 + usize::from(bytes[8])], None)?,
    ))
}
