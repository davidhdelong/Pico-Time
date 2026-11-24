# ESP32-P4 serial bring-up — 2026-11-24

## Verified after PPS and UART wiring corrections

After the user corrected the PPS and serial connections, the existing UBX
**0.2.8** image received the full receiver configuration ACK on its first
attempt. No further firmware change or flash was needed. PPS is on GPIO14;
GPS TX -> GPIO5, GPS RX <- GPIO4, with shared ground.

The latest serial check spans uptime 8–28 seconds. The clock was **LOCKED**
at every sample, advertising stratum 1 / GPS quality in status. Valid UBX
frames increased **9 -> 19 -> 29**, accepted UTC messages **8 -> 18 -> 28**,
and accepted PPS samples **7 -> 18 -> 28**. Configuration ACK count was 1,
NACK count 0; UART errors, capture faults and queue drops all remained 0.
GPS had a fix with 12 satellites. PPS periods were approximately 1 second.
Reported model uncertainty after acquisition was about 195–346 us in the
later snapshots; this is not an external accuracy measurement.

NMEA frames remain enabled alongside UBX, but only qualified UBX NAV-PVT
feeds UTC in this variant. The unchanged firmware successfully configures
and uses UBX once the command path is connected. The earlier jumper-contention
hypothesis was not established; the user reports both USB UART isolation
jumpers already open.

Evidence: ignored `build/p4-after-uart-rewire.log`. These checks verify the
serial receiver/control/PPS/clock paths. Ethernet was not connected, so HTTP
and NTP network service operation remains unverified. Earlier failures below
are historical observations from before the physical corrections.

## GPIO14 diagnostic build and earlier failed tests (0.2.8)

P4 UBX rev3 **0.2.8** was flashed on the same identified rev3.2 board with
esptool hash verification. PPS remains GPIO14. Live GPIO dump confirms input
enabled, output disabled, pull-up disabled and pull-down disabled. Unlike the
0.2.5/0.2.6 weak pull-up configuration, this F10N input has no internal bias.
The L76K variant retains its existing pull-down configuration.

The user reports that the GPS PPS LED flashes after booting with PPS detached,
and stops immediately when PPS is attached to GPIO14, including when attached
after startup. This is a receiver-side symptom, not merely missing software
edge detection. It does not establish a specific electrical cause. GPIO6 had
allowed the GPS LED to flash but the P4 did not detect transitions there.

0.2.6 received valid NMEA at 38400 with a fix and 12 satellites but no UBX ACK.
The later 0.2.7 and initial 0.2.8 checks received **zero UART bytes**, not just
unqualified UTC. After the user reboot/reconnect test, NMEA reception recovered
on 0.2.8 with a fix and 12 satellites, zero UART errors, but no UBX frames/ACKs. 0.2.8 GPIO14 sampled LOW in all 301 samples, with no raw IRQ
edges. After the requested GPS-only reboot/reconnect test, the user confirms that
attaching PPS to GPIO14 still stops the receiver LED with both host pulls
disabled. Removing internal bias did not resolve the symptom. Pin voltage /
loading and exact header mapping require physical measurement or a clear board
photo before further firmware changes. Do not report PPS, receiver control,
or clock lock as verified.
Ethernet remains disconnected per the user; network checks remain deferred.

Additional on-demand diagnostics:

- `gpspoll`: UBX-MON-VER poll plus the same volatile legacy NAV-PVT enable
  command used by the working Pico. Regular full-configuration ACK gating
  remains in force; a poll response alone cannot qualify UTC.
- `gps`: bounded 2048-byte UART snapshot, kept in ignored local evidence logs.
- `ppsprobe`: three-second floating/pull-up/pull-down comparisons after a
  fresh GPS fix. The probe is refused without that fix. Raw IRQs remain counted
  but are withheld from discipline during probing; normal bias is restored and
  qualification is reset. No GPS reboot should occur during this explicit test.

The initial bias comparison was refused while navigation was absent. Once
NMEA recovered, the full 0.2.8 probe ran with a fresh fix:

| Input bias | LOW samples | HIGH samples | IRQ edges within 3-second window |
|---|---:|---:|---:|
| Floating | 301 | 0 | 0 |
| Weak pull-up | 0 | 301 | 0 |
| Weak pull-down after startup | 301 | 0 | 0 |

