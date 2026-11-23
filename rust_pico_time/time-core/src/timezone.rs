//! Presentation only: this module must never be used by the UTC clock or NTP.
#![allow(clippy::type_complexity)]
include!(concat!(env!("OUT_DIR"), "/timezone.rs"));

fn inside(x: i32, y: i32, r: &(u16, u16, u32, i32, i32, i32, i32, u8)) -> bool {
    if x < r.3 || x > r.4 || y < r.5 || y > r.6 {
        return false;
    }
    let p = &POINTS[r.2 as usize..r.2 as usize + r.1 as usize];
    let mut result = false;
    let mut b = p[p.len() - 1];
    for &a in p {
        if (a.1 > y) != (b.1 > y)
            && (b.0 - a.0) as i64 * (y - a.1) as i64 / (b.1 - a.1) as i64 + (a.0 as i64) < x as i64
        {
            result = !result;
        }
        b = a;
    }
    result
}

pub fn from_coordinates(lat: i32, lon: i32) -> u16 {
    if !(-900_000_000..=900_000_000).contains(&lat)
        || !(-1_800_000_000..=1_800_000_000).contains(&lon)
    {
        return 0;
    }
    for r in &RINGS {
        if r.7 == 0 && inside(lon / 100, lat / 100, r) {
            if RINGS
                .iter()
                .any(|h| h.0 == r.0 && h.7 != 0 && inside(lon / 100, lat / 100, h))
            {
                return 0;
            }
            return r.0;
        }
    }
    0
}

pub fn name(id: u16) -> &'static str {
    ZONES.iter().find(|z| z.0 == id).map_or("UTC", |z| z.3)
}

pub fn id_from_name(name: &str) -> Option<u16> {
    if name == "UTC" {
        Some(0)
    } else {
        ZONES.iter().find(|z| z.3 == name).map(|z| z.0)
    }
}

pub fn offset(id: u16, utc: i64) -> Option<(i32, bool)> {
    if id == 0 {
        return Some((0, false));
    }
    if !(1_577_836_800..2_556_144_000).contains(&utc) {
        return None;
    }
    let z = ZONES.iter().find(|z| z.0 == id)?;
    let t = &TRANSITIONS[z.1 as usize..z.1 as usize + z.2 as usize];
    let i = t.partition_point(|t| t.0 as i64 <= utc);
    if i == 0 {
        return None;
    }
    Some((t[i - 1].1, t[i - 1].2 != 0))
}
