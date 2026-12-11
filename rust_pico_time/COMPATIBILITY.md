# C to Rust feature compatibility work

The target is the original Pico 2 W C appliance (`main.c`, `tm1637.c`,
`rtc_holdover.c`, `rtc_32k.c`, `ubx.c`, `timezone_lookup.c`), including both
L76K and UBX builds. This is a migration checklist, not a claim of parity.
Host checks alone do not establish electrical timing or hardware behavior.

| Feature / reference | Current Rust status | Evidence still required |
| --- | --- | --- |
| Onboard LED and TM1637 colon use captured PPS + UTC odd/even phase (`main.c:4900`, `tm1637_update`) | Implemented in 0.1.2 and visually confirmed; 0.2.3 additionally commits later UART epoch corrections only at a physical PPS edge and separates raw LED validity from the trusted NTP source | L76K diagnostics measured ~0.57 ms LED command and ~1.7 ms display completion; UBX electrical/visual test remains |
| Optional PPS trigger for an external indicator or instrument | PIO2 copies the receiver PPS to a free header pin when `PICO_PPS_TRIGGER_GPIO` is set. The assembled-program test exercises startup with PPS high and both edges using the default and remapped input pins. | Probe the output beside the receiver PPS and measure edge delay on physical hardware |
| Solid LED/colon in RTC fallback, off / 00:00 without trusted time (`update_led_mode_locked`, `tm1637_update`) | Implemented with C source distinctions: PPS phase, solid RTC including coarse calendar, coarse GPS off; host loss/recovery tests pass | Hardware GNSS-loss and SQW-loss tests |
| TM1637 ACK/error reporting and brightness (`tm1637.c`) | ACK checking/error counters restored; zero ACK errors in the L76K hardware test; 0.2.8 adds host-validated brightness 0–7 (default 7), and 0.2.18 adds display task/pin enable control | Hardware check of alternative brightness settings |
| PPS PIO counter reconstruction and DMA capture (`pps_capture.pio`, `main.c`) | 0.2.12 uses a DMA1 16-word PPS ring, guarded producer/consumer reads and a separate PIO wake-up slot; actual-instruction, allocation and register-plan tests pass | Ten-minute L76K monitor had zero DMA faults; electrical fault/overrun injection remains |
| Robust alpha-beta servo, jitter/outlier metrics and recovery (`pps_ab_*`, `ntp_uncertainty.*`, `gnss_recovery_*`) | 0.2.3 adds C accuracy-mode statistics, raw/trusted PPS separation, four-pulse recovery and retained-reference freshness to the C-matched alpha-beta port | Host outlier/quality/recovery and uncertainty integration tests pass; hardware drift/load comparison remains |
| L76K RMC/GGA quality gates, navigation statistics, learned UART latency (`gps_validation.h`, `main.c`) | 0.2.3 ports C bootstrap/EWMA UART-phase learning, residual windows, accuracy caps and reset policy; 30,000 phase helper updates match C; 0.2.6 adds GSA/GSV constellation/DOP state with 288 C-reference sentence comparisons | 0.2.5 IRQ ingress/load test has zero receive errors and rejected fixes over 599 s; physical input-fault/source-loss tests remain; the complete source-derived C health-key/type schema passes on the live L76K endpoint |
| UBX NAV-PVT, NAV-SAT, TIM-TP / configuration (`ubx.c`, `main.c`) | 0.2.2 adds full 1024-byte payload support, NAV-SAT per-constellation totals/used, raw NAV-PVT metadata and TIM-TP decoding; UART1 outputs enabled as in C; native parser/decoder C comparisons pass | UBX configuration, live receiver output and hardware UTC/position validity tests; original C does not apply TIM-TP quantization correction |
| RTC calendar/cache, robust SQW mapping and qualification (`rtc_holdover.c`, `main.c`) | 0.2.0 ports C median/MAD phase filter, 120 s drift regression, dual-polarity discovery, source selection, 24 h / 100 ms holdover limits and bounded continuity slew; host differential tests pass | 0.2.14 captures SQW time/polarity in the GPIO interrupt with bounded queue/fault handling; host clock-delay regressions pass. Hardware comparison, calendar writes and source-loss tests remain |
| RTC aging calibration and retained trim (`main.c` RTC aging functions) | C regression/uncertainty guards, bounded trim, verified writes/conversion are ported; 0.2.18 adds all seven aging build controls and configured status/metadata; unknown writes pause calibration | Host six-hour/trim boundary tests pass; long-duration hardware run and I2C failure tests remain |
| RTC 32 kHz measurement and qualification (`rtc_32k.c`) | 0.2.0 ports C block/sequence/outlier qualification and SI rate correction; native differential tests pass | Hardware frequency/timeout and qualified holdover integration |
| NTP source/quality policy, rate limiting, packet placement diagnostics (`main.c`, `ntp_uncertainty.*`) | 0.2.1 adds C source/quality headers, integer reference epochs, historical/expired-holdover budgets, rounded dispersion, 20/s quota and malformed counting; independent GPIO bounds fail closed; the C-matched placement/window/offset diagnostics are implemented and valid in the live 0.3.0 endpoint | 0.2.5 live UTC/load tests pass, but one PPS-edge health demotion exposed publication before the independent bound arrived; 0.2.6 gates publication on independent proof with fault/expiry/ordering regressions; hardware retest passed 340/340 GPS NTP replies, but follow-up monitoring reproduced RTC fallback; 0.2.7 fixes a GPIO level-check race, with 80 native tests passing; hardware confirmation pending |
| HTTP dashboard, full `/api/health`, `/index.html` (`http_*` in `main.c`) | Original C dashboard and all public keys/types ported; 0.2.17 adds bounded streaming headers, C size/routing behavior and quiet client EOF. Native actual-C comparisons and async reader tests pass | Live large-header, half-close, API and concurrent NTP checks on the new image; previous 0.2.13 page/load test passed 60/60 HTTP |
| Timezone AUTO / MANUAL / UTC, movement hysteresis and UTC/local display (`timezone_state_*`, `timezone_lookup.c`) | 0.2.8 adds shared AUTO/MANUAL/UTC policy, fresh-message movement confirmation, LOCAL/UTC display configuration and range/source metadata; native policy/configuration and UTC/NTP/indicator isolation tests pass | Hardware presentation tests; original C distance scale and stationary-candidate defects are corrected in Rust |
| Wi-Fi hostname, no power save, reconnect policy and watchdog (`network_core1`, CMake options) | 0.1.2 matches WPA2/AES, hostname ntp1, 30 s join timeout and 30–600 s backoff; 0.3.0 adds core separation and its hardware startup recovered from one timed-out join on the next attempt; the timing watchdog and network-heartbeat guard are active | Configuration/recovery tests and network soak |
| Core 0 timing / core 1 networking (`main.c`) | 0.3.0 separates core-0 timing/display/USB from core-1 Wi-Fi/NTP/HTTP/LED commands; owned three-buffer snapshots and network-only counter reports avoid shared mutable clock state; host handoff and stale-source tests pass | 0.3.0 L76K boot/IRQ operation and concurrent HTTP/NTP checks pass with no new PPS/DMA errors; physical UBX and longer stack/load soak tests remain |
| USB CDC / reset interface, optional debug configuration (Pico SDK setup) | 0.2.16 adds CDC, SDK reset requests, chip serial, WinUSB descriptors and optional bounded status logging (default off); actual builder/control simulation and all 65,536 SDK vendor values pass | Physical enumeration, reset execution and USB traffic load; no serial diagnostics or reset commands have been sent |
| Optional UDP health broadcast and CRC (`health_broadcast_*`) | 0.2.9 adds disabled-by-default full/compact C JSON, subnet broadcast, 1 s cadence, nonce, CRC and counters; native C format/CRC, overflow and scheduling tests pass; both receiver/configuration builds pass | Hardware packet reception, broadcast load/reconnect and independent verification of remaining diagnostic/state semantics |
| Optional WWVB AM output and dashboard schedule (C Pico) | Rust 0.3.1 adds optional hardware PWM on core 0, UTC frame encoding, and the same daily schedule controls on core 1. Defaults to GP20/GP21 and checks alternate pin pairs for conflicts with other signals. | Host checks cover frame format, DST, overnight windows, fragmented updates and loss of qualification. Recheck on both Pico variants and confirm reception with a radio clock. |
| Build pins and tuning (`CMakeLists.txt`) | Both protocol builds, original default wiring, configurable PPS/SQW/32 kHz/display pins and offline timezone tables. Rust 0.3.5 adds UART/I²C routing, receiver startup, servo gains, calendar sync and holdover controls, Wi-Fi auth and retry timing. | Electrical checks of alternate wiring and profiles. |
| Signed receiver epoch correction (`GPS_NMEA_TIME_OFFSET_SEC`) | One build-time setting applies to both RMC and NAV-PVT UTC labels before they reach the PPS clock, as in C. Default zero. | Live verification with a receiver profile that requires a correction |

