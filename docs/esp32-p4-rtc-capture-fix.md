# ESP32-P4 RTC capture under load and GPS correction status — 0.8.1

This follows the 0.8.0 stress run, which recorded two RTC capture rejections and
fresh qualification while GPS/PPS and stratum-1 NTP remained locked.

## RTC change

The old PCNT callback treated interrupt-entry time as the counter-reset time and
rejected any read count above two. It also checked the unused half-second events,
so even an unused event could discard the frequency/epoch calibration.

The new callback uses interrupt priority 3 and timestamps only complete
32,768-cycle reports. The unused 16,384-cycle half event only advances parity.
The full report brackets a PCNT count read with the monotonic timer. For count
`n`, read bracket `[before, after]`, and cycle range `[30,000, 31,000] ns:

```
earliest reset = before - (n + 1) * 31,000 ns
latest reset   = after  - n * 30,000 ns
report time    = midpoint of that interval
uncertainty    = half interval width + 100 ns tick allowance
```

The cycle range encloses the permitted 995–1005 ms local 32,768-cycle report
period, with margin. The post-reset count removes bounded handler delay from
the reported timestamp. An accepted report still requires uncertainty <=100 us;
the acceptance limit is unchanged. For example, 128 cycles of IRQ delay (about
3.9 ms) can produce a timestamp bound below 100 us instead of a false rejection.
The bound grows with count/read delay, so unprovable timestamps still fail closed.

Read failure, excessive uncertainty, and queue overflow have distinct counters.
Sequence gaps, invalid report periods, I2C/OSF faults, signal loss and stale task
processing still discard qualification. This change adds no SQW dependency,
per-edge GPIO interrupt, dynamic allocation in the handler, or flash logging.
The actual callback remains IRAM-resident with inline reconstruction arithmetic.

New health/dashboard diagnostics:

- `rtc_counter_read_errors`
- `rtc_counter_bound_rejections`
- `rtc_counter_queue_overflows`
- `rtc_counter_max_lag_cycles`
- `rtc_counter_compensated_reports` (accepted reports with count >2)
- `rtc_counter_irq_priority` (3)

The legacy `rtc_32k_queue_drops` remains the aggregate capture/queue rejection
count for compatibility. The new fields separate its causes.

## GPS quantization: what can and cannot be fixed on the P4

The receiver's TIM-TP message currently reports flags 27 (`0x1b`), including
`qErrInvalid=1`, with qErr=0. The
[manufacturer's SPG 6.00 interface specification](https://content.u-blox.com/sites/default/files/documents/u-blox-F10-SPG-6.00_InterfaceDescription_UBX-23002975.pdf)
defines that flag as an invalid quantization error. It is receiver-provided
message data, not a writable configuration key. The
[NEO-F10N integration manual](https://content.u-blox.com/sites/default/files/documents/NEO-F10N_IntegrationManual_UBXDOC-963802114-12193.pdf)
recommends 1 Hz measurements and pulses for TIM-TP, which this firmware already
configures. UTC pulse alignment and UART TIM-TP output are already enabled.
No documented setting was found to make the receiver provide valid qErr.

The P4 cannot reconstruct the missing per-pulse GPS quantization measurement or
safely mark it valid. No GPS firmware update or unsupported receiver command is
attempted, and this update does **not** claim to enable correction on this module.
The normal GPS-disciplined clock and its bounded frequency learner continue.

What is fixed is reporting and classification: the dashboard explicitly says
"Receiver reports correction unavailable", and health reports
`pps_qerr_state: "RECEIVER_INVALID"`. Such messages increment
`pps_qerr_unavailable`, not rejected corrections or rejected GPS fixes. Other
states distinguish missing messages, non-UTC pulses, unlocked pulses, waiting
for a matched pulse, and an applied correction. Existing valid-correction guards
remain; all documented known UTC standards 1–8, including UTC(NPLI), are accepted.
Unknown standards and receiver-invalid corrections remain rejected/unavailable.

## Verification and build

Host tests compile C11 with `-Wall -Wextra -Werror` and run normal and
ASan/UBSan/float-cast-overflow configurations. Tests exercise the actual PCNT
callback, counts 0–199, cycle lengths 30–31 us, varying sub-cycle phase, count
read brackets, short/long delay, queue/read errors, counter wrap and unchanged
uncertainty limits. Every accepted reconstruction must enclose the known reset.
The unused half event must not access timer/count registers or reject calibration.

The RTC integration simulations now inject varying 0–128-cycle IRQ delay during
GNSS calibration and +/-10 ppm RTC holdover/recovery/expiry. Existing GPS lock,
monotonic UTC, NTP, OTA, dashboard/formatter, map, learner and adapter suites pass.
Both required Pico C builds and timezone/GPS-validation/UBX host checks pass.
Isolated real chronyd runs with `-x` so host time is never changed.

Timezone source checks: embedded/local IANA **2026f**, embedded/latest upstream
boundaries **2026f**. No regeneration. Rules **2020–2050**, **301 zones**,
**73,617 points**, **1,374 rings**, **6,721 transitions**, held in flash/XIP.
Timezone conversion remains presentation-only. Pico L76K text/BSS:
**1,152,852 / 68,912 bytes**; Pico UBX **1,121,776 / 77,000 bytes**.

Final application sizes, hashes and physical load-test results follow below.

ESP-IDF **6.0.1**, all four P4 receiver/silicon builds:

| Variant | Application flash image | Actual DRAM BSS |
|---|---:|---:|
| UBX rev3 | 1,330,832 bytes | 36,824 bytes |
| UBX rev1 | 1,329,440 bytes | 36,824 bytes |
| L76K rev3 | 1,330,848 bytes | 35,784 bytes |
| L76K rev1 | 1,329,456 bytes | 35,784 bytes |

Final UBX rev3 application SHA-256:
`581ef7e14ba21e6730ca2ca9e05d6b3c2fc710846d3d9fcd9b9e0a0d426ff192`.

## Physical verification — 2026-11-25 UTC

The final UBX rev3 image above was uploaded through authenticated Ethernet OTA
to `10.254.0.11`, confirmed version 0.8.1 in `ota_1`, and cleared pending-verify.
The final 12-minute run recorded **721 PPS snapshots**, **360 dashboard-load
snapshots**, no host request failures, and **zero** RTC capture/read/bound/queue
errors. GPS/PPS stayed LOCKED throughout. RTC qualified at uptime **348 seconds**
and never lost qualification during the remaining load test. The largest observed
full-report post-reset count was **2 cycles**; accepted >2-cycle compensation
was validated by fault-injected callback and holdover tests, not naturally exercised
in this physical run. Normal physical capture bounds were about **16.5 us**.

Real chronyd accepted interleaved stratum-1 GPS NTP; ordinary NTP UTC/origin/source
checks and dashboard/browser desktop/mobile checks passed. During a separate
verification, the test client accidentally closed 12 dashboard responses before
reading their bodies, producing 12 HTTP send errors. The client was corrected to
consume the full response; repeating 12 requests left the counter unchanged at
12. The load recorder consumes responses fully and had no failed requests.
No RTC, UART or MAC timestamp faults accompanied those deliberate test-client
aborts. These historical HTTP errors are retained rather than resetting counters.

The receiver continued to report `RECEIVER_INVALID`; `pps_qerr_unavailable`
increased normally while `pps_qerr_rejected` and applied-correction counts stayed
zero. This is a receiver correction-data limitation, not a claim that qErr has
been enabled. Physical GPS-loss holdover/recovery and failed-boot rollback remain
outside this verification. Raw data/manifests are under ignored `build/p4-081-*`.
