# Rust Pico 2 W build validation — 2026-11-21

## 0.3.8 PPS recovery and GNSS selection build

Both receiver variants passed the full Rust host suite (200 tests), 33 build
configuration checks, the dashboard DOM and save-flow checks, and ELF/UF2,
GPIO IRQ and RAM bounds checks. The deprecated Pico C variants and their
timezone, GPS validation and UBX host tests also built and passed. The P4
C regression is linked into the Rust host test directly for comparison.

The GNSS regression tests compare served UTC, uncertainty, oscillator
period and stratum with the P4 fit monitor enabled and disabled. They also
exercise RTC stratum 2 during a receiver change, reacquisition of GPS PPS
stratum 1, and UART messages rejected by PPS pairing until a shifted delay
can relearn. Constellation tests check L76K mode encoding, F10N RAM-only
configuration and UTC grid, UBX ACK/NAK framing, HTTP validation and EEPROM
readback with interrupted writes. Actual receiver behavior after changing
constellations and rebooting remains a hardware check for these images.

The GP18/WWVB images use 1,236,288 flash bytes (L76K) and 1,214,880
flash bytes (UBX), with 308,892 BSS bytes each. IANA and boundaries were both
2026f, with 2020–2050 data (301 zones, 73,617 points, 1,374 rings and 6,721
transitions). The timezone audit found lookups in position policy, local
display/dashboard and WWVB presentation. PPS capture, NTP, RTC and the servo
use UTC. Neither 0.3.8 image was flashed in this build handoff.

## L76K PPS trigger and reference settings, 2026-12-10

The L76K Pico (BOOTSEL serial `44E15817A454A436`) booted the WWVB build with
`PICO_PPS_TRIGGER_GPIO=18`. The flashed UF2 SHA-256 was
`33a014e8a3a3beef600659c0a61cf3ae11879b2c9b4b42a48958545f98d7e944`.
The firmware reported GP18, L76K, GPS PPS lock by the first sample at
14 seconds, and timezone America/Chicago with IANA and boundaries 2026f.
Six dashboard requests to both URLs and 10 NTP probes passed. NTP reported
GPS stratum 1. HTTP and TM1637 error counters stayed at zero.

The onboard LED command matched UTC parity on 12 distinct PPS seconds.
Median firmware-reported latency from PPS was 1,987 µs to LED command
completion and 3,235 µs to display transfer completion. Those timestamps
describe software completion. The GP18 output still needs an external
electrical timing measurement. The EEPROM restored WWVB holdover enabled
with the transmitter disabled.

All 188 Rust host tests and 33 Python checks passed. Standard, WWVB and
GP18/WWVB builds passed for L76K and UBX. Host tests cover the generated PIO
instructions, pin conflicts, both pulse edges, configurable reference
expiry, and the contiguous GNSS recovery threshold. UBX was cross-built.

## L76K 0.3.2 HTTP update, 2026-11-29

The L76K was identified in BOOTSEL by serial `44E15817A454A436`.
The WWVB-enabled image matched SHA-256
`945810e354a9be40baa97d687160ee9316dce1bde4362e31e7a064422053e00a`.
The release build used LTO, size optimization, and a single codegen unit.
The appliance joined Wi-Fi on its first attempt and reported GPS/PPS lock
and stratum 1 by 26 seconds uptime. It selected America/Chicago with IANA
and boundaries 2026f and reported a fresh 32 kHz input.

Both dashboard URLs served 5,517 gzip bytes and decompressed to the 15,178-byte
plain dashboard. A request with `gzip;q=0` received the plain page. Twenty
parallel rounds served 20/20 requests for each of plain HTML, gzip HTML and
health JSON, plus 20/20 correctly timestamped GPS stratum-1 NTP replies.
Plain HTML, gzip HTML and health median latencies were 77.8, 42.3 and
63.5 ms. One gzip response took 1.08 seconds. These timings describe the
local Wi-Fi test. Three request-read timeouts were present at the start of
the paired rounds. All HTTP and NTP error counters held steady during them.
All eleven HTTP compatibility cases passed with zero new HTTP errors.
The ignored build directory contains `l76k-032-http-live.json` and
`l76k-032-http-compat.json`.

## L76K 0.3.1 WWVB build and hardware test, 2026-11-29

The visible RP2350 BOOTSEL volume matched L76K serial `44E15817A454A436`.
The installed WWVB image used default GPIO assignments and matched manifest
SHA-256 `c336a9660381d971e2a215c0280b162ad0147c2a0d68ddbd2f91fd061314a357`.
The appliance reported `0.3.1-rust-test` at `10.254.0.10`.

The first startup received GPS serial data with zero satellites and no PPS.
After USB re-enumerated, Wi-Fi joined on the second attempt and the device was
GPS/PPS stratum 1 by 65 seconds uptime. GPS selected America/Chicago using
IANA and boundaries 2026f. SQW qualified by 152 seconds. At 320 seconds, the
32 kHz input on GP22 qualified with four accepted blocks, zero rejections,
and a measured 32768.003413 Hz. One PPS capture gap and one UART error were
already counted at lock and did not recur during the monitored run.

The user confirmed the LED and TM1637 colon blinked together and aligned with
the other appliance. The observed LED command agreed with UTC parity on all
47 sampled PPS epochs. After 32 kHz qualification, health reported 1.80 ms
from PPS to the LED command and 2.98 ms to display completion. The timing
statistics measure firmware events. The alignment check was visual.

All eleven HTTP compatibility cases passed without raising the error counter.
Both dashboard URLs matched the C WWVB dashboard byte for byte. Schedule
updates, input validation, and the enabled outside-window state worked.
The original disabled schedule was restored. RF reception was not exercised.

An initial mixed load run recorded two dashboard connection resets and seven
new HTTP errors while the clock remained locked. A second test matched NTP
replies by originate timestamp. It received 30/30 GPS stratum-1 replies at
1 Hz, and 594/600 at 10 Hz alongside 60/60 successful dashboard requests.
The repeat added zero HTTP, NTP send, PPS capture, DMA, UART, or display
errors. The appliance counted 601 NTP responses queued during the second
mixed run. The reason six probes had no matching client reply is unresolved.
The diagnostic captures are stored under ignored `build/rust-pico-time/`
as `l76k-031-http.json`, `l76k-031-live.json`, and `l76k-031-network.json`.

Both receiver builds passed host and image checks. The physical UBX test and
L76K GPS-loss transition to qualified RTC holdover remain open.

## Previous L76K deployment: 0.3.0 (UBX cross-build only)

Core 0 now owns GNSS/PPS capture, UTC discipline, RTC, display, USB and the
watchdog. Core 1 owns radio/stack, NTP, HTTP, broadcast and LED commands. A
three-buffer single-producer/single-consumer exchange transfers owned timing
snapshots and separate network-counter reports. No full-State copy masks IRQs.
Publication occurs before the LED wake. Thread-only mutable state is private to
its owner core; both entry paths assert ownership. Core-0 DMA0 IRQ is disabled;
radio DMA0/PIO0 initialization enables the corresponding IRQs on core 1. GPIO
capture remains on core 0; the wrapper forwards other-core calls without
masking or acknowledging core-0 SQW flags. Both core stacks install guards;
core 1 has a static 32 KiB stack included in BSS below.

**163 native Rust tests and 25 Python tests pass.** New tests exercise coherent,
monotonic concurrent 4 KiB frames, superseded/consumed messages, repeated and
resplit buffer reuse, publication-before-LED-wake, network-counter ownership,
and stale snapshot precision/LED demotion with actual Clock and NTP code.
Formatting and native/both ARM Clippy with warnings denied pass. Both Rust
release builds pass UF2/ELF byte, GPIO vector/forwarding and RAM-bound checks.
All three required C host suites pass with `-Wall -Wextra -Werror`; both C
firmware builds pass. The upstream proc-macro-error2 future-compatibility notice
remains. No serial diagnostics or host reset command was used.

Before compiling, upstream boundary 2026f and host IANA 2026e matched embedded
boundary 2026f / IANA 2026e. Data is unchanged: 2020–2050, 301 zones, 73,617
points, 1,374 rings, 6,723 transitions. Tables remain in flash. Timezone call
sites remain presentation/position-policy only; PPS, NTP, RTC, holdover and
UTC discipline do not perform timezone conversion. No runtime download/TLS.

| Variant | text bytes | data bytes | BSS bytes | Verified ELF flash bytes |
| --- | ---: | ---: | ---: | ---: |
| L76K | 1,172,772 | 10,800 | 251,132 | 1,183,576 |
| UBX | 1,153,036 | 10,800 | 251,132 | 1,163,840 |

Images/manifest are preserved under ignored
`build/rust-pico-time/checkpoints/0.3.0-core1-network-host-validated/`.
On 2026-11-22 the L76K reappeared in visible BOOTSEL. Its serial was
44E15817A454A436 and the mounted RP2350 disk matched that serial. The copied
checkpoint UF2 SHA-256 was
`87044aca954c818c626c9d2f0d02c696153ebc4a9d4953940517bed65a7189b3`,
matching the validated manifest. The flushed copy completed and the board
re-enumerated as VID 2e8a / PID 0009 with the same serial, USB 2.1, CDC control,
CDC data, SDK reset interface and 250 mA descriptor. This was read-only USB
enumeration; no CDC port was opened and no reset command sent. Debug logging
remained false; health reports zero USB RX bytes/reset requests/failures.

Health first became reachable in the monitor at uptime 65 s. The first Wi-Fi
join had timed out, then the second succeeded; the cause of that first timeout
is unproven. Health reports 0.3.0-rust-test, timing_core 0, network_core 1,
GNSS_PPS_LOCKED / GPS stratum 1, valid independent PPS observation bounds,
America/Chicago (-06:00), IANA 2026e / boundary 2026f. RTC qualified at the
93 s sample; 32 kHz qualified at the 263 s sample near 32767.9996 Hz.

The user confirmed: **Both blink together and align** for the onboard LED and
display colon relative to the original appliance. The LED is still commanded
over CYW43 after the captured PPS, not wired directly to PIO. Hardware event
phase and measured command completion latency are separate quantities.

All eleven HTTP compatibility cases passed, including the original 1615-byte
failure, fragmented 4095-byte headers, 4096-byte rejection, half-close and quiet
empty/incomplete EOF. HTTP errors remained zero. A concurrent one-minute test
passed **60/60 dashboard requests** (13,157 bytes, byte-identical to the C
L76K page) and **600/600 NTP requests** at 10/s. Every NTP reply had GPS refid,
stratum 1, synchronized leap bits, server mode and matching origin timestamp.
The live JSON passes the source-derived C key/type schema. HTTP/UART/NTP errors,
UART queue overflows, PPS capture/DMA faults and timing source changes had
zero delta during this test. Median/max observed NTP RTT was 6.876/159.922 ms;
HTTP completion was 76.434/251.563 ms. Network RTT is not absolute clock error.

Artifacts under ignored `build/rust-pico-time/` include:

- `l76k-0.3.0-flash.json` — serial, image/hash and copy completion.
- `l76k-0.3.0-first-health.json` and `l76k-0.3.0-startup.jsonl` — actual snapshots.
- `l76k-0.3.0-http-compatibility.json` — all eleven protocol cases.
- `l76k-0.3.0-network-test.json` — all HTTP/NTP replies and before/after counters.
- `l76k-0.3.0-visual-check.json` — the user's physical LED/colon confirmation.

