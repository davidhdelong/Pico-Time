use pico_time_core::{
    network_time::{self, Anchor, Clock, Discipline, Model, Sample, Source},
    NS,
};

fn put_timestamp(packet: &mut [u8], offset: usize, utc: u64, fraction: u32) {
    packet[offset..offset + 4].copy_from_slice(&((utc + 2_208_988_800) as u32).to_be_bytes());
    packet[offset + 4..offset + 8].copy_from_slice(&fraction.to_be_bytes());
}

#[test]
fn accepts_matched_response_and_unfolds_the_ntp_era() {
    let cookie = [42; 8];
    assert_eq!(&network_time::request(cookie)[40..48], &cookie);
    for utc in [1_800_000_000, 2_100_000_000] {
        let mut packet = [0; 48];
        packet[0] = 0x24;
        packet[1] = 1;
        packet[24..32].copy_from_slice(&cookie);
        put_timestamp(&mut packet, 32, utc, 0);
        put_timestamp(&mut packet, 40, utc, 1 << 29);
        assert_eq!(
            network_time::reply(&packet, cookie, 225_000_000),
            Some((utc as i64 * NS + 175_000_000, 100_000_000))
        );
        assert_eq!(network_time::reply(&packet, [0; 8], 225_000_000), None);
        assert_eq!(network_time::reply(&packet, cookie, 100_000_000), None);
        assert_eq!(network_time::reply(&packet, cookie, 251_000_000), None);
        packet[1] = 0;
        assert_eq!(network_time::reply(&packet, cookie, 225_000_000), None);
        packet[1] = 1;
        packet[0] = 0xe4;
        assert_eq!(network_time::reply(&packet, cookie, 225_000_000), None);
    }
}

#[test]
fn only_a_fresh_verified_rtc_can_supply_holdover() {
    let mut clock = Clock::default();
    let at = 100 * NS as u64;
    let utc = 1_800_000_000 * NS;
    clock.rtc = Some(Anchor {
        mono_ns: at,
        utc_ns: utc,
    });
    assert!(matches!(clock.select(at), (Source::RtcOnly, Some(_))));
    clock.ntp = Some(Model::initial(Anchor {
        mono_ns: at - 70 * NS as u64,
        utc_ns: utc - 70 * NS,
    }));
    assert!(matches!(clock.select(at), (Source::RtcOnly, Some(_))));
    for seconds_ago in (0..3).rev() {
        clock.rtc_sqw.observe(Anchor {
            mono_ns: at - seconds_ago * NS as u64,
            utc_ns: utc - seconds_ago as i64 * NS,
        }, Some(utc - seconds_ago as i64 * NS));
        if seconds_ago > 0 {
            assert!(matches!(clock.select(at), (Source::RtcOnly, Some(_))));
        }
    }
    assert!(matches!(clock.select(at), (Source::Holdover, Some(_))));
    assert!(matches!(clock.select(at + 1_500_000_000), (Source::RtcOnly, Some(_))));
    assert!(matches!(
        clock.select(at + 3 * NS as u64),
        (Source::Unavailable, None)
    ));
    clock.rtc = Some(Anchor {
        mono_ns: at + 86_400 * NS as u64,
        utc_ns: utc + 86_400 * NS,
    });
    assert!(matches!(
        clock.select(at + 86_400 * NS as u64),
        (Source::RtcOnly, Some(_))
    ));
    clock.ntp = Some(Model::initial(Anchor {
        mono_ns: at,
        utc_ns: utc,
    }));
    assert!(matches!(
        clock.select(at + NS as u64),
        (Source::Ntp, Some(_))
    ));
}

fn sample(seconds: u64, offset: i64, delay_ns: u64) -> Sample {
    Sample {
        anchor: Anchor {
            mono_ns: seconds * NS as u64,
            utc_ns: (1_800_000_000 + seconds as i64) * NS + offset,
        },
        delay_ns,
    }
}

