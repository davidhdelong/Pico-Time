# ESP32-P4 PoE Ethernet timing appliance

Hardware-timestamped PTP grandmaster operation is available on wired Ethernet.
The PTP page offers PTP 2.0 and 2.1 for the same Layer 2, two-step, end-to-end
profile. PTP is disabled by default. [PTP architecture and configuration](PTP.md)

The `0.15.7-dropout-test` build compares the serving PLL with the two-state
Kalman filter and a rolling fit of phase and oscillator rate to qualified GNSS
PPS captures. The fit retains up to 64 edges and drops the oldest half when
clusters of same-sign residuals suggest the frequency model has changed.
After 60 valid updates, all three predictors take the same starting edge for
each 1, 30, 60 and 300 second forecast. Their estimates are frozen for that
interval and scored against the later PPS edge. Reference gaps and rejected
observations interrupt unfinished forecasts.

**Clock & discipline** and `kalman_shadow` in `/api/health` show paired RMS,
the regression rate and empirical coverage of its nominal three-sigma
prediction interval. The API also reports peak errors and mean prediction
bounds. The regression uses a 100 ns residual noise floor. The nominal
interval assumes a constant rate over the forecast and can miss real drift.
Statistics accumulate in RAM until reboot. The experiment leaves NTP, PTP,
and RTC holdover on the existing clock path.

Open **PPS dropout test**, choose 30, 60 or 300 seconds, and enter the device
update key to start. The test takes the latest qualified models at one GPS
PPS edge, withholds subsequent updates from those copies, and scores them
against each later hardware-captured edge. It reports RMS, peak and signed
error through the end of the gap, plus regression uncertainty coverage.
A missing or unqualified reference ends the test early. The physical GPS,
production clock, and RTC remain in normal operation. The experiment measures
open-loop drift and error at the first returning edge. It does not run the
production RTC failover or measure settling after GPS reacquisition.

`GET /api/dropout` returns the latest run, kept in RAM until reboot or the
next run. Send a bodyless `POST /api/dropout?seconds=60` to start or
`POST /api/dropout?action=cancel` to stop. Both POST commands require
`X-Update-Key`. Only one test may run at a time.

This test build also checks Delay_Req timestamps after dequeue and retains
the PTP UTC models needed to date queued events at their capture time.
[PTP timestamp handling and diagnostics](PTP.md)

