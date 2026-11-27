# ESP32-P4 32 kHz-only RTC holdover — 0.7.0

Version 0.7.0 implements the requested **DS3231 32.768 kHz → GPIO2** connection
and replaces the unflashed SQW proposal. It uses no SQW input for epoch, phase,
frequency or precision holdover. The RTC's square-wave output is disabled, and
its independent 32k output is enabled. Both UBX and L76K builds are available.
The UBX rev3.2 board has now been flashed over authenticated Ethernet OTA;
startup, physical 32k capture and GPS-based qualification passed as recorded below.

## Wiring and update

| DS3231 breakout signal | ESP32-P4-ETH connection |
|---|---|
| **32K / 32.768 kHz** | **GPIO2**, pin marked `2` |
| INT/SQW | Leave unconnected; disabled |
| SDA | GPIO7 |
| SCL | GPIO8 |
| VCC | 3V3 |
| GND | Shared GND |

GPIO2 is between GPIO3 and SCL/GPIO8 on the main header, verified against the
[Waveshare pinout/schematic](https://docs.waveshare.com/ESP32-P4-ETH/Resources-And-Documents).
It is GPIO number 2, not physical header position 2. The 32k output is open-drain:
use the module's pull-up or approximately 4.7 kohm to **3.3 V** if absent. GPIO2
is input-only with a weak pull-up; it is never driven as an output. The existing
I2C wiring remains unchanged. Keep the signal wire short.

Use **0.7.0** for this wiring. Released 0.6.0 firmware listened for 32k on GPIO10;
the superseded, unflashed 0.6.1 build assigned SQW to GPIO2 and is not the image
for this connection. No Pico firmware or wiring changes are part of this update.

## Acquisition and safety

- DS3231 control uses INTCN=1, alarm enables=0, BBSQW=0 and EOSC=0, preserving
  CONV. Thus it does not emit SQW. Status EN32k is enabled and read back. Existing
  aging trim, oscillator-stop and alarm status are preserved. Only a verified
  GPS-disciplined calendar write can acknowledge OSF. No automatic aging-register
  trimming is added; frequency compensation is applied in served software UTC.
- The P4 PCNT peripheral counts rising edges. Each 16,384-count high-limit event
  clears the hardware counter; two events create one 32,768-cycle report. There
  are approximately two counter IRQs/second, not 32,768 GPIO interrupts. A 1 us
  glitch filter rejects short input glitches.
- Each callback brackets a hardware count read with the monotonic timer. The
  post-limit count bounds IRQ latency: counts 0–2 and the read bracket must give
  a conservative bound <=100 us. A 31 us cycle allowance covers the accepted
  report-period range. Count-read/latency/queue faults discard qualification;
  queued events older than 100 ms are rejected. PCNT ISR/control functions run
  in IRAM so flash-cache operations do not mask reception.
- There is no SQW GPIO IRQ, ETM event, capture timer or polarity discovery. ELF
  checks confirm the old `on_sqw` and `p4_rtc_edge` functions are absent. The
  existing high-resolution timers/ETM path still capture GPS PPS and provide
  ordinary monotonic reads.

A 32k signal supplies rate and continuous cycle counts, not an absolute UTC
second. The new propagation model learns its UTC alignment from qualified GPS:

1. After PPS settling, four accepted 64-report blocks qualify oscillator
   frequency against the original PPS servo. ML interpolation never trains it.
2. Qualified GPS supplies fractional UTC at report timestamps, regardless of
   where the report falls within a GPS second. Predicted report-to-report UTC
   progression is checked using the measured oscillator frequency. Thirty-two
   stable alignment samples qualify the epoch mapping.
3. Each report represents exactly one nominal RTC second. During GNSS loss,
   report sequence advances the saved epoch; the monotonic timer interpolates
   between reports, and learned frequency error corrects accumulated RTC drift.
   The I2C calendar does not invent a precise second boundary.

Allow roughly **six minutes** of good GPS/PPS and continuous 32k input from a
cold start (60 settled intervals + 4×64 reports + 32 alignment samples). No GNSS
at boot means coarse calendar/stratum 16, even with a good battery calendar and
32k waveform. All calibration/epoch state is RAM-only and must requalify after
restart. GPS recovery requires fresh rate/alignment calibration for the next
RTC outage, while GPS resumes normal time service.

Sequence gaps, stale signal, >100 us qualified period steps, over-budget IRQ
latency, queue/capture faults, I2C loss, OSF, invalid calendar or a GPS epoch
change discard precision qualification. The counter period continues to track
local-timer/RTC rate during holdover; unproven cycle continuity is not repaired
by guessing missing whole seconds.

## UTC, NTP and uncertainty

GPS remains stratum 1 / `GPS ` while qualified. Qualified 32k holdover uses
stratum 2 / `RTC ` and the same continuous UTC/slew and recovery policies as
before. The shared internal precise-RTC quality enum retains its legacy SQW
name; that is a numeric policy class, not a physical SQW dependency.

Reference error includes GPS UTC uncertainty and the anchor capture bound.
Current capture/alignment jitter and the conservative frequency uncertainty
(minimum 5 ppm) contribute to holdover uncertainty. The shared 100 ms error or
24-hour policy expires synchronized service, whichever occurs first, while
retaining a coarse estimate. This does not promise 24 hours of usable precision.
No timezone conversions enter timing, oscillator calibration or RTC writes.

## Diagnostics

The dashboard replaces SQW displays with 32k report/qualification and UTC
alignment information. It reports learning while a frequency estimate is still
unavailable, instead of displaying a misleading zero Hz. `/api/health` identifies
`rtc_input: "32KHZ"` and reports:

- `rtc_32k_gpio`: 2; `rtc_32k_reports`: about one report/second when input is good.
- `rtc_32k_present`, `rtc_32k_qualified`: signal freshness and frequency validity.
- `rtc_32k_epoch_valid`, `rtc_32k_alignment_samples`: UTC mapping readiness.
- `rtc_32k_capture_bound_ns`, `rtc_32k_epoch_fraction_ns`: capture allowance and
  learned fractional UTC at a report (not an assumed SQW phase).
- `rtc_32k_queue_drops`, `rtc_capture_faults`, current input level, frequency
  error/uncertainty and holdover age/error.

`rtc_qualified` reports usable precision holdover readiness, including expiry
when holdover is active. Legacy `rtc_sqw_*` fields are disabled/zero with GPIO
−1 and level −1. The legacy SQW phase-valid/offset fields remain false/zero.

## Validation completed

- Normal and ASan/UBSan/float-cast-overflow P4 suites pass with C11
  `-Wall -Wextra -Werror`, including GNSS/ML/NTP, RTC, OTA/upload/startup,
  hardware timestamp adapter and malformed packet/fuzz/interleaving tests.
- RTC tests validate the no-SQW register configuration, retained aging and
  OSF/calendar safety; arbitrary and near-second-boundary counter phase;
  calibrated **+10/-10 ppm** oscillator rates; correct UTC and stratum-2 NTP
  without SQW; continuity faults, large period steps, latency excess, signal
  loss, I2C/OSF faults, report sequence wrap, cold boot without GPS, conservative
  expiry, GPS recovery and fresh requalification.
- The actual PCNT callback is compiled with mocked hardware and queue fault
  injection, normal and sanitized. Tests verify two-half-count reporting,
  latency brackets, count-read failure, queue failure and sequence wrap.
- Actual C formatter tests cover a ready 32k-only RTC HOLDOVER/stratum-2 snapshot,
  new diagnostics and explicitly disabled SQW. Embedded dashboard JS and Chrome
  local fixtures pass learner states, desktop/mobile/expanded layout checks and
  the GPIO2 report display. These are host fixtures, not physical board results.
- The isolated real chronyd `-x` host fixture passes interleaved NTP
  (basic=1/interleaved=3). No host clock adjustment is made.
- Required timezone, GPS validation and UBX host tests pass with warnings as
  errors, and both required Pico C variants build. Pico source and firmware
  images are unchanged. ELF text/BSS: L76K 1,152,804/68,912 bytes;
  UBX 1,121,728/77,000 bytes.

## Build handoff

The embedded and local IANA versions and latest upstream boundary release were
checked before compilation: **2026f** throughout. No regeneration was needed.
Data still covers **2020–2050**: **301 zones**, **73,617 points**, **1,374 rings**,
**6,721 transitions**. All timezone symbols are in `.flash.rodata`/XIP. P4
lookup calls remain solely in presentation formatting outside the timing mutex.

| P4 application | Flash image bytes | Actual `.dram0.bss` bytes |
|---|---:|---:|
| UBX rev1 (0.x/1.x) | 1,323,856 | 35,888 |
| UBX rev3 (3.x) | 1,325,248 | 35,888 |
| L76K rev1 (0.x/1.x) | 1,324,320 | 34,848 |
| L76K rev3 (3.x) | 1,325,712 | 34,848 |

All images fit the 1,966,080-byte OTA slot. BSS excludes the linker flash-rodata
padding that aggregate GNU size counts as BSS. Release JSON files record
receiver, revision range, layout and image hashes. UART/PCNT cache-safe capture,
Ethernet transmit serialization and OTA rollback are enabled; TLS stays disabled.
No new flash logging or runtime download/training service is added.

Connected UBX rev3.2 board application: `build-p4-ubx-rev3/pico_time_p4.bin`.
Use this application for OTA, not the merged factory image. Application SHA-256:
`deb43a9619ee968bdf0b974fccab0fa54c819de793644dc2b1a94944b558057e`.
L76K uses its corresponding `build-p4-l76k-<revision>/` image. Detailed manifests,
local browser fixtures/screenshots and test/build logs remain ignored under
`build/p4-070-*` and `/tmp/p4-070-*`; no credential or build artifact is tracked.

## Physical verification

The UBX rev3 application above was uploaded to `10.254.0.11`. The server
verified the image, rebooted into `ota_0`, and confirmed startup (`pending_verify`
false). Health reported version 0.7.0, `rtc_input: "32KHZ"`, GPIO2 for 32k and
GPIO −1 / absent for SQW. Raw reports advanced approximately once per second.

The actual RTC signal passed all four frequency blocks and UTC alignment;
full readiness was first observed at uptime **352 seconds**. Both
`rtc_32k_qualified` and `rtc_32k_epoch_valid` were true, and `rtc_qualified`
remained true at the final observation. The measured rate was approximately
**32767.984 Hz**, or **-0.492 ppm** against the GPS/PPS servo.
The final IRQ capture allowance was 32.9 us; this is an engineering bound,
not a measured absolute UTC accuracy claim.

GPS/PPS remained LOCKED and NTP served stratum 1 / GPS throughout. Ordinary
NTP packets passed LI/stratum/refid/origin checks; live chrony reported
`Interleaved: Yes`, four valid replies and three good replies. Thirty dashboard
requests ran concurrently with sixteen valid NTP replies while 32k reports
continued. RTC capture/queue, UART, PPS capture and HTTP error counters stayed
zero. Live desktop/mobile Chrome checks passed and displayed GPIO2 report
statistics. Timezone rules/boundaries remained 2026f / America/Chicago. The final
browser check also verified the qualified epoch/holdover-ready display.

Calibration and 32k physical capture are verified on this UBX board. A controlled
physical GNSS-loss/recovery test, extended holdover measurement, independent
absolute UTC accuracy measurement and L76K-board hardware verification remain
pending; NTP was not deliberately forced into RTC holdover during this flash.
Full traces and screenshots remain in ignored `build/p4-070-device-*` files.