#[test]
fn learns_frequency_without_stepping_for_small_phase_errors() {
    let mut discipline = Discipline::default();
    let mut clock = Clock::default();
    for i in 0..20 {
        let seconds = 1 + 16 * i;
        let offset = seconds as i64 * 23_000;
        let observation = sample(seconds, offset, 2_000_000);
        let before = clock.ntp_at(observation.anchor.mono_ns);
        let model = discipline.observe(observation).unwrap();
        clock.ntp = Some(model);
        if let Some(before) = before {
            assert_eq!(clock.ntp_at(observation.anchor.mono_ns), Some(before));
        }
    }
    let model = clock.ntp.unwrap();
    assert!(model.rate_learned);
    assert_eq!(model.rate_ppb, 23_000);
    assert!(model.phase_ns.unsigned_abs() < 1_000);
    let late = sample(321, 30_000_000, 60_000_000);
    let checked = discipline.observe(late).unwrap();
    assert_eq!(checked.samples, model.samples);
    assert_eq!(checked.anchor.mono_ns, model.anchor.mono_ns);
    assert_eq!(checked.last_valid_ns, late.anchor.mono_ns);
    assert_eq!(checked.rate_ppb, model.rate_ppb);
    assert_eq!(discipline.rejected, 1);
}

#[test]
fn confirms_a_large_jump_and_reacquires_after_stale_samples() {
    let mut discipline = Discipline::default();
    discipline.observe(sample(1, 0, 1_000_000)).unwrap();
    assert!(discipline.observe(sample(17, NS, 1_000_000)).is_none());
    let reset = discipline
        .observe(sample(33, NS + 1_000_000, 1_000_000))
        .unwrap();
    assert_eq!(
        reset.anchor.utc_ns,
        sample(33, NS + 1_000_000, 0).anchor.utc_ns
    );
    assert_eq!(reset.samples, 1);
    let reacquired = discipline.observe(sample(100, 0, 60_000_000)).unwrap();
    assert_eq!(reacquired.samples, 1);
    assert!(!reacquired.rate_learned);
}

#[test]
fn delayed_consistent_replies_do_not_restart_the_fit_or_force_holdover() {
    let mut discipline = Discipline::default();
    let initial = discipline.observe(sample(1, 0, 3_000_000)).unwrap();
    let mut clock = Clock::default();
    for seconds in [17, 33, 49, 65] {
        clock.ntp = discipline.observe(sample(seconds, 5_000_000, 50_000_000));
        let model = clock.ntp.unwrap();
        assert_eq!(model.anchor.mono_ns, initial.anchor.mono_ns);
        assert_eq!(model.samples, 1);
        assert!(matches!(
            clock.select(seconds * NS as u64),
            (Source::Ntp, Some(_))
        ));
    }
    assert!(discipline.observe(sample(81, 2 * NS, 50_000_000)).is_none());
    assert!(matches!(
        clock.select(125 * NS as u64),
        (Source::Unavailable, None)
    ));
}


#[test]
fn clock32_requires_ntp_and_calendar_agreement_then_counts_through_outage() {
    use pico_time_core::network_time::RtcSqw;
    let mut clock = RtcSqw::new();
    let epoch = 1_800_000_000 * NS + 250_000_000;
    for second in 1..=3 {
        let mono = second * NS as u64;
        let utc = epoch + second as i64 * NS;
        clock.observe_32k(mono, Some(utc), Some(utc + 10_000_000));
        assert_eq!(clock.at(mono), (second == 3).then_some(utc));
    }
    let mono = 4 * NS as u64;
    let utc = epoch + 4 * NS;
    clock.observe_32k(mono, None, Some(utc));
    assert_eq!(clock.at(mono + 100), Some(utc + 100));
    assert_eq!(clock.at(mono + 1_500_000_000), None);
    clock.observe_32k(6 * NS as u64, None, Some(epoch + 6 * NS));
    assert_eq!(clock.at(6 * NS as u64), None);
}
