# ESP32-P4 hardware-timestamped PTP

ESP32-P4 Time introduced an optional IEEE 1588-2008 ordinary clock on wired Ethernet in firmware 0.15.0. Firmware 0.15.3 adds PTP 2.1 (IEEE 1588-2019) wire support for the same Layer 2 E2E grandmaster profile. PTP is disabled for new installations. NTP and the dashboard keep their existing addresses and ports. The P4 firmware and this feature use C with ESP-IDF 6.1.1.

## Timing path

1. The NEO-F10N or L76K supplies UTC labels. GPIO14 uses ETM to capture the 10 MHz GPTimer at the physical PPS edge. UART arrival bounds second association. Only the hardware edge supplies the precision timestamp. The existing receiver validation, PPS dropout detection, outlier rejection, rolling frequency regression and phase PLL, and receiver-provided quantization corrections feed the authoritative UTC clock.
2. The DS3231 calendar backs startup and helps detect a backwards GNSS date. The RTC's GPIO2 32.768 kHz oscillator, PCNT capture, aging calibration, and qualified holdover remain the same clock's backup. The square wave stays disabled.
3. The EMAC counter is initialized once by the existing hardware NTP adapter and runs in digital rollover mode. ESP-IDF 6.1.1 exports no external GNSS-edge capture task for this EMAC counter. While PTP is enabled the worker takes eight bracketed EMAC reads four times per second, checks each candidate with a second MAC read to reject torn seconds/subseconds at rollover, and feeds the narrowest bracket into the existing bounded affine fit. The fit rejects delayed brackets, rate discontinuity, stale models and excessive uncertainty. NTP keeps its existing worker and fit of the same counters. Both protocols use the same protected UTC clock model. PTP projects a read-only snapshot, so its cadence does not advance NTP's continuity state.
4. The affine fit dates each EMAC event against the PPS timer. A protected, immutable UTC snapshot projects the event to UTC. The PTP encoder adds the valid TAI offset and writes a 48-bit seconds field and 32-bit nanoseconds. Absolute Unix timestamps use integers. Floating point applies only to short differences, rates and error statistics.

The PTP worker retains 16 published UTC models. Each model takes effect at its
sample time. An event uses the last model published at or before its mapped
capture time, with a 250 ms age limit. A reference or phase generation, source quality,
UTC offset, role, link, or configuration change invalidates the previous
history. Events from before the first published model after a phase reacquisition are discarded. The PTP phase RMS uses the phase-loop residual. A fresh read after dequeue checks the event against current time so
a frame that arrived during the worker pass can be processed normally. The PTP
worker owns this history and uses the shared GNSS-disciplined UTC model as input.
5. Sync uses the timestamp returned for its TX descriptor. The worker checks the transmission window, clock generation and link/configuration generation before emitting Follow_Up with the same sequence identifier. Delay_Resp uses the timestamp delivered with the Delay_Req RX descriptor and returns its sequence, requesting port identity and correction field. Zero timestamps, driver failures, excess uncertainty and stale associations suppress the paired message.

The free-running MAC counter preserves NTP's in-flight hardware timestamps and leaves the existing GNSS/RTC servo in control. A physical PPS output would require a disciplined MAC epoch and validation of a board GPIO. The UI and API report precision PPS output and direct external EMAC capture as unsupported. Runtime PTP configuration uses the existing servo gains and capture pins.

## ESP-IDF and upstream provenance

Espressif's [esp_ptp 0.1.0](https://components.espressif.com/components/espressif/esp_ptp/versions/0.1.0/readme) can build with the migrated SDK. Its L2 TAP daemon configures the clock itself, uses build-time datasets, and can steer the clock when elected a client. The project pins its wire definitions and adapts its dataset ordering from [Espressif commit 2cb9469](https://github.com/espressif/esp-ptp/tree/2cb9469f9ab26eb56fe7529afd797f1a162b2341/esp_ptp). The vendored header, license and notice are in [main/ptp_upstream](main/ptp_upstream/). The build has no new managed dependency or download.

