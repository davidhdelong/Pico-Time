#[path = "../../firmware/src/mailbox.rs"]
mod mailbox;
use mailbox::Mailbox;

#[test]
fn empty_consumed_and_superseded_values_are_distinct() {
    let mut channel = Mailbox::new();
    let (mut tx, mut rx) = channel.split();
    assert_eq!(rx.try_read(), None);
    assert!(tx.try_publish(1));
    assert!(tx.try_publish(2));
    assert!(tx.try_publish(3));
    assert_eq!(rx.try_read(), Some(3));
    assert_eq!(rx.try_read(), None);
    assert!(tx.try_publish(4));
    assert_eq!(rx.try_read(), Some(4));
}

#[test]
fn repeated_reuse_of_a_consumed_latest_slot_does_not_lose_the_new_value() {
    let mut channel = Mailbox::new();
    let (mut tx, mut rx) = channel.split();
    for n in 0..100_000u64 {
        assert!(tx.try_publish(n));
        assert_eq!(rx.try_read(), Some(n));
    }
}

#[derive(Clone, Copy)]
struct Frame {
    generation: u64,
    complement: u64,
    words: [u64; 512],
}
#[test]
fn concurrent_large_frames_are_coherent_monotonic_and_nonblocking() {
    const LAST: u64 = 100_000;
    let mut channel = Mailbox::new();
    let (mut tx, mut rx) = channel.split();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            for n in 1..=LAST {
                assert!(tx.try_publish(Frame {
                    generation: n,
                    complement: !n,
                    words: [n; 512]
                }));
                if n % 31 == 0 {
                    std::thread::yield_now();
                }
            }
        });
        let start = std::time::Instant::now();
        let mut last = 0;
        while last < LAST {
            if let Some(frame) = rx.try_read() {
                assert!(frame.generation > last);
                assert_eq!(frame.complement, !frame.generation);
                assert!(frame.words.iter().all(|&word| word == frame.generation));
                last = frame.generation;
            } else {
                std::thread::yield_now();
            }
            assert!(
                start.elapsed() < std::time::Duration::from_secs(15),
                "exchange stalled"
            );
        }
    });
}

#[test]
fn splitting_again_resets_all_buffer_ownership() {
    let mut channel = Mailbox::new();
    {
        let (mut tx, mut rx) = channel.split();
        tx.try_publish(5);
        assert_eq!(rx.try_read(), Some(5));
        tx.try_publish(6);
    }
    let (mut tx, mut rx) = channel.split();
    assert_eq!(rx.try_read(), None);
    tx.try_publish(7);
    assert_eq!(rx.try_read(), Some(7));
}