The original firmware retains the DS3231 aging register across power cycles;
its learned software timing/filter history is RAM state. Do not add a software
persistence requirement based solely on the initial Rust README's limitations.

The CYW43 onboard LED is reached through the Wi-Fi chip's host interface. The
original C firmware also updates it in software after a captured hardware PPS.
Neither port can drive that physical LED directly with a Pico PIO output.
The compatibility requirement is event-driven UTC phase and source-state
behavior, with bus/scheduler delay measured explicitly, not zero electrical
latency. Timezone conversion is presentation-only and must not change phase.

UART timestamping now uses a dedicated UART0 IRQ in 0.2.4, with FIFO
mode disabled as in C. Each queued byte retains its interrupt timestamp and
stream generation. Hardware errors/overflow force an atomic queue purge before
parsing resumes. Frame age is checked against the preserved first-byte time;
a host integration test rejects a whole-second-old queued RMC. Electrical IRQ
latency, hardware fault/overflow behavior and startup still need verification.

0.2.13 UART startup now defers RX interrupts until module configuration and baud settling complete. Configuration discard/error flags are separate diagnostics; live errors are retained. Host startup/error tests pass; the latest L76K startup reported one early operational error, unchanged during the five-minute monitor and load tests. Further startup investigation remains. RTC SQW qualification intermittently drops in the 0.2.12 monitor, so holdover hardware validation remains open.

