# ESP32-P4 dashboard and GNSS parity update — 0.5.1

This update implements the requested P4 dashboard/diagnostic expansion, additional
GNSS telemetry, and learned GNSS-message/PPS association. Both receiver variants
build for both supported silicon families. Only the connected UBX rev3.2 P4 is
in scope for flashing; the Pico appliances and L76K P4 hardware are not flashed.

## Behavior

- Dashboard groups UTC/source/stratum, reception, local time, RTC/holdover,
  satellites, PPS/association, calibration, uncertainty, Ethernet/NTP and system
  counters. It supports mobile widths, expandable details, single-flight fetches,
  hidden-tab pause, stale readings and bounded retry backoff. Text uses
  `textContent`, without remote assets or runtime downloads.
- UBX NAV-SAT supplies satellite/constellation totals and used counts; TIM-TP
  supplies raw pulse metadata. Both are enabled on UART1 in the RAM-only receiver
  configuration. NAV-PVT remains the only UBX UTC acceptance path. TIM-TP
  freshness means a decoded, recent message, not independent pulse qualification;
  its raw flags describe applicability of the raw qErr field. No qErr correction
  is applied to the PPS edge or served UTC.
- L76K GSA supplies DOP, and ordered complete GSV cycles supply visible totals.
  GSV cycles expire after ten seconds; a multipart sequence must finish within
  three seconds. A mixed GN total supersedes individual talker totals to avoid
  double-counting. NMEA constellation-used counts are unavailable. GP talker
  totals can include SBAS; mixed GN totals cannot identify constellations.
- Satellite diagnostics expire after ten seconds; DOP and TIM-TP after three.
  Diagnostic messages cannot refresh the navigation fix or qualify UTC.
- Association starts with the existing preceding-PPS 900 ms limit. Eight
  distinct accepted PPS epochs train a bounded 17-sample median/MAD latency
  estimate. The residual window is then 25–50 ms. Duplicates do not retrain;
  rejected samples do not widen the window. A three-second UTC interruption,
  PPS gap/fault, or accepted epoch discontinuity restarts training. Recovery
  retains the shared consecutive-good-pulse requirement and UTC continuity.
- Health JSON retains existing fields and adds telemetry validity, metadata,
  association state/rejections, RTC phase/frequency history and UTC uncertainty
  components. PPS components are unavailable for other sources; the qualified
  clock total remains displayed. Separate bounded 8 KiB HTTP/serial response
  buffers avoid larger task-stack requirements. UART failures have distinct FIFO,
  receive-buffer, framing and parity counters.

## Startup reception correction

The first 0.5.0 hardware test observed one UART fault around OTA boot confirmation
and a brief reacquisition. The prior build disabled `CONFIG_UART_ISR_IN_IRAM`.
ESP-IDF's UART Kconfig explicitly warns that this disables reception interrupts
for long periods during flash operations and can lose data. The new satellite
output increases UART traffic. Version 0.5.1 enables the IRAM UART ISR; the build
script updates cached configurations as well as new defaults, and packaging
rejects an image without this setting. A 0.5.1 startup test through 95 seconds
showed no UART/capture faults or association rejections. This supports the flash
stall explanation; the original aggregate UART counter did not identify the
individual error type.

## Build and timezone data

ESP-IDF 6.0.1. Upstream timezone-boundary-builder latest release, embedded
boundary version, local IANA source and embedded rules are all **2026f**.
The upstream release was checked before building. Data did not change and was
not regenerated: **2020–2050**, **301 zones**, **73,617 points**, **1,374 rings**,
**6,721 transitions**. ELF symbol checks put all timezone tables in read-only
flash/XIP. The only P4 timezone lookups are in health/presentation formatting,
outside the timing mutex. No timezone calls occur in GNSS/PPS discipline, RTC
synchronization, holdover or NTP timestamp generation. TLS transport stays off.

| P4 application | Flash image bytes | `.dram0.bss` bytes |
|---|---:|---:|
| UBX rev1 (0.x/1.x) | 1,316,928 | 37,600 |
| UBX rev3 (3.x) | 1,318,320 | 37,600 |
| L76K rev1 (0.x/1.x) | 1,317,232 | 36,560 |
| L76K rev3 (3.x) | 1,318,624 | 36,560 |