The six-minute startup monitor completed 73 polls: 64 valid JSON
samples from uptime 65–378 s, with 9 unavailable polls before
Wi-Fi became reachable. Every reachable sample remained GNSS/PPS locked at
stratum 1. No HTTP, UART, NTP, PPS/DMA or source-change counter increased.
RTC remained qualified after the 93 s sample; 32 kHz remained qualified after
263 s and ended at 32767.998847 Hz. Sampled LED command completion
latency had a 1902 us median and
2288 us maximum; display completion had a
3046 us median and
3842 us maximum. These sampled metrics are
not exhaustive electrical jitter measurements. A follow-up NTP run passed
100/100 GPS stratum-1 replies. The machine-readable monitor summary is
`l76k-0.3.0-monitor-summary.json`; follow-up results are
`l76k-0.3.0-steady-ntp.json`.

One early operational UART error remains, unchanged since startup; this release
does not claim to eliminate it. Physical source-loss, induced UART/I2C/DMA
faults, USB reset execution, nondefault wiring/tuning overrides and long-duration
aging/drift remain unverified. UBX Rust is cross-build only; the production UBX
has not been flashed. These limitations are not covered by the L76K success.

## C reference follow-up (2026-11-22; no firmware change)

The C UBX 0.5.2 endpoint became reachable again at uptime 294 s with GPS stratum
1, qualified RTC and valid 32 kHz. The read-only HTTP checker passed seven cases,
including the formerly failing Rust 1615-byte request and 4095/4096-byte limits.
The half-closed health request returned no response; unknown-path and quiet EOF
cases then timed out, as did final health. The report is incomplete. A subsequent
HTTP/NTP check found Rust L76K still reachable and locked while C UBX timed out.
The failure's cause is unknown; no device reset, serial diagnostic or C update
was attempted. The C reference result cannot be counted as a full eleven-case
pass. See `ubx-c-http-compatibility-baseline.json`,
`ubx-c-returned-health.json` and `c-reference-post-http-check.json` in ignored
`build/rust-pico-time/`.

## Previous host checkpoint: 0.2.18 (not flashed)

0.2.18 ports eleven missing C build controls: TM1637 enable, HTTP enable/port,
NTP request quota and the seven RTC aging parameters (enable, invert, window,
minimum samples, maximum step, ppm/LSB and maximum uncertainty). Inputs are
validated on the host, included in the explicit non-secret manifest allowlist,
and wired to hardware-task admission, TCP binding, the NTP gate and trim policy.
The health formatter reports configured values instead of hardcoded defaults.

The packaged images preserve C source defaults: display/HTTP on, TCP port 80,
20 NTP requests/second, aging enabled, inversion off, six-hour observation/trim
interval, six samples, four-register-step limit, 0.1 ppm/LSB, 0.05 ppm maximum
uncertainty. Logging remains off. Tests compile the actual selected C macro
definitions and compare these defaults; a generated custom/extreme profile is
also compiled using the actual Rust aging type. No custom/headless profile has
been flashed or packaged as the normal device update.

Disabling aging prevents automatic aging-register writes without discarding
frequency/phase learning or resetting the retained RTC aging value. Calendar
repairs for invalid/large UTC errors are separate and remain enabled. Custom
polarity/gain/step calculations match the actual C aging helper, including
register limits. Duration, sample count, freshness, uncertainty, conversion,
minimum trim interval and three-sigma guards remain. Invalid numerical state
fails closed. Calibration status now uses C's policy labels and configured
thresholds, including Disabled and Waiting / trim interval.

Disabling TM1637 skips its task/pin setup without changing the PPS/UTC indicator
policy. HTTP disable skips listener tasks; the configured TCP port is used when
enabled. NTP's quota is independent: zero blocks all requests, matching C;
it does not mean unlimited. The host HTTP checker accepts `--port` and records
it in reports. Disabling these services is an explicit build option, not the
profile used for normal flash verification.

The LED/Wi-Fi review found no new C/Rust mismatch in join handling: C also
updates the radio LED only after its blocking join attempt returns. The current
Rust path keeps the same behavior. A stronger no-pause reconnect indicator would
be an enhancement and has not been claimed as existing C behavior.

**156 native Rust tests and 25 Python tests pass.** Both release builds,
UF2/ELF byte comparison, linked GPIO IRQ/forwarding, RAM-symbol checks,
formatting, native and both ARM Clippy checks with warnings denied pass. All
three required C host suites pass with `-Wall -Wextra -Werror`; both original
C builds pass. The known upstream proc-macro-error2 future-compatibility notice
remains. No firmware debug logging or host serial/reset command was used.

Timezone sources were checked before compiling: embedded IANA 2026e / boundary
2026f match host IANA 2026e / latest upstream boundary 2026f. Data remains
2020–2050, 301 zones, 73,617 points, 1,374 rings and 6,723 transitions in flash.
The new host configuration module adds no runtime timezone/TLS/download code.
UTC discipline, GNSS/PPS, NTP, RTC and holdover do not call timezone conversion.

| Variant | text bytes | data bytes | BSS bytes | ELF flash bytes |
| --- | ---: | ---: | ---: | ---: |
| L76K | 1,167,108 | 5,408 | 201,692 | 1,172,520 |
| UBX | 1,147,524 | 5,408 | 201,692 | 1,152,936 |

Default images are preserved under ignored
`build/rust-pico-time/checkpoints/0.2.18-service-aging-settings-host-validated/`.
0.2.18 is not flashed; L76K remains on 0.2.13 and physical BOOTSEL is pending.
The C UBX health endpoint remained unreachable in this turn's read-only check;
its power/network state remains unknown. No update/reset was attempted.

Core-1 isolation, remaining configuration exposure and hardware verification
remain open. The new service/aging flags require device checks after flashing;
older 0.2.13 results do not prove new-image operation.

## Previous host checkpoint: 0.2.17 (not flashed)

0.2.17 fixes the confirmed HTTP header-size mismatch. It streams header bytes
through a 256-byte read buffer, retains only the 159-byte request line and waits
for the complete CRLF/CRLF terminator. It accepts headers through 4095 bytes and
returns C-compatible HTTP 400 at 4096 bytes or for an overlong request line.
The absolute three-second request deadline and bounded TCP buffers remain.
Trailing bodies or pipelined requests cannot start another response on the
Connection: close socket. Existing dashboard/health/404 routes are preserved.
A NUL byte in the request line is rejected as malformed.

A peer EOF before complete headers now closes quietly, matching C. Transport
errors, timeouts, formatting and write failures still count as HTTP errors.
Incomplete/empty client connections do not count as completed HTTP requests.
This is a statistics/behavior correction, not proof that these cases caused
the aggregate errors observed on the deployed 0.2.13 image.

Native regression tests compile the actual root C `http_recv` callback against
host-only transport/allocator stubs and compare routing/rejection behavior.
They cover browser-sized and 1615-byte requests, every two-fragment split of a
large health request, many chunk sizes, 4095/4096/4097/8192-byte boundaries,
request-line limits, trailing/pipelined data, unknown routes and incomplete EOF.
The actual Rust async receive helper is separately exercised with fragmented
reads, the exact original hardware-failure request, EOF, connection resets,
byte-budget rejection and a pending/cancellable reader. A native cancellation
test does not measure the real three-second timer deadline or TCP wire behavior.

**151 native Rust tests and 21 Python tests pass.** Both Rust release builds,
ELF/UF2 byte checks, GPIO IRQ vector/forwarding, RAM symbols, formatting, native
and both ARM Clippy checks with warnings denied pass. All three required C host
suites pass with `-Wall -Wextra -Werror`; both original C builds pass. The known
upstream proc-macro-error2 future-compatibility notice remains.

BSS is 5120 bytes smaller than 0.2.16; header support was expanded without
allocating a full 4096-byte header buffer for each listener. USB logging remains
explicitly disabled (`PICO_DEBUG_LOG=0` in the build manifest). Prior USB, SQW
IRQ, RTC-presence, health schema and LED/colon behavior changes are retained.

Timezone sources were checked before compilation: embedded IANA 2026e and
boundary 2026f match host IANA 2026e and upstream boundary 2026f. Embedded rules
cover 2020–2050, 301 zones, 73,617 points, 1,374 rings, 6,723 transitions in
read-only flash. Header processing adds no timezone or TLS/runtime-download
code. Timezone call sites remain presentation-only.

| Variant | text bytes | data bytes | BSS bytes | ELF flash bytes |
| --- | ---: | ---: | ---: | ---: |
| L76K | 1,164,460 | 5,368 | 201,692 | 1,169,832 |
| UBX | 1,144,892 | 5,368 | 201,692 | 1,150,264 |

Images are preserved in ignored
`build/rust-pico-time/checkpoints/0.2.17-streaming-http-host-validated/`.
0.2.17 has not been flashed; visible BOOTSEL is still required. L76K continues
to run 0.2.13 and UBX's last observed version remains C 0.5.2. No host reset or
serial diagnostics have been used.

### Host check tool and current network limitation

`tools/check_http.py HOST --expect-version VERSION --output REPORT.json`
provides eleven read-only HTTP checks: normal/large/fragmented headers, size and
line rejection, half-close, 404 and quiet EOF. It checks complete Content-Length
responses and zero aggregate HTTP error growth, and preserves partial progress.
It never flashes, opens serial or resets. After 0.2.17 is physically flashed,
run it against 10.254.0.10 with expected version 0.2.17-rust-test, then repeat
GPS/PPS/RTC/32k qualification and HTTP/NTP concurrency checks.

The attempted C reference network run did not complete: a TCP connection timed
out, and follow-up HTTP, NTP and ICMP checks found 10.254.0.11 unreachable
(host reported no route to host). It is not known whether power, Wi-Fi or
another condition caused this. The timing of the outage does not establish a
causal link to any request. No C firmware update or reset was performed, and
no eleven-case hardware pass is claimed. The final incomplete report is in
ignored `build/rust-pico-time/c-ubx-http-compatibility-baseline.json`.

During the follow-up, L76K still returned GPS stratum-1 NTP and reported locked
time at uptime 3506 seconds. Its UART counter remained one; HTTP errors had
increased to six (including the earlier intentional oversized-header probe).
The cause of the other aggregate errors remains unknown. Do not claim that
0.2.17 has fixed errors on a device still running 0.2.13.

Core-1 isolation, remaining build settings, live USB/SQW/HTTP load verification,
long-duration calibration/source-loss/fault tests and UBX hardware remain open.

## Previous host checkpoint: 0.2.16 (not flashed)

0.2.16 restores the Pico SDK USB interfaces with pinned embassy-usb 0.6.0:
CDC-ACM (control/data interfaces 0/1) and the Raspberry Pi reset interface 2
(class 0xff/subclass 0/protocol 1). Identity uses SDK RP2350 VID/PID 2e8a:0009,
Raspberry Pi/Pico strings, USB 2.1 and 250 mA declared bus current. The serial
uses the same RP2350 chip-info word/byte order as C and ROM BOOTSEL, not a new
flash-derived identifier. Failed chip-info retrieval omits the serial instead
of blocking timing startup.