## API audit baseline (0.2.13, 2026-11-21)

A read-only comparison of the running C UBX `/api/health` and Rust L76K
0.2.13 endpoints identified 34 C keys absent from Rust. Both Rust variants
already expose UBX diagnostic fields, so the protocol difference does not
account for these missing common fields. This is a presence audit, not proof
that all shared fields have matching semantics. The dashboard consumes none of
these missing fields, but external clients may need them.

- `dispersion_age_ms`
- `dispersion_frequency_uncertainty_ppm`
- `fixq`
- `ntp_root_delay_us`
- `ntp_root_dispersion_ntp16_16`
- `pll_phase_error_ns`
- `pps_interval_ns`
- `pps_jitter_max_us`
- `pps_jitter_min_us`
- `pps_jitter_us`
- `rtc_32k_frequency_uncertainty_ppm`
- `rtc_32k_pico_period_ns`
- `rtc_32k_reject_count`
- `rtc_32k_reject_reason`
- `rtc_aging_ppm_per_lsb`
- `rtc_calendar_valid`
- `rtc_drift_us_per_day_x10`
- `rtc_frequency_source`
- `rtc_phase_error_ns`
- `rtc_phase_reject_count`
- `rtc_phase_sample_count`
- `rtc_pico_frequency_ratio`
- `rtc_reject_reason`
- `rtc_sqw_age_ms`
- `rtc_sqw_interval_ns`
- `rtc_sqw_phase_us`
- `rtc_sqw_rephase_count`
- `rtc_trust`
- `sntp_refid`
- `sntp_send_errors`
- `timezone_last_lookup_age_s`
- `timing_source_changes`
- `timing_state`
- `utc_slew_remaining_ns`

These need real state/units and integration checks, especially rejection reasons,
phase reject counters and RTC trust, rather than placeholder values. Raw evidence
is preserved in ignored `build/rust-pico-time/health-schema-audit.json`.

0.2.15 closes the 34-key presence gap above. Its native schema check derives
149 L76K / 163 UBX fields from the actual C format strings and verifies all keys
and JSON types. Unit and fault tests cover wire dispersion, monotonic lookup
age, precision validity, retained RTC rejects, holdover frequency reporting and
calendar regression. Runtime value semantics still need hardware comparison.
It also fixes physical SQW-presence tracking: rejected/opposite edges do not
refresh trusted UTC, but do prevent a false missing-signal timeout. 133 native
Rust / 20 Python tests and both ARM builds pass. 0.2.15 is not yet flashed.

