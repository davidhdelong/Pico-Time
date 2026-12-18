# Pico-Time

Pico-Time builds GNSS-disciplined network time servers, WWVB broadcasters, and
a hardware PPS comparison monitor. Each board has its own firmware image.

| Board | Firmware and build options | What it does |
| --- | --- | --- |
| **Raspberry Pi Pico 2 W + GNSS** | [Pico Rust](rust_pico_time/README.md), `l76k` or `ubx`, optionally `--wwvb` | GPS/PPS-disciplined NTP over Wi-Fi, RTC holdover, TM1637 display, optional 60 kHz WWVB. The L76K build supports EEPROM-selectable crystal or MEMS RTC calibration. |
| **Raspberry Pi Pico 2 W without GNSS** | [Pico Rust WWVB client](rust_pico_time/README.md#ntp-fed-wwvb-broadcaster-without-gps), `wwvb-client` | NTP input over Wi-Fi, RTC backup, TM1637 display, and 60 kHz WWVB output. It does not serve NTP. |
| **Waveshare ESP32-P4-ETH with optional PoE** | [P4 C firmware](esp32_p4_ntp/README.md), `l76k` or `ubx`, `rev1` or `rev3` | Wired hardware-timestamped NTP and [PTP 2.0/2.1 grandmaster](esp32_p4_ntp/PTP.md). Optional NTP broadcast and GPS-referenced frequency output. |
| **Seeed Studio XIAO ESP32-C6** | [PPS monitor](esp32_pps_monitor/README.md), PlatformIO `esp32c6` | Independent hardware capture of two PPS inputs, with relative offset, drift, history, and CSV over Wi-Fi. |

The original [Pico 2 W C firmware](#deprecated-c-firmware-for-pico-2-w) is
deprecated. Use the Rust images for new Pico installations. The P4 and C6
firmware are separate ESP-IDF projects.

## Build and flash

### Pico 2 W Rust

Use **Rust 1.100.0**, the `thumbv8m.main-none-eabihf` target, Python 3, and
`picotool`. Run these commands from the repository root:

| Build command | UF2 under `build/rust-pico-time/` |
| --- | --- |
| `python3 rust_pico_time/tools/build.py --variant l76k` | `pico-time-rust-l76k.uf2` |
| `python3 rust_pico_time/tools/build.py --variant ubx` | `pico-time-rust-ubx.uf2` |
| `python3 rust_pico_time/tools/build.py --variant l76k --wwvb` | `pico-time-rust-l76k-wwvb.uf2` |
| `python3 rust_pico_time/tools/build.py --variant ubx --wwvb` | `pico-time-rust-ubx-wwvb.uf2` |
| `python3 rust_pico_time/tools/build.py --variant wwvb-client` | `pico-time-rust-wwvb-client.uf2` |

With no `--variant`, the script builds both GNSS variants. `--tests-only`
runs the host checks without Wi-Fi credentials. Use physical **BOOTSEL** and
copy the matching UF2 to the RP2350 volume. See the
[Pico build and hardware options](rust_pico_time/README.md#build-on-the-host)
for Wi-Fi, pin overrides, holdover, and verification.

- **Pico GNSS builds** take private Wi-Fi settings at build time. L76K uses
  NMEA and the u-blox variant uses UBX. The optional WWVB build adds the
  transmitter and EEPROM-backed schedule to the existing NTP server.
- **L76K RTC calibration** supports crystal DS3231 using 32 kHz against GPS
  PPS and DS3231M using 1 Hz SQW against PPS. Choose the chip type in the
  dashboard. The EEPROM stores the selection, and automatic aging writes
  stay off while the type is **Unknown**.
- **WWVB client** learns the Pico timer's frequency from NTP and slews small
  corrections. The dashboard shows the live clock, device uptime, transmit
  state, NTP discipline statistics, and detection of both RTC signals.
  Its EEPROM-backed RTC selector uses 32.768 kHz for the crystal DS3231SN or
  1 Hz SQW for the MEMS DS3231M during qualified holdover. Wi-Fi, timezone,
  NTP server, and broadcast settings also persist in EEPROM.
- Pico timezone data is offline and used for presentation and WWVB scheduling.
  The broadcast itself encodes UTC and the US daylight saving flags.

### ESP32-P4 Ethernet appliance

Activate **ESP-IDF 6.1.1**, then run:

```sh
. /path/to/esp-idf/export.sh
bash esp32_p4_ntp/tools/build.sh ubx rev3
bash esp32_p4_ntp/tools/build.sh ubx rev3 --ntp-broadcast --gpsdo
# Jumper-free timing experiments on rev3 silicon.
bash esp32_p4_ntp/tools/build.sh ubx rev3 --ntp-broadcast --pps-loopback
bash esp32_p4_ntp/tools/build.sh ubx rev3 --ntp-broadcast --emac-steer
```

Substitute `l76k` for the Quectel receiver. Choose `rev1` for ESP32-P4 silicon
0.x/1.x or `rev3` for 3.x. The deployed Waveshare board uses rev 3.2 and a
u-blox NEO-F10N. Both build flags are optional and can be used independently:

- `--ntp-broadcast` adds configurable NTPv4 broadcasts over Ethernet.
- `--gpsdo` adds the GPIO15 **2–20 MHz** frequency output. The default build
  omits it. Retunes can interrupt the waveform, and the output has no
  defined UTC phase. [GPSDO details](esp32_p4_ntp/PTP.md#gps-disciplined-frequency-output)

The standard firmware serves NTP and supports hardware-timestamped, two-step
Layer 2 PTP with E2E delay measurement. PTP is configurable at runtime and
defaults to disabled on a fresh installation. The P4 dashboard and health API
display UTC. Use the application BIN for authenticated Ethernet OTA and the
factory BIN for a wired installation as described in the
[P4 flash guide](esp32_p4_ntp/README.md#flash-and-verify).

The rev3 loopback test compares GPS PPS on GPIO14 with the EMAC PPS on
GPIO15 using one hardware capture timer. Leave GPIO15 unconnected. The
steering test uses the same capture to align the EMAC to GPS PPS. Both test
options share GPIO15 with GPSDO. Packet timestamps still use the existing
clock mapping. See the [PPS loopback and steering notes](esp32_p4_ntp/PTP.md#same-pad-pps-loopback-test).

### ESP32-C6 PPS monitor

Use the pinned PlatformIO environment in `esp32_pps_monitor/`. Set
`PPS_WIFI_SSID` and `PPS_WIFI_PASSWORD` privately, then run `pio run` from
that directory. See the [monitor build and flash guide](esp32_pps_monitor/README.md#build-and-flash).

## Hardware reference

These are GPIO labels and default assignments. See the per-board guides for
power, pull-ups, antenna wiring, PCB details, and configurable pins.

| Signal | Pico 2 W default | ESP32-P4 default |
| --- | --- | --- |
| GNSS TX → host RX | GP1 | GPIO5 |
| GNSS RX ← host TX | GP0 | GPIO4 |
| GNSS PPS | GP16 | GPIO14 |
| RTC I²C SDA / SCL | GP4 / GP5 | GPIO7 / GPIO8 |
| RTC 1 Hz SQW | GP17 on Pico | Unconnected |
| RTC 32.768 kHz | GP22 on Pico | GPIO2 |
| TM1637 CLK / DIO | GP14 / GP15 | No physical display |
| WWVB antenna drive | GP20 / GP21 on WWVB builds | — |
| Optional timing output | GP18 PPS trigger when enabled at build time | GPIO15 with `--gpsdo` |

The GPS-free WWVB client uses the same RTC I²C, display, and antenna pins.
It uses the selected RTC timing input for holdover and reads the RTC calendar
over I²C. The AT24C32 on the RTC module stores its runtime settings.
The DS3231 calendar is at I²C address `0x68`. The RTC module's AT24C32
settings EEPROM uses `0x57` by default. Power the RTC module at 3.3 V and
use 3.3 V signal levels and a shared ground for GNSS UART, PPS, and I²C.
The Waveshare P4 uses its onboard IP101 10/100 Ethernet PHY.

The PPS monitor takes the two separate 3.3 V PPS signals on XIAO
**D0/GPIO0** and **D1/GPIO1**, with common ground. Its ESP32-C6FH4 has
4 MB embedded flash.

**Keep build outputs private.** The Pico and C6 images contain the Wi-Fi
credentials used to build them. Private build configuration, firmware
artifacts, and P4 OTA keys belong outside Git.

## Deprecated C firmware for Pico 2 W

The sections below document the C firmware for existing Pico installations.

Reads NMEA sentences from the Waveshare L76K GPS module over UART and prints
parsed GPS stats (fix, satellites, HDOP, altitude, lat/lon, speed, time/date)
to the Pico's USB serial (debug) port. The Pico 2 W connects to WiFi via DHCP
and can drive a TM1637 4-digit display with UTC time. The HTTP dashboard is
enabled by default; disable it with `-DHTTP_SERVER_ENABLE=0`.
WiFi/SNTP runs on core 1 while GPS/RTC handling runs on core 0.
The onboard LED blinks at 1 Hz when GPS PPS is active, is solid during RTC
fallback, and is off when no synchronized time source is available.

## Wiring (default)

- GPS TX -> Pico GP1 (UART0 RX)
- GPS RX -> Pico GP0 (UART0 TX)
- GPS PPS -> Pico GP16 (optional, for PPS discipline)
- RTC SQW/1Hz -> Pico GP17 (optional, for RTC holdover discipline)
- 3V3 -> 3V3, GND -> GND

The Waveshare module defaults to UART0 on GP0/GP1 at 9600 baud. On boot, the
firmware configures it at `GPS_UART_BOOT_BAUD` (9600 by default), then changes
it to `GPS_UART_BAUD` (115200 by default).
The firmware uses the GPS NMEA UTC fields directly by default
(`GPS_NMEA_TIME_OFFSET_SEC=0`) for PPS epoch alignment and RTC discipline.

## Optional: u-blox UBX input

For a u-blox F10N, build the UBX variant with:

```
cmake .. -DPICO_BOARD=pico2_w \
  -DGPS_PROTOCOL_UBX=1 -DGPS_CONFIGURE_MODULE=0 -DGPS_UART_BAUD=9600
```

Configure the receiver to output `UBX-NAV-PVT` and `UBX-TIM-TP` at 1 Hz,
configure the TIMEPULSE output for 1 Hz aligned to UTC, and wire TIMEPULSE to
the configured PPS GPIO. UBX-NAV-PVT supplies validated UTC/navigation data;
UBX-TIM-TP is checksum-validated and decoded for time-pulse metadata; the
physical PPS edge remains the high-precision timing reference. The receiver
must be configured with u-center or its UBX configuration protocol because
the L76K-specific PCAS startup commands are disabled in UBX mode.
The UBX dashboard reports PDOP; NAV-PVT does not provide an HDOP value.

If PPS is wired, it is used to discipline the time between NMEA updates
and keep GPS as the active time source when PPS is present. The RTC is
only adjusted on the normal sync interval (not every PPS tick), so it
slews toward the PPS-disciplined time over time. Some PPS pins are
open-drain; add a pull-up to 3V3 if needed.

PPS is captured by a PIO state machine with a free-running hardware counter;
the captured counter value is transferred through the PIO FIFO, so PPS
intervals are not dependent on variable CPU interrupt latency. The resulting
interval is filtered by the PPS PLL and used for the PPS-disciplined software
timebase and NTP responses.
If RMC time is too far from the PPS edge, it is ignored for epoch updates.
The RMC window tightens dynamically as PPS/RMC alignment stabilizes.
The signed RMC-to-PPS latency is learned during bootstrap, and subsequent
samples are checked against the learned residual so a consistent UART/NMEA
delay is accepted without widening the rejection window. You can
tune the bootstrap and residual limits with `RMC_PPS_BOOTSTRAP_MAX_OFFSET_US`,
`RMC_PPS_MAX_OFFSET_US`, and `RMC_PPS_MIN_OFFSET_US`.
The PPS interval is filtered with a simple PLL-style filter; you can tune
`PPS_PLL_FILTER_SHIFT`, `PPS_PLL_MIN_US`, and `PPS_PLL_MAX_US` at build time.

The DS3231 SQW phase is learned against qualified GNSS PPS, robustly filtered,
and compensated in software during holdover. A constant phase offset does not
trigger an RTC write. Qualification requires at least 60 PPS ticks and 32
accepted RTC phase samples with at most 1 ms jitter by default. The discovery
and absolute offset limit is 450 ms; stability, not proximity alone, determines
trust. Defaults are configurable in `rtc_holdover.h` and through CMake.

A bounded phase-slope regression supplies RTC oscillator frequency in ppm.
Aging calibration needs six hours of stable observations and a sufficiently
precise estimate, independent of calendar offset. The nominal sensitivity is
0.1 ppm/LSB (8.64 ms/day), not 0.1 seconds/day. Positive register changes slow
the oscillator. Manual temperature conversion applies the adjustment, with
nonblocking completion checks. `RTC_AGING_INVERT` remains an explicit override.

Holdover uncertainty grows with age. The default policy stops synchronized NTP
at 100 ms estimated error or 24 hours, while retaining the time estimate.
GNSS recovery requires four accepted consecutive PPS observations; normal
transitions slew at up to 500 ppm without stepping served UTC backward.
The dashboard and `/api/health` expose phase, jitter, frequency, uncertainty,
aging, temperature, startup OSF, source state, and optional 32 kHz diagnostics.
See [implementation and validation details](docs/rtc-holdover-implementation.md).

RMC time acceptance can be tightened with:
`RMC_MIN_FIX_QUALITY`, `RMC_MAX_HDOP`, and `RMC_MIN_SATS`.

## TM1637 UTC display

A TM1637 4-digit display shows synchronized UTC as `HH:MM`; it shows `00:00` until GPS/PPS or trusted RTC-SQW synchronization is available. The default wiring is `CLK -> GP14`, `DIO -> GP15`, `VCC -> 3V3`, and `GND -> GND`. The display is powered at the configured brightness and shows `00:00` until time is synchronized. Change the pins or disable it at build time with `-DTM1637_CLK_PIN=...`, `-DTM1637_DIO_PIN=...`, or `-DTM1637_ENABLE=0`.

## DS3231SN RTC wiring (default)

- RTC SDA -> Pico GP4 (I2C0 SDA)
- RTC SCL -> Pico GP5 (I2C0 SCL)
- RTC SQW/1Hz -> Pico GP17 (optional, recommended for low-jitter holdover)
- 3V3 -> 3V3, GND -> GND

The RTC calendar always contains UTC. Startup preserves the oscillator-stop
flag; a stopped or unreadable RTC needs a valid GNSS calendar set before trust.
Qualified SQW takes over when the last trusted PPS is 1.5 seconds old. Without
qualified SQW, the RTC calendar is a coarse, unsynchronized fallback. RTC SQW
freshness expires after 2.5 seconds; GNSS message freshness separately expires
after 10 seconds. Reboot requires fresh SQW qualification even with a valid RTC.

The optional DS3231 32.768 kHz output can be connected to a user-selected free
GPIO and enabled with `-DRTC_32KHZ_GPIO=<gpio>`. There is no default pin; `-1`
(the default) disables the feature. This open-drain output needs an appropriate
external pull-up to **3.3 V**. Do not connect a module pull-up to 5 V. A PIO1
state machine counts rising edges and interrupts only once per 32768 cycles.
It supplies an additional frequency reference, not 30.5 us timestamp resolution.
SQW remains required for qualified holdover. With an absent 32 kHz signal,
normal SQW-only operation continues.

The deployment builds (`build-ubx-webfix` and `build-l76k-webfix`) enable this input with
`RTC_32KHZ_GPIO=22`: connect DS3231 32kHz to Pico GP22 (physical pin 29),
keeping SQW on GP17. To recreate the setting in an already configured deployment
build, run `cmake -S . -B build-ubx-webfix -DRTC_32KHZ_GPIO=22` or
`cmake -S . -B build-l76k-webfix -DRTC_32KHZ_GPIO=22` before building.

Run the deterministic timing tests with `sh tools/test_rtc_holdover.sh`.

NTP root dispersion uses a source-specific uncertainty model, not elapsed PPS
age divided by four. `/api/health` and the NTP uncertainty dashboard section
show the capture/handoff, interval residual, frequency growth, margin and
output-mapping contributions, along with the rounded wire value. PPS absolute
placement is bounded by reporting-only low/high pin observations; these never
change PIO/DMA timestamps or servo corrections. If a narrow pulse or processing
stall prevents a usable bracket, NTP reports unqualified time rather than
claiming a small error from interval jitter alone.

Run `sh tools/test_ntp_uncertainty.sh` and
`python3 tests/test_ntp_dashboard.py` (the latter requires Node.js) for the
encoding, uncertainty, transition, packet-header and dashboard regressions.
See [the root-dispersion report](docs/ntp-dispersion-fix.md) for the original
cause, model assumptions, diagnostics, verification and deployment status.

## Automatic offline timezone display

The firmware keeps GNSS/PPS, the disciplined clock, NTP, RTC and holdover
in UTC. The display and HTTP dashboard may additionally
show local civil time. By default, a valid GNSS position selects the IANA zone
from static generated geographic boundaries (`TIMEZONE_MODE=AUTO`), with three
consecutive candidate results required before changing zones. Lookup is
repeated after approximately 15 km of movement. A no-polygon position safely
falls back to UTC. Compile-time alternatives are `-DTIMEZONE_MODE=\"UTC\"` or
`-DTIMEZONE_MODE=\"MANUAL\" -DTIMEZONE_MANUAL_NAME=\"America/Chicago\"`.

Regenerate the embedded data with:

```
python3 tools/timezone_generator/generate.py
```

The generated database covers 2020–2050 and is entirely offline at runtime.

## Build

```
export PICO_SDK_PATH=/path/to/pico-sdk
mkdir build
cd build
cmake .. -DPICO_BOARD=pico2_w
make -j4
```

Copy `pico_gps_l76k.uf2` to the Pico 2 W.

## Optional: use UART1

If your hardware is wired to UART1 (GP4/GP5), build with:

```
cmake .. -DPICO_BOARD=pico2_w \
  -DGPS_UART_ID=uart1 -DGPS_UART_TX_PIN=4 -DGPS_UART_RX_PIN=5
```

## Optional: change PPS pin

```
cmake .. -DPICO_BOARD=pico2_w -DGPS_PPS_PIN=16
```

## Optional: change GPS NMEA time offset

If your module needs a fixed NMEA-to-UTC correction, build with:

```
cmake .. -DPICO_BOARD=pico2_w -DGPS_NMEA_TIME_OFFSET_SEC=1
```

## Optional: change RTC SQW pin

```
cmake .. -DPICO_BOARD=pico2_w -DRTC_SQW_PIN=17
```

All compile-time settings defined near the top of `main.c` can be overridden
with `-DNAME=value` during CMake configuration. This includes GPS quality
freshness (`GPS_QUALITY_MAX_AGE_MS`, default 3000 ms), RTC SQW thresholds,
PPS filtering, accuracy-mode thresholds, and retry limits.

## Optional: use I2C1 for RTC

If your RTC is on I2C1 (GP2/GP3), build with:

```
cmake .. -DPICO_BOARD=pico2_w \
  -DRTC_I2C_ID=i2c1 -DRTC_SDA_PIN=2 -DRTC_SCL_PIN=3
```

## WiFi config

Set your SSID/password at build time:

```
cmake .. -DPICO_BOARD=pico2_w \
  -DWIFI_SSID=\"YourSSID\" -DWIFI_PASSWORD=\"YourPassword\"
```

These settings are required. They are stored in the ignored build directory;
configuration fails before compilation if either setting is missing. Source
defaults are placeholders and must not be used for a deployable image.

Set a DHCP hostname (default is `ntp1`):

```
cmake .. -DPICO_BOARD=pico2_w -DWIFI_HOSTNAME=\"ntp1\"
```

Disable WiFi power save for steadier timing (disabled by default):

```
cmake .. -DPICO_BOARD=pico2_w -DWIFI_NO_POWERSAVE=1
```

The firmware connects via DHCP and prints the IP address to the USB serial
port.

A hardware watchdog is enabled by default and can be tuned with
`WATCHDOG_TIMEOUT_MS` (default 8000 ms; accepted range 1–8388 ms, which fits
both RP2040 and RP2350). RTC I2C transfers have a 20000 us deadline
(`RTC_I2C_TIMEOUT_US`) and bounded open-drain bus recovery after a timeout.

The HTTP dashboard and SNTP server have no authentication and are intended for
a trusted local network. Disable the dashboard with `-DHTTP_SERVER_ENABLE=0`
when it is not needed.

## Debug output

Debug prints are disabled by default. Enable them with:

```
cmake .. -DPICO_BOARD=pico2_w -DDEBUG_LOG=1
```

## Host tests

The hardware-independent GPS validation tests can be run with:

```
cc -std=c11 -Wall -Wextra -I. tests/test_gps_validation.c -o /tmp/test_gps_validation
/tmp/test_gps_validation
cc -std=c11 -Wall -Wextra -I. tests/test_ubx.c ubx.c -o /tmp/test_ubx
/tmp/test_ubx
```

## SNTP server

The Pico serves SNTP on UDP port 123. Point clients at the Pico's IP to sync
time from GPS/RTC.

When PPS is available, SNTP replies include sub-second fractional time based
on PPS edge timestamps for higher accuracy.

## Web dashboard

The Pico serves a self-contained live dashboard over HTTP on port 80 by
default. Open `http://<pico-ip>/` in a browser. Disable it with
`-DHTTP_SERVER_ENABLE=0` when it is not needed.
The raw JSON endpoint is available at `http://<pico-ip>/api/health` and
refreshes without browser caching.

The overview prioritizes served UTC, clock uncertainty, GPS reception, local
time, and RTC/holdover readiness. Timing diagnostics and network/timezone/system
details expand on demand. SQW offset is explicitly identified as a
software-compensated offset, not an NTP error. The old rephase counter remains
in the JSON for compatibility; the dashboard instead shows actual successful
RTC calendar writes since boot. Calibration status/history, trim read validity,
and absent/learning/qualified 32 kHz states are reported separately.

Snapshots are fetched every two seconds after the previous request completes.
There is at most one dashboard fetch in flight per tab. Background tabs stop
polling; failed requests mark retained readings stale and back off to 30 seconds.
The displayed UTC is a device snapshot, not a browser-interpolated precision clock.
No external CSS, JavaScript, fonts, images, or services are used.

Timing diagnostics also expose PPS timestamp placement: `pps_placement_valid`,
`pps_observation_window_us`, and `pps_timestamp_offset_us`. The window spans the
observed low-to-high GPIO transition. Signed offset is reconstructed timestamp
minus the window midpoint (positive means later). The midpoint is not an exact
edge measurement. These fields share the uncertainty snapshot and are unavailable
for non-PPS sources or missing/invalid brackets. They do not feed the servo or
reduce the conservative NTP dispersion. See `docs/pps-placement-diagnostics.md`.

Firmware 0.5.1 maps the PIO counter start to the local clock inside an
interrupt-masked enable bracket. The first captured counter value establishes
PPS phase independently of FIFO/DMA processing latency; later pulses retain
the corrected hardware interval timeline. A lost/stalled capture stream starts
a fresh counter and requalifies GNSS trust. The enable bracket, input sampling,
and local clock mapping still have finite uncertainty, so the existing 100 us
engineering allowance and independent GPIO placement checks remain in force.
This improves timestamp anchoring; it is not a calibrated UTC accuracy claim.

HTTP has at most two active application connections and retires clients after
15 seconds without progress. Immutable HTML is transmitted directly from flash
without a full-page heap copy. A health response owns its snapshot until all TCP
bytes are acknowledged; unused formatter capacity is returned with `mem_trim`.
Header parsing is bounded to 4 KiB, stores only a 160-byte request-line buffer,
and handles fragmented headers without generating duplicate responses. Temporary
send-memory shortages and close failures are retried on the TCP poll callback.
Extra connections are rejected rather than consuming unbounded network memory.
UDP health broadcast remains disabled by default.

Host UI/HTTP checks (from the repository root):

```sh
python3 tests/test_ntp_dashboard.py
python3 tests/test_http_server.py
python3 tests/test_rtc_reporting.py
node tests/test_dashboard_browser.js
```

The browser test uses local fixture data, Chrome (`CHROME_BIN` can override its
path), and Node's `ws` package. It checks both variants at desktop/mobile widths
and saves screenshots to a temporary directory. It does not flash a device or
claim to test Wi-Fi behavior. See `docs/web-interface-refresh.md` for the build
and memory handoff.

## Optional WWVB radio-clock output

Pico 2 W builds can generate a local **60 kHz WWVB-compatible AM time code**
for a nearby radio-controlled clock. Enable it when configuring either the
L76K or UBX C build:

```sh
cmake -S . -B <configured-pico-build-dir> -DWWVB_ENABLE=ON
cmake --build <configured-pico-build-dir> -j2
```

The default pair is **GP20 (physical pin 26)** and **GP21 (physical pin 27)**.
Wire GP20 → **220 Ω series resistor** → small antenna loop or 60 kHz
loopstick → GP21. Place it near the receiving clock. The regular build omits
the transmitter. To use different pins, set `WWVB_GPIO` to the first pin of a
free, even-numbered GPIO pair. The build rejects conflicts with configured GPS,
RTC, or enabled display pins.

In a WWVB-capable build, open **WWVB radio-clock output** on the dashboard,
check **Enable 60 kHz output**, choose **Start** and **Stop**, and select
**Apply schedule**. The daily window uses the appliance's configured timezone.
For example, **22:00 to 06:00** runs overnight. Equal start and stop times
permit all-day transmission. A timed window waits for a valid timezone, and
the schedule follows local clock time through DST changes. The firmware
starts with output disabled after each reboot. The switch and schedule are
kept in RAM.

Hardware PWM generates the carrier. The envelope uses the appliance's
GPS/PPS-disciplined UTC, starts at a full UTC minute within the scheduled window, and pauses when GPS
timing is no longer qualified. The receiver sets its own display timezone.
The WWVB DST flags come from the embedded US timezone rules. This is the
legacy AM format for compatible clocks. DUT1 is encoded as zero and the
leap-second warning stays clear. See the
[NIST format description](https://tf.nist.gov/general/pdf/85.pdf) and the
[Pico-WWVB project](https://github.com/geerlingguy/Pico-WWVB) for antenna
placement examples.

Run the host encoder and envelope test with:

```sh
cc -std=c11 -Wall -Wextra -Werror -I. tests/test_wwvb.c wwvb.c \
  timezone_lookup.c generated/timezone_data.c -o /tmp/test_wwvb
/tmp/test_wwvb
```

## Optional health broadcast

The legacy JSON broadcast can be enabled explicitly if needed. Default port: 4040.

```
cmake .. -DPICO_BOARD=pico2_w \
  -DHEALTH_BROADCAST_ENABLE=1 -DHEALTH_BROADCAST_PORT=4040
```

CRC can be toggled with:

```
cmake .. -DPICO_BOARD=pico2_w -DHEALTH_BROADCAST_CRC=1
```

## UTC time and health fields

Firmware 0.5.0 serves the GNSS receiver's UTC without leap smearing. The
leap-file network client, EEPROM cache and associated configuration options
have been removed. Existing EEPROM contents are left untouched and ignored.
RTC frequency calibration and aging trim still operate independently.

NTP reports LI=0 for synchronized GPS/RTC time and LI=3 when unsynchronized.
There is no application-generated leap announcement. GNSS UTC interpretation,
the fixed NTP epoch offset and Gregorian leap-year handling remain in place.

The health API and UDP broadcaster no longer contain `leap_*` fields, and the
dashboard no longer has a Leap Data section. Consumers using those fields
must update for 0.5.0. All timing uncertainty and RTC diagnostics are retained.

PPS jitter stats are reported as:
`pps_jitter_us`, `pps_jitter_min_us`, `pps_jitter_max_us`,
`pps_jitter_rms_us`, plus nanosecond-resolution
`pps_jitter_ns`, `pps_jitter_min_ns`, `pps_jitter_max_ns`, and
`pps_jitter_rms_ns`. The nanosecond values reflect the PPS capture
counter resolution; the UBX build uses a 50 MHz counter (20 ns ticks).

Additional health fields:
`uptime_s`, `wifi_link`, `wifi_rssi`, `ip`, `rmc_age_ms`, `rtc_offset_s`,
`rtc_offset_us`, `rtc_sqw`, `rtc_sqw_time`, `rtc_sqw_age_ms`,
`rtc_sqw_phase_us`, `rtc_sqw_rephase_count`, `rmc_pps_offset_us`,
`rmc_pps_window_us`, `accuracy_mode`, `pll_filter_shift`, `clock_state`,
`rtc_status`, `rtc_state`, `rtc_trust`.

`rtc_trust` reports `PRESENT`, `TRACKING`, `TRUSTED_HOLDOVER`, `MISSING`, or
`FAULT`, so RTC availability is distinct from whether its SQW-derived time is
trusted.

When RTC SQW timing is valid, `rtc_offset_s` is derived from the SQW-tracked RTC
second edge instead of a raw RTC register read, and `rtc_offset_us` reflects the
measured SQW phase against GPS PPS. If SQW timing is not valid, the offset falls
back to the coarse RTC register comparison.

When the broadcaster falls back to compact/diagnostic mode, it may also include:
`heap_*`, `lwip_*`, `rtc_offset_us_valid`, `rmc_phase_ok_count`,
`rmc_pps_window_us`, `rtc_track_good`, `rtc_track_bad`,
`health_fmt_drop_count`, `health_alloc_fail_count`, `health_send_err_count`,
`health_rtc_busy_count`, and `health_compact`.
