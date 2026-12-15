//! Bounded HTTP body handling for the broadcaster settings.
use embedded_io_async::Read;
use pico_time_core::http_request::{Decoder, Route};
pub async fn receive_client<R: Read>(
    reader: &mut R,
) -> Result<
    Option<(
        Route,
        heapless::Vec<u8, { crate::wwvb_settings::BODY_LIMIT }>,
    )>,
    R::Error,
> {
    let mut parser = Decoder::with_wwvb(true);
    let mut header = heapless::Vec::<u8, 1024>::new();
    let mut body = heapless::Vec::new();
    let mut chunk = [0; 256];
    loop {
        let n = reader.read(&mut chunk).await?;
        if n == 0 {
            return Ok(None);
        }
        for (index, &byte) in chunk[..n].iter().enumerate() {
            let _ = header.push(byte);
            let Some(route) = parser.feed(&[byte]) else {
                continue;
            };
            if route != Route::NotFound {
                return Ok(Some((route, body)));
            }
            let Ok(header) = core::str::from_utf8(&header) else {
                return Ok(Some((Route::BadRequest, body)));
            };
            let mut lines = header.split("\r\n");
            let first = lines.next().unwrap_or_default();
            if matches!(
                first,
                "GET /api/settings HTTP/1.1" | "GET /api/settings HTTP/1.0"
            ) {
                return Ok(Some((Route::ClientSettings, body)));
            }
            if !matches!(
                first,
                "POST /api/settings HTTP/1.1" | "POST /api/settings HTTP/1.0"
            ) {
                return Ok(Some((route, body)));
            }
            if !header.ends_with("\r\n\r\n") {
                return Ok(Some((Route::BadRequest, body)));
            }
            let mut length = None;
            let mut binary = false;
            for (name, value) in lines.filter_map(|line| line.split_once(':')) {
                let value = value.trim();
                if name.eq_ignore_ascii_case("transfer-encoding") {
                    return Ok(Some((Route::BadRequest, body)));
                }
                if name.eq_ignore_ascii_case("content-length") {
                    if length.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
                        return Ok(Some((Route::BadRequest, body)));
                    }
                    length = value.parse::<usize>().ok();
                    if length.is_none() {
                        return Ok(Some((Route::BadRequest, body)));
                    }
                }
                if name.eq_ignore_ascii_case("content-type") {
                    binary = value == "application/octet-stream";
                }
            }
            let Some(length) = length.filter(|len| binary && (1..=body.capacity()).contains(len))
            else {
                return Ok(Some((Route::BadRequest, body)));
            };
            let rest = &chunk[index + 1..n];
            body.extend_from_slice(&rest[..rest.len().min(length)])
                .unwrap();
            while body.len() < length {
                let want = length - body.len();
                let got = reader.read(&mut chunk[..want]).await?;
                if got == 0 {
                    return Ok(None);
                }
                body.extend_from_slice(&chunk[..got]).unwrap();
            }
            return Ok(Some((Route::SaveClientSettings, body)));
        }
    }
}