All applications fit the 1,966,080-byte OTA slot. GNU `size`'s aggregate BSS is
not the P4 RAM figure: it includes `.flash_rodata_dummy`; the table reports the
actual `.dram0.bss` section. UBX rev3 application SHA-256:
`7b00303604e142bdaf9bbd19093f87dfc4dc4210140a387b986baedb75547e77`.
Release JSON files carry each application/factory image's hash and silicon range.

Required Pico regression builds also pass: L76K ELF text 1,152,804 bytes,
BSS 68,912 bytes; UBX ELF text 1,121,728 bytes, BSS 77,000 bytes. No Pico flash
was performed.

## Validation

- Host C tests use `-std=c11 -Wall -Wextra -Werror`; timezone, GPS validation and
  UBX tests pass, as do both required Pico C builds.
- P4 normal and ASan/UBSan tests pass for GNSS/clock/NTP, RTC, update identity,
  packet timestamping/interleave and the new diagnostics tests. Tests cover
  truncated metadata, GSA validation, incomplete/out-of-order/stale GSV,
  mixed-talker overlap, latency outliers, duplicate training suppression,
  changed-delay relearning and capture faults.
- Actual health formatter and dashboard JS pass fresh/stale/locked/holdover/
  unavailable cases; OTA handler, startup, uploader, MAC adapter and existing
  malformed-frame/fuzz tests pass. An isolated real chronyd 4.8 fixture reports
  interleaved NTP. All chrony checks use `-x`; they do not alter the host clock.
- Live browser checks render the P4's real page/JSON at 1280 px desktop and
  390/320 px mobile widths, including expanded details, without horizontal
  overflow or clipped values. Screenshots remain in ignored build storage.

## Live final-image verification

The final UBX rev3 image above was uploaded using the existing private key to
`10.254.0.11`. Upload verification succeeded and the device confirmed startup;
`pending_verify` is false. The final image is in `ota_0`.
Across 89 health samples from uptime 4–95 seconds, every observed state was
`LOCKED`. GPS fix/PPS and stratum 1 / `GPS ` replies were present. NAV-SAT and
TIM-TP counters increased at approximately 1 Hz; metadata remained fresh.
The learned UART delay was about 72.5 ms with a ±25 ms residual window and
zero rejected associations. The warmed clock reported approximately
123 µs engineering uncertainty, without an independent UTC accuracy claim.
All four individual UART error counters, the aggregate UART counter, capture
faults, queue drops and HTTP errors stayed zero through boot confirmation.

Five ordinary NTP requests passed LI/stratum/refid/origin checks. Chrony 4.8
reported `Interleaved: Yes`, four valid replies and three good replies from the
real P4; MAC RX/TX and interleaved counters advanced without timestamp faults.
Another 60 dashboard requests ran concurrently with 30 valid NTP replies,
with no increase in error counters. This is a short functional load check,
not sustained capacity testing. The live browser checks passed again against
the final image. Timezone reporting remained `America/Chicago`, UTC−06:00,
rules/boundaries 2026f. RTC presence/calendar remained valid; SQW/32k are absent.

Detailed health traces, chrony output, browser screenshots and full build
manifests remain in ignored `build/p4-051-*` files; no keys or build artifacts
are added to Git.

## Remaining scope and limits

RTC SQW/32 kHz accessible-pin remapping, automatic aging-register trim and the
optional TM1637 display remain separate work. Independent GPIO low/high placement
brackets are not implemented on P4; the UI labels them unavailable and separately
shows the hardware capture mapping bound. RTC detection/calendar reads are tested,
but the current wiring does not provide SQW/32 kHz, so live precision RTC
qualification and holdover are not claimed. L76K P4 hardware testing, deliberate
failed-boot rollback, sustained high-load testing and independent absolute UTC
accuracy measurements remain pending. Reported uncertainty and MAC mapping bounds
are engineering estimates, not certified end-to-end accuracy.