ESP-IDF 6.1.1 firmware (application 0.15.3) for the ESP32-P4-ETH / ESP32-P4-POE-ETH board family in
the supplied Amazon listing (ASIN B0FN7JQ2V8). Board wiring follows the
[Waveshare schematic](https://files.waveshare.com/wiki/ESP32-P4-ETH/ESP32-P4-ETH-datasheet.pdf).
The internal RMII MAC uses the onboard IP101 PHY, GPIO31 MDC, GPIO52 MDIO,
GPIO51 reset and external RMII reference clock on GPIO50. The remaining RMII
pins match ESP-IDF's ESP32-P4 default pin assignment. PoE power conversion is
handled by the board/module; Ethernet firmware needs no separate PoE setting.

This project is separate from the Pico firmware and ESP32-C6 comparison
monitor. No existing device needs an update to use the P4 server.

## 0.15.0 deployment check

The UBX rev3 appliance was updated over Ethernet with the NTP broadcast build. The boot supervisor confirmed OTA slot `ota_1`, and the appliance locked to GNSS PPS. Eight unicast NTP probes returned stratum 1 GPS replies. The appliance recorded hardware NTP timestamps and sent its first scheduled broadcast with zero broadcast errors. The PTP dashboard and status API were reachable and PTP stayed disabled. On-wire PTP accuracy and RTC holdover were outside this deployment check.

## Features and limits

- Separate L76K and UBX / NEO-F10N builds, one receiver per server.
- Rising PPS captured by GPIO ETM directly into a hardware GPTimer at 10 MHz
  (100 ns ticks). A separate, equally clocked GPTimer supplies ordinary clock
  reads, so software cannot overwrite the PPS capture latch. At startup, 64
  read triplets calibrate their offset using the narrowest bracket; that bound
  and tick allowance contribute to uncertainty. The origin stays fixed thereafter.
- Validated UTC date/time from NMEA RMC or UBX NAV-PVT. A frame must associate
  with the preceding PPS within 900 ms during bootstrap. After eight distinct
  PPS-associated messages, a median/MAD filter learns UART latency and tightens
  the residual window to 25–50 ms. Rejected samples cannot widen the window;
  a three-second UTC-message interruption or PPS fault/gap restarts learning. Four good consecutive intervals qualify
  the reference. Robust interval rejection and alpha-beta frequency tracking
  discipline the clock; the existing UTC continuity/slew logic is reused.
- IPv4 Ethernet DHCP, UDP/123 NTP v3/v4 clients, stratum 1 / `GPS ` when locked,
  stratum 2 / `RTC ` during qualified DS3231 holdover.
  Malformed requests are rejected and clients are limited to 16 replies/s per
  address in a bounded 32-entry table. The table is an overload guard, not an
  authentication boundary.
- Local HTTP dashboard and `/api/health` show UTC, timezone, lock status,
  uncertainty, GPS/PPS, Ethernet and error counters. Everything is served
  locally with no browser CDN or firmware download client.
- Embedded timezone rules/boundaries remain presentation-only, in flash/XIP.
  No Wi-Fi credentials, internet time source, HTTPS client or TLS transport is
  used. TLS transport is explicitly disabled in the SDK configuration.
  ESP-IDF's baseline crypto initialization may still link platform crypto
  objects; no TLS handshake/client code is required by this application.

Optional DS3231 support uses the **32.768 kHz output on GPIO2**, without SQW.
The P4 counts rising edges in hardware and produces one report per 32,768 pulses.
Qualified GPS/PPS supplies the initial fractional UTC alignment and rate
calibration. After calibration, the counter advances that saved UTC alignment
during GNSS loss, with stratum 2 / `RTC ` and bounded uncertainty growth. A
valid battery calendar by itself provides coarse UTC, not precision holdover.

Frequency qualification uses four good 64-report blocks after PPS settling,
followed by 32 stable UTC alignment samples. Allow about six minutes of good
GPS/PPS and uninterrupted 32k input from a cold start. Counter/latency/sequence
faults, missing 32k input, stale I2C status, oscillator stop and invalid calendar
remove precision qualification. The shared 100 ms estimated-error/24-hour
holdover policy remains, with a conservative 5 ppm frequency-uncertainty floor.
No claim is made that all 24 hours will be usable.

SQW is disabled at the DS3231 and has no P4 capture pin, timer, GPIO interrupt
or epoch dependency. The DS3231 retains the signed aging register on backup
power. Calibration and epoch learning are held in RAM and requalify after a
restart. Local-time presentation retains the last known timezone during GNSS
loss. RTC, GNSS, servo and NTP operations use UTC. The RTC is optional, and
no TM1637 display is required or driven.

### Automatic RTC aging trim

Version 0.13.1 measures the RTC's 32 kHz rate against GPS in parallel with
the existing holdover estimator. Each hardware counter report represents
32,768 oscillator cycles. The test fits the change in accumulated phase
against GPS UTC using up to 192 points, spaced at least 120 seconds apart.
It adds a bound for correlated capture and GPS timing errors to the fit
uncertainty. GPS loss, a discontinuity, RTC invalidation or a changed
aging register starts a new observation window.

The **RTC & holdover** panel and `rtc_trim_test_*` health fields report
observation time, the rate estimate, uncertainty and the next eligible step.
An adjustment requires fresh GPS lock, qualified RTC holdover data, at least
six hours of fit data, uncertainty at most 0.05 ppm and an offset at least
three times its uncertainty. The lower end of the estimated error magnitude
must also exceed half the nominal 0.1 ppm trim step to avoid reversing trim
near zero. The firmware changes the aging register by one LSB at a time.

Version 0.13.2 reads each trim back and verifies a forced DS3231 temperature
conversion. It relearns the holdover mapping and starts a new six-hour
observation window after each adjustment. The separate holdover frequency
estimator continues to compensate residual oscillator error. A failed write,
readback or conversion pauses further automatic trim until reboot, and RTC
holdover must requalify from fresh observations. The `rtc_aging_pending`,
`rtc_aging_failed`, `rtc_aging_adjustments` and `rtc_aging_failures` fields
show the operation state and counters.

The 0.13.2 UBX rev3 deployment at `10.254.0.11` confirmed OTA slot `ota_1`
and resumed GPS stratum 1. The new observation window started with aging
offset zero and no trim faults. All 30 live NTP probes passed with hardware
timestamps. The first automatic register adjustment awaits six hours of
qualified measurements from this boot.

The first read-only UBX rev3 deployment (0.13.1) at `10.254.0.11` confirmed OTA slot `ota_0`,
GPS stratum 1, and qualified 32 kHz holdover. The trim test collected three
points over its first 294 seconds. All 30 NTP checks returned GPS stratum 1
with zero new capture faults, timestamp fallbacks or send errors.

NTP uses MAC RX/TX timestamps when its MAC-to-UTC mapping is qualified,
with interleaved NTP and software fallback. PTP uses the same UTC timebase
and requires hardware timestamps for timing packets.
Capture/timer resolution is not an absolute UTC accuracy certification;
physical accuracy and network asymmetry require independent measurement.

## Dashboard and GNSS diagnostics (0.5.0+)

The dashboard now groups served UTC, reception, local time, RTC/holdover,
satellites, PPS/association, calibration, UTC uncertainty components, Ethernet
packet timing, and system counters. Details expand on demand. It keeps one
request in flight, pauses polling in hidden tabs, marks retained readings stale
on failure and backs off to 30 seconds. Text is inserted with `textContent`.

UBX NAV-SAT supplies visible/used constellation counts. TIM-TP reports week,
TOW, signed quantization error in picoseconds, flags and reference metadata;
valid GPS-locked UTC forecasts can correct their uniquely matched next PPS
(0.8.0+); invalid, stale, unlocked or mismatched corrections are ignored.
TIM-TP never qualifies UTC. UBX NAV-DOP supplies PDOP, HDOP, VDOP and TDOP.
NAV-PVT supplies fallback PDOP when NAV-DOP is unavailable. The dashboard
shows Time DOP when a fresh UBX fix and a valid TDOP reading are present.
L76K GSA supplies PDOP, HDOP and VDOP, and complete, ordered GSV cycles
supply visible satellite totals. Incomplete/stale cycles are excluded; mixed GN
totals take precedence over overlapping individual talkers. NMEA talker counts
are not per-satellite deduplication across signal bands; GP may include SBAS.
The used count per constellation is available only from UBX NAV-SAT.

Metadata has its own freshness checks (DOP/TIM-TP three seconds, satellite
summaries ten seconds). Metadata never refreshes a fix or UTC. `/api/health`
retains existing fields and adds association learning/rejections, satellite/DOP,
TIM-TP, RTC phase/frequency history, and UTC uncertainty components. The health
and serial status responses use separate bounded 8 KiB static buffers rather
than increasing task-stack use. Independent GPIO low/high placement brackets
are still unavailable on P4 and are labelled as such. Version 0.7.0
introduced 32 kHz-only RTC holdover on GPIO2. The optional physical display
remains separate work.

See [the 0.5.0 implementation and verification handoff](../docs/esp32-p4-parity-update.md).

## 32 kHz-only RTC input (0.7.0+)

Connect DS3231 **32K/32.768 kHz → GPIO2**. Leave INT/SQW unconnected.
SDA→GPIO7, SCL→GPIO8, VCC→3V3 and shared GND remain unchanged. The independent
32k output is enabled and verified over I2C. INTCN is enabled with both alarms
disabled and battery SQW disabled, so INT/SQW does not produce a square wave.
Output configuration and calendar writes preserve the aging register. Only a
verified UTC calendar write can acknowledge OSF.

GPIO2 is input-only with a weak pull-up; use the breakout's existing pull-up or
about 4.7 kohm to **3.3 V** externally when absent. PCNT counts only rising
edges and filters sub-microsecond glitches. Two 16,384-count high-limit events
produce one full 32,768-cycle report. There are about two PCNT IRQs per second,
not 32,768 GPIO interrupts. Cache-safe ISR/control settings keep capture alive
during flash operations. A bracketed post-limit count reconstructs the reset
edge and bounds its uncertainty; a report with an unproven/>100 us bound, queue fault or stale processing
cannot qualify holdover.

GPS/PPS calibrates both rate and the fractional UTC at a counter report.
A qualified 32k report then advances the saved nominal second while the calibrated
frequency corrects RTC drift. This is a counter-based UTC propagation model;
I2C calendar reads do not create an assumed second boundary. SQW is never used.
Counter sequence gaps, period steps over 100 us after qualification, signal loss,
I2C/OSF faults and GNSS epoch changes discard the learned mapping. On GPS recovery,
fresh rate/alignment calibration is required while GPS again serves time.

The RTC dashboard now reports 32k frequency/epoch qualification, GPIO2, report
count and input level. JSON identifies `rtc_input: "32KHZ"` and exposes
`rtc_32k_reports`, `rtc_32k_pin_level`, `rtc_32k_queue_drops`,
`rtc_32k_epoch_valid`, `rtc_32k_alignment_samples`, `rtc_32k_capture_bound_ns`
and `rtc_32k_epoch_fraction_ns`. Legacy SQW fields are explicitly disabled/zero
with GPIO −1; the old SQW phase field is not repurposed as a physical phase.
See [the 0.7.0 implementation/build handoff](../docs/esp32-p4-rtc-32k.md).

## Bounded learning time discipline (0.6.0+)

The original alpha-beta servo remains the baseline, with the Pico's gains
(alpha 1/8, beta 1/64), median/MAD interval rejection, UTC continuity and shared
GNSS recovery/RTC holdover policy. A separate **online supervised linear
regression** learns slow PPS-frequency drift; it is not a neural network or a
new UTC reference. Training uses accepted intervals only while GNSS UTC/PPS is
qualified. It uses neither NMEA arrival latency nor network/client offsets as
clock-frequency training targets.

Every 16 accepted intervals form an averaged training block. A rolling window
of up to 32 blocks fits frequency versus elapsed sample time. After at least
eight blocks, each one-second forecast is scored against the next PPS interval
**before** that interval enters training, alongside the actual alpha-beta
one-step forecast. With 64 fresh validation samples, learning engages after
30 consecutive accepted PPS updates with more than a 15% reduction in mean
squared prediction error. It disengages after 30 consecutive updates with
a reduction of 5% or less. Training restarts after source loss or a clock fault.

Only 25% of the learned prediction difference is applied, limited to ±2 ppm
(2,000 ns per nominal second). Normal transitions ramp the correction by at
most 25 ns per accepted interval, including the return to zero. A failed
guard, invalid model or source loss removes the correction immediately.
GPS still determines
phase and epoch; the model cannot promote stratum, replace missing PPS, extend
RTC holdover or lower uncertainty. Any difference from the baseline period is
added to the conservative frequency/age uncertainty allowance. RTC 32k
calibration uses the baseline PPS servo to avoid feedback.

The **Time Discipline** panel and `/api/health` expose the baseline period,
median/MAD, gains, innovation/rate, served period, learning state, block and
validation progress, forecast errors, learned correction and drift. Learning
state is `TRAINING`, `VALIDATING`, `ACTIVE`, or `BASELINE`. Guard counts and
training history belong to the current learning session and reset with it.

All training data and coefficients stay in bounded RAM, without periodic flash
writes or network training services. No temperature predictor is enabled: the
DS3231 sensor is not treated as the P4 oscillator's temperature. Synthetic
100 ns-quantized PPS tests demonstrate a benefit for the tested slow-drift/noise
profiles; board accuracy and improvement require hardware measurement after
flashing. See [the implementation/build handoff](../docs/esp32-p4-learning-discipline.md).

## Wiring

Use GPIO numbers printed on the P4 board, not physical header positions or
the C6 monitor's D0/D1 pins. Camera/audio/display/SD peripherals are unused.

| Receiver signal | P4 board connection |
|---|---|
| GPS TX | GPIO5 (server UART RX) |
| GPS RX | GPIO4 (server UART TX) |
| GPS PPS / TIMEPULSE | GPIO14 |
| GPS ground | GND |
| GPS power | Supply appropriate for the receiver breakout |

For NEO-F10N, GPIO14 is input-only with both internal pulls disabled.
TIMEPULSE shares SAFEBOOT_N and must not be loaded low at receiver startup. See the
[u-blox integration manual](https://content.u-blox.com/sites/default/files/documents/NEO-F10N_IntegrationManual_UBXDOC-963802114-12193.pdf).

Signal levels must be 3.3 V. Share ground, keep PPS wiring short, and do not
connect two receiver outputs together. Board USB/PoE supplies power separately.
Only one host should drive the receiver's RX configuration input at a time.

Optional DS3231 connections (GPIO numbers, not header positions):

| DS3231 signal | P4 connection |
|---|---|
| VCC | 3V3 |
| GND | GND |
| SDA | GPIO7 |
| SCL | GPIO8 |
| INT/SQW | **Leave unconnected; disabled** |
| 32kHz / 32K | **GPIO2** (firmware 0.7.0+, pin marked `2`) |

Version 0.7.0 assigns GPIO2 exclusively to the **32.768 kHz output**.
Use the pin labelled `2`, between GPIO3 and SCL/GPIO8; this is a GPIO number,
not header position 2. [Waveshare pinout/schematic](https://docs.waveshare.com/ESP32-P4-ETH/Resources-And-Documents).
Earlier released firmware (0.6.0 and below) used 32k GPIO10 and SQW GPIO9;
the superseded, unflashed 0.6.1 build assigned SQW to GPIO2. Use **0.7.0** for
the requested 32k-to-GPIO2 wiring.

SDA/SCL and the open-drain 32k output must pull up to **3.3 V**. Use module
pull-ups or external pull-ups if absent (about 4.7 kohm for 32k). Do not connect
5 V pull-ups. The shared I2C pins serve unused onboard peripherals; DS3231
address is 0x68. Calendar writes repair invalid/OSF calendars or errors of at
least five seconds using disciplined UTC, verify readback and preserve trim.
No SQW wire is used for frequency calibration or precision holdover.

L76K startup sends its baud command at 9600, switches to 115200, and enables
1 Hz GGA/GSA/GSV/RMC output using the Pico project's existing PCAS commands. A
receiver already at 115200 can accept the subsequent configuration there.

UBX startup expects **UART1 at 38400 baud**, matching the current Pico UBX
appliance, and sends a RAM-only UBX-CFG-VALSET:
NAV-PVT, NAV-SAT and TIM-TP at 1 Hz, UART1 UBX output, and a positive 1 Hz / 100 ms TIMEPULSE on
the UTC grid. It does not overwrite flash configuration or antenna/user delay
calibration. Older receivers that lack VALSET need separate configuration.
The UBX build requires the receiver's matching configuration ACK before
accepting UTC; a NACK or absent ACK leaves it unqualified and is reported as
`receiver_configured: false`. Incompatible settings or absent UTC messages
leave the server unqualified.
The keys follow [SparkFun's receiver library](https://github.com/sparkfun/SparkFun_u-blox_GNSS_v3/blob/main/src/u-blox_config_keys.h).

## Serial diagnostics without Ethernet

The board's USB-UART console runs at **115200 baud** (separate from the GPS
UART at 38400). Diagnostics are on demand; no continuous debug stream is
enabled. `status`, `gps` and `pins` are read-only:

- `status` followed by Enter prints the same health JSON as `/api/health`.
- `update-key` prints the persistent network-update key over USB serial only.
  Save it privately; it survives normal reboots and application OTA updates.
- `gps` prints a bounded 2048-byte snapshot of received GPS bytes in hex/ASCII.
- `pins` prints GPIO4/5/14 configuration, then samples GPIO14 independently for
  three seconds and reports high/low levels, transitions and raw IRQ edges.
  This diagnostic sampling never supplies clock timestamps or discipline.
- `gpspoll` requests UBX-MON-VER and sends the same volatile NAV-PVT enable
  command used by the Pico. It does not save settings or qualify UTC. Use
  `gps` and `status` for the response; the regular configuration gate remains.
- `ppsprobe` requires a fresh navigation fix and compares three-second floating,
  weak pull-up and weak pull-down samples after receiver startup. Raw edges
  remain counted but are withheld from timing discipline during the probe.
  Normal input bias is restored afterward and the clock must reacquire. Do not
  power-cycle the GPS during this explicit bias test.

`fix` describes fresh navigation data independently of UTC qualification.
A valid NMEA fix in a UBX build does not bypass the NAV-PVT/configuration gate;
`receiver_configured`, `synced` and stratum indicate timing qualification.
UART receive bytes, valid UBX/NMEA frames, configuration attempts/ACK/NACK and
raw PPS edges are separate counters. If there is no configuration ACK, the
firmware retries at five-second intervals. It first sends the documented
NMEA-PUBX-CONFIG UART1 protocol-enable command at the existing 38400 baud, then
its RAM-only UBX configuration. No saved configuration or calibration is erased.

See [serial bring-up results](../docs/esp32-p4-serial-validation.md) for the
current hardware findings. GPIO4 is marked RESERVED in the IDF GPIO dump because
the UART driver owns that TX pad; this does not mean it is a flash-memory pin.

## Build

Tested with **ESP-IDF 6.1.1**, using its native CMake/Ninja build and official
ESP32-P4 toolchain. PlatformIO's installed platform lacks a P4 board definition;
the C6 monitor's PlatformIO target is not reused or modified.

Check out Espressif tag v6.1.1, install its ESP32-P4 tools, and source export.sh. Then run from the repository root:

```sh
. /path/to/esp-idf/export.sh
bash esp32_p4_ntp/tools/build.sh l76k rev1
bash esp32_p4_ntp/tools/build.sh ubx rev1
bash esp32_p4_ntp/tools/build.sh l76k rev3
bash esp32_p4_ntp/tools/build.sh ubx rev3
```

`rev1` covers **silicon 0.x/1.x**; `rev3` covers **silicon 3.x**. These are
silicon versions, not PCB version labels. ESP-IDF 6 requires distinct binaries
for the two families. Check the chip revision before choosing a flash image.
The previously tested board is silicon **3.2**, which uses `rev3`.
Version 0.12.0 was deployed over authenticated OTA to that UBX rev3.2 board.
Live checks covered GPS/PPS lock, RTC qualification, MAC timestamps, chrony
interleaving, and NTP service during repeated history requests. [Espressif chip revision configuration](https://github.com/espressif/esp-idf/blob/v6.1.1/components/esp_hw_support/port/esp32p4/Kconfig.hw_support).

Outputs live under `build-p4-<receiver>-<silicon>-idf6.1.1/`. Defaults use DIO, 40 MHz,
a conservative 4 MB flash layout and no credential files. The rev3 build uses
PSRAM for diagnostic history when available. Timing-critical allocations stay
in internal RAM, and the timezone database stays in flash. Larger physical flash does not need to
be enabled for this layout.
Each directory contains `pico_time_p4.bin` (application, USB offset **0x20000**) and
`pico_time_p4.factory.bin` (merged bootloader/partition/application image for
offset 0x0). The factory image is generated from the exact IDF flash manifest.
`pico_time_p4.release.json` records the receiver, supported silicon range,
layout, image sizes and SHA-256 hashes. The build uses `sdkconfig.hwntp` to enable the required Ethernet transmit
mutex as well as OTA rollback when upgrading an existing build directory.
Packaging rejects a build without transmit serialization, cache-safe UART RX or rollback.
UART RX interrupts run from IRAM so flash operations such as OTA boot
confirmation do not mask reception. The build script also updates these
required settings in an existing build configuration.

## Hardware packet timestamps and interleaved NTP (0.4.0+)

The P4 configures the Ethernet MAC's experimental IEEE 1588 timestamp
API for all receive frames and hardware transmit capture. NTP and PTP share
the MAC timestamp engine and require no additional GPS/RTC wires. IPv4 unicast NTP requests use
a bounded Ethernet-to-NTP queue, preserving the driver receive timestamp.
DHCP, ARP, HTTP and other traffic retain the normal esp-netif/lwIP path.
The standard UDP/123 listener remains as fallback for packets that are not
intercepted, including IP options/fragments processed by the stack. IPv6 NTP
service is not added by this feature. Raw and lwIP transmissions share IDF's
Ethernet transmit mutex.

The MAC clock is initialized once to a free-running epoch, not stepped to UTC.
The NTP worker brackets eight MAC-clock reads with GPTimer reads every 250 ms
and selects the narrowest bracket. A fit over up to 32 recent observations
maps MAC timestamps to GPTimer time. Excessively wide samples, resets,
implausible ratios, stale mappings and excessive estimated error disable
hardware use. Packet
conversion then uses a current immutable snapshot of the GPS/RTC-disciplined
UTC clock. Queued timestamps never rewind shared discipline/holdover state.
The mapping error is estimated; it is not a hardware cross-capture guarantee.

For ordinary NTP, the response contains the current request's receive time and
an estimated current transmit time. For clients negotiating **RFC 9769
interleaved NTP**, a response carries the previously captured actual transmit
time. The server retains at most 64 timestamp pairs, separated by client IP,
not port, with a one-hour lifetime. Cookies are consumed once. Clock-generation
or time-quality changes invalidate saved pairs. Missing timestamps, cache
expiry/eviction and insufficient clock quality fall back to basic NTP rather
than inventing a hardware timestamp. NTPv3 clients receive basic v3 replies;
NTPv4 clients negotiate interleaving implicitly.

Example chrony configuration for a server at 10.254.0.11:

```conf
server 10.254.0.11 iburst xleave
```

If the client's own NIC supports hardware timestamps (`ethtool -T eth0`), it
can additionally use `hwtimestamp eth0` with its actual interface name. That
controls the **client's** packet timestamps; it does not enable the P4 feature.
Check `chronyc -n ntpdata 10.254.0.11` for `Interleaved: Yes` after several
exchanges. The P4 health endpoint supplies the server-side capture counters.

| Health field | Meaning |
|---|---|
| `ntp_hw_supported` / `ntp_hw_enabled` | Capability / successful MAC setup |
| `ntp_clock_map_valid` | A recent clock mapping passes the acceptance checks |
| `ntp_clock_map_bound_ns` | Estimated additional error at the latest mapping anchor; individual packets can have larger age-dependent error |
| `ntp_hw_rx` / `ntp_hw_tx` | Hardware timestamps captured and successfully mapped, including TX captures from basic replies |
| `ntp_basic` / `ntp_interleaved` | Successfully sent response modes |
| `ntp_timestamp_fallbacks` | Requests lacking usable hardware RX and/or TX timestamps |
| `ntp_timestamp_faults` / `ntp_raw_queue_drops` | Missing TX capture / queue-pressure diagnostics |

The displayed clock uncertainty still describes UTC discipline. NTP root
dispersion additionally includes mapping error and the retained transmit
stamp's uncertainty. MAC timestamps remove software packet-processing jitter;
they do not remove GPS/clock-model error, uncalibrated PHY latency, switches,
network asymmetry or client-side timestamp error. Measuring absolute UTC
accuracy requires an independently calibrated reference.

Host tests cover frame checksums and malformed inputs, affine mapping,
immutable UTC conversion, cookie matching/replay/expiry/eviction/collisions,
receiver/quality/failure cases, Ethernet callback buffer ownership and a real
isolated `chronyd -x` client. Run the optional chrony interoperability test with
`python3 esp32_p4_ntp/tests/test_chrony.py`; it uses loopback/private runtime
files and does not set the host clock. Live MAC RX/TX capture and chrony
interleaving have been verified on the UBX rev3.2 board after OTA installation.
See the
[hardware timestamp build handoff](../docs/esp32-p4-hwntp-build.md).

### Wired chrony snapshot

On November 27, 2026, a wired chrony client selected the UBX P4 as its
stratum-1 GPS source. Its last eight polls had replies (reach 377), and
`chronyc ntpdata` reported `Interleaved: Yes` with kernel timestamps on the
client. The source fit covered 388 seconds.

| Measurement | Reading |
| --- | ---: |
| Client tracking RMS offset | 1.05 µs |
| Latest measured offset magnitude | 1.86 µs |
| Source sample standard deviation | 1.62 µs |
| Round-trip peer delay | 88 µs |
| Client poll interval | 64 s |
| Latest source sample estimated error | ±167 µs |

These figures describe one client and network path. The offset and sample
spread describe tracking relative to the selected server. The estimated
error includes the source's reported uncertainty and the network delay
allowance. Absolute UTC accuracy requires independent calibration.

## Optional NTP broadcast (0.13.0+)

The default build serves unicast NTP. To also send RFC 5905 NTPv4 mode 5
announcements on Ethernet, build an opt-in image. For example, for the
UBX revision 3 appliance:

```sh
bash esp32_p4_ntp/tools/build.sh ubx rev3 --ntp-broadcast
```

Use the normal receiver and silicon arguments for your appliance. The
opt-in application is in the corresponding build directory with the
`-broadcast` suffix. The example produces
`build-p4-ubx-rev3-idf6.1.1-broadcast/pico_time_p4.bin`. For a direct IDF build the
equivalent setting is `-DP4_NTP_BROADCAST=1`.

The existing NTP task sends an unauthenticated UDP/123 packet about every
64 seconds to the DHCP subnet's IPv4 broadcast address. Announcements use
GPS/PPS-qualified stratum 1 time and a software transmit timestamp. The
root dispersion includes a 5 ms allowance for software transmit timing.
Broadcast pauses if Ethernet, the IPv4 lease, or qualified GPS/PPS is
unavailable. Unicast stays available and continues to support qualified RTC
holdover. Enabled builds report `ntp_broadcast_sent` and
`ntp_broadcast_errors` in `/api/health`.

Clients need explicit broadcast receive support. Chrony clients continue to
use unicast, including `xleave`. Check for UDP packets from the P4 with NTP
version 4 and mode 5 on the appliance's local subnet.
[RFC 5905 broadcast operation](https://www.rfc-editor.org/rfc/rfc5905.html#section-3) ·
[Chrony broadcast support](https://chrony-project.org/doc/4.8/chrony.conf.html#broadcast)

## Ethernet firmware updates (0.3.0+)

The initial transition from 0.2.x needs **one USB flash of the factory image**.
It installs an OTA-aware bootloader and a new partition table. Application
images now start at **0x20000**, not the old 0x10000. Do not write an app-only
0.3.0 image over the old layout. USB boot, GPS/PPS, and RTC operation have
been verified on the UBX rev3.2 board. Authenticated Ethernet uploads and startup confirmation have
also been verified on that board. Rollback decisions are covered by host tests.
A deliberately failed boot or power-loss rollback has yet to be exercised on
the physical device. See the
[OTA release verification notes](../docs/esp32-p4-ota-build.md).

The 4 MB layout contains unchanged NVS/PHY regions, OTA selection data at
0x10000, and two 1,966,080-byte slots: `ota_0` at 0x20000 and `ota_1` at
0x200000. The running image is not overwritten during an application upload.
No bootloader or partition-table updates are accepted over HTTP.

After initial USB installation:

1. At the 115200-baud USB console, enter `update-key` and save the key privately.
   It is randomly generated and stored in NVS, never exposed by HTTP, included
   in source/build files or automatically printed in logs. Normal OTA retains
   it; re-flashing a merged factory image can erase NVS and regenerate the key.
2. Open `http://<device-IP>/update` from the dashboard's Firmware update link.
3. Choose **`pico_time_p4.bin`**, the application-only file for the same receiver
   and compatible silicon family. Never upload `.factory.bin` or a Pico UF2.
4. Enter the update key and upload. The device streams to the inactive slot,
   validates the whole image through ESP-IDF, selects it only after success,
   responds and restarts. Reopen the dashboard after about 30 seconds.
5. Inspect `GET /api/update`: version/receiver/slot should match the image,
   `pending_verify` should become false after startup checks. Verify UTC/PPS,
   HTTP and NTP again. NTP availability can pause during flashing/reboot.

Uploads require a 64-character per-device key in the `X-Update-Key` header.
Use a trusted local network: this is HTTP, so the key and upload are not
transport-encrypted. Do not expose the update endpoint to the Internet.
Image checksum/SHA-256 validation detects corruption; secure-boot signatures
and eFuse anti-rollback are not configured by this feature.

Before erasing the inactive slot, the handler rejects missing/wrong keys,
oversized images, invalid headers, wrong chip/revision, receiver mismatch and
incompatible update metadata/layout. Interrupted, timed-out and corrupt
uploads cannot select a new boot image. In-flight updates are serialized;
a second upload is refused while a restart or startup verification is pending.

On an OTA image's first boot, the application waits 20 seconds and checks
progress of the GNSS, PPS-processing and bound NTP tasks during the last
10 seconds, with the HTTP routes registered and update-key storage available.
It confirms the image only if those checks pass; otherwise it requests IDF
rollback. Boot crashes/resets before confirmation also trigger IDF rollback.
GPS fix, RTC presence, Ethernet carrier and DHCP are not requirements for
startup confirmation; losing an external signal must not cause a boot loop.
This is a startup check, not a continuous external time-accuracy test.

An optional host uploader avoids putting the key in shell history:

```sh
python3 esp32_p4_ntp/tools/upload.py http://10.254.0.152 \
  build-p4-ubx-rev3-idf6.1.1/pico_time_p4.bin --key-file /private/path/p4-update-key
```

Omit `--key-file` to enter the key through a hidden prompt. The host tool
checks device/receiver readiness, sends a raw binary body and refuses HTTP
redirects. The firmware has no update downloader, periodic update check,
HTTP client or TLS dependency. Timezone data still updates only through host
builds and the complete application image.

## Flash and verify

Flashing is a separate action. Identify the **P4's** USB-UART device first;
do not use the connected Pico's serial port. The build output prints the
appropriate esptool command. With the correct build directory and port:

```sh
idf.py -C esp32_p4_ntp -B build-p4-l76k-rev1 -p /dev/ttyUSB_P4 flash monitor
```

Use the actual P4 device path in place of the example. Select the receiver
and silicon directory that matches your hardware. Its DHCP hostname is
`esp32-p4-time`; find the lease in the router or read the console's dashboard
URL. No mDNS `.local` name is configured.

After acquisition, verify valid health JSON, `LOCKED`, fix/PPS present,
stratum 1 / `GPS ` NTP replies, timezone versions and expected local zone,
complete dashboard loads with no new HTTP errors, and zero queue/capture
faults. With an RTC attached, verify `rtc_present`, `rtc_calendar_valid`, `rtc_32k_present`
and eventually `rtc_qualified`; the dashboard shows Learning/Qualified and any
oscillator-stop condition. Optional `rtc_32k_present` and `rtc_32k_qualified`
distinguish signal presence from the longer frequency qualification. Allow
about six minutes of uninterrupted GPS/PPS and 32 kHz input. The RTC needs
PPS settling, four 64-report frequency blocks, and 32 UTC alignment samples.
Then test PPS and UART loss/recovery and Ethernet disconnect/reconnect. After
qualified GNSS is lost, expect HOLDOVER, stratum 2 / `RTC `, and increasing
`holdover_age_s` / `holdover_error_ns`. Without a qualified RTC, or after loss
of the 32 kHz input or error-budget expiry, expect unsynchronized LI=3 /
stratum 16. Holdover and GPS recovery are covered by host tests. A controlled
physical GPS outage and independent UTC accuracy measurement remain open.

## Tests

```sh
bash esp32_p4_ntp/tools/test.sh
python3 esp32_p4_ntp/tests/test_dashboard.py
python3 esp32_p4_ntp/tests/test_status.py
```

Tests compile the real clock, GNSS parsing, NTP packet and shared UTC code
with warnings as errors, both normally and with ASan/UBSan/float-cast checks.
They cover acquisition, fractions, NTP fields and originate echo, v3/v4,
2036-era wrap, loss/recovery, capture faults, UTC jumps, bad requests,
checksum/date/coordinate validation, and a checksum-verified RAM-only UBX
configuration frame. RTC tests exercise actual register transport with a fake
bus, 2000–2099 calendar round-trips, 12-hour decoding, OSF-safe verified writes,
retained trim, missing/failing I2C, phase outliers, GPS loss/recovery, stratum-2
NTP, error-budget expiry, cold-start coarse RTC, 32 kHz qualification/timeout,
and the actual 38400-baud constant. Dashboard tests run its actual embedded JS with healthy,
unsynchronized and offline fixtures.

See [build handoff](../docs/esp32-p4-ntp-initial-build.md) for artifact sizes,
source versions and validation results.

See the [RTC/38400-baud build handoff](../docs/esp32-p4-rtc-build.md) for this update.

## Timestamp refinement and measurement (0.8.0+)

Version 0.8.0 tightens the startup timer cross calibration, fits the Ethernet
clock to up to 32 cross timestamps (about eight seconds), and rejects clock-map
outliers. Timestamp conversion fails closed on a suspected step, stale mapping
or excessive uncertainty. Model bounds propagate every read bracket and include
observed residuals and a drift allowance; a smaller bound is not an accuracy
measurement. The baseline servo now carries integer division remainders to avoid
a dead band for small innovations, retaining its original gains and limits.

The dashboard shows map sample/residual/rejection statistics and whether a valid
TIM-TP correction was actually applied. The installed NEO-F10N currently sets
`qErrInvalid`, so its correction stays inactive; zero is not interpreted as a
valid correction when that flag is set. Version 0.8.1 explicitly reports
`RECEIVER_INVALID` and counts these as unavailable, separately from rejected
corrections or bad GPS fixes. There is no documented configuration switch to
override the receiver-provided validity bit. A negative valid correction is represented
as signed UTC phase of the physical capture, preserving lock at the edge.

Record diagnostics on the host without logging to device flash:

```sh
python3 esp32_p4_ntp/tools/timing_record.py record http://10.254.0.11 \
  build/p4-timing.jsonl --duration 3600 --load
python3 esp32_p4_ntp/tools/timing_record.py analyze build/p4-timing.jsonl
```

The load option alternates quiet and modest dashboard traffic every minute.
Each PPS is recorded at most once; gaps, reboots and unqualified samples are
excluded from causal prediction comparisons. Longer runs are useful for thermal
changes. The recorder includes the RTC aging register, temperature, and trim
success and failure counters alongside the long-window frequency fit. Use these
fields to compare settled readings at similar temperatures before and after
an adjustment. These measurements cannot establish absolute UTC accuracy or remove
client-side Wi-Fi asymmetry. See [the 0.8.0 handoff](../docs/esp32-p4-precision.md).

## RTC capture under load (0.8.1+)

The PCNT interrupt uses priority 3. Only full 32,768-cycle reports read and
validate a timestamp; the unused half-period interrupt only advances parity.
A bracketed post-reset counter read reconstructs the actual reset edge instead
of treating interrupt-entry time as that edge. A conservative 30–31 us cycle
range bounds the correction. Reports still require a computed uncertainty of
at most 100 us; excessive uncertainty, read failures and queue overflows still
invalidate calibration. No SQW input or 32 kHz per-edge interrupt is added.

Health/dashboard counters distinguish `rtc_counter_read_errors`,
`rtc_counter_bound_rejections`, `rtc_counter_queue_overflows`,
`rtc_counter_max_lag_cycles` and `rtc_counter_compensated_reports`. An accepted
compensated report is not a dropped pulse. See
[the 0.8.1 load-test handoff](../docs/esp32-p4-rtc-capture-fix.md).

## Monitoring dashboard (0.9.0+)

The overview prioritizes sync state/stratum, estimated UTC uncertainty, GPS/PPS
reception, RTC readiness, packet timestamp health, and frequency offset in ppm
and ppb. Fault counters are explicitly since boot; newly increasing timing faults
produce a notice. Short uncertainty and PPS residual histories use browser RAM
only, show gaps when observations are missing, and reset on a device restart.
History continues during holdover even if PPS stops. Stale snapshots are dimmed
and marked historical; the page never advances an unverified clock locally.

Frequency offset and forecast residuals are labelled separately from formal
stability; Version 0.10.0 adds raw local-timer/GPS overlapping Allan deviation; TDEV is not measured. RTC offset displays
its available frequency uncertainty. Complete readings are grouped in four native
expandable sections. The UI is responsive and self-contained, with no external
fonts, scripts, CDN, telemetry service, local storage or device flash writes.

The source asset is `main/dashboard.html`, embedded as null-terminated read-only
flash data by ESP-IDF. It is no longer maintained as one escaped C string. The
polling and bounded backoff use one request at a time, pause when hidden, and
insert device strings as plain text. See
[the dashboard build/test handoff](../docs/esp32-p4-dashboard.md).

## Measured stability and adaptive filtering (0.10.0+)

Overlapping Allan deviation at 1/10/100/1000 seconds now reports the captured
local timer against qualified GPS PPS, including reference noise/quantization.
The dashboard displays ppb, window/term counts and explicit warm-up. It does not
substitute the servo's filtered output or claim absolute UTC/NTP client accuracy.
The 4097-point RAM window resets on reference loss, capture faults or epoch changes.
No model/metric data is written to flash.

Slower/faster shadow alpha-beta filters use this stability profile plus 128 causal
validation scores. A candidate needs at least 5% lower squared prediction error
than the baseline and any active learner for 32 consecutive evaluations. Its
correction is capped at 500 ns per nominal second with a 25 ns/PPS ramp; corrections
are not stacked with the existing learner. Original servo gains, RTC calibration,
UTC continuity and the baseline uncertainty floor remain intact. BASELINE remains
a healthy result when a candidate does not qualify.

`frequency_source` reports the actual controller; learning eligibility and applied
state are separate. See [implementation, measured replay and build/test details](../docs/esp32-p4-stability.md).

PPS phase tracking and its validation are described in
[the phase-filter notes](../docs/esp32-p4-phase-filter.md).

## On-device timing history (0.12.0)

Open **24-hour timing history** on the dashboard for the latest 20 one-minute
summaries. Use **Older** to page back and **Latest** to refresh. Minute labels
are relative to boot, so loss of UTC does not disturb the timeline.

The 1,440-record ring occupies 45 KiB of internal RAM and clears on reboot.
A low-priority task samples once per second without waiting for the clock
lock. Sample counts distinguish partial minutes and missed samples. GPS
counts samples with fresh trusted PPS and UTC. RTC ready counts samples with
a qualified RTC when GPS is unavailable. Phase clears include repeated calls
while the filter is inactive. Stability resets count clears of populated
stability history. Reference invalidations track changes to the clock
generation. Capture faults combine PPS and RTC capture faults.

GET /api/history returns column names and up to 20 rows in reverse order.
Use next_before as the exclusive before cursor. Zero ends pagination.
An empty page with a nonzero cursor represents a sampling gap.
A max_message_age_ms of 4294967295 indicates unavailable message age in at
least one sample. A zero phase sample count indicates an unavailable peak
phase residual. The endpoint reports internal heap headroom. JSON formatting
and network sends take place after the history lock is released.

The deployed UBX rev3 application occupies 1,372,560 bytes of flash and
123,248 bytes of DRAM BSS. Timezone sources are both 2026f with rules for
2020–2050, 301 zones, 73,617 points, 1,374 rings, and 6,721 transitions.
Timezone, GPS, UBX, both Pico regression builds, and the P4 host suite
passed. The history test simulated a full day and verified rollover,
pagination, and sampled gaps. On the P4, the browser rendered the history
at desktop and mobile widths. The server answered 120 of 120 NTP probes
under repeated history requests with zero increases in capture faults,
timestamp fallbacks, or send errors. Chrony confirmed interleaving.
