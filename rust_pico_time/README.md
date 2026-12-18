# Pico 2 W Rust firmware

This native Rust firmware is the successor to the
[deprecated C firmware](../README.md#deprecated-c-firmware-for-pico-2-w) for
**RP2350 Pico 2 W** appliances. The images below are experimental builds for
the Pico 2 W.

Current source version is **0.3.16**. The `l76k` and `ubx` builds
provide GPS/PPS NTP and accept the optional `--wwvb` build flag. The separate
`wwvb-client` build gets UTC from NTP and broadcasts WWVB. The L76K 0.3.16
build and the NTP-fed WWVB client have run on hardware. The latest UBX
variant has build and host-test coverage.

## NTP-fed WWVB broadcaster without GPS

The `wwvb-client` variant is for the same Pico 2 W PCB with the GPS module
unpopulated. It joins Wi-Fi, queries up to three configurable unicast NTP servers and
drives the existing TM1637 display and 60 kHz WWVB output. It does not listen
on UDP/123 or serve NTP. Build from the repository root:

```sh
PICO_WWVB_NTP_SERVER=10.251.0.11 python3 rust_pico_time/tools/build.py --variant wwvb-client
```

The IPv4 default is the P4 at `10.251.0.11`. The default DHCP hostname is
`pico-wwvb`. The image is `build/rust-pico-time/pico-time-rust-wwvb-client.uf2`.
The build-time settings provide first-boot defaults. On firmware 0.3.10 or
newer, the dashboard's **Device settings** form changes Wi-Fi, timezone and
the prioritized NTP server list, and the RTC holdover input. The timezone menu groups US zones and shows the active
display time separately from UTC. These settings are stored together in alternating
AT24C32 records and applied after EEPROM readback. Settings are restored at
boot. The password field stays blank on load. Leave it blank to retain the
password for the same SSID and security mode. A Wi-Fi change reconnects the
Pico and may change its DHCP address. If the new credentials fail, the Pico
tries the Wi-Fi credentials baked into the image. Use the settings page on a
trusted LAN because the HTTP connection is unencrypted.
Select **Reset saved settings** and confirm to erase the broadcaster's
device settings and WWVB schedule from AT24C32. The firmware verifies the
erased pages before restoring the built-in defaults. The reset turns WWVB off
and can change the Wi-Fi connection. It preserves the DS3231 calendar and
EEPROM records for other firmware variants.
The existing pin overrides still apply.
The default pins are GP4/GP5 for RTC I²C, GP14/GP15 for the display and
GP20/GP21 for the antenna. RTC INT/SQW connects to GP17 and 32 kHz to GP22
by default. Select DS3231SN to use its compensated 32.768 kHz output or DS3231M
to use its compensated 1 Hz SQW output. Existing settings default to SQW.
The dashboard shows detection of each input and qualification of the selected
reference. Holdover requires three consecutive observations agreeing with
fresh NTP and the calendar. A missing or unqualified selected input leaves
valid RTC calendar time available for the display. This variant has no
GPS-based aging trim.

Display and schedule default to UTC because the board has no GPS position.
Set `PICO_TIMEZONE_MODE=MANUAL` and `PICO_TIMEZONE_MANUAL_NAME` to the desired
IANA zone for local display and local-time schedules. WWVB encodes UTC. The
dashboard provides the existing EEPROM-backed enable, schedule and holdover
settings. It shares the schedule record format with the GPS WWVB build.

Enter one to three distinct unicast IPv4 addresses separated by commas.
Each poll starts with the first server. If a server fails to return a valid
reply within two seconds, the client tries the next address. It retries the
preferred server on the next poll. The dashboard shows the last source that
updated the clock. A saved single-server configuration remains valid.

The client checks reply origin, mode, stratum, timestamps and round-trip time.
The WWVB client filters high-delay samples, fits the Pico timer's frequency
using up to 32 accepted NTP observations, and slews small phase corrections.
An isolated large time jump is rejected. A higher-delay reply that agrees with
the running clock can keep the reference fresh without altering the fit. The
dashboard reports the frequency
correction, phase correction queued at the last update, round-trip delay,
sample count, filtered replies, and age of the last accepted sample. The live
clock card shows uptime since boot (`uptime_s` in `/api/health`) independently
of NTP synchronization. The
displayed frequency correction applies to the Pico timer while NTP is active.
The SQW path uses captured edges at calendar rollovers. For the 32 kHz path
PIO counts 32,768 cycles per report, and fresh NTP supplies phase at the report
edge. During holdover, each consecutive report advances the phase anchor by
one second. The RTC calendar provides an independent sanity check.
NTP is unauthenticated and intended for a trusted LAN. After 60 seconds
without a usable reply, the qualified selected RTC signal may feed WWVB for up to
24 hours from the last accepted NTP sample if holdover is enabled. A valid RTC
can display time after a cold offline boot. Transmission waits for NTP
qualification in that boot because the age of the RTC reference is unknown.
Timing accuracy, carrier reception and outage recovery on the PCB require
hardware validation.

## Optional WWVB output

Rust 0.3.1 adds the same local 60 kHz WWVB AM protocol and dashboard schedule
as the C Pico firmware. Run `python3 rust_pico_time/tools/build.py --wwvb`
from the repository root for the separate L76K and UBX WWVB images. The normal
build excludes the transmitter. The default pair is GP20 and GP21. To select
a different pair, set `PICO_WWVB_GPIO` to its first pin (2, 6, 8, 10, 12,
14, 16, 18, 20 or 26). Free both pins by moving or disabling any overlapping
signals. WWVB builds require the HTTP dashboard for schedule control. See the
[C Pico wiring and schedule instructions](../README.md#optional-wwvb-radio-clock-output).

Enable the output and set the daily window in the dashboard. Overnight
windows follow the appliance's timezone, and equal start and stop times permit
all-day operation. **Allow broadcast during qualified RTC holdover** is off by
default. When enabled, the transmitter can use qualified RTC UTC during GPS
loss and stops when the clock falls below holdover quality. A new frame starts
on a whole UTC minute.

The firmware saves both switches and both times in an AT24C32 EEPROM on the
RTC I²C bus. The default 7-bit address is `0x57`; set
`PICO_WWVB_EEPROM_ADDR` to the wired address if it differs. The firmware
reserves two pages at `0x0FC0` and `0x0FE0`. On **Apply schedule**, it
reads the stored settings and verifies any new write byte for byte before
reporting success or changing the active schedule. An unchanged save still
reads and verifies the stored record. On reboot the firmware restores the newest
valid record, or starts disabled if the EEPROM is missing or unreadable.
Schedules saved by earlier firmware restore with holdover disabled.
Physical EEPROM reboot verification and WWVB reception remain pending.

## Current compatibility build

**0.3.5-rust-test** adds build-time controls for GPS UART and RTC I²C routing,
receiver startup, RTC calendar sync and holdover limits, servo gains, and
Wi-Fi authentication and retry timing.

**0.3.8-rust-test** restores the Pico's fractional alpha-beta frequency
discipline and guarded learning assist. The P4's 64-edge regression still
runs on hardware-verified PPS edges and is visible in Time Discipline.
Its residual and rate estimates serve as diagnostics only. PPS lock,
served UTC, and the DS3231 rate reference use the previous Pico timing
path. The last UTC message accepted for a PPS determines precision freshness.
A receiver message can continue to update coarse calendar time without
extending an old PPS lock. If the learned UART delivery window goes stale,
the Pico relearns it and qualifies PPS again.

With the DS3231 32 kHz input enabled, aging trim uses a separate PPS-referenced
fit with at least six hours of data and at most 0.05 ppm uncertainty. The
firmware bounds the 32 kHz capture time, applies at most one aging count,
verifies the write and temperature conversion, and relearns after each step.
Firmware 0.3.7 pauses trim during brief GNSS reference interruptions. It
resumes the existing fit within 12 seconds only when RTC reports remained
continuous, the hardware PPS segment is unchanged, and the newly qualified UTC
projection agrees with the RTC report count. Long gaps, capture faults, and
UTC discontinuities start a fresh fit. An aging write requires a fresh,
qualified GPS reference.
On the L76K Rust build, use **RTC calibration** in the dashboard to identify
the installed module. **DS3231 crystal** uses the 32 kHz fit when that input is
enabled in the build. **DS3231M MEMS** disables 32 kHz calibration and uses
1 Hz SQW against GNSS PPS, with a nominal 0.12 ppm per aging step. **Unknown**
leaves automatic aging writes off. Selecting a different type resets the
measurement fit and holdover qualification. The Pico verifies the saved type
in the RTC board's AT24C32 EEPROM before applying it.

The L76K **Reset saved settings** button erases that type, the L76K
constellation selection, the PPS test-output setting, and the shared WWVB
schedule from the RTC EEPROM. It verifies the erase and reboots. It preserves
the RTC calendar, age-trim register, and the separate NTP-fed WWVB client
settings.

Builds with 32 kHz explicitly disabled retain SQW-based calibration.
`/api/health` reports the 32 kHz trim fit and GNSS frequency regression statistics.
The Pico still uses SQW for holdover phase. Hardware validation of this
calibration and servo update is pending.

**0.3.2-rust-test** serves a build-time gzip copy of the dashboard to clients
that accept gzip. The plain HTML remains available for other clients.
The HTTP workers use larger send queues and allow four seconds for a
response to complete. Health JSON breaks down `http_errors` into accept,
request timeout, request I/O, health formatting, response timeout and
response I/O counters. The L76K hardware was tested with WWVB support.
See [VALIDATION.md](VALIDATION.md) for the live results.

On **0.3.1-rust-test**, the user confirmed that the PPS-driven LED and display
colon blinked together and aligned with the other appliance. The WWVB schedule
was exercised with the current time outside the configured window.

Timing, GNSS, RTC and the display run on core 0. Wi-Fi, HTTP, NTP and radio
LED commands run on core 1. Owned timing snapshots cross a nonblocking three-buffer
exchange; network counters return separately. PPS snapshots are published before
waking the LED task. USB, streaming HTTP, the C dashboard/API and configurable
service/aging behavior from the preceding builds are retained.
Both variants pass 166 Rust and 27 Python tests, and both default and WWVB
images pass UF2, GPIO IRQ vector, and RAM checks.

In the previous **0.3.0 L76K test**, the appliance reported GNSS/PPS lock at stratum 1,
core-0 timing/core-1 networking, qualified RTC and 32 kHz near 32767.9996 Hz.
The user confirmed the onboard LED and display colon blink together and align
with the original appliance. All eleven HTTP compatibility cases passed,
including the old large-header failure. Concurrent load passed 600/600 NTP and
60/60 byte-identical C dashboard requests with no error-counter or source-change
increase. USB CDC/reset descriptors and the expected chip serial enumerated;
no serial port or reset command was used. One initial Wi-Fi join timed out
before the second attempt succeeded; one startup UART error remains, with no
increase in the monitored run. UBX remains cross-build only. See
[VALIDATION.md](VALIDATION.md) for evidence and limits.

Version 0.2.12 restored Wi-Fi by separating PPS and CYW43 PIO wake-up slots.
Its ten-minute monitor retained GPS stratum 1 with zero new UART errors or DMA
faults. The LED and colon were visually confirmed aligned. Concurrent tests
passed 60/60 HTTP and 339/340 NTP requests; a follow-up passed 100/100 NTP.
Intermittent RTC qualification still needs investigation. See
[VALIDATION.md](VALIDATION.md) for exact evidence and limitations.
The broader C compatibility migration is tracked in
[COMPATIBILITY.md](COMPATIBILITY.md); it is not complete.

- Hardware PPS capture wakes the onboard LED and TM1637 display directly.
  Both use UTC odd/even phase (on for odd seconds), matching the original C
  firmware. Later UART epoch corrections are consumed at the next physical
  edge so a calendar message cannot create a second mid-second LED transition. They stay solid in qualified RTC fallback, and off / 00:00 when
  no trusted time is available. The 500 ms free-running colon timer is removed.
  The L76K user confirmed visual alignment with the C appliance. The CYW43 LED
  command still has bus/scheduler latency; this is not a direct PIO-driven LED.
- TM1637 acknowledgements are checked and errors counted. Health JSON exposes
  `led_mode`, `indicator_phase`, `led_command_on`, `led_updates`,
  `led_pps_latency_us`, `tm1637_errors`, `display_updates`, and
  `display_pps_latency_us` for verification.

- CYW43439 Wi-Fi with DHCP hostname `ntp1`, WPA2/AES matching the C default,
  30-second join timeout, 30–600-second retry backoff, and radio power saving
  disabled. LED events are serviced while waiting between connection retries.
  `PICO_WIFI_HOSTNAME` can override the hostname at build time.
- L76K checksum-validated RMC UTC and GGA navigation input at 115200 baud, with the 9600-baud
  startup configuration used by the existing appliance.
- UBX checksum-validated NAV-PVT input at **38400 baud**, matching the existing
  UBX Pico build. Requests NAV-PVT, NAV-SAT and TIM-TP output using CFG-MSG,
  retaining the NAV-PVT CFG-VALSET fallback. Satellite constellation totals/used,
  PDOP, altitude, time accuracy and TIM-TP metadata appear in health JSON. TIM-TP
  is diagnostic; the physical PPS remains authoritative, matching C. Keep the
  receiver's existing **UTC-aligned 1 Hz time pulse** configuration.
- UTC acceptance is independent of navigation coordinates/thresholds. Invalid
  position metadata cannot move the timezone position or discard resolved UTC.
  NMEA fractional seconds and UBX nano metadata do not replace PPS phase.
- Rising-edge PPS captured by PIO1 SM0 at 100 MHz, including counter wrap and
  pulse-path overhead correction. FIFO stalls/backlogs invalidate the clock.
- The Pico fractional alpha-beta PPS servo and guarded learning assist, with a
  configurable median/MAD interval gate, 60-sample jitter diagnostics and
  bounded served-clock phase slew. The P4 regression runs for diagnostics.
  GPS lock requires qualified recovery pulses, fresh UTC/PPS pairs and less than
  1 ms residual phase error. Invalid or missing input advertises NTP unsynchronized.
- UART0 RX timestamps each byte in its interrupt, with FIFO disabled as in C.
  A bounded queue of 4096 byte entries retains timestamps and stream generations. The
  first-byte age check rejects stale frames without substituting task read time.
  Hardware errors or overflow purge partial/queued data before requalification;
  trusted PPS ages out normally and the RTC mapping/rate is retained. TX yields
  while waiting for UART capacity and uses bounded timeouts. Health reports
  received bytes, errors, overflows and task-consumption lag.
- C message/PPS phase learning: eight bootstrap samples within 250 ms,
  integer EWMA delay/variance, residual windows around the learned delay,
  accuracy-mode cap and interruption reset. RMC/NAV-PVT UTC pairing requires
  consistent phase. A UART interruption uses the C 10-second availability
  policy while fresh PPS continues; NTP references remain on the last qualified
  edge until its 1.5-second freshness window expires. Raw LED validity and NTP
  recovery qualification are separate, as in C.
- A qualified PPS waits for independent GPIO proof before replacing the prior
  bounded NTP reference. Missing proof expires normally; publication supports
  either notification order. `pps_bound_pending` / `pps_bound_deferrals` expose
  this state without logging. The 0.2.6 network tests passed, but recurring source transitions remain under investigation.
- NMEA GSA/GSV navigation statistics restore per-constellation view/used counts,
  fix types and PDOP/HDOP/VDOP, including NMEA 4 GSV signal-ID extensions. These
  are presentation data and never gate UTC. Default output trimming is retained;
  GSV is decoded when provided by the receiver.
- NTP v3/v4 server on UDP/123, with originate, receive, transmit and reference
  timestamps, root dispersion and the C default 20 requests/second global limit. Malformed requests
  do not consume the quota; larger requests can carry extension bytes.
- DS3231 calendar/cache validation, temperature/aging readout and 1 Hz SQW.
  RTC phase qualification matches the C nine-sample median/MAD filter and
  32-sample requirement after GNSS settles. Drift uses the C 192-point regression
  with at least 120 seconds between samples. Holdover is limited to 24 hours
  and 100 ms estimated uncertainty, then demotes to unsynchronized calendar
  time. A cold battery-backed calendar is available for display but is stratum 16.
- RTC aging is retained and adjusts only after qualified regression, sufficient
  signal and low uncertainty. The 32 kHz path limits each step to one register
  count. The SQW-only fallback retains its configurable step limit. An
  uncertain write or conversion pauses precision RTC use until reboot. The calendar
  is set for invalid/oscillator-stop or at least five-second disagreement,
  synchronized to a predicted PPS when GNSS is locked. Routine operation does
  not rephase the RTC every second.
- RTC 32.768 kHz enabled on GP22 and counted independently by PIO1 SM2.
  The C block/sequence/outlier rules qualify four valid 64-second blocks and
  feed SI rate correction to holdover when fresh and consistent with SQW.
  Allow roughly 4–6 minutes after lock. GNSS loss pauses new calibration while
  retaining the valid frequency estimate, as in C.
- NTP uncertainty and source-policy helpers match C host regression vectors.
  Independent GPIO observations bracket PPS reconstruction; precision replies
  demote if that physical bound is unavailable. Hardware validation of the new
  pad-observation path and RTC changes is still required.
- `/api/health` JSON, a local dashboard at `/`, and TM1637 local time display.
  A missing display does not prevent clock/network operation.
- The same offline geographic timezone database as C: IANA **2026f**, boundaries
  **2026f**, years **2020–2050**, 301 zones, 73617 points, 1374 rings and 6721
  transitions. Rust tables are translated from the existing generated const
  data during the host build and remain in flash/XIP. Only the HTTP/display
  presentation code calls timezone lookup. There is no runtime download or TLS.

## Deliberate test limits

Timing state is owned by core 0, with independent IRQ ingress locks. Core 1
handles network requests and sends LED commands to the CYW43. PIO captures
PPS independently of task scheduling.
SQW and 32 kHz report arrival timestamps have software scheduling latency.
The servo and RTC/uncertainty helpers are native ports with C differential
coverage. Message acceptance windows and hardware integration still require
soak/comparison testing. Reported
uncertainty is a conservative engineering budget, not a measured accuracy result.
The 32 kHz measurement is not a certified frequency counter.

The 0.1.2 hardware image serves one HTTP connection at a time and can refuse
connections while busy. Version 0.2.5 uses eight listeners and serves both `/`
and `/index.html`; the L76K repeat test passed 60/60 HTTP requests. Broader soak testing remains. An earlier three-listener trial failed startup before explicit
WPA2/AES selection was restored. The cause of that failure is not established.

The public C health keys and original dashboard are ported. Remaining build
settings and hardware source-loss cases are tracked in
[COMPATIBILITY.md](COMPATIBILITY.md).
The original C firmware decodes TIM-TP but does not apply quantization correction.
The LED and display follow captured PPS rather than Wi-Fi link state.
Timezone names/offsets are presentation only; UTC remains the clock/NTP/RTC basis.

### GNSS constellations

In **GNSS constellations**, check the systems you want and select
**Save selection**. On the u-blox NEO-F10N, check GPS alone for GPS-only
operation, or choose among GPS, BeiDou, Galileo, QZSS, SBAS and NavIC. At
least one of GPS, BeiDou or Galileo must remain enabled. QZSS and NavIC
require GPS. The Pico sends the selection to receiver RAM with UBX CFG-VALSET
and shows whether the receiver acknowledged it. The timepulse grid stays
in UTC. [NEO-F10N integration manual](https://content.u-blox.com/sites/default/files/documents/NEO-F10N_IntegrationManual_UBXDOC-963802114-12193.pdf#page=10)

The L76K exposes GPS, BeiDou and GLONASS. Selecting just GPS sends the
documented GPS mode. The module handles QZSS internally. The Pico confirms
UART transmission because PCAS04 has no documented acknowledgement or
readback. [Quectel L76K protocol specification](https://www.waveshare.net/w/upload/d/dd/Quectel_L76K_GNSS_Protocol_Specification_V1.1.pdf#page=26)

The Pico verifies the selection in the RTC module's AT24C32 EEPROM before
sending the receiver command. Each receiver variant uses its own pair of
CRC-protected pages. The newest valid record is applied at startup. Blank
pages leave the existing receiver setup alone. EEPROM addresses are
`0x0f00` and `0x0f20` for L76K or `0x0f40` and `0x0f60` for UBX, separate
from GP18 and WWVB settings. Changing the receiver selection withdraws the
old GNSS precision reference until fresh UTC/PPS qualify. A qualified RTC
can continue to serve during reacquisition. Builds using
`PICO_GPS_CONFIGURE_MODULE=0` keep receiver setup under external control.

### Optional hardware PPS trigger

Build with `PICO_PPS_TRIGGER_GPIO=18` to expose the receiver's raw pulse per
second (PPS) on GP18, physical header pin 24. The dashboard's **PPS test output**
card appears when the firmware has a trigger pin. Clear **Enable raw GNSS PPS**
and select **Save to EEPROM** to stop the output and drive the pin low. With the
switch enabled, the output waits for the input to be low, then starts at the next
rising edge. The default build setting of `-1` omits the trigger entirely.
The build checks the assigned pin against all other uses, including WWVB.

The GNSS receiver's PPS arrives at GP16 in the default wiring. A PIO2 state
machine reads that pad and drives GP18 high on the rising edge and low on the
falling edge. The output preserves the receiver's pulse polarity and width,
subject to the fixed hardware sampling and output delay. It runs independently
of Wi-Fi, HTTP, and executor scheduling. Use a shared ground with a scope or
logic analyzer, or a series resistor with an external LED. GP18 uses 3.3 V logic.

The pulse is an electrical indicator of receiver activity. It carries no UTC
timestamp or quality flag and follows any pulse the receiver emits before time
qualification. When the receiver stops pulsing, PIO produces no replacement
pulses during holdover. The onboard CYW43 LED and TM1637 colon continue to
indicate UTC second parity and clock source. The RP2350 PIO inputs see the PPS
pad while PIO1 owns timestamp capture. [RP2350 datasheet](https://pip-assets.raspberrypi.com/categories/1214-rp2350/documents/RP-008373-DS-4-rp2350-datasheet.pdf#page=20)

The switch uses two CRC-protected records in the DS3231 board's AT24C32 EEPROM
at offsets `0x0f80` and `0x0fa0`, separate from the WWVB schedule. The controller
reads the record back before applying a change or confirming the save. Repeating
a saved value verifies the existing record without rewriting it. The pin starts
low until EEPROM restore succeeds. Blank pages default to enabled for a
trigger-capable build. If the EEPROM cannot be read or both records fail
validation, the pin remains off until a setting is verified.

## Default wiring

| Signal | Pico GPIO | Physical header pin |
| --- | --- | --- |
| GPS RX | GP0 (Pico TX) | 1 |
| GPS TX | GP1 (Pico RX) | 2 |
| DS3231 SDA | GP4 | 6 |
| DS3231 SCL | GP5 | 7 |
| TM1637 CLK | GP14 | 19 |
| TM1637 DIO | GP15 | 20 |
| GPS PPS / u-blox TIMEPULSE | GP16 | 21 |
| DS3231 SQW | GP17 | 22 |
| DS3231 32 kHz | GP22 | 29 |

Set `PICO_GPS_PPS_PIN`, `PICO_RTC_SQW_PIN`, `PICO_RTC_32KHZ_GPIO`,
`PICO_TM1637_CLK_PIN`, or `PICO_TM1637_DIO_PIN` in the host build
environment to use different GPIO numbers. The build rejects collisions
and pins that are unavailable on the Pico 2 W header. Set
`PICO_RTC_32KHZ_GPIO=-1` to disable 32 kHz capture and the DS3231 32 kHz
output. The option leaves SQW and the RTC calendar available.

Select the GPS bus with `PICO_GPS_UART_ID`, `PICO_GPS_UART_TX_PIN`, and
`PICO_GPS_UART_RX_PIN`. Select the RTC bus with `PICO_RTC_I2C_ID`,
`PICO_RTC_SDA_PIN`, `PICO_RTC_SCL_PIN`, and `PICO_RTC_I2C_BAUD`. The build
checks the RP2350 pin mux and conflicts with PPS, SQW, 32 kHz, the display,
and WWVB. The default buses are UART0 and I²C0 at 100 kHz. The WWVB EEPROM
uses the selected RTC bus.

L76K normally starts at 9600 baud and switches to 115200. UBX normally opens at
38400 baud. Override the configured rate with `PICO_GPS_UART_BAUD`. Use
`PICO_GPS_UART_BOOT_BAUD` for the L76K startup rate and
`PICO_GPS_CONFIGURE_MODULE=0` to use a preconfigured receiver at the operating
baud. UBX startup commands select messages and preserve the receiver baud.
The C setting `PICO_GPS_NMEA_TIME_OFFSET_SEC` defaults to zero and applies a
signed whole-second UTC epoch correction to either receiver before PPS
association. Display timezone settings are separate.

### Deployment tuning

| Setting | Default |
| --- | --- |
| `PICO_PPS_AB_ALPHA_SHIFT` / `PICO_PPS_AB_BETA_SHIFT` | 3 / 6 |
| `PICO_PPS_PRESENT_TIMEOUT_US` / `PICO_GPS_HOLDOVER_TIMEOUT_MS` | 1500000 µs / 10000 ms |
| `PICO_RTC_SQW_PRESENT_TIMEOUT_US` / `PICO_GNSS_RECOVERY_GOOD_PULSES` | 2500000 µs / 4 |
| `PICO_RTC_HOLDOVER_MAX_DURATION_S` / `PICO_RTC_HOLDOVER_MAX_ERROR_NS` / `PICO_RTC_HOLDOVER_MARGIN_NS` | 86400 s / 100000000 ns / 2000000 ns |
| `PICO_RTC_SYNC_INTERVAL_MS` / `PICO_RTC_SYNC_EXTENDED_MS` / `PICO_RTC_SYNC_FORCE_SET_SEC` | 1000 ms / 1000 ms / 5 s |
| `PICO_WIFI_CONNECT_TIMEOUT_MS` / `PICO_WIFI_RETRY_MIN_MS` / `PICO_WIFI_RETRY_MAX_MS` | 30000 ms / 30000 ms / 600000 ms |
| `PICO_WIFI_AUTH` | `WPA2_AES` (also accepts `OPEN`, `WPA3`, and `WPA2_WPA3`) |
| `PICO_WIFI_NO_POWERSAVE` / `PICO_WATCHDOG_TIMEOUT_MS` | 1 (radio power save off) / 8000 ms |

Use the existing common ground and 3.3 V signal levels. CYW43 uses PIO0 SM0
and DMA0; timing uses PIO1, so the hardware capture programs do not share the
radio state machine. The default 150 MHz RP2350 clock yields the exact 1.5 PIO
divider required for the 100 MHz PPS program.

## Build on the host

Install Rust **1.100.0**, the `thumbv8m.main-none-eabihf` target, Python 3, and
`picotool` with UF2 conversion support. The toolchain pin and `Cargo.lock` are
tracked. The current workstation's isolated installation under
`build/rust-tools/` is reused automatically; otherwise the script uses `cargo`
from PATH and `picotool` from PATH or the existing Pico SDK build.

Provide `PICO_WIFI_SSID` and, for secured networks, `PICO_WIFI_PASSWORD` through your private environment.
If unset, the script reuses the already-private values from
`build-l76k-webfix/CMakeCache.txt`. It never prints these values. Credentials are
compiled into the images; treat build outputs as private. Source/lockfiles do
not contain credentials.

From the repository root:

```sh
python3 rust_pico_time/tools/build.py
# Optional single variant:
python3 rust_pico_time/tools/build.py --variant ubx
# Portable clock/parser/NTP/timezone tests without private Wi-Fi settings:
python3 rust_pico_time/tools/build.py --tests-only
```

The script checks upstream timezone boundary releases and the host IANA version
before compilation. If a newer source exists, it stops for regeneration under
the root `AGENTS.md` policy. It does not silently compile outdated data. The
CYW43 binary firmware is downloaded **on the host only**, from a pinned Embassy
revision, and SHA-256 checked. Assets, generated Rust tables, credentials,
compiler outputs, manifest and images are under ignored `build/` directories.

Outputs:

```text
build/rust-pico-time/pico-time-rust-l76k.uf2
build/rust-pico-time/pico-time-rust-ubx.uf2
build/rust-pico-time/pico-time-rust-l76k.elf
build/rust-pico-time/pico-time-rust-ubx.elf
build/rust-pico-time/manifest.json
```

Each UF2 is checked block-by-block: RP2350 ARM Secure family ID, block counts,
flash address range, non-overlap, and every ELF load byte. No build command
accesses an attached device.

## First hardware test and rollback

Only flash the matching receiver image, after the Pico is visibly in BOOTSEL.
Physical BOOTSEL remains the required recovery/update workflow for this project.
0.2.16 adds SDK-compatible reset interfaces, but they have not been hardware-tested;
do not use host reset commands in place of the AGENTS.md BOOTSEL requirement. The Wi-Fi radio uses its hardware MAC, so an existing DHCP
reservation should still apply (`10.254.0.10` L76K, `.11` UBX); confirm the lease.

1. Open `/api/health` and confirm the version from the build and the receiver.
2. Wait for `pps_present`, `gps_fix`, `clock_state: LOCKED` and `stratum: 1`.
   Confirm local zone and timezone database versions in the dashboard.
3. Query UDP/123 from the existing chrony host. Confirm replies show the GPS
   reference and the same UTC second as the other appliance; compare offset,
   jitter and reachability over several hours, not a single Wi-Fi exchange.
4. Confirm `rtc_present`, no oscillator-stop flag, the previously retained aging
   value, SQW qualification, and fresh 32 kHz reports/qualification. Repeat HTTP
   requests while NTP runs and confirm `http_errors` and `ntp_errors` stay stable.
5. For holdover testing, remove the GPS input only after RTC qualification;
   verify stratum 2 and increasing uncertainty, followed by recovery when GNSS
   returns. Never disconnect the common ground while signal lines are attached.

To roll back, use physical BOOTSEL and the original C UF2:
`build-l76k-webfix/pico_gps_l76k.uf2` or
`build-ubx-webfix/pico_gps_l76k.uf2`. This port does not change their sources,
private configuration, or images.

## Validation record

See [VALIDATION.md](VALIDATION.md) for the completed host/cross-build checks and
memory sizes and initial L76K results. Extended timing, reconnection and soak
tests remain outstanding.
The L76K has been flashed for initial tests; the UBX has not been flashed.

The redistributed CYW43 firmware license is reproduced in
[CYW43-LICENSE.txt](CYW43-LICENSE.txt); retain it with image distributions.

## Presentation build settings

Set these environment variables before running `tools/build.py`. They affect
only the display and dashboard; clock discipline, RTC and NTP remain UTC.
Timezone rules remain entirely offline and stored in flash.

| Setting | Default | Values |
| --- | --- | --- |
| `PICO_TIMEZONE_MODE` | `AUTO` | `AUTO`, `MANUAL`, `UTC` |
| `PICO_TIMEZONE_MANUAL_NAME` | `UTC` | Canonical name present in the embedded table, e.g. `America/Chicago` |
| `PICO_DISPLAY_TIME_MODE` | `LOCAL` | `LOCAL`, `UTC` |
| `PICO_TIMEZONE_MOVE_THRESHOLD_KM` | `15` | Integer 0–20000; 0 evaluates every distinct fresh position |
| `PICO_TIMEZONE_CANDIDATE_COUNT` | `3` | Integer 1–255 |
| `PICO_TM1637_BRIGHTNESS` | `7` | Integer 0–7; 0 is the dimmest enabled setting |

AUTO accepts its first valid fresh navigation position immediately. A later
zone change requires the configured number of distinct fresh observations.
Pending candidates continue to be checked after movement stops; re-rendering
one retained observation does not count. The previous zone survives GNSS loss,
while offsets/DST continue to follow UTC. UTC is used for display offset when
non-UTC rules are outside the supported year range, with an explicit health
flag. The movement gate uses the documented kilometer scale; this corrects the
original C factor-of-ten error. All dashboard/display consumers share one zone
selection. Brightness and local/UTC display choice do not change LED/colon phase.

## Optional UDP health broadcast

The C-compatible broadcast is disabled by default. Set
`PICO_HEALTH_BROADCAST_ENABLE=1` when building to send a health datagram once
per second to the current IPv4 subnet's broadcast address. The source port is
ephemeral. `PICO_HEALTH_BROADCAST_PORT` defaults to 4040 (valid range 1–65535).
Set `PICO_HEALTH_BROADCAST_CRC=1` to append the C-compatible CRC field; the CRC
covers the JSON prefix before `,"crc":...}`, rather than the complete JSON.
Both flags accept only 0 or 1. Configurations and checksums are recorded in the
private build manifest; credentials are excluded from its configuration list.

The full C field set and compact fallback are supported with fixed buffers.
Broadcasts do not read the RTC bus or affect UTC discipline. Formatting/send
failures are counted and never send truncated JSON. No backlog is replayed
when connectivity returns. New health fields include `health_broadcast_sent`,
`health_fmt_drop_count`, `health_send_err_count`, `wifi_rssi` and its age,
`gps_line_drops`, and `pps_capture_faults`. Allocation/RTC-busy counters stay
zero because this path uses neither dynamic allocation nor the RTC bus.
Rust capture uses the DMA1 PPS ring from 0.2.12 onward. The broadcast
`pps_dma_overruns` field reports its actual overrun counter; other capture
fault reasons and SQW IRQ diagnostics are available over HTTP.

Broadcast/CRC-enabled builds are host-validated and archived separately from
the default images. Packet reception and timing/load behavior have not yet
been verified on hardware. See [VALIDATION.md](VALIDATION.md) for exact evidence.

## USB CDC and reset interfaces

0.2.16 enables CDC and the SDK vendor reset interface, with RP2350 VID/PID
`2e8a:0009` and the existing chip serial number. No GNSS UART bridge or input
command parser is provided. USB diagnostics remain silent unless a build
explicitly sets `PICO_DEBUG_LOG=1`; only `0` and `1` are accepted. Enabled
logging writes bounded status lines every five seconds while DTR is asserted.
Do not enable logging solely to verify a flash; use HTTP/NTP as AGENTS.md directs.

The control protocol recognizes SDK 1200-baud BOOTSEL, vendor BOOTSEL and flash
reset requests. Native tests verify descriptors and requests, including the
WinUSB interface GUID, but device enumeration, Windows installation and resets
have not yet been hardware-tested. This does not change the physical BOOTSEL
requirement for project device updates.

## HTTP compatibility checks

The 0.2.17 server streams headers up to C's boundary, retaining only the request
line. A header ending at byte 4095 is accepted; at byte 4096 it receives HTTP
400. The existing three-second absolute read deadline remains. Empty/unfinished
EOF closes quietly. Transport errors and response failures remain errors.

After flashing the L76K, run:

```sh
python3 rust_pico_time/tools/check_http.py 10.254.0.10 \
  --expect-version 0.3.16-rust-test \
  --output build/rust-pico-time/l76k-http-compatibility.json
```

This host-only check makes normal GET requests, including deliberately over-limit
requests, and checks expected 200/400/404/EOF responses and error-counter growth.
It never opens serial or triggers a reboot. UDP NTP, source qualification and
USB hardware checks remain separate.

## Service and aging build controls

Set these environment variables when running `tools/build.py`; they map to the
same C option name without the `PICO_` prefix. The normal packaged images use
the defaults below. Settings are host-only: no runtime configuration download.

| Setting | Default | Meaning |
| --- | --- | --- |
| `PICO_TM1637_ENABLE` | `1` | `0` skips display task and pin setup; the onboard LED remains independent |
| `PICO_HTTP_SERVER_ENABLE` | `1` | `0` omits HTTP listeners; NTP remains separate |
| `PICO_HTTP_SERVER_PORT` | `80` | TCP port 1–65535 |
| `PICO_SNTP_MAX_REQUESTS_PER_SECOND` | `20` | Unsigned 32-bit per-second quota; zero blocks all, as in C |
| `PICO_RTC_AGING_ENABLE` | `1` | Automatic trim enable, 0/1; disabling retains measurements and the existing hardware trim |
| `PICO_RTC_AGING_INVERT` | `0` | Invert calibration direction, 0/1 |
| `PICO_RTC_AGING_WINDOW_SEC` | `21600` | Observation duration and minimum interval between trim attempts, unsigned seconds |
| `PICO_RTC_AGING_MIN_SAMPLES` | `6` | Minimum frequency-filter sample count |
| `PICO_RTC_AGING_MAX_STEP` | `4` | Maximum register change, 0–255; hardware register bounds still apply |
| `PICO_RTC_AGING_PPM_PER_LSB` | `0.1` | Finite positive trim sensitivity |
| `PICO_RTC_AGING_MAX_UNCERTAINTY_PPM` | `0.05` | Finite nonnegative calibration uncertainty limit |

Clock/frequency qualification, reference freshness, conversion verification,
register limits and the three-sigma decision remain in force. Turning aging
off suppresses aging-register adjustments; it does not suppress necessary RTC
calendar repair or overwrite the retained trim. Health JSON reports the actual
configured policy. New calibration labels follow C (Disabled, Learning,
Qualified, Paused / no GPS reference, and Waiting / trim interval).

Use `tools/check_http.py HOST --port PORT` for a configured HTTP port. Headless
or display-disabled profiles have native/configuration checks; the normal
default-enabled images remain the device-update candidates. Other C wiring and
tuning overrides are not all exposed yet; see COMPATIBILITY.md.
