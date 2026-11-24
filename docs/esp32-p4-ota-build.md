# ESP32-P4 Ethernet update build — 0.3.0

## USB installation verified; Ethernet update tests pending

The UBX rev3 factory image was USB-flashed to the identified ESP32-P4
**rev3.2**, USB bridge serial `5C94042878`, on 2026-11-24 after the user
reconnected it and requested flashing. Esptool verified the full written hash.
The bootloader reports both OTA slots and loads the app at **0x20000**.

Serial checks show version **0.3.0**, acknowledged UBX configuration,
**LOCKED / stratum 1**, GPS fix with 12 satellites and advancing PPS/UBX/UTC
counters. UART errors, capture faults and queue drops remain zero. The DS3231
is present with valid calendar and oscillator-stop flag cleared. The explicit
`update-key` command returns a correctly formatted key; the key itself is not
stored in diagnostic logs or Git.

Ethernet is disconnected per the user. **HTTP/NTP network checks, application
upload over Ethernet and actual power-loss/bootloader rollback tests remain
pending.** Initial USB installation is verified; this does not establish that
the network update/rollback path has passed a hardware test. Earlier 0.2.8
serial notes are historical.

For the previously identified **UBX / ESP32-P4 rev3.2** device, the initial USB
image is `build-p4-ubx-rev3/pico_time_p4.factory.bin`, written at **0x0** with
DIO / 40 MHz / 4 MB settings. Select the P4 USB bridge (`5C94042878`), not a
Pico. Do not use an app-only image to migrate the old partition layout.

After that USB migration, the network-upload file is
`build-p4-ubx-rev3/pico_time_p4.bin`. Both OTA slots have 1,966,080 bytes.
The application USB offset is now **0x20000** (previously 0x10000). The merged
factory image includes the matching OTA-aware bootloader, partition table,
blank OTA selection data and application, generated from the IDF manifest.

## Behavior

- Dashboard Firmware update link -> `/update`. Local binary upload uses
  authenticated `POST /api/update`, with status at `GET /api/update`.
- A persistent random 256-bit per-device update key is generated with the
  hardware entropy source enabled before peripheral initialization and saved
  in NVS. Retrieve it only with explicit USB serial `update-key`. No key is
  included in HTTP responses, source/build configuration, release manifests
  or automatic logs. Application OTA retains NVS; merged USB reinstallation
  can erase it and regenerate the key.
- Prefix validation rejects wrong chip/revision, receiver variant, update
  layout/identity and non-application/oversized images before flash erase.
  Both receiver variants carry fixed-offset identity metadata in flash.
- Uploads stream in bounded blocks to the inactive slot, with a 120-second
  receive deadline. IDF validates the full image checksum and appended SHA-256.
  The boot slot changes only after successful completion. Failure aborts the
  handle; interruption leaves the existing selection unchanged.
- A successful upload responds before a delayed reboot. Concurrent/pending
  uploads and uploads during first-boot confirmation are rejected.
- On a pending OTA boot, startup confirmation checks key storage, HTTP route
  registration and GNSS/PPS/NTP task progress during the last 10 seconds of a 20-second check after HTTP
  registration.
  Optional external GPS fix, RTC, carrier and DHCP are not prerequisites.
  Failed startup checks request rollback; IDF rollback is enabled in both
  application and bootloader configurations. This is a startup check, not a
  continuous time-quality monitor.
- Host `tools/upload.py` supports a hidden key prompt/private key file, exact
  binary uploads, receiver/readiness preflight and no credential forwarding
  through redirects. It was tested against a local fixture server only.

Use a trusted LAN: HTTP does not encrypt the key/image in transit. No runtime
HTTP client/downloader, TLS dependency, automatic update check, secure-boot
fuse change, or timezone-download code was added. Reboot/time-service
interruption is expected during an update. Checksums are integrity checks,
not secure-boot signatures.

The RTC GPIO9/10 assignments remain unchanged and are not exposed on this
board's main header. The README now calls this out; SQW/32 kHz need a separate
remap before wiring. OTA does not change GPS PPS GPIO14 or UART GPIO4/5.