The raw IRQ total increased from 0 to 1 across the bias changes, while accepted
PPS samples remained 0. This bias-induced transition demonstrates an interrupt
response; it is not a GPS pulse and was withheld from discipline. A subsequent
floating-input poll was 301/301 LOW with no transitions or IRQ edges. The input
follows host bias instead of showing a repeating receiver-driven waveform;
this does not identify the physical cause. Both pulls were restored disabled.
The identity/Pico-command probe still received no UBX frames or ACK/NACK, and
the 2048-byte snapshot contained NMEA only. GPS retained a fix with 12 satellites
and zero UART errors; the clock correctly remained UNSYNCED / stratum 16.
Physical voltage/loading and header-position evidence is needed to proceed.

All four 0.2.8 P4 builds and the required Pico L76K/UBX builds passed. P4 host
GNSS/clock/RTC suites passed normally and under ASan/UBSan/float-cast-overflow;
health formatter and embedded dashboard tests passed. Required C timezone,
GPS-validation and UBX tests passed with `-Wall -Wextra -Werror`.
ELF/application versions, merged flash offsets, read-only timezone tables and
absence of linked runtime HTTP-client/TLS-handshake symbols were checked.

Timezone sources were checked before compiling: embedded and host IANA
**2026f**, latest boundary release **2026f**, unchanged. Range **2020–2050**;
**301 zones, 73,617 points, 1,374 rings, 6,721 transitions**. Conversion remains
confined to presentation; UTC timing paths are unchanged. No Pico was flashed.

| Receiver | Silicon | Application flash bytes | Static BSS bytes | Factory SHA-256 |
|---|---|---:|---:|---|
| UBX | rev1 | 1,236,432 | 17,792 | `76641fa4cfdacc595ddc5fe517ba40dfaf0ec603c75fa321b91bccf72a3d69b1` |
| UBX | rev3 | 1,237,552 | 17,792 | `c13d3093aa0eb73216ac050ecff44ebb2f9a819e193ffd771c3137a29d9d0160` |
| L76K | rev1 | 1,235,328 | 16,752 | `7d51aee751a70ac7c661d949034370acf856ed5f770bff31117c7f8e79e77001` |
| L76K | rev3 | 1,236,448 | 16,752 | `9966db50fb07141651696209305ed1912219792260d278a56bdd5cd5796ffdd4` |

BSS counts include only named BSS sections, excluding flash-map placeholders,
heap and stacks. Raw diagnostic logs are ignored under `build/`. Current image
manifest: `build/p4-current-build-manifest.json` (not tracked).

## Earlier GPIO6 result (0.2.5)

UBX **0.2.5** is flashed on the identified ESP32-P4 **revision 3.2**, base MAC
`e8:f6:0a:eb:8d:c3`, through USB-UART serial `5C94042878`. Esptool verified the
flash hash after writing the matching rev3 factory image. No Pico was flashed.

The user explicitly requested serial diagnostics and deferred Ethernet tests.
The P4 boots normally. The GPS is confirmed to be NEO-F10N; valid checksummed
NMEA is received at **38400 baud**, reporting a position fix and **12 satellites**.
UART errors remain zero. UBX frames and configuration ACK/NACK are not seen.
`receiver_configured` is false, so NMEA navigation data is not promoted into
qualified UBX timing. The clock remains UNSYNCED / stratum 16. A valid GPS fix
is deliberately reported independently of UTC qualification.

The user reported a blinking PPS LED and reseated/replaced the signal cable.
Two independent three-second polls in 0.2.4 read GPIO6 HIGH in all 602 samples,
with zero transitions and zero raw IRQ edges. GPIO dump confirmed input enabled,
output disabled. After changing the F10N input to a weak pull-up (no pull-down),
0.2.5 again read 301/301 HIGH, zero transitions/IRQs. The raw edge counter runs
before GPS/UTC qualification and is not gated by the missing UBX ACK. The input
has not demonstrated a repeating electrical PPS signal. **PPS capture and time
synchronization are not verified.** A connector/pin/continuity check is still
needed; the current evidence does not establish the specific wiring fault.