The hardware NTP adapter already uses the SDK's esp_eth_mac_ptp_enable, esp_eth_mac_set_ptp_time, esp_eth_mac_get_ptp_time, esp_eth_mac_enable_ts4all and esp_eth_update_input_path_info APIs. The PTP adapter uses the same RX callback and synchronous esp_eth_transmit_ctrl_vargs descriptor path, plus the add/delete MAC filter ioctls. A failed RX timestamp or timed-out TX timestamp is zero. The driver's TX wait is limited to 50 descriptor checks. The SDK's esp_eth_mac_get_ts_resolution registers its subsecond increment in the PTP status API. When available, one increment is added to the existing uncertainty budget. The increment describes timestamp granularity. The absolute error is reported separately. The SDK also exposes esp_eth_mac_adj_ptp_freq_ppb for relative addend changes. The shared clock continues to correlate the free-running counter without a second servo.

The P4 pre-3.0 and 3.x builds are separate. Hardware support uses the SDK's SOC_EMAC_IEEE1588V2_SUPPORTED capability and successful initialization of the timestamp engine. The firmware reports the runtime silicon revision code and fails closed when timestamping or the multicast filter is unavailable. The existing RMII PHY, pinout and IP configuration stay in place.

## Profile and election

### IEEE 1588-2019 scope

With transmit version 2.1 selected, the appliance implements a local IEEE 1588-2019
Layer 2 multicast E2E grandmaster on SDO 0. Annex E specifies EtherType
0x88F7 and the multicast destination 01:1B:19:00:00:00 for these messages.
The 2.1 Layer 2 header transmits minorVersionPTP 1 and a zero controlField
(13.3.2.13). PORT_DATA_SET carries just the major version in its versionNumber
field (Table 90). The multicast-only port ignores unicast Delay_Req (16.9.3).

