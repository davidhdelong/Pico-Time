# ESP32-P4 hardware/interleaved NTP — 0.4.0 build handoff

## OTA installation and hardware capture verified

Version **0.4.0** implements native P4 EMAC RX/TX timestamps, bounded MAC-clock
mapping to disciplined UTC, RFC 9769 interleaved client/server NTP and ordinary
NTP fallback. All four receiver/silicon builds and host tests pass.

On 2026-11-24 the identified UBX rev3.2 P4 at **10.254.0.11** was updated over
Ethernet, using the private saved key and app-only image SHA-256
`517535359fed56a4333ec10a81e408a98dd9dc1ff7fa4b17446266eac281a1e9`.
The upload succeeded, changing the active slot from **ota_0 to ota_1**. Firmware
0.4.0 remained up, update readiness returned, and `pending_verify` is false:
startup verification completed. The saved key still authenticates after OTA,
confirmed with a zero-length upload rejected before any flash write. No key
contents appear in logs, source or this report.

Live checks at uptime 45–93 seconds showed **LOCKED / stratum 1**, a GPS fix
with 12 satellites, PPS, acknowledged UBX configuration, a valid DS3231
calendar with OSF clear, America/Chicago and timezone rules/boundaries 2026f.
Dashboard, update page and health/update APIs returned successful responses.
Ordinary NTP returned 48-byte stratum-1 GPS replies with valid origin matching.

A real isolated chrony **4.8** client, configured `xleave` against the P4,
reported **Interleaved: Yes**, four valid responses and three good measurements.
P4 counters after that test were **10 mapped hardware RX, 10 mapped hardware
TX, 7 basic replies and 3 interleaved replies**. Timestamp fallbacks/faults,
raw/PPS queue drops, capture/UART/HTTP errors were all zero. The mapping-anchor
estimated bound was about **1.10–1.15 us**; this is additional clock-mapping
uncertainty, **not measured absolute UTC accuracy**. The client test's roughly
216-us offset and 2.6-ms delay are relative to the host, not an independent
reference. Longer stability, network-load and independent accuracy tests
remain pending.

Ignored evidence: `build/p4-040-ota-verification.jsonl` and
`build/p4-040-live-chrony.txt`. No USB access was used for this deployment.
The initial successful upload and confirmation are now verified. Deliberate
failed-boot/power-loss rollback testing remains pending until USB recovery is
available; `rollback_enabled` alone is not treated as a completed rollback test.

For future updates use **`build-p4-ubx-rev3/pico_time_p4.bin`** and the private
key. The existing identity/layout 1 remains compatible; no partition-table
migration is needed from 0.3.0.

## Timing/transport behavior

- The native Ethernet MAC is configured for digital subsecond rollover, an
  XTAL source and hardware capture. Its time is initialized once to an
  arbitrary free-running epoch. The firmware does not step it to GPS UTC,
  advertise PTP, or open PTP network ports.
- Eight GPTimer/MAC/GPTimer read brackets are sampled every 250 ms. The
  narrowest bracket is used in a two-anchor affine mapping. Samples wider
  than 20 us, intervals outside the model, non-monotonic clocks, ratios beyond
  +/-500 ppm, mappings older than one second and packet conversion estimates
  over 50 us are rejected. A 1 ppm rate-uncertainty floor and timestamp
  quantization margins are included. These are estimated bounds, not a
  calibrated hardware cross-capture guarantee.
- A current immutable UTC view converts packet times using the public clock's
  continuity rate. Retrospective packet conversion does not rewind or mutate
  the shared clock/holdover model. Faults and epoch discontinuities invalidate
  protocol history through a generation counter; quality transitions do too.
- Only complete checksummed unicast IPv4/UDP NTP requests without IP options
  or fragments are intercepted. A 16-entry bounded queue preserves the MAC
  RX timestamp; queue pressure forwards the packet once to the existing IP
  stack. Other traffic retains normal esp-netif/lwIP processing. The UDP/123
  socket remains for fallback; IPv6 NTP is not added.
- Replies on the captured path use the request's Ethernet peer and local
  IPv4 address, valid IP/UDP checksums and IDF's per-transmission timestamp
  API. DHCP/IP changes prevent sending a queued response from an old address.
  The required **Ethernet transmit mutex** serializes raw NTP and normal IP
  traffic. The RX task has a 4096-byte stack for bounded packet parsing plus
  normal-stack forwarding.
- Basic replies use the current receive time and estimated current TX time.
  Interleaved replies use the matching prior response's actual hardware TX
  timestamp. A fixed 64-pair cache is keyed by source IP, not UDP port, and
  expires at one hour. Receive cookies are consumed once; low-order type bits
  and collision checks separate receive/transmit cookies. Missing capture,
  stale model/cache, errors and insufficient clock quality use basic mode.
  V3 requests receive basic v3 responses; v4 clients negotiate implicitly.
- NTP root dispersion includes the clock/model error plus packet mapping
  error or the retained prior transmit stamp's uncertainty. This does not
  calibrate PHY delay, switches or client-side timestamp errors. No absolute
  nanosecond accuracy is claimed.