TIMEPULSE shares SAFEBOOT_N in the NEO-F10N. An external pull-down is not
appropriate; the firmware now uses a weak pull-up for this receiver and retains
the existing L76K pull-down policy. This startup precaution does not establish
the cause of the missing signal. See the
[u-blox manual](https://content.u-blox.com/sites/default/files/documents/NEO-F10N_IntegrationManual_UBXDOC-963802114-12193.pdf).

RTC/SQW/32 kHz are not detected on the connected setup. RTC hardware operation
was not requested/established in this check. Ethernet is unplugged per the user;
HTTP, DHCP and NTP network checks are deferred, not counted as passed.

## Software changes

- On-demand `status`, `gps` and `pins` console commands; no continuous debug
  stream is enabled. Status uses the same bounded formatter as HTTP under its
  own formatting mutex, separate from the short clock-state snapshot lock.
- Receive-byte, valid UBX/NMEA-frame, UTC-message, configuration attempt/ACK/NACK
  and raw PPS-edge counters distinguish wiring/protocol issues from clock policy.
- A 128-byte receive snapshot is copied under a short critical section and
  printed only by the explicit `gps` command. Raw location samples remain in
  ignored host build logs; no precise user location is included in these notes.
- Navigation fixes remain visible even if UBX UTC is unqualified; stale fixes
  expire after three seconds. NMEA observation cannot bypass the UBX timing gate.
- Configuration retries are bounded to one attempt per five seconds until ACK.
  A checksum-tested NMEA-PUBX-CONFIG frame opens UART1 UBX/NMEA protocols while
  retaining 38400 baud, followed by the existing RAM-only timing configuration.
  No save, factory reset or antenna/user-delay calibration command is sent.

## Build handoff

All four 0.2.5 P4 images compile with project `-Wall -Wextra -Werror`.
Factory images are for offset 0x0; application-only images are for 0x10000.

| Receiver | Silicon | Application flash bytes | Static BSS bytes | Factory SHA-256 |
|---|---|---:|---:|---|
| UBX | rev1 | 1,235,040 | 15,864 | `7d3d69edb0b076f22e97db7201014996412a4c88acc62b0d14575fc9fb441673` |
| UBX | rev3 | 1,236,160 | 15,864 | `2cd1125419abde70203c387d0911b89faf783b7617367d7d68b142023cab864d` |
| L76K | rev1 | 1,233,920 | 14,824 | `5d34daede76a8de234640f3e10828c7a1f12e6cd68dee0881007a21db963ffd9` |
| L76K | rev3 | 1,235,040 | 14,824 | `f30c2cd2d80bcb4ff21e22de02eb48ac716adc0c0c8c5bb1a03cb12733103907` |

Artifacts: `build-p4-<receiver>-<silicon>/pico_time_p4.factory.bin` and
`pico_time_p4.bin`. Manifest: ignored `build/p4-current-build-manifest.json`.
Named BSS totals exclude flash-mapping dummy sections, initialized data, heap
and task stacks. ELF versions, merged payload offsets and read-only/XIP
timezone symbols were checked; no runtime HTTP client/TLS handshake is linked.

Validation:

- Existing P4 GNSS/NTP and RTC suites pass with warnings denied, both normally
  and under ASan/UBSan/float-cast-overflow checks.
- The actual C health formatter is compiled/tested for fresh NMEA navigation
  without UTC lock, stale navigation, GPS lock and bounded JSON output.
- The manufacturer-format UART bootstrap packet matches its exact checksum
  fixture. Existing RAM-only UBX configuration/ACK/NACK tests pass.
- Actual embedded dashboard JS and shell syntax/whitespace checks pass.
- Required timezone, GPS-validation and UBX host tests pass with warnings as
  errors; both original Pico variants were rebuilt successfully.

## Timezone regeneration

Host IANA advanced from **2026e to 2026f**. The upstream boundary release remains
**2026f**. The matching `timezones-1970.geojson.zip` was downloaded to the ignored
host workspace, and the exact generator command was run without changing its
2020–2050 range, asset type, pinned boundary version or simplification settings.
Generated data now contains **301 zones, 73,617 points, 1,374 rings and 6,721
transitions**. The geographic source is unchanged; rules reflect host IANA
2026f. No runtime download/TLS or database-in-RAM copy was added. Only HTTP/
status presentation performs timezone conversion; PPS, RTC synchronization,
UTC discipline, holdover and NTP timestamps remain UTC.

Hardware evidence is preserved in ignored `build/p4-025-final-serial.log`,
`p4-025-final-health.json`, `p4-0.2.5-hardware-verification.json` and prior
`p4-new-wire-check.log`. These records prove GPS reception, not PPS operation.