The local 125 ms Sync default is an extended interval relative to the
required range in Annex I.3.2. That clause permits manufacturers to support
wider ranges. To match the Annex I.3 cadence and priority defaults, select
domain 0, priorities 128 and 128, `log_sync=0` (1 second), `log_announce=1`
(2 seconds), `log_delay=0` (1 second), and `announce_timeout=3`.
These values match the profile's settings. Full Annex I.3 conformance also
requires the Clause 9.3.2 BMCA and applicable port state behavior. This
firmware's automatic mode yields to a better grandmaster and stays passive
while preserving its local GNSS discipline. It implements a subset of the
election and management behavior and has no PTP receiver servo. Release
validation covers the local grandmaster and does not certify Annex I.3 or
independent timing accuracy. See [IEEE 1588-2019](https://standards.ieee.org/ieee/1547/6825/).

- PTPv2 over IEEE 802.3 Layer 2, EtherType 0x88F7, multicast MAC 01:1B:19:00:00:00, two-step Sync and E2E delay requests and responses.
- The transmit version applies to all outbound messages, including delay and management replies. The port accepts PTP 2.0 and 2.1 frames in its configured domain and profile (transportSpecific 0 in 2.0, SDO ID 0 in 2.1). Clients that require 2.0 headers should use the 2.0 transmit setting. PTP 2.1 support covers this profile's existing messages and excludes optional authentication, peer-delay profiles, and gPTP. [IEEE 1588-2019 changes](https://sagroups.ieee.org/1588/wp-content/uploads/sites/144/2020/04/IEEE-1588-2019-changes.pdf)
- The stable clock identity inserts ff:fe into the permanent Ethernet MAC. The single port number is 1.
- Automatic mode initially listens. Up to eight foreign sources are tracked by port identity. Two distinct, advancing Announce sequences qualify a source. Election compares priority 1, clock class, accuracy, variance, priority 2 and grandmaster identity. Candidates for the same foreign grandmaster favor the shorter path and then the port identity. A better source places the local port in passive state while GNSS continues to discipline the clock.
- Grandmaster-only mode uses the locally qualified reference. Select distinct domains or automatic mode for multiple potential providers. This is a single-port E2E implementation. Read-only PTP Management GET handles DEFAULT_DATA_SET, TIME_PROPERTIES_DATA_SET and PORT_DATA_SET. Queries must target the exact local clock and port. The response is unicast and limited to four messages per second. Unsupported GET IDs return a management error. SET, COMMAND and unicast negotiation do not change clock configuration.

An active provider advertises class 248 and unknown offset-scaled variance. Live GNSS accuracy is rounded upward from the estimated uncertainty with a floor of 1 ms. During holdover accuracy is unknown and traceability is cleared. A live GNSS peer with otherwise equal higher-priority properties wins before priority 2 is considered. Steps removed is zero when the local device transmits. The advertised category has not been measured on the wire.

The uncertainty estimate adds the GNSS or RTC allowance, the cross-timestamp allowance, a 10 µs allowance for uncharacterized PHY timing, and the SDK-reported timestamp increment. Holdover uses the existing calibrated RTC-assisted clock. PTP stops when the configured age or uncertainty limit expires. A reboot during a GNSS outage does not make calendar time eligible to serve as a grandmaster.

While the shared PPS uncertainty model is warming up, the PTP port reports
acquisition and withholds grandmaster transmission. The model switches to its
normal frequency allowance after 60 accepted PPS intervals. This prevents
repeated startup role transitions as the uncertainty grows between pulses.
Valid UTC, a usable Ethernet clock map, and the configured error limit still
govern grandmaster qualification. NTP follows its existing qualification rules.

The 100 µs engineering allowance in the locked PPS model budgets
uncharacterized GNSS and clock-model errors. Internal PPS residuals and the
Ethernet clock correlation bound are tracked separately. An independent UTC
reference and measurement of the PPS-to-wire path are needed to validate or
reduce this allowance on the P4.

## UTC, TAI and leap seconds

UBX builds poll NAV-TIMELS after PTP is enabled. The firmware derives TAI minus UTC by adding the fixed GPS-to-TAI offset of 19 seconds to the validated GPS-minus-UTC value. It checks the announced event week/date against the trusted UTC epoch and the reported time to the event. Receiver default and unknown sources are insufficient for qualification. NVS stores validated metadata when the offset or scheduled event changes, or when refreshing the record after seven days. Routine measurements are held in RAM.

An administrator can enter a verified TAI-minus-UTC value with an expiry when a receiver does not provide this metadata. Supply both values. There is no default 37-second offset. Stale manual values cannot override a known leap guard. The GNSS date must be within the supported epoch range. A backwards GNSS date that contradicts the fresh RTC date by more than one day prevents PTP qualification.

Validated leap flags are announced during the last UTC day preceding the event. PTP withdraws across the transition and NTP replies advertise unsynchronized status. Once UBX confirms the expected offset change, both services retire the old epoch and reacquire. Neither service smears time. A manually configured L76K offset cannot discover new leap events.

## Configuration and API

Open **PTP** from the appliance navigation. Saves and statistics resets require the existing update key in the X-Update-Key header. Existing appliance HTTP does not encrypt this key in transit. Use the trusted management network. Ordinary PTPv2 does not authenticate foreign grandmasters. A peer can influence automatic election but cannot steer the local clock.

| Setting | Default | Range |
|---|---:|---|
| enabled | 0 | 0 or 1 |
| automatic | 1 | 0 grandmaster only, 1 automatic |
| minor_version | 0 | 0 sends PTP 2.0, 1 sends PTP 2.1 |
| domain | 0 | 0–127 |
| priority1, priority2 | 128, 100 | 0–255 |
| log_sync | −3 | −3 to 1, base-2 seconds |
| log_announce | 0 | −1 to 4, base-2 seconds |
| announce_timeout | 3 | 2–10 received announce intervals |
| log_delay | 0 | 0–5, advertised minimum Delay_Req interval |
| antenna_ns | 0 | 0–100,000 ns |
| input_ns | 0 | ±100,000 ns |
| tx_ns, rx_ns | 0 | ±100,000 ns |
| holdover_s | 300 | 0–3,600 s, 0 disables PTP holdover |
| max_error_ns | 1,000,000 | 1,000–10,000,000 ns |
| utc_offset, utc_valid_until | 0, 0 | Clear both, or supply 19–99 s and a Unix UTC expiry |

The antenna and input corrections subtract their sum from the shared PPS measurement when PTP is enabled. Changing the combined correction causes both protocols to reacquire the reference. TX correction adds to the TX timestamp and RX correction subtracts from the RX timestamp. Apply corrections based on measured path delays. Configuration is persisted before it takes effect.

On upgrade, the previous PTP settings are loaded with transmit version 2.0.
Select **PTP 2.1** under **Transmit version** to opt in. Saving a changed
configuration persists it in NVS and restarts PTP qualification. The original
configuration record is retained for firmware rollback. The status API
reports `ptp_version` (major) and `ptp_minor_version` (minor).

| Endpoint | Purpose |
|---|---|
| GET /api/ptp/status | Reference state, role, identities, PTP properties, hardware capabilities and uncertainty |
| GET /api/ptp/clock | GNSS residuals, rate conversion, UTC and TAI view, resource diagnostics |
| GET /api/ptp/config | Stored settings |
| PUT /api/ptp/config | Authenticated partial update using application/x-www-form-urlencoded |
| GET /api/ptp/stats | PTP, timestamp, election, queue and link counters |
| GET /api/ptp/peers | Recently observed foreign masters |
| GET /api/ptp/history?minutes=60 | Bounded snapshots for 1, 15, 60, 1,440, or 10,080 minutes |
| POST /api/ptp/stats/reset | Authenticated reset with an empty body |

The statistics include separate RX and TX rejection counts for unavailable
MAC maps, future and stale timestamps, incompatible UTC models, and exceeding
the uncertainty budget. TX also counts timestamps older than its send window.
Requests received while the port is not grandmaster have their own counter.
The original association and timestamp-error totals remain available.

Unavailable measurements are JSON null. The web UI distinguishes the measured EMAC rate conversion from the applied hardware frequency correction, which is zero. The one-minute ring samples each second and stays in internal RAM. On rev3 with
PSRAM, the extended ring retains seven days of one-minute samples. The NTP
history ring also uses PSRAM and retains its existing 24-hour window.
Without PSRAM, the PTP ring retains 24 hours of minute samples and seven days
of hourly samples if the internal allocation succeeds. Extended PTP history is
freed on disable. All history is volatile.

The dashboard downsamples long PTP views to at most 60 points per response.
Use GET /api/ptp/history?minutes=60&before=<uptime_seconds> to read previous
one-hour windows at their stored resolution. The before timestamp is exclusive.
The PTP status API identifies the history allocation and seven-day sampling interval.
GET /api/history reports the NTP history allocation and total and free PSRAM.

The priority-7 unpinned PTP worker sits below the existing priority-18 PPS, priority-17 RTC capture, priority-12 GNSS and priority-10 NTP tasks. The Ethernet RX task copies bounded frames and timestamps into a 16-entry queue without blocking. The worker handles up to four frames per pass and replies to at most 32 Delay_Req messages per second. Disabled mode removes the multicast filter and sleeps the worker. Timing measurements and chart rendering stay outside the PPS interrupt path.

## Validation and deferred work

Run the internal suites with bash esp32_p4_ntp/tools/test.sh. PTP tests cover UTC/TAI arithmetic, invalid and expired metadata, leap directions and rollover, wire encoding and parsing, configuration, foreign master qualification and expiry, and holdover states. The adapter harness exercises the actual Sync/Follow_Up and Delay_Req/Delay_Resp paths against simulated descriptor timestamps, including missing and stale timestamps, generation changes, and link loss.

On the UBX rev3 appliance, the 0.15.3 OTA image confirmed its boot slot and
preserved the existing grandmaster configuration. During the PTP 2.1 check,
the firmware counted 65 hardware TX timestamps with matching Follow_Up
messages and 14 hardware RX timestamps with matching Delay_Resp messages.
Timestamp error and drop counters did not increase. NTP returned stratum 1
GPS replies and continued broadcasting. The appliance was returned to its
previous 2.0 transmit mode after the check. These observations came from the
appliance's counters. Client conformance and physical time transfer accuracy
remain to be measured.

Build with ESP-IDF tag v6.1.1 (commit 051e4c4eb20346e043cdd47bc388fde75ff8af63) and esp32_p4_ntp/tools/build.sh for the appropriate receiver and silicon family. The SDK version is included in the artifact directory name. UDP PTP, signaling and management writes, multiport/transparent-clock behavior, secondary GNSS, and precision hardware PPS output are deferred. Hardware timestamp behavior, interoperability, holdover performance and physical accuracy need independent validation. No external clients, switches, or other devices were configured for this implementation.

## NEO-F10N startup configuration

The P4 opens the existing UBX UART and polls MON-VER and the RAM configuration.
The serial log reports the software and hardware versions and the MOD, FWVER
and PROTVER extensions supplied by the receiver. A matching RAM configuration
qualifies immediately. Otherwise the P4 writes the documented SPG settings to
RAM, waits for VALSET acknowledgment, and verifies each key and value with
VALGET before qualifying GNSS UTC. Unknown keys, missing replies and mismatches
leave the receiver unqualified and the task retries. Receiver flash and backup
storage require no writes.

The profile uses 1 Hz navigation, a UTC-aligned 1 Hz rising-edge pulse with a
100 ms locked pulse width and zero unlocked pulse width, the stationary
navigation model, and USNO UTC. NAV-PVT and TIM-TP remain enabled at 1 Hz.
NAV-DOP runs every five epochs, NAV-SAT keeps its existing rate, and NAV-CLOCK,
NAV-TIMEUTC, and NAV-TIMEGPS are requested at 1 Hz. The extra messages are
available on UBX UART and are groundwork for decoded telemetry. Validated
NAV-PVT remains the epoch authority and the existing TIMELS handling controls
leap metadata. Electrical verification of unlocked pulse suppression and
comparison against an independent UTC reference are pending.

## USB receiver maintenance bridge

The UBX build exposes a local maintenance bridge on the existing 115200 baud
USB serial console. Run `python3 esp32_p4_ntp/tools/gnss_bridge.py /dev/ttyACM0`
with pySerial installed. The command prints a Linux pseudo-terminal path that
starts at 38400 baud. The host bridge forwards receiver bytes and translates
standard terminal baud settings into GNSS UART changes, including 9600 baud
for ROM safeboot. The console's speed stays at 115200 baud. The bridge is
paced by the console and does not provide modem-control signals.

Entering maintenance retires the GNSS timing anchor, suppresses new PPS
captures, and transfers UART ownership from normal receiver polling to the
bridge. Time service follows its existing loss-of-GNSS policy. After the
receiver utility has exited, Ctrl-C releases the bridge and restores the
normal receiver baud, parser, and configuration verification. If the relay
fails, the P4 stays in maintenance for recovery. Reconnect to the console
and send `quit` once the receiver is ready for normal operation.

Verify MON-VER and back up the receiver before any flash write. Validate the
updater against the pseudo-terminal with the receiver still in normal mode.
A receiver update and recovery test with the official utility remain hardware
validation steps.

## Constellation selection

The GNSS settings page lets UBX installations select Galileo, BeiDou, QZSS,
SBAS/WAAS, and NavIC. GPS stays enabled because the appliance asks the receiver
for USNO UTC. The receiver retains its existing signal plan and per-band
configuration. NavIC with plan 4 requires Selective L5 to be disabled on the
receiver. Constellation saves use the local web interface without an update key.

On the P4, the AT24C32 at address 0x57 uses two dedicated records at offsets
0x0e00 and 0x0e20. A save writes the alternate record and verifies it by
reading it back. The selected mask is applied to receiver RAM through the
GNSS task and verified by VALGET. The receiver configuration must qualify
again after a change. A unit without a saved selection uses its receiver's
existing constellation settings. A unit without an EEPROM rejects saves.

## GPS-disciplined frequency output

The standard P4 build omits this feature. Add `--gpsdo` to include it. For
example, to build UBX firmware for revision 3 with NTP broadcasts and GPSDO:

```sh
bash esp32_p4_ntp/tools/build.sh ubx rev3 --ntp-broadcast --gpsdo
```

This writes to a separate build directory ending in `-gpsdo`. GPSDO settings
remain in EEPROM when switching to a build without GPSDO.

Open **GPS clock output** at `/gpsdo`. Select a preset, enter a custom frequency
from 2 to 20 MHz, or select Off. The setting is accessible on the local network
without an update key and is saved to the RTC module AT24C32 EEPROM with readback
verification. API writes use `POST /api/gpsdo` with `Content-Type: application/json`
and an integer frequency in Hz. Use 0 for Off.
Existing GPSDO settings in P4 flash migrate to EEPROM at startup. Output starts
disabled on a new installation.

The P4 routes I²S MCLK from its audio PLL to **GPIO15** on the Waveshare
Ethernet board. Use a common ground and a compatible high-impedance logic
input. Use a suitable output buffer for coax or a 50 Ω instrument input.

The output waits for GPS lock and 60 accepted PPS intervals with an active
frequency fit. The P4 uses that fit to correct the requested frequency and
retunes at most every 30 seconds for a change of at least 2 ppm. In holdover
it retains the last setting for up to five minutes, then stops the output.
The dashboard shows the driver-reported frequency and the output state.

The MCLK output is frequency disciplined. Its edges have no defined UTC
phase. APLL retunes can interrupt the output. Output amplitude, jitter,
frequency error, and retune continuity require bench measurement.


## Same-pad PPS loopback test

Build the rev3 UBX test image with `bash esp32_p4_ntp/tools/build.sh ubx rev3 --ntp-broadcast --pps-loopback`
after activating ESP-IDF 6.1.1. Leave GPIO15 unconnected. The EMAC drives
its 1 PPS output on GPIO15, and the GPIO matrix feeds the same pad to one
MCPWM capture channel. A second channel on the same timer captures the
existing GNSS PPS on GPIO14. GPSDO and this build option share GPIO15.

The PTP statistics card and `/api/ptp/status` show whether capture
initialized, the capture timer frequency, both edge counts and the
signed EMAC-minus-GNSS phase modulo one second. Phase is unavailable until
both channels report recent, regular pulses. The free-running EMAC phase
will drift. This diagnostic does not associate UTC seconds, steer the MAC
or feed the existing PTP and NTP timestamp conversion paths.

On hardware, confirm both edge counts increase about once per second
without an external connection to GPIO15. Check capture stability under
normal network load before using these observations for a servo.

### Experimental EMAC steering

Use `bash esp32_p4_ntp/tools/build.sh ubx rev3 --ntp-broadcast --emac-steer`
for the opt-in steering image. It uses the same jumper-free GPIO15 loopback.
When both PPS signals and the GNSS reference qualify within a bounded boot
window, the firmware coarsely aligns the MAC phase before Ethernet starts.
The MAC counter keeps its local epoch. The existing PTP and NTP conversions
still supply TAI and UTC respectively and observe the actual MAC rate.

After startup, the controller applies bounded absolute frequency corrections
through ESP-IDF. It never steps the MAC while serving traffic. Loss of a
qualified PPS reference freezes the last applied correction. The status and
clock APIs report capture phase, startup alignment, servo activity, applied
ppb and hardware adjustment failures. A PTP client comparison against the
monitor-only build is needed to establish any precision gain.

On the UBX rev3.02 appliance, the steering image booted, passed OTA
verification, and resumed serving PTP and Stratum 1 NTP. Nine consecutive
live phase samples ranged from −25 ns to +6 ns with 13 ns RMS. This is
on-board loopback alignment. The packet cross-clock mapping still reported
about 1.68 µs estimated uncertainty, and downstream PTP accuracy was
outside the scope of this test.

### Packet timestamp mapping diagnostics

The PTP overview and `/api/ptp/status` report the latest accepted MAC read
bracket, clock-fit residual, map age at publication, and fit sample count.
The read bracket spans the GPTimer reads around the EMAC time read. The
residual describes the current fit, and the reported cross-clock bound is
evaluated at the latest fit anchor. Individual event timestamps can have
additional uncertainty when projected away from the anchor. Fields are
unavailable until the map qualifies. These diagnostics reuse the PTP worker's
existing map snapshot and do not make additional clock reads or alter packet
timestamp conversion.

On the deployed rev3 steering build, 24 readings showed a 1,200 ns read
bracket and a 53–69 ns fit residual. The anchor uncertainty was 1,685–1,702 ns.
These are on-device estimates. Client-side synchronization and absolute UTC
accuracy require separate measurements.

### Faster cross-clock reads and PPS anchor comparison

Build the rev3 steering image with `--fast-map` on ESP-IDF 6.1.1. This enables
the steering build and brackets the EMAC subsecond register read with
GPTimer reads. The seconds register is checked on both sides to reject a
rollover. Both PTP and hardware NTP use the resulting clock observations
through their existing conversion logic.

The status API's `pps_anchor_shadow_delta_ns` is the signed phase shift that
would result from anchoring the existing mapping rate to the paired hardware
PPS captures. The current map identifies the MAC integer second, and the
firmware rejects stale or ambiguous pairing. A null value means no qualified
comparison. On the live-anchor build, `pps_anchor_applied_ns` reports the
correction applied to both PTP event timestamp directions. Candidates outside
±500 ns are rejected, and the correction moves at most 25 ns per 250 ms
toward the accepted candidate or zero if qualification is lost. The base
map still validates event timestamps and supplies their rate and epoch. The
uncertainty budget includes the magnitude of the applied correction. Hardware
NTP and the EMAC frequency servo retain their existing timing paths.