The 1200-baud control request and vendor BOOTSEL/flash reset formats match C.
Activity GPIO, polarity, disabled-interface flags and the RP2350 A2 activity-LED
workaround are retained. Reset requests are acknowledged before a deferred ROM
call. Arbitrary CDC input is discarded/countable, matching the C application's
lack of an input command parser; it is not forwarded to GNSS UART. Unknown or
malformed reset requests cannot cause a reset. ROM-returned failures are counted.
Microsoft OS 2.0 descriptors advertise the SDK WinUSB reset-interface GUID.
Windows driver installation, physical enumeration and reset execution remain
hardware-unverified. No host USB/serial reset command has been sent.

The USB IRQ uses RP2350's lowest priority byte 0xf0, below UART/PIO/DMA and
GPIO capture (HAL P3=0xc0). The published HAL exposes four RP2040-style priority
values, so the owned USB priority byte is set through cortex-m NVIC before the
USB driver enables it, with a compile-time RP2350 priority-width check. No
other priority or interrupt enable is changed by that write.

USB remains silent by default (`PICO_DEBUG_LOG=0`, explicitly checked in the
manifest). A validated 0/1 build setting can enable bounded five-second USB
status lines when DTR is active, with asynchronous writes and finite deadlines.
It is separate from GNSS UART ingress. Debug logging was not enabled for device
checks. USB configuration, serial validity, RX bytes and reset/failure counters
are exposed in the normal health endpoint.

Native tests run the actual descriptor builder and control handler against a
simulated USB host, checking device/configuration/serial/BOS/MS OS responses,
interface/endpoint classes, CDC line-coding updates/ACK forwarding, malformed
requests, reset decisions and detach/reset state. Another test extracts and
compiles the installed SDK callback and compares all 65,536 vendor BOOTSEL
parameter values. The SDK source at this host is commit
`98a542c1a62fb549ffb5d66a3e5892b06276b670`. That comparison runs when SDK source
is available; the independent protocol/descriptor tests always run. These
native tests never execute a hardware reboot.

**141 native Rust tests and 21 Python tests pass.** Both release builds,
UF2/ELF byte checks, linked GPIO wrapper/forwarding, RAM-symbol checks,
formatting, native and both ARM Clippy checks with warnings denied pass. The
three required C host suites with `-Wall -Wextra -Werror` and both C builds pass.
The known upstream proc-macro-error2 future-compatibility notice remains.
No native C reference helpers or std symbols are linked into the ARM image.

Timezone sources were checked before compilation and remain IANA 2026e /
boundary 2026f (host IANA 2026e, upstream boundary 2026f). Rules cover 2020–2050,
301 zones, 73,617 points, 1,374 rings, 6,723 transitions in read-only flash.
USB adds no timezone, HTTP client, TLS or runtime database-download dependency.
Time conversion remains outside capture, NTP, RTC, holdover and UTC discipline.

| Variant | text bytes | data bytes | BSS bytes | ELF flash bytes |
| --- | ---: | ---: | ---: | ---: |
| L76K | 1,164,124 | 5,368 | 206,812 | 1,169,496 |
| UBX | 1,144,564 | 5,368 | 206,812 | 1,149,936 |

Both default, logging-disabled images are preserved in ignored
`build/rust-pico-time/checkpoints/0.2.16-usb-cdc-reset-host-validated/`.
0.2.16 has not been flashed; visible BOOTSEL is still pending. L76K remains on
0.2.13 and UBX remains on C; UBX Rust is cross-build only.

### New transport evidence and remaining gaps

At L76K uptime 2518 seconds, 0.2.13 remained GPS-locked, both RTC inputs
qualified and UART errors still one. HTTP errors were three before the new
probe, so do not describe the entire post-flash run as error-free. Their
cause is unknown from the aggregate counter. A valid 1615-byte HTTP header
probe then reproduced a specific compatibility gap: Rust reset the connection
with no response and incremented errors from three to four; C UBX returned
HTTP 200 without increasing its error count. Source confirms a 1024-byte Rust
header buffer versus C's 4096-byte streaming limit. This does not establish
that large headers caused the three pre-existing errors. The gap remains in
0.2.16 and needs a bounded streaming-header implementation and regression tests.
Evidence: ignored `build/rust-pico-time/http-header-parity-probe.json` and
`l76k-0.2.13-usb-port-baseline.json`.

Core-1 networking, the remaining build-setting inventory, hardware source-loss,
long-duration calibration/fault tests and UBX hardware remain open. The original
user-visible PPS LED/colon behavior was confirmed on 0.2.12/0.2.13; new USB and
SQW capture changes still need a hardware load/qualification comparison.

## Previous host checkpoint: 0.2.15 (not flashed)

0.2.15 adds the remaining 34 public C health fields, retaining Rust diagnostics.
The native formatter tests extract the actual C JSON format keys/types for both
receiver branches (149 L76K keys, 163 UBX keys), reject missing/wrongly typed
fields and duplicate JSON keys, and check units and source/trust behavior. This
proves key/type coverage and tested value semantics, not complete runtime parity.
The existing 8192-byte HTTP buffer still fits the large-counter fixture.

RTC raw phase, lifetime phase rejects and persistent reject reason now survive
mapping resets, matching C diagnostics. Holdover frequency reporting uses the
qualified frozen relationship instead of a reset learning filter. Monotonic
lookup age does not change when UTC changes. Root dispersion includes the exact
NTP 16.16 value; coarse sources cannot claim precision-valid uncertainty.
The legacy SQW rephase count remains zero because both implementations disable
automatic phase writes. Calendar repairs and software phase correction remain.

The calendar-drift diagnostic now ports C's whole-second regression and 1 h /
10 min sampling intervals, with reset after calendar writes or trim attempts.
A native comparison runs 30,000 irregular, quantized updates through the actual
C helpers. It is distinct from SQW phase/frequency learning and never controls
UTC or the aging register. Sign/scale, zero denominators, cadence, exclusions
and integer saturation have additional tests.

A regression test exposed a real SQW-presence bug: Rust watched the last accepted
second to detect signal loss. With repeated phase outliers, the mapping could
reset with SQW_TIMEOUT even though physical edges continued. 0.2.15 tracks raw
edges of either polarity separately, as C does. Accepted-reference freshness
still gates RTC time selection; rejected/opposite edges cannot make stale UTC
trusted. Tests cover three outliers and retained rejection history, opposite
edges without a refreshed UTC mapping, genuine timeout and IRQ-capture faults.
This reproduces and fixes the code defect; it does not prove that it explains
all intermittent qualification losses observed on 0.2.12.

**133 native Rust tests and 20 Python tests pass.** Both receiver release builds,
UF2/ELF byte comparison, RAM symbols, linked GPIO vector/forwarding checks,
formatting, native and both ARM Clippy checks with warnings denied pass. All
three required C host suites pass with `-Wall -Wextra -Werror`; both original
C builds pass. The upstream proc-macro-error2 future-compatibility notice remains.

Timezone sources were checked before compilation and are unchanged: IANA 2026e,
boundary 2026f, host IANA 2026e, latest upstream boundary 2026f. The embedded
2020–2050 rules contain 301 zones, 73,617 points, 1,374 rings, 6,723 transitions
in read-only flash. No timezone call enters PPS/SQW capture, NTP timestamping,
RTC synchronization, holdover or UTC discipline.

| Variant | text bytes | data bytes | BSS bytes | ELF flash bytes |
| --- | ---: | ---: | ---: | ---: |
| L76K | 1,150,552 | 5,344 | 204,140 | 1,155,900 |
| UBX | 1,130,880 | 5,344 | 204,140 | 1,136,228 |

Images are preserved in ignored
`build/rust-pico-time/checkpoints/0.2.15-health-parity-sqw-presence-host-validated/`.
0.2.15 is not flashed. The physical BOOTSEL request is pending; 0.2.13 remains
running. UBX remains cross-build only, and core-1 networking, USB/build-setting
parity and remaining hardware validation are still open.

## Previous host checkpoint: 0.2.14 (not flashed)

0.2.14 closes the SQW timestamping gap: GPIO17 edge time and polarity are now
captured in the GPIO bank IRQ, as in C. The task receives the original timestamp
rather than adding its scheduling delay to the phase/period estimate. An
eight-entry IRQ-safe queue rejects ambiguous edge latches, overflow and samples
older than 100 ms; faults invalidate the RTC mapping before accepting new data.
These paths retain error counts and maximum task-lag diagnostics in health JSON.
This is interrupt-service timestamping, not a hardware-latched sub-microsecond
measurement or proof that all earlier qualification drops have been solved.