## Build artifacts

All four builds pass project `-Wall -Wextra -Werror` under ESP-IDF 6.0.1.

| Receiver | Silicon | Application bytes | Named BSS bytes | Factory SHA-256 |
|---|---|---:|---:|---|
| UBX | rev1 | 1,294,400 | 17,944 | `2ee068f03649c466a297274b4dc951fcbe7bc4615585f3efc0c0765e1babe9da` |
| UBX | rev3 | 1,295,792 | 17,944 | `d234b0885825aa6860db23326451038b7c586b2fb6491fd84f9558a161faeb9f` |
| L76K | rev1 | 1,293,312 | 16,904 | `1ba94a4b07b7119d186d9f098ca4b5f332c4c0a3f1a6c75529166d799a2f2374` |
| L76K | rev3 | 1,294,688 | 16,904 | `1a91af546f2392715b5c364d051e7146f6df6d54b9740b41946d416af6042df4` |

Each build directory contains `pico_time_p4.bin`, `pico_time_p4.factory.bin`
and `pico_time_p4.release.json`. Named BSS excludes flash-map placeholders,
heap, initialized data and task stacks. The upload allocates one 4096-byte
streaming buffer; it never loads an application image wholesale into RAM.

Packaging checks verify exact slot layout, application offset, fixed identity,
receiver, chip revision limits, rollback configuration and every merged flash
payload. ELF checks verify versions, const timezone tables in read-only flash
and absence of linked `esp_http_client_*` / TLS-handshake functions. Manifest
and raw build logs remain ignored host artifacts under `build/` and `/tmp`.

## Validation completed

- Existing GNSS/PPS/NTP and DS3231 host suites: normal and ASan/UBSan /
  float-cast-overflow; warnings treated as errors.
- Update image/key validation: normal and sanitized builds.
- Actual C upload handler with injected HTTP/flash failures: authentication,
  wrong target/variant, size, prefix fragmentation, exact streaming, truncated
  input, timeout, begin/write/end/selection failures and delayed reboot gating.
  Normal and ASan/UBSan runs pass. These are host mocks of IDF calls, not a
  hardware flash/power-loss test.
- Actual startup supervisor: recent task progress, failed key setup, failed
  confirmation, rollback decision and reboot delay.
- Actual embedded dashboard and update-page JavaScript: healthy/offline
  rendering, authentication header/key clearing, progress, rejection, oversized
  file, success and lost connection behavior.
- Actual host uploader against a local HTTP fixture: exact bytes/header,
  variant preflight, server rejection, redirect refusal and no key logging.
- Required timezone, GPS-validation and UBX C tests pass under
  `-std=c11 -Wall -Wextra -Werror`; both Pico firmware variants rebuild.
  Neither Pico was flashed.
- Shell syntax and Git whitespace checks pass. UTC-only timing paths audited;
  timezone lookup remains presentation-only.

Timezone sources were checked before compilation: embedded/host IANA **2026f**,
latest upstream boundary **2026f**, unchanged. Generated range **2020–2050**:
**301 zones, 73,617 points, 1,374 rings, 6,721 transitions**. No generated
files were rewritten for this OTA update.

## Device validation when reconnected

1. Identify the P4 and USB-flash the matching merged factory image. Verify
   version 0.3.0, DHCP/HTTP, GPS/UBX ACK/PPS, qualified UTC/NTP and RTC detection.
2. Retrieve/save the key privately; confirm `/api/update` reports the correct
   receiver, slot, capacity and readiness.
3. Upload the matching application image over Ethernet. Confirm the alternate
   slot, startup confirmation within about 30 seconds and restored NTP/HTTP.
4. Verify rejection of wrong keys, factory images, wrong receiver/silicon and
   corrupt/truncated uploads while retaining the current boot slot.
5. In a controlled test with USB recovery available, exercise interruption and
   an unconfirmed/bad-startup image to verify actual bootloader rollback.

Step 1 is complete for USB boot, GPS/PPS/UBX, RTC and key initialization.
Its HTTP/DHCP/NTP checks and steps 2–5 involving Ethernet remain pending.
