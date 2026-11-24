# ESP32-P4 DS3231 / UBX baud build handoff

Application **0.2.0**, built 2026-11-23 with ESP-IDF 6.0.1. This update adds
optional DS3231 support and changes the UBX UART from 115200 to **38400 baud**,
matching the existing Pico UBX appliance. L76K retains its 9600 → 115200 setup.

## Wiring and behavior

Existing GPS wiring stays TX → P4 GPIO5, RX → GPIO4, PPS → GPIO6, common ground.
The DS3231 uses 3V3, GND, SDA → GPIO7, SCL → GPIO8, INT/SQW → GPIO9 and optional
32kHz → GPIO10. Pull-ups must go to 3.3 V. See the
[DS3231 data sheet](https://www.analog.com/media/en/technical-documentation/data-sheets/ds3231.pdf)
and [project wiring](../esp32_p4_ntp/README.md). No display is required or driven.

The bounded I2C adapter runs without holding the timing mutex. It configures
1 Hz SQW/battery operation and enables 32 kHz output. Calendar decoding validates
BCD, Gregorian dates, 12/24-hour mode and the supported 2000–2099 range. A stopped
oscillator or invalid calendar cannot qualify. GPS repairs invalid calendars or
errors of at least five seconds; readback must match before OSF is cleared.
Alarm flags and the existing signed aging register are preserved. Temperature
and aging are reported, but automatic aging-register trimming is not added.

SQW edges use GPIO ETM into a third GPTimer capture latch, separate from PPS
capture and software reads. Dual-polarity discovery, the shared robust phase
filter and frequency regression qualify SQW against settled GNSS. Captures with
backlog/queue errors, invalid intervals, repeated outliers or stale status lose
qualification. Hardware counts 16,384 rising 32 kHz edges per PCNT event; two
events produce each 32,768-cycle timestamp report. The shared 64-second / four-
good-block filter reports frequency qualification. It does not steer UTC or
replace SQW. Missing 32 kHz does not prevent SQW holdover.

GNSS/PPS remains stratum 1 / GPS. Qualified RTC holdover is stratum 2 / RTC,
with growing uncertainty and the existing 100 ms / 24-hour maximum policy.
A 5 ppm minimum frequency-uncertainty allowance can expire precision much sooner
(roughly five hours depending on initial error). Expired or unavailable precision
uses LI=3 / stratum 16. A valid battery calendar at cold boot supplies coarse UTC;
phase/frequency learning must be reacquired after reboot. The health endpoint
and dashboard distinguish LOCKED, HOLDOVER, acquisition, RTC/32 kHz presence and
qualification. Local-time presentation retains its last known zone during GNSS
loss; timing, calendar synchronization, NTP and holdover always remain UTC.

## Built images

All four variants compile with project warnings treated as errors. Factory
images are merged for offset **0x0**; application-only images use **0x10000**.
`rev1` targets silicon 0.x/1.x; `rev3` targets 3.x. They are not PCB labels.

| Receiver | Silicon | App flash-image bytes | Static BSS bytes | Factory bytes | Build directory |
|---|---|---:|---:|---:|---|
| UBX | rev1 | 1,226,128 | 15,680 | 1,291,664 | `build-p4-ubx-rev1/` |
| UBX | rev3 | 1,227,248 | 15,680 | 1,292,784 | `build-p4-ubx-rev3/` |
| L76K | rev1 | 1,229,680 | 14,640 | 1,295,216 | `build-p4-l76k-rev1/` |
| L76K | rev3 | 1,230,800 | 14,640 | 1,296,336 | `build-p4-l76k-rev3/` |

Static BSS sums the named `.bss` sections; it excludes flash-mapping dummy
sections, initialized data, dynamic driver allocations and task stacks. ELF
version 0.2.0, factory payload offsets and read-only timezone tables were checked.
No HTTP client or TLS handshake symbols are linked. The unchanged SDK baseline
crypto objects are not a runtime TLS client.

Factory SHA-256:

```text
ubx  rev1 14ef8c94b45a0ce28cb7bb0397ae403e24f417ef8ad986a81f4a755476ffe826
ubx  rev3 88e41c89c189caf1a2d9d516935468b1d483b46d0488d19f7beb88b5713f3b98
l76k rev1 f0f5421897411c7befe43cee08658b04889bf8bfe2f44dd26323e86c2e648c1c
l76k rev3 9082bb300ba52e160794da2a0a9277b1cb010bcc665163cfcf1803eb799e54f3
```

The ignored `build/p4-rtc-build-manifest.json` records the same artifact data.

## Validation and limits

- `bash esp32_p4_ntp/tools/test.sh`: existing GNSS/NTP suite and new RTC suite
  pass normally and with ASan/UBSan/float-cast-overflow checks, all with
  `-std=c11 -Wall -Wextra -Werror`.
- RTC cases cover every supported calendar day, malformed BCD/dates, 12-hour
  decoding, OSF-safe verified writes/readback failure, alarm/aging preservation,
  missing/failing I2C, settled qualification, repeated outliers, GPS recovery,
  RTC stratum-2 NTP, holdover expiry, SQW loss, and cold-boot coarse UTC.
- A +10 ppm simulated RTC is trained for 900 s; after 600 s of holdover its
  compensated UTC remains within 2 ms of the simulated reference. This is a
  software model test, not a hardware accuracy measurement.
- 32 kHz tests cover four-block qualification and stale/missing report rejection.
- `python3 esp32_p4_ntp/tests/test_dashboard.py`: actual embedded JS passes
  healthy, holdover, oscillator-stop, absent-RTC, unsynchronized/offline states
  and one polling timer. Shell syntax and whitespace checks pass.
- Required timezone/GPS-validation/UBX C host suites pass with warnings denied;
  both original Pico firmware builds pass.

No P4 was flashed or serial console opened. Electrical wiring, actual PCNT/ETM
capture, I2C failure recovery, RTC holdover/UTC accuracy and Ethernet operation
on the physical board remain to be verified. These images are ready for that
hardware test; host tests do not establish absolute timing accuracy.

## Timezone sources

Before compiling, embedded and host IANA **2026e** and embedded/latest upstream
boundary **2026f** matched. No regeneration was required. The flash/XIP tables
remain **2020–2050**, **301 zones**, **73,617 points**, **1,374 rings** and
**6,723 transitions**. Call-site audit finds geographic/rule conversion only in
HTTP presentation, outside the timing mutex. RTC, PPS, NTP, holdover and clock
discipline contain no timezone lookup or runtime timezone/TLS download.