0.2.16 restores USB CDC/reset/default identity and optional logging configuration.
141 native Rust / 21 Python tests and both ARM builds pass, with logging disabled.
A live 1615-byte HTTP request exposed a separate remaining transport mismatch:
Rust 0.2.13 resets requests above its 1024-byte header buffer, whereas C accepts
the same request under its 4096-byte streaming limit. This remains in 0.2.16;
streaming-header parity and regressions are next. The aggregate HTTP errors
already present before that probe have no established cause. See VALIDATION.md.

0.2.17 closes the HTTP streaming gap in software, with actual-C callback and
async-reader regressions. 151 native Rust / 21 Python tests and both builds pass.
The new host checker covers eleven protocol cases but its C reference network
run did not complete: UBX became unreachable over HTTP/NTP/ICMP. Cause unknown;
no firmware update/reset occurred. L76K remains on 0.2.13; new-image hardware
verification is still pending physical BOOTSEL.

0.2.18 ports display enable, HTTP enable/port, the NTP quota and all seven RTC
aging build controls. Source-default comparison and a compiled custom profile,
C aging-delta comparisons and configured health-field checks pass. Default
images keep all prior enable flags and six-hour aging policy unchanged.
156 native Rust / 25 Python tests and both ARM builds pass. Wiring, additional
tuning options and multicore isolation still require work; no new image is
hardware-verified until the L76K is physically placed in BOOTSEL and flashed.

## Core separation: 0.3.0 (L76K flashed; UBX cross-build only)

Timing state is exclusively owned by core 0. Core 1 receives immutable owned
copies and reports only its network counters. Both executors use explicit
core-ownership assertions. The three-buffer exchange transfers ownership with
atomic swaps; payload copies run without interrupt masking. Publication precedes
the LED wake, so the radio cannot consume the previous PPS phase on notification.
Core-1 radio PIO0/DMA0 interrupts are enabled there; core-0 PIO1 capture, GPIO
SQW, UART, RTC/I2C and USB retain their original owner. The GPIO wrapper forwards
other-core calls without touching core-0 SQW flags. Both stacks have guards.

Native tests exercise concurrent coherent 4 KiB transfers, superseded updates,
mailbox reuse, publication-before-wake, counter ownership, and a stalled timing
producer losing GPS precision/LED validity using actual Clock/NTP/indicator code.
These tests cannot prove physical IRQ routing or radio timing. The onboard LED
remains a CYW43 software command after hardware PPS, as in C. Device flash and
load/latency verification remain required.

0.3.0 L76K hardware verification (2026-11-22): confirmed serial
44E15817A454A436 and UF2 hash before copying in visible BOOTSEL. Health
reports core 0 timing / core 1 network, GNSS/PPS stratum 1, qualified RTC and
32 kHz. The user reconfirmed LED/colon alignment. Eleven HTTP protocol cases
passed with zero HTTP-error delta; concurrent 60/60 dashboard requests matched
the C HTML byte for byte and all 600 NTP replies were GPS stratum 1. Error and
source-change counters did not increase. SDK-compatible USB 2.1 CDC/data/reset
interfaces and chip serial enumerate, with logging off and no serial/reset
command sent. First Wi-Fi join timed out; retry succeeded. One startup UART
error remains; the operational count stayed constant. Source-loss, electrical
fault injection, long-duration drift/aging and physical UBX tests remain open.

The historical packet-placement limitation above is superseded for the normal
GPS/PPS path: actual C placement/error-budget comparisons are in
`time-core/tests/uncertainty_reference.rs`, and the current live endpoint reports
valid independent pin bounds, observation windows and reconstructed offsets.
The C dashboard uses those live fields. Physical calibration of this observation
against an external reference remains separate from code/API compatibility.

A later read-only C reference check on 2026-11-22 reached UBX 0.5.2 again,
with GPS stratum 1 and RTC/32 kHz qualified. Seven HTTP compatibility cases
passed, including the 4095/4096-byte header boundary. The half-closed health
request returned no response and later cases timed out; final health could not
be read. This is an incomplete C baseline, not a successful reference run or
proof that a particular request caused a firmware fault. No C image or device
reset was performed. Rust L76K had passed all eleven cases and remained reachable.
Evidence: `build/rust-pico-time/ubx-c-http-compatibility-baseline.json` and
`c-reference-post-http-check.json`.
