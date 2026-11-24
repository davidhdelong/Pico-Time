# ESP32-P4 PoE Ethernet NTP server

ESP-IDF port (application 0.6.0) for the ESP32-P4-ETH / ESP32-P4-POE-ETH board family in
the supplied Amazon listing (ASIN B0FN7JQ2V8). Board wiring follows the
[Waveshare schematic](https://files.waveshare.com/wiki/ESP32-P4-ETH/ESP32-P4-ETH-datasheet.pdf).
The internal RMII MAC uses the onboard IP101 PHY, GPIO31 MDC, GPIO52 MDIO,
GPIO51 reset and external RMII reference clock on GPIO50. The remaining RMII
pins match ESP-IDF's ESP32-P4 default pin assignment. PoE power conversion is
handled by the board/module; Ethernet firmware needs no separate PoE setting.

This project is separate from the Pico firmware and ESP32-C6 comparison
monitor. No existing device needs an update to use the P4 server.

## Features and limits

- Separate L76K and UBX / NEO-F10N builds, one receiver per server.
- Rising PPS captured by GPIO ETM directly into a hardware GPTimer at 10 MHz
  (100 ns ticks). A separate, equally clocked GPTimer supplies ordinary clock
  reads, so software cannot overwrite the PPS capture latch. Its start mapping
  is bracketed; that bound contributes to uncertainty.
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

Optional DS3231 support includes UTC calendar read/synchronization, oscillator-stop
validation, 1 Hz SQW configuration and hardware ETM/GPTimer edge capture, learned
SQW phase/frequency and bounded RTC holdover. During GNSS loss a qualified RTC
serves stratum 2 / `RTC `; uncertainty grows with elapsed holdover time. The shared
policy expires precision at 100 ms estimated error or 24 hours, whichever comes
first. Frequency uncertainty has a conservative 5 ppm floor; no claim is made
that the full 24 hours will be usable. SQW loss, stale I2C status, oscillator stop,
invalid calendar, queue faults or expired budgets remove precision qualification.
NTP then reports LI=3 / stratum 16; coarse calendar time may remain available.

The optional 32 kHz input uses PCNT hardware counting (32,768 rising edges per
report) and the shared 64-second block / four-good-block frequency qualifier.
It is diagnostic, not a substitute for SQW or a second independent UTC source.
Temperature and the signed aging register are read and reported. **Automatic
aging-register trimming is not implemented in this P4 update**; the existing
battery-retained trim is preserved. Phase/frequency learning is RAM state and
must requalify against GNSS after a restart. Local-time presentation retains the
last known zone during a GNSS outage; timing and RTC operations remain UTC. A valid battery calendar alone
provides coarse UTC, not immediate stratum-2 qualification after power-up.

The RTC is optional: an absent device leaves normal GNSS/NTP operation intact.
The P4 still has no TM1637 display driver; no display is required.

Since 0.4.0, NTP uses MAC RX/TX packet timestamps when the MAC-to-UTC mapping
is qualified, with interleaved NTP and software fallback. It is not a PTP
grandmaster. The 100 ns PPS capture tick is resolution, not a UTC accuracy
certification. The engineering uncertainty allowance is retained; real packet
latency and client accuracy require measurements on the board.

## Dashboard and GNSS diagnostics (0.5.0+)

The dashboard now groups served UTC, reception, local time, RTC/holdover,
satellites, PPS/association, calibration, UTC uncertainty components, Ethernet
packet timing, and system counters. Details expand on demand. It keeps one
request in flight, pauses polling in hidden tabs, marks retained readings stale
on failure and backs off to 30 seconds. Text is inserted with `textContent`.

UBX NAV-SAT supplies visible/used constellation counts. TIM-TP reports week,
TOW, signed quantization error in picoseconds, flags and reference metadata;
these values are diagnostic and do not correct PPS or qualify UTC. NAV-PVT
supplies PDOP, not HDOP. L76K GSA supplies DOP and complete, ordered GSV cycles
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
are still unavailable on P4 and are labelled as such. Automatic aging trim,
RTC SQW/32k pin remapping and the optional physical display remain separate work.

See [the 0.5.0 implementation and verification handoff](../docs/esp32-p4-parity-update.md).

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
one-step forecast. Sixty-four fresh validation samples and at least 10% lower
mean squared prediction error are required before a learned contribution is
allowed. This normally takes at least about 3¼ minutes of qualified observations;
training restarts after source loss or a clock fault. It may remain on the
baseline indefinitely when learning does not help.

Only 25% of the learned prediction difference is applied, limited to ±2 ppm
(2,000 ns per nominal second), and its ramp toward an active correction is limited to 25 ns per accepted
interval. Returning to the baseline removes the model contribution immediately;
the existing UTC continuity/slew logic still protects served time. An implausible model, excessive drift, poor validation, a large
prediction miss or source loss removes the contribution. GPS still determines
phase and epoch; the model cannot promote stratum, replace missing PPS, extend
RTC holdover or lower uncertainty. Any difference from the baseline period is
added to the conservative frequency/age uncertainty allowance. RTC SQW/32k
calibration continues to use the baseline PPS servo to avoid feedback.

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
| INT/SQW | GPIO9 in firmware; **not on this board's main header** |
| 32kHz | GPIO10 in firmware; **not on this board's main header** |

The SQW/32 kHz assignments need a separate firmware remap to accessible
pins before wiring those signals on the ESP32-P4-ETH. Version 0.3.0 adds OTA
and leaves these assignments unchanged. VCC/GND/SDA/SCL can be connected
for RTC detection/calendar use.

SDA/SCL and the open-drain SQW/32 kHz outputs must pull up to **3.3 V**. Use
module pull-ups or external pull-ups (typically 4.7 kohm for the output signals)
if absent. Do not power a module's pull-ups from 5 V. The board's shared I2C pins
also serve unused onboard peripherals; the DS3231 uses address 0x68. Only this
firmware should configure/write the RTC during the test. Connect SQW for precise
holdover; I2C-only operation provides coarse calendar/status. The 32 kHz wire can
be omitted without preventing SQW-based holdover. Calendar writes use disciplined
UTC only, repair invalid/OSF calendars or errors of at least five seconds, verify
readback before clearing OSF, preserve alarm flags and do not alter aging trim.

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

Tested with **ESP-IDF 6.0.1**, using its native CMake/Ninja build and official
ESP32-P4 toolchain. PlatformIO's installed platform lacks a P4 board definition;
the C6 monitor's PlatformIO target is not reused or modified.

Activate your ESP-IDF 6.0.1 environment, then run from the repository root:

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
Version 0.4.0 has passed host tests and authenticated OTA installation on
that rev3.2 board, including live GPS/PPS/RTC, MAC RX/TX capture and chrony 4.8
interleaved NTP. Load/independent accuracy and failed-boot rollback tests
remain pending; see the 0.4.0 verification notes. [Espressif chip revision configuration](https://github.com/espressif/esp-idf/blob/v6.0.1/components/esp_hw_support/port/esp32p4/Kconfig.hw_support).

Outputs live under `build-p4-<receiver>-<silicon>/`. Defaults use DIO, 40 MHz,
a conservative 4 MB flash layout, no PSRAM, and no credential files. The
timezone database remains in flash. Larger physical flash does not need to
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

P4 firmware 0.4.0 configures the Ethernet MAC's experimental IEEE1588 timestamp
API for all receive frames and hardware transmit capture. **It does not serve
PTP**, and requires no additional GPS/RTC wires. IPv4 unicast NTP requests use
a bounded Ethernet-to-NTP queue, preserving the driver receive timestamp.
DHCP, ARP, HTTP and other traffic retain the normal esp-netif/lwIP path.
The standard UDP/123 listener remains as fallback for packets that are not
intercepted, including IP options/fragments processed by the stack. IPv6 NTP
service is not added by this feature. Raw and lwIP transmissions share IDF's
Ethernet transmit mutex.

The MAC clock is initialized once to a free-running epoch, not stepped to UTC.
The NTP worker brackets eight MAC-clock reads with GPTimer reads every 250 ms
and selects the narrowest bracket. Two recent observations form an affine
MAC-to-GPTimer mapping. Excessively wide samples, resets, implausible ratios,
stale mappings and excessive estimated error disable hardware use. Packet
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

Chrony client example, after installing 0.4.0:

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
network asymmetry or client-side timestamp error. No nanosecond absolute
accuracy or measured improvement is claimed before device/load tests.

Host tests cover frame checksums and malformed inputs, affine mapping,
immutable UTC conversion, cookie matching/replay/expiry/eviction/collisions,
receiver/quality/failure cases, Ethernet callback buffer ownership and a real
isolated `chronyd -x` client. Run the optional chrony interoperability test with
`python3 esp32_p4_ntp/tests/test_chrony.py`; it uses loopback/private runtime
files and does not set the host clock. Live MAC RX/TX capture and real-client interleaving have been verified on
the UBX rev3.2 board after OTA installation. Independent accuracy and load
benchmarks remain pending. See
[the 0.4.0 build handoff](../docs/esp32-p4-hwntp-build.md).

## Ethernet firmware updates (0.3.0+)

The initial transition from 0.2.x needs **one USB flash of the factory image**.
It installs an OTA-aware bootloader and a new partition table. Application
images now start at **0x20000**, not the old 0x10000. Do not write an app-only
0.3.0 image over the old layout. The UBX rev3 image has passed USB boot/GPS/PPS/RTC verification on the
previously identified rev3.2 board. Ethernet upload and rollback hardware
tests are still pending; see [the release verification notes](../docs/esp32-p4-ota-build.md).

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
  build-p4-ubx-rev3/pico_time_p4.bin --key-file /private/path/p4-update-key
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
`pico-time-p4`; find the lease in the router or read the console's dashboard
URL. No mDNS `.local` name is configured.

After acquisition, verify valid health JSON, `LOCKED`, fix/PPS present,
stratum 1 / `GPS ` NTP replies, timezone versions and expected local zone,
complete dashboard loads with no new HTTP errors, and zero queue/capture
faults. With an RTC attached, verify `rtc_present`, `rtc_calendar_valid`, `rtc_sqw_present`
and eventually `rtc_qualified`; the dashboard shows Learning/Qualified and any
oscillator-stop condition. Optional `rtc_32k_present` and `rtc_32k_qualified`
distinguish signal presence from the longer frequency qualification. Allow
roughly 90 seconds of good PPS/SQW for initial SQW qualification and over four
minutes for the four 64-second 32 kHz blocks. Actual acquisition can take longer.
Then test PPS and UART loss/recovery and Ethernet disconnect/reconnect. After
qualified GNSS is lost, expect HOLDOVER, stratum 2 / `RTC `, and increasing
`holdover_age_s` / `holdover_error_ns`. Without a qualified RTC, or after SQW loss
or error-budget expiry, expect unsynchronized LI=3 / stratum 16.
Physical PoE/link/timing behavior and end-to-end NTP accuracy remain unverified.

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