The published HAL owns the GPIO vector, so the build uses the standard
[linker wrapper mechanism](https://sourceware.org/binutils/docs/ld.html) to
capture GPIO17 first and call the unchanged HAL dispatcher for other pins.
GPIO17's edge enables are temporarily masked during dispatch; raw edge latches
remain active, so an edge arriving during dispatch pends another interrupt on
restore. Only GPIO17 edge flags are acknowledged. GPIO16 PPS level waits remain
owned by the HAL. No third-party source or PIO wake slots are modified.

Every UF2 check now also reads the actual ELF interrupt-vector word and checks
that it targets the wrapper, then checks the linked wrapper's forwarding branch
to the HAL. Native regressions cover edge polarity, 20–40 ms task-delay immunity,
queue overflow/recovery, stale/future rejection, GPIO register masks and clock
qualification with variable task delay. These tests do not measure IRQ latency.

**122 native Rust tests and 19 Python tests pass.** Both receiver release
builds, native and both ARM Clippy checks, formatting, the three required C host
suites with warnings denied, and both original C builds pass. The known upstream
proc-macro-error2 future-compatibility notice remains.

Timezone versions remain IANA 2026e / boundary 2026f; host IANA 2026e and latest
upstream boundary 2026f were checked before compilation. Data covers 2020–2050,
301 zones, 73,617 points, 1,374 rings, 6,723 transitions in flash. Timezone calls
remain presentation-only, outside capture, UTC discipline, NTP, RTC and holdover.

| Variant | text bytes | data bytes | BSS bytes | ELF flash bytes |
| --- | ---: | ---: | ---: | ---: |
| L76K | 1,146,440 | 5,248 | 204,084 | 1,151,692 |
| UBX | 1,126,776 | 5,248 | 204,084 | 1,132,028 |

Images are preserved in the ignored
`build/rust-pico-time/checkpoints/0.2.14-sqw-irq-host-validated/` directory.
0.2.14 has not been flashed. L76K still runs 0.2.13; at uptime 727 seconds it
remained GPS-locked, both RTC inputs qualified and UART errors unchanged at one.
Visible physical BOOTSEL is required before the next test copy. UBX remains
cross-build only. The wider migration checklist remains open.

## Previous hardware checkpoint: 0.2.13

Version 0.2.13 enables UART reception only after receiver configuration and baud
settling, matching the original C startup order. Discarded configuration bytes
and their hardware error flags have separate diagnostics; operational errors
are never cleared by this change. Its L76K image was flashed after checking
BOOTSEL and serial 44E15817A454A436. Wi-Fi returned and GPS acquired stratum 1.
The first sampled health response at uptime 30 seconds reported one operational
UART error, versus 12 in the previous image's first sample. The counter did not
increase during concurrent network tests or a 100-request follow-up. This is
an improvement in this startup, not proof that UART startup is fully fixed.

The live dashboard matches the C page byte for byte (13,157 bytes). Concurrent
load completed 60/60 HTTP and 339/340 GPS stratum-1 NTP replies, with one UDP
timeout; the follow-up passed 100/100 NTP. HTTP/NTP application errors, UART
queue overflows, DMA faults/overruns and source changes had zero deltas during
the load test. Local time and timezone versions matched host zoneinfo.

The five-minute follow-up monitor recorded 60 valid snapshots with zero
request failures (uptime 42–342 seconds). Every snapshot remained GPS
stratum 1. UART errors stayed at one, queue overflow/HTTP/NTP/DMA fault counters
stayed zero, and the source-change counter stayed at two. SQW first qualified
at sampled uptime 93 seconds and 32 kHz at 266 seconds; neither subsequently
lost qualification during this monitor. The final 32 kHz measurement was
32767.997067 Hz. This short observation does not close the intermittent
RTC qualification issue seen on 0.2.12 or establish long-term UART fault immunity.

The dashboard is now extracted from the actual C string for each receiver.
Native tests compare it byte for byte with a compiled C literal, check every
field consumed by its JavaScript against real health payloads, and execute the
script with simulated DOM/network state. This covers the dashboard contract;
unused C API fields and the broader migration remain incomplete.

Both Rust receiver variants pass release builds, UF2/ELF byte and RAM-symbol
checks, formatting, and native/test plus both ARM Clippy checks with warnings
denied. **116 native Rust tests and 18 Python tests pass.** The three required
C host suites pass with `-Wall -Wextra -Werror`, and both original C variants
build. The upstream proc-macro-error2 future-compatibility notice remains.

Timezone sources are unchanged: IANA **2026e**, boundary **2026f**, host IANA
2026e, upstream boundary 2026f. The embedded 2020–2050 tables contain 301 zones,
73,617 points, 1,374 rings and 6,723 transitions, stored in flash. Presentation
conversion remains outside PPS capture, NTP timestamping, RTC synchronization,
holdover and the discipline servo.

0.2.13 image sizes (bytes):

| Variant | text | data | BSS | ELF flash bytes |
| --- | ---: | ---: | ---: | ---: |
| L76K | 1,145,576 | 4,992 | 204,076 | 1,150,572 |
| UBX | 1,125,888 | 4,992 | 204,076 | 1,130,884 |

### Hardware findings through 0.2.12

0.2.10 introduced a DMA-backed PPS ring but blocked Wi-Fi startup. Disabling
RSSI queries in 0.2.11 did not fix it. The published embassy-rp 0.10.0 HAL
shares IRQ waker slots between PIO blocks; PPS and CYW43 both used slot zero.
0.2.12 moves PPS to slot one and restores normal RSSI polling. Wi-Fi joined on
the first attempt. The independent PIO blocks retain distinct hardware IRQs.
Native tests check the actual PIO program's IRQ selection and DMA configuration.

0.2.11 also corrected linker-provided heap/stack-limit symbols that incorrectly
pointed into flash. Both current images pass the added RAM-bound verifier.
This is a symbol correction, not evidence that a runtime stack guard is enabled.

0.2.12 ran a 600-second monitor starting at uptime 58 seconds. Recorded NTP
source remained GPS stratum 1; source-change count stayed at two, DMA faults and
overruns stayed zero, and HTTP/NTP application error counts did not rise. The
user confirmed the onboard LED and display colon blink together and align with
the original UBX appliance. Network testing completed 60/60 HTTP requests and
339/340 NTP requests under concurrent load (one UDP timeout); a follow-up passed
100/100 NTP requests. Host-relative network offsets are not absolute PPS accuracy.

RTC 32 kHz first qualified at uptime 263 seconds. RTC SQW qualification was
intermittent: it repeatedly invalidated and reacquired despite uninterrupted
GPS service. The cause remains unverified; do not treat holdover as fully
validated. SQW timestamps currently reflect async task wake-up rather than an
IRQ capture. GNSS-loss, I2C faults, six-hour aging, broadcast-enabled operation,
and UBX hardware remain untested.

Evidence is retained under ignored `build/rust-pico-time/` in the 0.2.12 startup,
network-test, steady-NTP and flash records. Version 0.2.13 is preserved in
`checkpoints/0.2.13-uart-dashboard-host-validated` before its L76K test flash.

## Earlier checkpoint evidence (historical)

Version 0.2.9 adds the missing optional UDP health broadcast. It preserves the
C full JSON field set, compact overflow fallback, one-second cadence, wrapping
32-bit nonce, subnet-directed IPv4 destination and optional IEEE CRC-32.
CRC covers the open JSON prefix before the uppercase eight-digit `crc` field,
matching C. Defaults remain disabled, port 4040, CRC disabled.

Payload formatting uses a copied RAM snapshot, fixed buffers (1800-byte prefix,
2200-byte output), no heap and no RTC I2C transaction. Failed formatting cannot
send a partial or stale packet. Send admission has a 100 ms deadline; offline
periods are skipped without a catch-up burst. Counters and radio diagnostics
are exposed in health JSON. Build manifests record only explicitly allowed
non-secret configuration keys, so enabled-test images can be distinguished
from the normal defaults without storing credentials in source.

The public coarse-source labels now match C: `GPS_COARSE` and `RTC_COARSE`.
No precision source is advertised as synchronized when its uncertainty is
invalid. RTC offset reporting requires an independent GPS reference rather
than comparing an RTC-derived served clock with itself. UBX decimal navigation
formatting retains the C float precision. Optional RSSI queries have a 20 ms
deadline and, while PPS is active, begin only 200–700 ms after an edge so the
query is kept away from the next expected LED transition. This is a scheduling
guard, not a hardware latency measurement.

**100 native Rust tests**, **13 Python configuration tests**, formatting, and
native/test plus L76K/UBX ARM Clippy checks pass with warnings denied. Both ARM
variants were checked and release-built with broadcasting disabled and with
broadcast/CRC enabled. All four images pass ELF/UF2 byte verification. Required
C timezone/GPS/UBX host suites pass with `-Wall -Wextra -Werror`, and both
original C receiver builds pass. The known upstream `proc-macro-error2 2.0.1`
Cargo future-compatibility notice remains.

Native evidence includes 4096 CRC comparisons against the actual extracted C
function plus independent IEEE/zlib vectors; compact packets compared byte for
byte with the actual C format; exact full field-set comparison and decoded
measurement checks; real formatter overflow injection and terminal failure;
offline/reconnect cadence, nonce wrap, directed subnet broadcast, coarse/cold
source safety, and the radio-query PPS exclusion window. Full measurement/state
parity is not established by a field-set test alone. In particular, Rust still
uses FIFO/IRQ capture: `pps_dma_overruns` is zero and actual capture faults have
an independent `pps_capture_faults` counter. Rephase count is zero because Rust
does not perform a separate precision rephase write. Line drops count Rust
parser capacity failures; byte-queue overflow remains a separate diagnostic.

Timezone sources remain IANA **2026e** / boundaries **2026f**, matching host IANA
and the upstream latest boundary release checked before compilation. Rules
cover **2020–2050**, with **301 zones / 73617 points / 1374 rings / 6723
transitions**. Arrays remain read-only at flash/XIP addresses; conversion is
presentation-only, absent from PPS, NTP timestamps, RTC, holdover, leap processing
and alpha-beta discipline. The C broadcast oracles are native-test-only and
absent from both ARM images. No runtime timezone or TLS client was added.

| Configuration / variant | Text/read-only | Data | BSS | ELF flash load |
| --- | ---: | ---: | ---: | ---: |
| Default L76K | 1126872 | 4920 | 179188 | 1131796 |
| Default UBX | 1106504 | 4920 | 179188 | 1111428 |
| Broadcast + CRC L76K | 1136556 | 4920 | 188772 | 1141480 |
| Broadcast + CRC UBX | 1116208 | 4920 | 188772 | 1121132 |

Default UF2 SHA-256:

```text
cc5686834e21fe565bf13272fb45612906715ddcac9ef7aa0ce65de48159d8cc  pico-time-rust-l76k.uf2
46a3fb2a096c172da333b5a5d7d4c1e4d3f93ef1a8f0266e1340f46e14ea859d  pico-time-rust-ubx.uf2
```

Broadcast + CRC test UF2 SHA-256:

```text
04da61de04b1b3eed21d297a055415209bf57e0de06fff33343193ed2cd31230  pico-time-rust-l76k.uf2
fbdd18b8348666eb0cd7bebc9320ca9fa7ab09e8795414072ebf05fdd8d17bc0  pico-time-rust-ubx.uf2
```

Ignored checkpoints preserve both configurations, manifests, sizes and logs:
`build/rust-pico-time/checkpoints/0.2.9-default-host-validated/` and
`0.2.9-broadcast-crc-enabled-host-validated/`. The normal build output has been
restored to the disabled-by-default configuration.

**Hardware verification is pending.** No BOOTSEL device was visible; neither
0.2.9 variant was flashed. The L76K still reports 0.2.6 at uptime 18390 s, GPS/PPS
LOCKED, stratum 1, zero UART/HTTP/NTP errors, aging +5 with no adjustment, and
159 source changes. The previously reproduced source-transition issue still
requires a hardware retest of the GPIO observer fix. UBX Rust remains
cross-build only. Packet reception, enabled-broadcast load, RSSI cancellation,
LED latency and reconnect behavior require hardware validation. Full feature
compatibility remains incomplete.

## Previous host build: 0.2.8; deployed L76K: 0.2.6

Version 0.2.8 retains the 0.2.7 GPIO observer correction and restores the missing
presentation configuration: AUTO/MANUAL/UTC timezone policy, movement gating,
three-message candidate confirmation, LOCAL/UTC display mode, and TM1637
brightness 0–7. Defaults remain AUTO, LOCAL and brightness 7. Configuration is
validated on the host against embedded zone names; no runtime service is added.

One presentation task owns zone selection for all HTTP/display consumers.
Heavy geographic lookup no longer runs separately inside every HTTP worker or
the PPS-woken display task. Valid navigation positions can select a local zone
without a successful UTC/PPS association: PVT, GGA and RMC positions retain their
IRQ ingress time and are independently range-, age- and order-checked. Stale,
future or reordered messages cannot count as new candidate confirmations.

Two intentional corrections to the original C movement policy are covered:
use 90090 e7 coordinate units per km (the C factor 9009 was ten times too small),
and continue evaluating a pending candidate on subsequent distinct fresh
positions even when the appliance stops moving. Longitude subtraction uses
wide integers and wraps safely across the date line. The geographic lookup and
rule tables themselves are unchanged; this is not a claim that all geographic
edge cases in the shared database/lookup algorithm have been corrected.

**91 native Rust tests**, **11 Python configuration tests**, formatting and
native/test plus both ARM Clippy checks pass with warnings denied. ARM checks
also cover MANUAL/UTC builds, UTC display, brightness 0, movement threshold 0
and one-message confirmation. Both default release builds pass ELF/UF2 byte
verification. Required C timezone/GPS/UBX host tests pass with
`-Wall -Wextra -Werror`, and both C firmware variants build. The upstream
`proc-macro-error2 2.0.1` Cargo future-compatibility notice remains.

Tests include stationary candidate completion/cancellation, accumulated small
movements, real kilometer thresholds, repeated/stale/future/reordered fixes,
date-line/extreme coordinates, manual/UTC/ocean behavior, DST and year-range
limits without GNSS, complete health JSON, and position-only startup. Actual
clock/NTP integration verifies identical reply bytes and hardware indicator
phase across timezone modes, including a non-hour offset. Health now exposes
selection mode/source/candidate, offset/DST/rule-range status, display mode and
brightness. Its checked buffer increased from 4096 to 5120 bytes; formatting
failure still returns an explicit error instead of truncated JSON.

Embedded IANA **2026e** / boundaries **2026f** match host IANA and upstream latest
release. The **2020–2050** range and **301 zones / 73617 points / 1374 rings /
6723 transitions** remain unchanged. Symbol inspection places all database
arrays read-only in flash/XIP. Audit finds conversion/lookup only in
presentation code; none in UTC discipline, PPS capture, NTP timestamps, RTC,
holdover, leap processing or alpha-beta servo. No firmware TLS/download client
was introduced.

| Variant | Text/read-only | Data | BSS | ELF flash load |
| --- | ---: | ---: | ---: | ---: |
| L76K 0.2.8 | 1125544 | 4864 | 179180 | 1130412 |
| UBX 0.2.8 | 1105256 | 4864 | 179180 | 1110124 |

```text
79ea459564d8da722dd65de62f34a8cc8583dd0620491e63a673b31498f96d5e  pico-time-rust-l76k.uf2
2c4be0c5fc8087241a4cad52b4ad875d082ee8a9521f97b4188113a10a64666a  pico-time-rust-ubx.uf2
```

Both images and the manifest/build log are preserved under ignored
`build/rust-pico-time/checkpoints/0.2.8-presentation-host-validated/`.
The L76K is still running 0.2.6; no BOOTSEL device was visible at this handoff.
Hardware verification of both the observer fix and presentation changes remains
pending. UBX Rust is still cross-build only. Full compatibility is not complete.

## Previous host build: 0.2.7; deployed L76K: 0.2.6

A 75-second follow-up run recorded 443 health samples on 0.2.6 and reproduced
four RTC stratum-2 samples during one missed PPS bound. Trusted PPS ages were
1527–1986 ms while raw PPS was fresh; service returned to GPS at the next edge.
The source-change counter increased from 149 to 151. This confirms the concern
is recurring rather than only a startup event.

Code review found two concrete GPIO observer race windows: a rise after the
initial high check but before the later low check, and a rise after the
post-timeout high check but before the next loop's initial high check. Both
could enter `wait_for_low` without recording that rising edge. Version 0.2.7
uses one level read per iteration and retains the latest confirmed low across
all timeout and IRQ wakeups. Every observed high consumes that low evidence
once; an initial high cannot fabricate a bracket. Bounds still include the
1 us timer quantum; long scheduler gaps still fail the existing precision
policy. No PIO-derived timestamp is substituted for independent pad evidence.

Five new native regressions cover 52001 rise placements across wakeup/check
windows, startup-high and duplicate-high behavior, latest-low selection,
invalid timestamp ordering, and rejection of excessively wide brackets.
All **80 native Rust tests** and **4 Python configuration tests**, formatting,
and native/test plus both ARM Clippy checks pass with warnings denied. The
known upstream `proc-macro-error2 2.0.1` future-compatibility notice remains.
Both release cross-builds and ELF/UF2 checks pass, as do the required C host
suites with warnings as errors and both original C receiver builds. Hardware
confirmation of 0.2.7 remains pending visible BOOTSEL. UBX was not flashed.

Timezone data is unchanged: IANA **2026e**, boundary **2026f**, rules
**2020–2050**, **301 zones / 73617 points / 1374 rings / 6723 transitions**.
The host IANA and upstream boundary release were checked before compilation.
Arrays remain read-only in flash; timezone calls remain presentation-only.

| Variant | Text/read-only | Data | BSS | ELF flash load |
| --- | ---: | ---: | ---: | ---: |
| L76K 0.2.7 | 1123584 | 4832 | 170940 | 1128420 |
| UBX 0.2.7 | 1103048 | 4832 | 170940 | 1107884 |

```text
90787cef46ed1d8b1096f6b9e32de68282f49259953421d3cce28d70fc77866e  pico-time-rust-l76k.uf2
458b05a58c8f50bfcd9179e260af84f939b8d41d45f6548a6f43402410d8b71e  pico-time-rust-ubx.uf2
```

## Previous build and deployed L76K image: 0.2.6

Version 0.2.6 gates qualified PPS publication on independent GPIO proof and
restores GSA/GSV navigation statistics. The L76K was positively identified in
BOOTSEL (USB serial `44E15817A454A436`) and flashed with the image below. UBX
Rust remains cross-build only. Hardware results and remaining concerns follow;
this is not a claim of complete C compatibility or a completed long-term fix.

**75 native Rust tests**, **4 Python configuration tests**, formatting,
native/test and both ARM Clippy checks, both release builds and ELF/UF2 byte
checks pass with warnings denied. Required C timezone/GPS/UBX host suites pass
under `-Wall -Wextra -Werror`, and both original C receiver builds pass. The
known upstream `proc-macro-error2 2.0.1` Cargo future-compatibility notice remains.

Qualified PPS edges now wait as pending candidates until their independent
GPIO bracket exists and the observed counter has reached the reconstructed
edge. The prior bounded reference remains current only within its original
freshness/error limits. GPIO confirmation commits the old served segment
before publishing the candidate; PIO-first and GPIO-first notification order
are both supported. Capture/UART faults and rejected intervals cannot promote
pending data. Missing, wrong-edge or expired proof still demotes precision.
Production capture now passes actual observation time separately from the PIO
counter estimate. `pps_bound_pending` and `pps_bound_deferrals` make this
ordering visible without debug logging. Indicator consumers are notified on
confirmation and retain the raw physical-edge phase.

Five new clock/NTP integration cases cover both notification orders, late proof,
missing/wrong/expired proof, rejected pulses, UART/capture fault cancellation,
cold acquisition, slightly future estimates, monotonic served time and LED
phase. The earlier source-policy test now verifies retention of the old bounded
reference rather than requiring a transient unsynchronized response.

GSA/GSV state includes per-constellation satellites in view/used, fix type and
PDOP/HDOP/VDOP. **288 checksummed sentence cases** match the actual extracted C
helpers across talkers, counts, missing fields, malformed DOP values and NMEA 4
GSV signal-ID extensions. Empty DOP fields retain prior values as in C; GGA can
update HDOP independently. New health fields use C internal counter names;
complete public C API/dashboard parity remains outstanding. Actual formatter
tests verify field/measurement mapping and complete JSON within 4096 bytes.
These navigation values never gate UTC/PPS acceptance. Receiver output trimming
is unchanged; GSV is decoded when supplied, not newly enabled by this update.

Timezone checks are unchanged: embedded IANA **2026e** / boundaries **2026f**,
host IANA 2026e / upstream latest boundary 2026f. Rules cover **2020–2050** with
**301 zones / 73617 points / 1374 rings / 6723 transitions**. Conversion call
sites remain HTTP/display only, and arrays remain read-only in flash/XIP.
No runtime timezone download or firmware TLS dependency was added. C reference
helpers are native-test-only and absent from both ARM images.

| Variant | Text/read-only | Data | BSS | ELF flash load |
| --- | ---: | ---: | ---: | ---: |
| L76K 0.2.6 | 1123704 | 4832 | 170924 | 1128540 |
| UBX 0.2.6 | 1103176 | 4832 | 170924 | 1108012 |

```text
86c22ecee04f0d99e9be7bf5e50a5902d38988ab1f90ac4ace729bcccff7317b  pico-time-rust-l76k.uf2
efa3b33c760a8d02955de68706f852389fd8ad17aa7e3958aef8c48964869954  pico-time-rust-ubx.uf2
```

Images, manifest and build log are preserved under ignored
`build/rust-pico-time/checkpoints/0.2.6-bounded-pps-nmea-host-validated/`.

## L76K 0.2.6 hardware verification

The flashed UF2 matched SHA-256
`86c22ecee04f0d99e9be7bf5e50a5902d38988ab1f90ac4ace729bcccff7317b`.
Initial monitoring recorded 125 health samples over 330 seconds. GPS/PPS locked,
RTC and 32 kHz qualified, timezone versions matched, and America/Chicago local
rendering matched the UTC epoch. Wi-Fi joined on its second attempt after one
startup timeout. No debug logging or serial diagnostics were used.

Concurrent load checks passed **60/60 HTTP requests** across `/`, `/index.html`
and `/api/health`, plus **40/40 GPS stratum-1 NTP replies**. A separate PPS-edge
run passed **300/300 GPS stratum-1 NTP replies**, including six transmit stamps
within 10 ms after a UTC second boundary. These network measurements do not
establish electrical PPS phase or absolute UTC accuracy. HTTP latency
min/median/max was 29.720 / 40.675 / 63.405 ms; the concurrent NTP RTT was
4.610 / 6.068 / 81.222 ms. UART errors, queue overflows, HTTP/NTP application
errors and TM1637 ACK errors remained zero.

**An unresolved source-transition concern remains.** One startup health sample
at uptime 121 s reported RTC holdover, stratum **2**, while the next PPS awaited
its independent bound and the old trusted PPS had expired (trusted age 1827 ms).
This was not a stratum-16 observation. All 340 tested NTP replies used GPS
stratum 1, but that limited sample does not prove uninterrupted GPS service.

At uptime **16966 s** (about 4.7 h), the device was GPS/PPS LOCKED, stratum 1,
with RTC and 32 kHz qualified. Reported uncertainty was 149692 ns; 32 kHz was
32767.999574 Hz. UART errors, queue overflows, HTTP/NTP errors and TM1637 ACK
errors were still zero. However, `time_source_changes` had reached **147**,
with 1635 PPS-bound deferrals and 89 rejected UTC pairings. Deferrals alone can
be normal notification ordering; the recurring source transitions require
investigation and prevent declaring the issue resolved. Aging remained +5
with no calibration adjustment, before its six-hour guard.

The user previously confirmed LED/colon alignment on 0.2.5; 0.2.6 retains that
physical-PPS phase implementation. No new oscilloscope measurement or UBX
hardware test has been performed. Raw evidence is saved in the ignored
`build/rust-pico-time/l76k-0.2.6-*.json*` artifacts. Broader feature compatibility
and source-loss, reconnect and long-duration tests remain outstanding.



## L76K 0.2.5 hardware verification

The L76K was positively identified in BOOTSEL as USB serial `44E15817A454A436`
and flashed from the preserved 0.2.5 checkpoint, SHA-256
`bea4db375622503b90e907f45b3d1ec560bab5f2268d5a4f4b2ffeaefafca7ea`.
The user confirmed the onboard LED and display colon blink together and align
with the original appliance. UBX was not flashed.

At uptime **599 seconds**: GPS/PPS **LOCKED**, stratum **1**, RTC and 32 kHz
qualified, retained DS3231 aging **+5**, 32 kHz measured **32767.997131 Hz**,
zero UART errors/queue overflows/rejected fixes, and zero HTTP/NTP application
errors or TM1637 ACK errors. RTC first qualified in the recorded samples at
93 s and 32 kHz at 263 s. Wi-Fi again succeeded on its second join after one
initial timeout; no subsequent reconnect occurred during these checks.

The same concurrent test that exposed 0.2.4 failures passed **60/60 HTTP
requests** to `/`, `/index.html` and `/api/health`, plus **40/40 GPS stratum-1
NTP requests**. UART, rejected-fix and application-error counters stayed zero.
HTTP latency min/median/max was 27.263 / 37.992 / 124.366 ms; NTP RTT was
3.949 / 7.763 / 80.538 ms. An additional **12/12** checks validated packet
headers, echoed origin stamps, monotonic receive/transmit stamps and UTC
agreement against the host. Host NTP offset min/median/max was
-0.263 / +0.497 / +2.425 ms, with RTT 5.321 / 6.909 / 11.240 ms. These Wi-Fi
measurements do not calibrate absolute PPS phase. Timezone versions and
America/Chicago local rendering were checked against host zoneinfo using the
appliance's UTC epoch.

Steady recorded software completion latencies (min/median/max): onboard LED
1009 / 1073 / 1949 us; TM1637 2168 / 2243 / 7676 us. Electrical edges were not
scoped. Valid GPIO placement bounds ranged 15270 / 25860 / 539750 ns; corresponding
uncertainty was 116300 / 135099 / 650995 ns. Presentation/packet processing can
widen the independent pad bracket on this single-core implementation.

**One remaining issue was observed:** 1 of 131 recorded health samples briefly
reported stratum 16 at a PPS edge (raw/trusted age 0 ms, valid recovery, but no
independent placement bracket yet). The new pulse became current before its
GPIO bound was available, so the conservative uncertainty policy demoted it.
All 52 explicitly tested NTP replies passed, but that does not eliminate this
publication-order gap. Retaining the previous bounded reference until the new
edge's bound arrives remains to fix/test. Full parity, source-loss/fault tests
and long-duration aging/reconnection checks also remain outstanding.

Raw startup, concurrent network, UTC, timezone and final health results are in
ignored `build/rust-pico-time/l76k-0.2.5-*` files. No debug logging or serial
console was enabled. The build checks, timezone versions/counts, memory sizes
and image checksums in the following build handoff are unchanged.


## 0.2.5 build handoff and preceding 0.2.4 findings

L76K 0.2.4 was flashed only after positive BOOTSEL identification of serial
`44E15817A454A436`, using verified UF2 SHA-256
`404f51cb8e4a1549b874dafbd0a91533a9436978624a68321d45035b3ca84b5e`.
It rebooted, timed out its first Wi-Fi join and succeeded on its second attempt.
The first reachable health sample was at uptime 75 s: valid JSON, GPS/PPS
LOCKED, stratum 1, IRQ timestamping active, physical PPS bounds valid,
America/Chicago, IANA 2026e / boundaries 2026f, retained aging +5 and zero
TM1637 ACK errors. RTC and 32 kHz subsequently qualified.

**Hardware verification is not a full pass.** Receive errors/fault generations
rose during service/load activity, resetting timing qualification. Errors were
observed increasing from 15 to 601, and later to 2577. The software byte queue
reported zero overflows. A corrected concurrent test completed **40/40 GPS
stratum-1 NTP replies**, but only **29/60 HTTP requests**; failures were connection
refusals before application acceptance. NTP RTT min/median/max was
4.749 / 8.165 / 16.932 ms. HTTP/NTP application-error counters remained zero,
which does not account for refused TCP connections. An earlier harness invocation
had a callable/list mistake and did not save a complete result; its traffic
is not counted as a completed network test. Raw startup and corrected load
results are under ignored `build/rust-pico-time/`.

Version **0.2.5** addresses two source issues, pending another BOOTSEL test:

- Clock calculations and full State snapshots ran under an interrupt-disabling
  mutex. All State users run in the core-0 thread executor, and IRQ ingress has
  its own short queue lock. State now uses a thread-mode mutex with an explicit
  core-0 assertion, allowing UART IRQs during clock math and copies. This cannot
  be reused as shared mutable State on core 1; future networking must use
  published snapshots. The change is a fix candidate for the receive errors,
  not hardware proof of their cause.
- Three HTTP workers could all await response ACK/FIN with no listening socket
  available. Eight workers and twelve socket slots now retain spare listening
  capacity for normal concurrent requests. Repeat the same HTTP/NTP load test
  before declaring the service issue fixed.

The 0.2.5 build passes **67 native Rust tests**, **4 Python configuration tests**,
formatting, native/test and both ARM Clippy checks with warnings denied, both
release builds and ELF/UF2 byte checks. Required C timezone/GPS/UBX host tests
pass with `-Wall -Wextra -Werror`; both original C firmware builds pass. The
known upstream Cargo future-compatibility notice in `proc-macro-error2 2.0.1`
remains. UBX has not been flashed.

Timezone sources were checked before compiling: embedded IANA **2026e** /
boundaries **2026f**, host IANA 2026e / upstream latest boundary 2026f; unchanged.
Rules cover **2020–2050**, **301 zones / 73617 points / 1374 rings / 6723
transitions**. Arrays remain read-only in flash/XIP, with conversion confined
to HTTP/display presentation. No UTC/PPS/NTP/RTC timezone calls or runtime
firmware download/TLS dependency were added. ARM images contain no C test helpers.

| Variant | Text/read-only | Data | BSS | ELF flash load |
| --- | ---: | ---: | ---: | ---: |
| L76K 0.2.5 | 1121408 | 4760 | 170884 | 1126172 |
| UBX 0.2.5 | 1101576 | 4760 | 170884 | 1106340 |

```text
bea4db375622503b90e907f45b3d1ec560bab5f2268d5a4f4b2ffeaefafca7ea  pico-time-rust-l76k.uf2
07fa2f4769f116dd38ddce4bbef8675a0033fd334b0f5433611c8373df5ebbdf  pico-time-rust-ubx.uf2
```

Images and manifest/log are preserved under ignored
`build/rust-pico-time/checkpoints/0.2.5-state-lock-http-host-validated/`.
Physical BOOTSEL is requested for the next verification; no running-device
software reset, debug logging or serial-console session was attempted.
Full compatibility remains incomplete: [COMPATIBILITY.md](COMPATIBILITY.md).


## Previous host-validated build: 0.2.4, hardware test pending

Version 0.2.4 supersedes the unflashed 0.2.3 image. The L76K was rechecked on
0.1.2 at uptime 5693 s: LOCKED, stratum 1, RTC and 32 kHz qualified, zero
HTTP/NTP application errors. BOOTSEL is not visible; no new copy was attempted.

**67 native Rust tests**, **4 Python configuration tests**, native/test and
both ARM Clippy checks, both release builds and UF2/ELF byte checks pass with
warnings denied. The upstream Cargo future-compatibility notice for
`proc-macro-error2 2.0.1` remains. Required C timezone/GPS/UBX host tests pass
with `-Wall -Wextra -Werror`; both original C firmware builds pass.

UART0 reception now timestamps bytes in its dedicated IRQ, not when the task
consumes the buffered byte. FIFO mode is disabled as in C. A 4096-entry channel
retains byte/arrival/generation metadata; first-byte timestamps and inter-byte
gaps survive task delays unchanged. The existing 500 ms frame-age check now
uses that actual IRQ anchor and the real processing time. Native integration
coverage verifies a whole-second-old queued RMC cannot relabel current PPS or
refresh the UTC-message freshness timer.

PL011 framing/parity/break/overrun status or channel overflow enters a dropping
state. Queue purge and acknowledgement are atomic against the RX IRQ, then the
parser and message-phase association restart. Previously trusted PPS expires
normally; physical counter/rate and qualified RTC mapping are preserved.
Tests exercise every error bit, overflow/drop generation, timestamp/maximum-lag
retention and UTC/RTC recovery. Startup TX yields while waiting for capacity,
with bounded write/flush deadlines. Baud changes keep FIFO disabled and clear
old receive/error state before resuming the IRQ. The typed interrupt binding
and strong `UART0_IRQ` symbol are present in both ARM images.

Health reports UART byte/error/overflow/generation counters, consumption lag
and `uart_timestamp_source: IRQ`. The actual formatter passes JSON tests with
maximum counters and extreme navigation metadata within its 4096-byte buffer.

**Hardware behavior remains unverified:** IRQ latency, receiver configuration,
UART fault/overflow recovery, PPS/LED behavior under load, RTC holdover and
concurrent HTTP/NTP startup need a BOOTSEL flash/test. Core isolation, DMA,
GSA/GSV statistics and other compatibility work remain listed in
[COMPATIBILITY.md](COMPATIBILITY.md). No new debug logging or serial-console
session was enabled; UART0 here is the GNSS input.

Timezone source checks remain unchanged: embedded IANA **2026e** / boundary
**2026f**, host IANA 2026e / upstream latest boundary 2026f. Rules cover
**2020–2050** with **301 zones / 73617 points / 1374 rings / 6723 transitions**.
Timezone arrays remain read-only in flash/XIP and all call sites remain in
HTTP/display presentation. UTC/PPS/NTP/RTC paths have no timezone calls, runtime
timezone download or TLS dependency. Neither ARM ELF contains C test helpers.

| Variant | Text/read-only | Data | BSS | ELF flash load |
| --- | ---: | ---: | ---: | ---: |
| L76K 0.2.4 | 1122312 | 4760 | 125532 | 1127076 |
| UBX 0.2.4 | 1102376 | 4760 | 125532 | 1107140 |

The timestamped byte channel accounts for the main BSS increase from 0.2.3.
It remains within the linked 512 KiB RAM region; BSS excludes runtime stack.

```text
404f51cb8e4a1549b874dafbd0a91533a9436978624a68321d45035b3ca84b5e  pico-time-rust-l76k.uf2
81444ccc0d6d3a0e9af834b6e1e24d836dcf4500f6af7919f4c6016d6bdb7fbd  pico-time-rust-ubx.uf2
```

Images, manifest and build log are preserved under ignored
`build/rust-pico-time/checkpoints/0.2.4-irq-uart-host-validated/`.


## Previous host-validated build: 0.2.3, hardware test pending

Version 0.2.3 supersedes the unflashed 0.2.2 image. The L76K remains on the
hardware-tested 0.1.2 image; BOOTSEL is not visible and no copy was attempted.

**62 native Rust tests**, **4 Python configuration tests**, native/test and
both ARM Clippy checks, both release builds and ELF/UF2 consistency checks pass
with warnings denied. The known upstream Cargo future-compatibility notice in
`proc-macro-error2 2.0.1` remains. All required C timezone/GPS/UBX host tests pass
with `-Wall -Wextra -Werror`; both original C firmware builds pass.

Message/PPS phase helpers are extracted from actual `main.c` and compiled only
into native test executables. **30,000 samples** match the C bootstrap window,
integer EWMA mean/variance, learned residual window, accuracy cap, negative
phase/sub-microsecond rounding and reset behavior. Host vectors cover learning
180 ms delivery, rejecting 700 ms bootstrap/delivery, resetting after loss,
and relearning a changed UART delay. UART/PPS availability now follows the C
10-second UTC-message timeout while physical PPS continues. Accuracy mode
uses the C microsecond jitter RMS/peak thresholds and update cadence.

The raw PPS/UTC label is distinct from the last qualified NTP reference.
Four accepted recovery pulses update the trusted edge/epoch/period; a rejected
new interval leaves the previous reference in place for its remaining 1.5 s
freshness window. Capture faults explicitly invalidate the trusted edge while
retaining the oscillator period/rate. NTP uncertainty and reference timestamps
use the trusted edge. RTC learning still requires GNSS recovery and the C
60-tick settle interval, which resets after interruption.

The onboard LED now follows raw UTC/PPS and PLL validity independently of
NTP recovery, as the C LED mode does. Later UART epoch changes are consumed
at the next physical edge. Tests verify a calendar correction cannot cause a
second mid-second LED transition, rejected intervals cannot replace a trusted
reference, precision expires on schedule, and normal UTC parity/RTC fallback
continues to pass. Tests of the actual health formatter confirm complete JSON
with the additional phase/window/accuracy/raw/trusted diagnostics.

**Arrival timestamp parity is not complete.** C records sentence start in the
UART IRQ; Rust's current buffered reader timestamps consumption. The phase
gate rejects off-phase delay, but cannot prove freshness for an old message
queued by a whole second. Hardware arrival timestamping/queue-age handling,
multicore isolation and hardware tests remain required before full parity.
No new image has been electrically or operationally tested on either receiver.

Timezone data is unchanged: embedded IANA **2026e** and boundaries **2026f**,
host IANA 2026e and upstream latest boundary 2026f, checked before compiling.
Range **2020–2050**; **301 zones / 73617 points / 1374 rings / 6723 transitions**.
Timezone calls remain only in HTTP/display presentation and arrays remain
read-only in flash/XIP; no runtime timezone download or firmware TLS was added.
Both ARM ELFs contain no C reference-test helpers.

| Variant | Text/read-only | Data | BSS | ELF flash load |
| --- | ---: | ---: | ---: | ---: |
| L76K 0.2.3 | 1120780 | 4712 | 64276 | 1125496 |
| UBX 0.2.3 | 1101068 | 4712 | 64276 | 1105784 |

```text
4eb537b6e2def9a316714d23237b43f0e50f7c9087b062f63c0df307e2df7510  pico-time-rust-l76k.uf2
e6011441fbe07d0c9de541582f6d2a1b948d66850dab042873d1b6221c8ceb71  pico-time-rust-ubx.uf2
```

Images and manifest/log are preserved under ignored
`build/rust-pico-time/checkpoints/0.2.3-phase-trusted-pps-host-validated/`.
Full compatibility remains in progress in [COMPATIBILITY.md](COMPATIBILITY.md).


## Previous host-validated build: 0.2.2, hardware test pending

Version 0.2.2 supersedes the unflashed 0.2.1 image. No new firmware has been
copied while awaiting physical BOOTSEL; the L76K remains on 0.1.2.

**54 native Rust tests**, **4 Python configuration tests**, native/test Clippy,
both ARM Clippy checks, both release builds and ELF/UF2 byte checks pass with
warnings denied. The existing upstream Cargo future-compatibility notice for
`proc-macro-error2 2.0.1` remains. Required C timezone/GPS/UBX host tests pass
with `-Wall -Wextra -Werror`; both original C firmware builds pass.

New native NAV-PVT, NAV-SAT and TIM-TP decoders match original `ubx.c` over all
payload lengths from 0 through 1024 with randomized fields. A streaming parser
comparison verifies noise, repeated sync prefixes, checksum corruption,
zero/oversized/extended frames and the full C 1024-byte payload bound, including
first-byte timestamp association. Both ARM images contain no C reference
helpers. Firmware enables the same UART1 PVT/SAT/TIM outputs as C, retaining
the prior NAV-PVT VALSET fallback. TIM-TP is diagnostic only; the original C
firmware likewise does not apply its quantization metadata to captured PPS.

UTC validity is separated from navigation position. Resolved UTC plus receiver
validity flags can remain usable when coordinates or navigation thresholds are
unavailable, matching C; invalid coordinates cannot replace the last valid
position used for timezone lookup. NMEA fractional metadata no longer rejects
an otherwise valid integer UTC second. PPS remains the phase reference.

L76K GGA checksum/time/quality/satellite checks and HDOP/altitude readout are
restored. Missing/malformed/nonfinite numeric measurements use finite -1
sentinels, while valid negative altitude is preserved. GGA navigation statistics
never gate RMC UTC acceptance. Host vectors cover malformed quality/counts,
checksum failure and UTC without coordinates. Health tests exercise actual
GGA rendering and extreme UBX metadata, retaining complete valid JSON within
the existing 4096-byte response buffer.

Live receiver output/configuration, updated GPIO edge bounds, RTC failure
injection/holdover, concurrent HTTP load and long-duration calibration remain
hardware tests. This checkpoint does not establish full C compatibility.
NMEA GSA/GSV reporting and learned message-latency policy remain outstanding,
along with the other items in [COMPATIBILITY.md](COMPATIBILITY.md).

Timezone source checks remain unchanged: embedded IANA **2026e** / boundary
**2026f**; host IANA 2026e / upstream latest boundary 2026f. Years **2020–2050**,
**301 zones / 73617 points / 1374 rings / 6723 transitions**. Database symbols
remain read-only in flash/XIP. Timezone calls are confined to HTTP/display
presentation; UTC timing/PPS/NTP/RTC paths have none. No runtime download or
firmware TLS dependency was added.

| Variant | Text/read-only | Data | BSS | ELF flash load |
| --- | ---: | ---: | ---: | ---: |
| L76K 0.2.2 | 1118756 | 4632 | 64196 | 1123392 |
| UBX 0.2.2 | 1098916 | 4632 | 64196 | 1103552 |

```text
eaafda65c20f895dac357d0b0e0118f11297b9702c2777b8b972ccbc739048db  pico-time-rust-l76k.uf2
084009f77f2aa45b9ee14cfc16fac9775e88623a93a99afc5faa53a343c59943  pico-time-rust-ubx.uf2
```

The images and manifest/log are preserved under ignored
`build/rust-pico-time/checkpoints/0.2.2-gnss-host-validated/`.


## Previous host-validated build: 0.2.1, hardware test pending

Version 0.2.1 supersedes the unflashed 0.2.0 image. The L76K still runs 0.1.2;
no firmware was copied while waiting for physical BOOTSEL. The root C firmware
sources and production behavior are unchanged.

**48 native Rust tests**, **4 Python configuration tests**, native/test Clippy,
both ARM Clippy checks, both release builds and ELF/UF2 byte checks pass with
warnings denied. The known Cargo future-compatibility notice for upstream
`proc-macro-error2 2.0.1` remains. Required C timezone/GPS/UBX host tests pass
with `-Wall -Wextra -Werror`, and both original C firmware builds pass.

The new native alpha-beta implementation matches the actual extracted C servo
for **60,000 samples** with drift, noise, outliers, ring wrap and initial rate
rails. C code is extracted from `main.c` and linked only into host tests; no C
reference helper is present in either ARM ELF. Capture recovery retains the
learned period/rate but clears sample history, matching C. Rejected physical
intervals remain in the 60-sample jitter/error envelope; a clock integration
test verifies they do not retune frequency and require four contiguous good
pulses to restore precision. NTP uncertainty now uses actual RMS/MAD/innovation
statistics rather than zero placeholders. Health diagnostics expose the C servo
and jitter fields.

NTP admission matches C's default **20 accepted requests per second**, with
malformed and rate-limited packets counted separately. Malformed packets do
not consume quota. The server copies only the fixed header and accepts
extension-bearing packets that fit its receive queue. Regression tests cover
all mode/version combinations, quota/reset boundaries, echoed origin stamps,
integer PPS/last-qualified-RTC reference timestamps, historical slew allowance
and expired holdover error preserved through coarse-calendar fallback.

HTTP now has **three listener tasks**, six socket resource slots (DHCP, NTP,
three HTTP workers and one spare), and `/index.html` as well as `/`. The actual
health formatter is tested for complete valid JSON in cold, locked, holdover
and large-counter states. Network startup and concurrent-load behavior of this
new pool still require hardware testing; the earlier failed trial used mixed
WPA2/WPA3 authentication, but that is not proof of its cause.

Timezone sources are unchanged and checked before the final build: embedded
IANA **2026e**, boundaries **2026f**; host IANA 2026e, upstream boundaries 2026f.
Rules cover **2020–2050**, with **301 zones / 73617 points / 1374 rings / 6723
transitions**. Database symbols remain read-only in flash/XIP. Timezone calls
remain confined to HTTP/display presentation; PPS, clock discipline, NTP and
RTC code have none. No firmware runtime timezone download or TLS was added.

| Variant | Text/read-only | Data | BSS | ELF flash load |
| --- | ---: | ---: | ---: | ---: |
| L76K 0.2.1 | 1113664 | 4520 | 64188 | 1118188 |
| UBX 0.2.1 | 1095036 | 4520 | 64188 | 1099560 |

```text
4cac8535b87940cbd1b66ac1ede445911fd2b204ed999a7c45f52449b8a643a5  pico-time-rust-l76k.uf2
c2506a273ae2d50d35ece83a17d0ec85c64e1a3204735f41e5eac87b6e3d3e1b  pico-time-rust-ubx.uf2
```

Both images and the manifest/log are preserved under the ignored
`build/rust-pico-time/checkpoints/0.2.1-servo-http-host-validated/` directory.
Full parity remains incomplete: see [COMPATIBILITY.md](COMPATIBILITY.md).


## New compatibility build: 0.2.0, hardware test pending

Both L76K and UBX UF2 images build with Rust 1.100.0 and pass ELF/UF2 byte
checks. The L76K remains on 0.1.2; neither new 0.2.0 image has been flashed.
The 0.1.2 L76K was still LOCKED, stratum 1, RTC and 32 kHz qualified, with
zero HTTP/NTP application errors at uptime 2805 seconds.

**40 native Rust tests** and **4 Python configuration tests** pass with Rust
warnings denied. Core/test Clippy and both ARM firmware Clippy checks pass
with `-D warnings`. The known upstream Cargo future-compatibility notice for
`proc-macro-error2 2.0.1` remains. All three required C host suites pass under
`-Wall -Wextra -Werror`; both original C receiver builds pass.

New tests link original C helpers into native host tests only, comparing
RTC phase median/MAD rejection, long-window drift regression, aging bounds,
OSF/alarm-safe status writes, holdover error/expiry, recovery, source selection,
continuity slew, 32 kHz qualification and NTP uncertainty/header behavior.
Production ARM ELF symbols contain no original C timing/uncertainty helpers.
Additional integration tests cover the first missing PPS without repeated
RTC epoch, six-hour trim gating/reset, both SQW polarities, coarse calendar
boot, physical-edge-bound failure, source expiry and actual health JSON
formatting at cold boot, lock, holdover and large counters. The HTTP response
buffer fits these payloads; formatter failures now return a counted HTTP 500
rather than truncated JSON.

The new firmware adds independent GPIO PPS brackets alongside PIO capture.
It demotes precision NTP quality if those physical observations are unavailable.
GPIO/SIO interrupts and PIO share the PPS pad strictly as inputs; hardware
validation of interrupt behavior and conservative placement bounds is pending.
RTC I2C transactions have deadlines. Calendar writes are read back before OSF
clear; aging writes are read back and followed by forced conversion. Unknown
write/conversion results invalidate RTC precision and pause calibration until
reboot. Hardware failure injection and the six-hour calibration run remain.

Timezone check: embedded IANA **2026e** / boundaries **2026f**, host IANA 2026e,
latest upstream boundary release 2026f. No regeneration was necessary. Years
**2020–2050**, **301 zones / 73617 points / 1374 rings / 6723 transitions**.
Timezone call sites are confined to HTTP/display presentation. Timing, PPS,
NTP, RTC and discipline have no timezone calls or runtime timezone downloads.
The large Rust timezone arrays remain read-only at flash addresses `0x100...`.

| Variant | Text/read-only | Data | BSS | ELF flash load |
| --- | ---: | ---: | ---: | ---: |
| L76K 0.2.0 | 1110712 | 3936 | 46068 | 1114652 |
| UBX 0.2.0 | 1092076 | 3936 | 46068 | 1096016 |

```text
dc7d6c253479c122fbd68c8b390821b9363efd874c55cf28d68a445d3a1ad600  pico-time-rust-l76k.uf2
df3a10544ab971834376f873471fde117940026825ed4f37f771ff910d192b2f  pico-time-rust-ubx.uf2
```

This is a compatibility checkpoint, not full parity. The alpha-beta servo,
DMA/multicore isolation, full GNSS metadata/quality gates, full HTTP API and
concurrency, timezone settings/movement policy, USB and optional broadcast
remain listed in [COMPATIBILITY.md](COMPATIBILITY.md). The tested 0.1.2
checkpoint and original C images are preserved under ignored build outputs.


## Hardware-tested indicator update: 0.1.2, Rust 1.100.0

Both receiver UF2 images cross-build with pinned Rust 1.100.0. The L76K image
was flashed to confirmed BOOTSEL USB serial `44E15817A454A436` and tested.
The user confirmed its onboard LED and TM1637 colon blink together and align
with the original C appliance. Both are now woken by hardware PPS capture and
share UTC odd/even phase. Source-state tests cover RTC solid, acquisition/off,
loss/recovery and timezone-independent phase.

Checks: **20 native Rust tests**, **4 Python configuration tests**, core/tests
and both firmware Clippy checks with `-D warnings`, both release cross-builds,
UF2 payload checks, and the root AGENTS.md C host tests/builds passed.

The first concurrent HTTP/NTP sample completed 16/16 health requests and
15/16 NTP replies; the appliance reported all 16 responses queued without send
errors. A subsequent NTP run passed **20/20** with RTT min/median/max
3.844 / 7.314 / 46.614 ms. The cause of the one earlier timeout is not established.
At uptime 205 s: GPS/PPS LOCKED, stratum 1, no rejected fixes, one successful
WPA2/AES join with no join failures/timeouts, RTC qualified, no TM1637 ACK errors,
and no HTTP/NTP application errors. The 32 kHz signal was present, measured at
32768.001175 Hz, with qualification still accumulating after the reflash.

Steady-state PPS-to-command/transfer completion diagnostics over 16 health
samples: LED 552 / 571.5 / 727 us; display 1712 / 1727 / 3496 us
(minimum / median / maximum). These are software completion times, not an
oscilloscope measurement of electrical edges. The first lock transition can
be later because the UTC message establishes validity after its PPS.

The 0.1.1 indicator build did not become reachable while using the driver's
default mixed WPA2/WPA3 mode. Version 0.1.2 explicitly matches the C firmware's
WPA2/AES settings and joined successfully. This is evidence of a corrected
configuration difference, not proof that it explains every prior startup failure.

Timezone data remains unchanged: IANA **2026e**, boundaries **2026f**, years
**2020–2050**, 301 zones / 73617 points / 1374 rings / 6723 transitions.
All timezone call sites remain presentation only; no runtime download or TLS.

| Current variant | Text/read-only | Data | BSS | ELF flash load |
| --- | ---: | ---: | ---: | ---: |
| L76K 0.1.2 | 1093812 | 384 | 42428 | 1094200 |
| UBX 0.1.2 | 1074768 | 384 | 42428 | 1075156 |

```text
1ada7bd80e457a98a1341acc22a4ef2a20e28d95a3bf40ee2f1693344e204a51  pico-time-rust-l76k.uf2
1767262355e0b9bf5e6fa504d220c6f9cfa0f8ebd61b8558d8a78db4b9a54556  pico-time-rust-ubx.uf2
```

The lockfile includes Windows/loom dependencies with Rust 1.95 minimums; they
are absent from the RP2350 and Linux clock-test build graphs. The toolchain pin
is nevertheless updated to 1.100.0 to cover the locked requirements, and the
packages declare Rust 1.95 as their minimum. Cargo also reports a separate
upstream future-compatibility warning in host build dependency
`proc-macro-error2 2.0.1` (private `proc_macro` re-export, Rust issue 127909).
It does not fail this compiler's build; it must be revisited before a future
toolchain update. There are no project Clippy/compiler warning failures.

The broader compatibility goal is still active; see [COMPATIBILITY.md](COMPATIBILITY.md).
The record below describes the earlier 0.1.0 image, not the installed 0.1.2 image.

## Earlier 0.1.0 validation record

Result: **both experimental images are ready for a hardware test flash**.
The L76K appliance has been flashed for initial hardware tests. The UBX appliance
remains on production C firmware. Serial/debug logging was not enabled. See the
hardware test notes below; this is not a production validation.

## Completed checks

| Check | Result |
| --- | --- |
| Rust 1.93.1 host tests, `RUSTFLAGS=-D warnings` | 16 passed |
| Private Wi-Fi CMake import regression tests | 4 passed |
| Host Clippy, core library and all test targets, `-D warnings` | Passed |
| RP2350 Clippy, UBX firmware release, `-D warnings` | Passed |
| RP2350 L76K/UBX release cross-builds, `-D warnings`, locked dependencies | Passed |
| Actual shared PIO instruction simulation over 24 hours | Zero timestamp reconstruction error; 86401 captures, over 1000 wraps |
| Actual PIO instruction simulation at varying pulse widths and forced wraps | Passed |
| Actual PIO FIFO stall simulation | Detected; confirms timebase restart is necessary |
| Servo update continuity and oscillator frequency estimation | Passed |
| RTC calendar roundtrip, invalid dates/BCD, 12-hour conversion | Passed |
| RTC holdover, learned frequency correction, SQW loss and expiration | Passed |
| RMC/UBX checksums, malformed input, bounds and parser recovery | Passed |
| NTP v3/v4 origin echo, UTC fractions, source/stratum and unsynchronized reply | Passed |
| 32 kHz qualification, report gaps and stale signal reporting | Passed |
| Rust timezone geographic selection, movement/borders, DST, non-hour offsets, ocean fallback and year bounds | Passed |
| Existing C timezone/GNSS validation/UBX host tests, `-Wall -Wextra -Werror` | Passed |
| Required `build-l76k-webfix` and `build-ubx-webfix` C builds | Passed |
| UF2 block structure, family, addresses and every ELF flash load byte | Passed for both images |
| `picotool info` target/image header inspection | RP2350, ARM Secure |
| `cargo fmt`, Python build helper syntax and whitespace checks | Passed |

The host test source is in `time-core/tests/`; its instruction simulator imports
the exact PPS program used by the firmware. Simulation establishes arithmetic
and state-machine behavior, not the phase calibration of real electrical edges.

## Timezone source check

Upstream `timezone-boundary-builder/releases/latest` returned **2026f**.
The embedded boundary release is **2026f**; the embedded and host IANA database
versions are both **2026e**. No regeneration or generated-data rewrite was needed.
The 1970-boundary dataset and rule years **2020–2050** were retained.

| Database content | Count |
| --- | ---: |
| Zones | 301 |
| Points | 73617 |
| Rings | 1374 |
| Transitions | 6723 |

Audit: timezone call sites are restricted to HTTP health/dashboard rendering and
the TM1637 display. There are none in PPS capture, UTC clock discipline, NTP
packet generation, RTC synchronization or holdover. No runtime timezone network
client, TLS dependency or timezone update service was added.

`arm-none-eabi-nm` marks the timezone arrays read-only at flash addresses
`0x100...`; the large database is not copied into RAM.

## Memory and images

Measured from the release ELF files using `arm-none-eabi-size`:

| Variant | Text/read-only bytes | Initialized data bytes | BSS bytes | ELF flash load bytes |
| --- | ---: | ---: | ---: | ---: |
| L76K | 1091192 | 312 | 42180 | 1091508 |
| UBX | 1072076 | 312 | 42180 | 1072392 |

Flash load size includes initialized data and segment alignment. BSS excludes
runtime CPU stack usage. Both images fit the Pico 2 W's 4 MiB flash and 520 KiB
SRAM. The linker uses the primary 512 KiB RAM banks and leaves SRAM8/9 available.

UF2 checksums for this build:

```text
dc3792f15cbdf1bab6918cb0cbc3bd72719c531c4a3252e06c6405d635a921f5  pico-time-rust-l76k.uf2
271c00bc51cf327677e64c2fa941b78998beca9684b5a7e2014a48a800a898ab  pico-time-rust-ubx.uf2
```

Files and the generated `manifest.json` are in `build/rust-pico-time/` and are
excluded from Git. Images contain private Wi-Fi settings; keep image downloads
private. See [README.md](README.md) for build, wiring, test limits and rollback.

## Initial L76K hardware test

The L76K Pico was positively identified in BOOTSEL by USB serial
`44E15817A454A436` before each UF2 copy. The installed final image has SHA-256
`dc3792f15cbdf1bab6918cb0cbc3bd72719c531c4a3252e06c6405d635a921f5`.

The first image could not join Wi-Fi because the host build helper imported
the CMake string-literal quotation marks as part of the SSID/password. This
was corrected by decoding the cache string once while preserving explicit
environment overrides. Four synthetic configuration tests cover this behavior;
private values were not logged or added to source control.

The corrected image reached `LOCKED` approximately 17–18 seconds after startup
and reported GPS fix, PPS, NTP stratum 1, a valid DS3231 calendar, aging value
`+5` and fresh 32 kHz reports. America/Chicago rendering was checked against
the UTC epoch and was correctly UTC−06:00, with IANA 2026e / boundaries 2026f.

The final restored image answered **30/30** NTP v4 requests with the expected
GPS reference, valid UTC receive/transmit stamps and echoed originate stamps.
Wi-Fi round-trip delay was 4.973 / 7.836 / 70.188 ms minimum / median / maximum.
Median NTP offset against this host was −3.692 ms; this is a network measurement,
not an independent calibration of PPS phase or absolute UTC accuracy. No NTP
send errors or rate limits were reported.

**HTTP testing is not a full pass:** 29/30 dashboard requests completed, with
one connection refusal. The single HTTP listener can refuse new connections
while busy or closing; `http_errors` remains zero because such rejected TCP
connections never reach the application. A three-worker listener trial did not
return to the network, including after a normal power cycle, and was reverted.
Restoring the earlier image reproduced successful startup. The cause of the
multi-worker startup failure has not been established. Retest any future HTTP
concurrency change on hardware before relying on it.

The corrected image's initial run qualified RTC holdover and measured 32 kHz
at 32767.995639 Hz. Reflashing clears software qualification, so qualification
must be learned again on the final run. The DS3231 aging register was retained.
GPS-loss failover, long-term accuracy and reconnection soak tests have not been
performed. The display colon's 500 ms refresh timer is not a PPS phase reference.

Raw test results, final health JSON and the private image manifest are saved in
the ignored `build/rust-pico-time/` workspace. No debug logging or serial
diagnostics were enabled.
