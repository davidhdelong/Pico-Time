//! Shared with native transport tests. The caller supplies one absolute timeout.
use embedded_io_async::Read;
use pico_time_core::http_request::{Decoder, Route};

pub async fn receive<R: Read>(reader: &mut R) -> Result<Option<Route>, R::Error> {
    let mut parser = Decoder::new();
    let mut chunk = [0; 256];
    loop {
        let n = reader.read(&mut chunk).await?;
        if n == 0 {
            return Ok(None);
        } // C closes an unfinished request quietly.
        if let Some(route) = parser.feed(&chunk[..n]) {
            return Ok(Some(route));
        }
    }
}
