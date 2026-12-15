#[path = "../../firmware/src/http_request.rs"]
mod receive;
use embedded_io_async::{Error, ErrorKind, ErrorType, Read};
use pico_time_core::http_request::Route;
use std::{
    collections::VecDeque,
    future::{pending, Future},
    pin::pin,
    task::{Context, Poll, Waker},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Failure;
impl core::fmt::Display for Failure {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("connection reset")
    }
}
impl std::error::Error for Failure {}
impl Error for Failure {
    fn kind(&self) -> ErrorKind {
        ErrorKind::ConnectionReset
    }
}
struct Reader {
    pieces: VecDeque<Result<Vec<u8>, Failure>>,
    calls: usize,
    wait: bool,
    allow_short_buffer: bool,
}
impl ErrorType for Reader {
    type Error = Failure;
}
impl Read for Reader {
    async fn read(&mut self, buffer: &mut [u8]) -> Result<usize, Failure> {
        self.calls += 1;
        assert!(buffer.len() == 256 || (self.allow_short_buffer && buffer.len() < 256)); // full header block is never buffered
        if self.wait {
            return pending().await;
        }
        match self.pieces.pop_front() {
            None => Ok(0),
            Some(Err(error)) => Err(error),
            Some(Ok(mut bytes)) => {
                let n = bytes.len().min(buffer.len());
                buffer[..n].copy_from_slice(&bytes[..n]);
                bytes.drain(..n);
                if !bytes.is_empty() {
                    self.pieces.push_front(Ok(bytes));
                }
                Ok(n)
            }
        }
    }
}
fn ready<F: Future>(future: F) -> F::Output {
    let mut cx = Context::from_waker(Waker::noop());
    match pin!(future).poll(&mut cx) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpectedly pending fixture"),
    }
}
fn reader(pieces: Vec<Result<Vec<u8>, Failure>>) -> Reader {
    Reader {
        pieces: pieces.into(),
        calls: 0,
        wait: false,
        allow_short_buffer: false,
    }
}

#[test]
fn actual_async_reader_accepts_hardware_failure_probe_and_stops_at_headers() {
    let request=format!("GET / HTTP/1.1\r\nHost: appliance\r\nX-Compatibility-Probe: {}\r\nConnection: close\r\n\r\n","a".repeat(1536));
    assert_eq!(request.len(), 1615);
    let mut input = reader(vec![Ok(request.into_bytes()), Err(Failure)]);
    assert_eq!(
        ready(receive::receive(&mut input, false)),
        Ok(Some(Route::Dashboard))
    );
    assert_eq!(input.calls, 7);
    assert_eq!(input.pieces.len(), 1); // never read after complete request
}

#[test]
fn network_fragments_split_across_crlf_and_route_are_reassembled_without_a_big_buffer() {
    let request = b"GET /api/health HTTP/1.1\r\nHost: appliance\r\n\r\n";
    for split in 1..request.len() {
        let mut input = reader(vec![
            Ok(request[..split].to_vec()),
            Ok(request[split..].to_vec()),
        ]);
        assert_eq!(
            ready(receive::receive(&mut input, false)),
            Ok(Some(Route::Health)),
            "split {split}"
        );
        assert_eq!(input.calls, 2);
    }
}

#[test]
fn empty_and_partial_eof_are_quiet_but_transport_failures_are_preserved() {
    for pieces in [vec![], vec![Ok(b"GET / HTTP/1.1\r\n".to_vec())]] {
        let mut input = reader(pieces);
        assert_eq!(ready(receive::receive(&mut input, false)), Ok(None));
    }
    let mut input = reader(vec![Ok(b"GET / HTTP/1.1\r\n".to_vec()), Err(Failure)]);
    assert_eq!(ready(receive::receive(&mut input, false)), Err(Failure));
}

#[test]
fn oversized_headers_return_a_bad_request_route_instead_of_reading_until_eof() {
    let mut request = b"GET / HTTP/1.1\r\nX: ".to_vec();
    request.extend(vec![b'a'; 8000]);
    let mut input = reader(vec![Ok(request)]);
    assert_eq!(
        ready(receive::receive(&mut input, false)),
        Ok(Some(Route::BadRequest))
    );
    assert_eq!(input.calls, 16);
}

#[test]
fn stalled_read_yields_and_can_be_cancelled_by_the_callers_absolute_deadline() {
    let mut input = reader(vec![]);
    input.wait = true;
    {
        let mut cx = Context::from_waker(Waker::noop());
        let mut future = pin!(receive::receive(&mut input, false));
        assert!(matches!(future.as_mut().poll(&mut cx), Poll::Pending));
    }
    assert_eq!(input.calls, 1);
    input.wait = false;
    input
        .pieces
        .push_back(Ok(b"GET / HTTP/1.1\r\n\r\n".to_vec()));
    assert_eq!(
        ready(receive::receive(&mut input, false)),
        Ok(Some(Route::Dashboard))
    );
}

mod wwvb_settings {
    pub use pico_time_core::wwvb_settings::BODY_LIMIT;
}

#[path = "../../firmware/src/wwvb_http.rs"]
mod wwvb_http;

#[test]
fn broadcaster_settings_accept_split_body_and_reject_untrusted_content_types() {
    let body = b"Test\nOPEN\n\nUTC\n10.251.0.11";
    let header = format!("POST /api/settings HTTP/1.1\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n", body.len());
    let mut first = header.into_bytes();
    first.extend_from_slice(&body[..3]);
    let mut input = reader(vec![Ok(first), Ok(body[3..].to_vec())]);
    input.allow_short_buffer = true;
    let (route, received) = ready(wwvb_http::receive_client(&mut input)).unwrap().unwrap();
    assert_eq!(route, Route::SaveClientSettings);
    assert_eq!(&received[..], body);
    for headers in [
        "Content-Type: text/plain\r\nContent-Length: 1",
        "Content-Type: application/octet-stream\r\nContent-Length: 1\r\nContent-Length: 1",
        "Content-Type: application/octet-stream\r\nContent-Length: 1\r\nTransfer-Encoding: chunked",
    ] {
        let message = format!("POST /api/settings HTTP/1.1\r\n{headers}\r\n\r\na");
        let mut input = reader(vec![Ok(message.into_bytes())]);
        let (route, _) = ready(wwvb_http::receive_client(&mut input)).unwrap().unwrap();
        assert_eq!(route, Route::BadRequest);
    }
}