Health JSON and the dashboard expose MAC setup/mapping readiness, mapped
hardware RX/TX counts, basic/interleaved reply counts, timestamp fallbacks,
missing-TX diagnostics and queue drops. A successful MAC TX capture from a
basic reply counts as a capture even though that reply cannot carry its own
post-transmission timestamp. Only a later interleaved reply can convey it.
The mapping-bound field describes the latest anchor, not a universal bound
for every packet's extrapolation. The on-screen clock uncertainty remains
UTC discipline uncertainty; root dispersion accounts for packet mapping too.

## Builds and sizes

ESP-IDF **6.0.1**; project C warnings treated as errors. Build config now uses
`sdkconfig.hwntp`, ensuring old cached defaults do not leave the transmit
mutex disabled. Packaging verifies both transmit serialization and rollback,
partition/image layout, application identity, receiver, silicon and merged
flash payload offsets. The OTA partition layout is unchanged.

| Receiver | Silicon | Application bytes | Named BSS bytes | Factory SHA-256 |
|---|---|---:|---:|---|
| UBX | rev1 | 1,304,112 | 20,704 | `15bf637e9e3f329d152634883080533acda6949520e939b59bfb09637f0d1089` |
| UBX | rev3 | 1,305,504 | 20,704 | `75ce5baae8898e09567877f0aff184923ecc491d65b74ea1e69ab791a163cd5f` |
| L76K | rev1 | 1,302,976 | 19,664 | `72897069ce733c570a4061e04bb5195782ee348348db990d2059369e727acd9f` |
| L76K | rev3 | 1,304,368 | 19,664 | `3e58aefd135784e50d40de1f7eb946eb0135bce66feac0190784bc1fd7043598` |

Factory images are merged USB/recovery files for offset **0x0**. Application
images live at USB offset **0x20000** or are uploaded as app-only binaries.
Each slot is 1,966,080 bytes. BSS excludes initialized data, heap, flash-map
dummies and task stacks; the raw RX queue additionally holds 16 bounded packet
records on the heap. The timezone tables remain const/read-only flash/XIP.
Image/release manifests and raw logs remain ignored build artifacts.

## Validation passed

- Existing P4 GNSS/PPS/NTP, RTC, update/authentication, failure injection,
  startup, dashboard and host uploader suites pass.
- New C tests pass normally and with ASan/UBSan/float-cast-overflow: checksum
  and truncation checks, 20,000 malformed-frame fuzz inputs, affine mapping
  drift/reset/staleness, retrospective UTC conversion, era wrap, replay,
  client IP isolation, equal RX/TX request rejection, v3 fallback, loss/missing
  TX handling, quality/generation invalidation, cookie collisions, capacity
  eviction and expiration.
- The actual Ethernet RX/TX callback code is compiled under driver/queue mocks
  to verify timestamp copying, exact buffer ownership, single fallback on
  queue pressure, transmit metadata/error handling and IP-change guards.
  Normal and ASan/UBSan runs pass.
- Actual health formatter tests validate each new counter/type/value; embedded
  dashboard JS verifies mapping-ready and software-fallback rendering.
- An isolated real `chronyd -x` process exchanges NTP with the actual protocol
  engine on loopback. `chronyc ntpdata` reports **Interleaved: Yes** and valid
  responses; server counters show basic then multiple interleaved replies.
  The host system clock and existing daemon configuration are not modified.
  This uses synthetic host timestamps and is not a P4 hardware accuracy test.
- Required timezone, GPS-validation and UBX C tests pass with
  `-std=c11 -Wall -Wextra -Werror`. Both original Pico firmware variants
  rebuild; neither was flashed. Shell syntax and Git whitespace checks pass.
- All four ELF/image identities and versions were checked; timezone symbols
  are read-only; no runtime HTTP client/TLS handshake symbols are linked.
  Timezone calls remain in presentation, outside capture/NTP/RTC/holdover
  and discipline paths.

Before compilation, source checks confirmed embedded/host IANA **2026f** and
latest timezone-boundary release **2026f**, unchanged. Geographic source is
still the 1970 asset. Rules cover **2020–2050** with **301 zones, 73,617 points,
1,374 rings and 6,721 transitions**. No timezone data regeneration was needed.

## Remaining hardware validation

1. Continue sustained RX/TX capture and mapping monitoring, including actual
   client port changes and lost packets.
2. Compare client offset/jitter against the 0.3.0 software path, idle and while
   HTTP/Ethernet traffic is active. Where supported, enable client NIC
   `hwtimestamp` separately. Use an independent reference for accuracy claims.
3. Test link loss, GPS loss/holdover, mapping failures and cache pressure;
   ordinary clients must retain basic NTP fallback with honest quality.
4. Exercise deliberate failed-boot/power-loss rollback with USB recovery
   available. Do not infer this result from a successful OTA/confirmation.

References: [RFC 9769](https://www.rfc-editor.org/rfc/rfc9769.html),
[Espressif Ethernet timestamp APIs](https://docs.espressif.com/projects/esp-idf/en/v6.0.1/esp32p4/api-reference/network/esp_eth.html),
[chrony configuration](https://chrony-project.org/doc/latest/chrony.conf.html).
