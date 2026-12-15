use pico_time_core::http_request::{Decoder, Route, HEADER_LIMIT, LINE_CAPACITY};
use std::sync::Mutex;

#[test]
fn dashboard_negotiates_gzip_across_streamed_headers() {
    for (headers, expected) in [
        (
            "aCcEpT-eNcOdInG: br, GZip, deflate\r\n",
            Route::DashboardGzip,
        ),
        ("Accept-Encoding: gzip;q=0.125\r\n", Route::DashboardGzip),
        ("Accept-Encoding: gzip;q=1.000\r\n", Route::DashboardGzip),
        ("Accept-Encoding: gzip;q=0.000, *\r\n", Route::Dashboard),
        ("Accept-Encoding: x-gzip, br\r\n", Route::Dashboard),
        ("Accept-Encoding: gzip;q=1.001\r\n", Route::Dashboard),
        (
            "Accept-Encoding: gzip\r\nAccept-Encoding: gzip;q=0\r\n",
            Route::Dashboard,
        ),
        ("X-Accept-Encoding: gzip\r\n", Route::Dashboard),
    ] {
        let message = format!("GET / HTTP/1.1\r\n{headers}\r\n");
        for width in 1..=message.len() {
            let mut decoder = Decoder::new();
            assert_eq!(
                message
                    .as_bytes()
                    .chunks(width)
                    .find_map(|chunk| decoder.feed(chunk)),
                Some(expected),
                "headers={headers:?}, width={width}"
            );
        }
    }
    let mut decoder = Decoder::new();
    assert_eq!(
        decoder.feed(b"GET /api/health HTTP/1.1\r\nAccept-Encoding: gzip\r\n\r\n"),
        Some(Route::Health)
    );
}

static C_REFERENCE: Mutex<()> = Mutex::new(());
unsafe extern "C" {
    fn http_reference_reset();
    fn http_reference_feed(bytes: *const u8, size: u16) -> u8;
    fn http_reference_eof_errors() -> u32;
}
fn c_step(chunk: &[u8]) -> u8 {
    unsafe { http_reference_feed(chunk.as_ptr(), chunk.len().try_into().unwrap()) }
}
fn request(path: &str, padding: usize) -> Vec<u8> {
    format!("GET {path} HTTP/1.1\r\nHost: appliance\r\nX-Compatibility-Probe: {}\r\nConnection: close\r\n\r\n","a".repeat(padding)).into_bytes()
}
fn compare(message: &[u8], chunks: usize, expected: Route) {
    let _guard = C_REFERENCE.lock().unwrap();
    unsafe {
        http_reference_reset();
    }
    let mut rust = Decoder::new();
    let mut result = None;
    for chunk in message.chunks(chunks) {
        result = rust.feed(chunk);
        let c = c_step(chunk);
        assert_eq!(
            result.map_or(0, Route::code),
            c,
            "chunk={chunks}, input length={}",
            message.len()
        );
    }
    assert_eq!(result, Some(expected));
}

#[test]
fn browser_sized_headers_and_all_routes_match_actual_c_across_chunk_sizes() {
    for (path, route) in [
        ("/", Route::Dashboard),
        ("/index.html", Route::Dashboard),
        ("/api/health", Route::Health),
        ("/favicon.ico", Route::NotFound),
        ("/api/health?x=1", Route::NotFound),
    ] {
        for padding in [0, 128, 512, 1536, 3000] {
            let message = request(path, padding);
            for chunk in [1, 2, 3, 7, 16, 64, 127, 256, 1024, 4096] {
                compare(&message, chunk, route);
            }
        }
    }
    assert_eq!(request("/", 1536).len(), 1615); // exact hardware failure probe
}

#[test]
fn header_limit_and_line_limit_match_c_without_allocating_a_header_block() {
    let base = request("/", 0).len();
    for size in [
        HEADER_LIMIT as usize - 1,
        HEADER_LIMIT as usize,
        HEADER_LIMIT as usize + 1,
        8192,
    ] {
        let message = request("/", size - base);
        for chunk in [1, 3, 127, 256, 1024, 8192] {
            compare(
                &message,
                chunk,
                if size < HEADER_LIMIT as usize {
                    Route::Dashboard
                } else {
                    Route::BadRequest
                },
            );
        }
    }
    for line in [LINE_CAPACITY - 1, LINE_CAPACITY, LINE_CAPACITY + 1] {
        let mut message = b"GET / ".to_vec();
        message.extend(vec![b'X'; line - 8]);
        message.extend_from_slice(b"\r\n\r\n");
        for chunk in [1, 2, 160, 4096] {
            compare(
                &message,
                chunk,
                if line <= LINE_CAPACITY {
                    Route::Dashboard
                } else {
                    Route::BadRequest
                },
            );
        }
    }
    assert!(core::mem::size_of::<Decoder>() <= 192);
}

#[test]
fn every_split_of_header_terminator_and_first_line_matches_c() {
    let message = request("/api/health", 1536);
    let _guard = C_REFERENCE.lock().unwrap();
    for split in 0..=message.len() {
        unsafe {
            http_reference_reset();
        }
        let mut rust = Decoder::new();
        for part in [&message[..split], &message[split..]] {
            let result = rust.feed(part);
            let c = c_step(part);
            assert_eq!(result.map_or(0, Route::code), c, "split={split}");
        }
        assert_eq!(rust.feed(&[]), Some(Route::Health));
    }
}

#[test]
fn trailing_body_pipeline_and_repeat_feeds_never_start_another_request() {
    let mut message = request("/", 0);
    message.extend(request("/api/health", 8000));
    for chunk in [1, 16, 256, 8192] {
        compare(&message, chunk, Route::Dashboard);
    }
    let mut decoder = Decoder::new();
    assert_eq!(
        decoder.feed(b"GET /\0 HTTP/1.1\r\n\r\n"),
        Some(Route::BadRequest)
    );
    assert_eq!(decoder.feed(&request("/", 0)), Some(Route::BadRequest));
}

#[test]
fn eof_before_complete_headers_is_not_a_completed_request_or_a_c_error() {
    let _guard = C_REFERENCE.lock().unwrap();
    for message in [
        b"".as_slice(),
        b"GET / HTTP/1.1\r\n",
        b"GET /api/health HTTP/1.1\r\nX: incomplete",
    ] {
        unsafe {
            http_reference_reset();
        }
        let mut rust = Decoder::new();
        assert_eq!(rust.feed(message), None);
        assert_eq!(c_step(message), 0);
        assert_eq!(unsafe { http_reference_eof_errors() }, 0);
    }
}

#[test]
fn l76k_settings_routes_decode_only_supported_values() {
    for (path, expected) in [
        ("/api/rtc-type/0", Route::RtcType(0)),
        ("/api/rtc-type/1", Route::RtcType(1)),
        ("/api/rtc-type/2", Route::RtcType(2)),
        ("/api/rtc-type/3", Route::BadRequest),
        ("/api/l76k-settings/reset", Route::ResetL76kSettings),
    ] {
        let request = format!("PUT {path} HTTP/1.1\r\nHost: pico\r\n\r\n");
        let mut decoder = Decoder::new();
        for byte in &request.as_bytes()[..request.len() - 1] {
            assert_eq!(decoder.feed(&[*byte]), None);
        }
        assert_eq!(decoder.feed(&request.as_bytes()[request.len() - 1..]), Some(expected));
    }
}
