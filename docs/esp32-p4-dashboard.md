# ESP32-P4 monitoring dashboard — 0.9.0

The dashboard now prioritizes the readings needed for routine monitoring:

- Sync state, UTC snapshot and NTP stratum.
- Estimated UTC uncertainty, with network delay explicitly excluded.
- GPS fix/PPS reception and satellite count.
- RTC holdover readiness and calibration progress.
- Hardware packet timestamp availability, requests received and interleaved replies.
- P4/RTC frequency offsets in ppm and ppb; the RTC's available frequency uncertainty.
- PPS/RTC/UART/NTP timestamp fault counters, explicitly since boot.

The main screen has four status cards, a frequency-tracking panel, a timing
integrity panel and short UTC uncertainty/PPS prediction-residual histories.
Full readings are retained in four expandable groups: clock/discipline, GPS,
RTC/holdover and network/system. Unavailable receiver quantization correction
stays a diagnostic item rather than appearing as a failing primary clock state.

Frequency offset, interval MAD and prediction residuals are not labelled as
formal oscillator stability or absolute UTC accuracy. Allan deviation/TDEV are
not implemented. A zero MAD is shown with the 100 ns capture-tick limitation,
not as proof of a perfect clock. The P4 raw frequency offset is only shown when
GPS-locked; it is identified as compensated in served UTC. RTC frequency offset
is shown as a calibrated estimate, with its available ppm uncertainty.

## Runtime behavior

The complete asset is `esp32_p4_ntp/main/dashboard.html`, embedded as a
null-terminated string in `.flash.rodata` by ESP-IDF `EMBED_TXTFILES`. It replaces
the single large escaped C literal. No fonts/scripts/CDN, runtime downloads,
server-side rendering, flash logging, local storage or analytics are added.
The hardware UTC/RTC/NTP/servo paths are unchanged from 0.8.1.

The browser retains at most 120 snapshots in RAM. Charts use actual device
uptime on the horizontal axis, break across missing/invalid data or gaps over
six seconds, and reset when device uptime goes backwards. Uncertainty history
continues during holdover even when the PPS sequence stops. They represent
sampled diagnostics, not a continuous record of every PPS edge.

Polling has one fetch in flight, a four-second deadline, a two-second delay after
completion, hidden-tab pause and exponential failure backoff up to 30 seconds.
Device strings are inserted with `textContent`, never injected as HTML. Stale
snapshots are dimmed and explicitly labelled historical; the primary sync state
becomes unknown. The page never advances a synthetic local clock between server
snapshots. Newly increasing timing faults create a one-minute notice; existing
since-boot counts remain visible without pretending every historical event is a
current outage. Unsynchronized time, RTC holdover, Ethernet loss and RTC OSF have
explicit current-state notices. The UI uses native keyboard-accessible details,
visible focus indicators, text status labels and responsive layouts down to 320 px.

## Build and validation

ESP-IDF **6.0.1**, C warnings treated as errors. Every image was checked to contain
the exact current **35,738-byte** asset followed by its null terminator. Linker
symbols are in `.flash.rodata`, with unchanged DRAM BSS from 0.8.1:

| Variant | Application flash image | Actual DRAM BSS |
|---|---:|---:|
| UBX rev3 | 1,352,080 bytes | 36,824 bytes |
| UBX rev1 | 1,350,688 bytes | 36,824 bytes |
| L76K rev3 | 1,352,080 bytes | 35,784 bytes |
| L76K rev1 | 1,350,688 bytes | 35,784 bytes |

UBX rev3 application SHA-256:
`5176c8c195560294050c6cee6bdc6563f901bc6547bbbd2fdfb170d19d71d499`.

Timezone sources checked before compilation: embedded/local IANA **2026f** and
embedded/latest upstream boundaries **2026f**. No regeneration. Rules remain
**2020–2050**, **301 zones**, **73,617 points**, **1,374 rings**, **6,721 transitions**
in flash/XIP. Geographic/rule calls remain presentation-only. Required timezone,
GPS validation, UBX host tests and both Pico C builds pass. Pico L76K text/BSS:
**1,152,852 / 68,912 bytes**; UBX **1,121,776 / 77,000 bytes**.

The full P4 normal/sanitized host suite passes. Actual embedded JavaScript tests
cover ppm/ppb formatting, correction-unavailable states, chart gaps, restart reset,
PPS-stopped holdover history, fresh/historical data, fault notices and the single
polling timer. Actual C health formatting remains bounded and valid. Real Chrome
preview tests exercise healthy, holdover, acquisition, missing RTC, network loss,
recovery and new faults at desktop, 390 px mobile and 320 px expanded-detail
widths, with no page overflow or clipped values. Hardware NTP engine/chronyd
interoperability, OTA, RTC and timing regression tests remain passing.

## Physical update

Version 0.9.0 was installed through authenticated Ethernet OTA at `10.254.0.11`.
The 0.8.1 RTC reconstruction/priority fix and receiver-invalid qErr classification
are retained. The preceding 0.8.1 load test recorded 721 PPS snapshots over 12
minutes, zero RTC capture/read/bound/queue errors, and uninterrupted qualification
after 348 seconds; see [the capture-fix handoff](esp32-p4-rtc-capture-fix.md).
Post-update monitoring and current dashboard screenshots are under ignored
`build/p4-090-*` artifacts. Final on-device verification follows below.

The final image confirmed startup in `ota_0` with pending verification cleared.
Post-update monitoring captured **421 PPS snapshots over seven minutes**, including
**179 dashboard-load snapshots**, with no host request failures. GPS/PPS remained
LOCKED. RTC qualified at uptime **348 seconds** and retained qualification.
RTC capture/read/bound/queue, UART, HTTP and MAC timestamp fault counters remained
**zero** throughout this run. This includes the larger 35.7 KB dashboard payload.

Final checks passed for 12 ordinary UTC/GPS/stratum-1 NTP replies, complete HTTP
responses, valid JSON, 2026f/America/Chicago presentation and real chronyd
interleaved replies. The deployed page was tested at desktop/mobile widths with
RTC ready, all diagnostic groups expanded, and live history samples present.
Receiver qErr remains explicitly unavailable; no invalid correction was applied.
Live screenshots: ignored `build/p4-090-live-desktop.png`,
`build/p4-090-live-mobile.png` and expanded-detail counterparts. Detailed build
manifest, health, OTA state and monitoring logs remain under ignored
`build/p4-090-*`. Physical GPS-loss holdover and failed-boot/power-loss rollback
were not performed as part of this dashboard update.
