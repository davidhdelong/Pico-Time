use pico_time_core::{
    http_request::{Decoder, Route},
    timezone,
    timing::Quality,
    wwvb::{encode_minute, Envelope, Schedule},
    NS,
};

#[test]
fn frame_contains_utc_bcd_markers_and_us_dst_flags() {
    let leap_day = encode_minute(1_709_250_420).unwrap();
    let ones = [1, 6, 7, 8, 12, 17, 18, 26, 27, 36, 38, 47, 51, 55];
    for (index, duration) in leap_day.into_iter().enumerate() {
        let expected = if index == 0 || index % 10 == 9 {
            8
        } else if ones.contains(&index) {
            5
        } else {
            2
        };
        assert_eq!(duration, expected, "second {index}");
    }
    for (utc, expected) in [
        (1_772_841_600, [2, 2]),
        (1_772_928_000, [5, 2]),
        (1_773_014_400, [5, 5]),
        (1_793_491_200, [2, 5]),
        (1_793_577_600, [2, 2]),
    ] {
        assert_eq!(encode_minute(utc).unwrap()[57..59], expected);
    }
    assert!(encode_minute(1_709_250_421).is_none());
}

#[test]
fn schedule_and_streamed_put_match_the_dashboard() {
    let schedule = Schedule {
        enabled: true,
        holdover: true,
        start: 1320,
        stop: 360,
    };
    let line = b"PUT /api/wwvb/1/22:00/06:00/1 HTTP/1.1\r\nHost: pico\r\n\r\n";
    let compact = b"PUT /api/wwvb/1/2200/0600/1 HTTP/1.1\r\nHost: pico\r\n\r\n";
    assert_eq!(Decoder::with_wwvb(true).feed(compact), Some(Route::Wwvb(schedule)));
    for size in 1..=line.len() {
        let mut decoder = Decoder::with_wwvb(true);
        let route = line.chunks(size).find_map(|c| decoder.feed(c));
        assert_eq!(route, Some(Route::Wwvb(schedule)));
    }
    for malformed in [
        b"PUT /api/wwvb/1/24:00/06:00 HTTP/1.1\r\n\r\n".as_slice(),
        b"PUT /api/wwvb/0/22:00/06:60 HTTP/1.1\r\n\r\n",
        b"PUT /api/wwvb/1/22:00/06:00/ HTTP/1.1\r\n\r\n",
        b"PUT /api/wwvb/1/22:00/06:00/2 HTTP/1.1\r\n\r\n",
    ] {
        assert_eq!(
            Decoder::with_wwvb(true).feed(malformed),
            Some(Route::BadRequest)
        );
    }
    assert_eq!(Decoder::new().feed(line), Some(Route::NotFound));
    for request in [
        b"PUT /api/wwvb/1/22:00/06:00 HTTP/1.1\r\n".as_slice(),
        b"PUT /api/wwvb/1/22:00/06:00/0 HTTP/1.1\r\n",
    ] {
        assert_eq!(
            Schedule::parse_request(request),
            Some(Schedule {
                holdover: false,
                ..schedule
            })
        );
    }
    let day = 1_772_928_000;
    assert!(schedule.allows(day + 22 * 3600, 0));
    assert!(schedule.allows(day + 6 * 3600 - 1, 0));
    assert!(!schedule.allows(day + 6 * 3600, 0));
    let local = Schedule {
        enabled: true,
        holdover: false,
        start: 120,
        stop: 240,
    };
    let chicago = timezone::id_from_name("America/Chicago").unwrap();
    assert!(!local.allows(day + 8 * 3600 - 1, chicago));
    assert!(local.allows(day + 8 * 3600, chicago));
    assert!(!local.allows(day + 9 * 3600, chicago));
}

#[test]
fn holdover_opt_in_only_allows_qualified_rtc_time() {
    let default = Schedule::default();
    let opted_in = Schedule {
        holdover: true,
        ..default
    };
    assert!(default.accepts_clock(Quality::Pps));
    assert!(!default.accepts_clock(Quality::RtcSqw));
    assert!(opted_in.accepts_clock(Quality::Pps));
    assert!(opted_in.accepts_clock(Quality::RtcSqw));
    for quality in [Quality::None, Quality::CoarseRtc, Quality::CoarseGps] {
        assert!(!opted_in.accepts_clock(quality));
    }
}

#[test]
fn loss_and_missed_samples_wait_for_the_next_whole_minute() {
    let mut envelope = Envelope::default();
    let start = 2_085_978_480;
    assert!(!envelope.carrier(Some(start * NS + 75_000_000)));
    assert!(!envelope.active());
    let next = start + 60;
    let frame = encode_minute(next).unwrap();
    for (second, duration) in frame.into_iter().enumerate() {
        for ms in (0..1000).step_by(10) {
            let utc = (next + second as i64) * NS + ms * 1_000_000;
            assert_eq!(envelope.carrier(Some(utc)), ms >= i64::from(duration) * 100);
        }
    }
    assert!(envelope.active());
    assert!(!envelope.carrier(None));
    assert!(!envelope.active());
    assert!(!envelope.carrier(Some((next + 61) * NS)));
    assert!(!envelope.active());
    assert!(!envelope.carrier(Some((next + 120) * NS)));
    assert!(envelope.active());
    assert!(!envelope.carrier(Some((next + 120) * NS + 60_000_000)));
    assert!(!envelope.active());
}
