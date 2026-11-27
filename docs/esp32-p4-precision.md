# ESP32-P4 timestamp refinement and measured servo update — 0.8.0

This update keeps the existing NEO-F10N/P4 wiring, GPS-defined UTC, hardware PPS
capture, Ethernet RX/TX timestamps, interleaved NTP and 32 kHz-only RTC holdover.
It adds four software refinements. These changes do not establish independently
measured absolute UTC accuracy or compensate client-side Wi-Fi asymmetry.

## Timer alignment

The PPS capture timer and the ordinary-read timer still share their clock and
10 MHz divider, with independent capture registers. After both timers start,
64 edge/read/edge counter triplets measure the offset. The narrowest valid
bracket supplies a fixed origin and a half-bracket plus two-tick uncertainty
allowance. This avoids including the entire software timer-start operation in
the alignment bound. The origin never changes while timestamps are published.
No per-PPS software timestamp replaces the ETM capture.

The board reported a 12,700 ns bound before this update and 1,200 ns after it.
This is a tighter measured alignment bracket, not proof of a corresponding
absolute time-error reduction. The independent 100 us engineering margin stays.

## Ethernet clock fit

The previous two-point affine mapping is replaced by a centered least-squares
fit over up to 32 bracketed cross timestamps, sampled every 250 ms. Relative
coordinates avoid precision loss from large absolute counter values. It starts
with two points and fills in about eight seconds.

Once four samples exist, a narrow read whose residual exceeds 1 us plus three
combined bracket/residual allowances is rejected. Conversion immediately becomes
unavailable while an outlier is unresolved; three consecutive outliers restart
acquisition. MAC/system resets, a gap over two seconds and implausible clock
ratios also invalidate the model. Conversion remains bounded to one-second-old
models/events, +/-500 ppm clock ratios and at most 50 us mapping uncertainty.
Normal software fallback remains available and is counted.

Uncertainty propagates every sample bracket through the fit's absolute prediction
weights, adds the largest fitted residual, a 250 ns fixed allowance and at least
1 ppm extrapolation growth. Filtering does not justify reducing the advertised
bound by a square-root-of-samples factor. In particular, the fitted bound can be
larger than the old two-point bound while the measured conversion noise improves.

Dashboard/health diagnostics add sample count, residual, rejects and acquisitions.

## GPS pulse quantization correction

The [F10 SPG 6.00 protocol specification](https://content.u-blox.com/sites/default/files/documents/u-blox-F10-SPG-6.00_InterfaceDescription_UBX-23002975.pdf)
defines TIM-TP as a forecast for the **next** pulse. A correction is eligible only
when UTC is the pulse time base, UTC is available, qErr is valid, the pulse is
GNSS-locked, the UTC standard is known, and week/TOW describes an integral second.
Corrections larger than 1 us are rejected.

A forecast is consumed at most once. It must arrive before the physical capture,
be less than 1.5 seconds old, and its full UTC epoch must exactly match the next
NAV-PVT-qualified epoch. No GNSS-to-UTC leap offset is guessed. Missing, invalid,
late, duplicate, stale, unlocked, fractional or mismatched forecasts do not move
the anchor or qualify UTC.

Positive qErr means a late physical edge: subtract its local-counter equivalent
from the capture used for interval/frequency estimation. UTC interpolation uses
the physical capture plus its signed UTC phase. Keeping freshness tied to the
physical capture avoids a brief stratum demotion when a negative correction puts
the ideal second slightly after the physical edge. The shared zero-phase API and
observation ABI remain unchanged for Pico and Rust callers.

**The installed NEO-F10N currently reports flags 27 (qErrInvalid set) and qErr 0.**
Its correction is therefore inactive. Zero with an invalid flag is not accepted.
Valid positive/negative corrections are covered by host tests, including exact
pulse edges, UTC week rollover, lost UTC, faults and replay/staleness rejection.
There is no claim of a measured correction benefit on this receiver.

## Servo measurement and refinement

The alpha-beta gains remain alpha=1/8 and beta=1/64, with the same plausibility,
rejection, recovery, continuity and learning guards. Previously, integer division
silently discarded innovations smaller than the divisors. The new baseline carries
signed division remainders so small corrections accumulate instead of creating a
dead band. Its independent state still anchors the existing bounded frequency
learner. The learner must beat the actual new baseline on fresh causal samples;
it may correctly remain in BASELINE mode more often when the baseline improves.

Four deterministic ten-hour synthetic scenarios cover stationary frequency, slow
drift, a thermal cycle and a frequency step with 100 ns capture quantization.
Forecast error against the known synthetic period changed as follows:

| Scenario | Legacy integer servo RMS | Fraction-carry servo RMS |
|---|---:|---:|
| Stationary | 12.869 ns | 8.898 ns |
| Slow drift | 12.659 ns | 8.924 ns |
| Thermal cycle | 12.637 ns | 8.929 ns |
| Frequency step (settling excluded from comparison) | 12.748 ns | 8.890 ns |

These are simulated ten-hour sequences, not ten-hour observations of the board.
The Ethernet synthetic cross-timestamp jitter test changed conversion RMS from
163.60 ns (two-point) to 19.77 ns (fitted), with error remaining inside the bound.

`tools/timing_record.py` records one sample per physical PPS to a **host** JSONL
file; it never writes appliance flash and excludes GPS coordinates and update
credentials. It can alternate quiet/dashboard traffic every minute. The analyzer
scores the next interval against predictions made before that interval arrived;
gaps, restarts and unqualified samples do not form pairs. ML comparison also
reports the baseline on the same model-valid cohort.

`tools/timing_replay.c` replays a recording's sequence/interval CSV through the
actual new baseline and the legacy integer implementation, scoring forecasts
before observation and discarding 120 warmup intervals after every gap. Compile
with the same host sources as the precision test. This comparison measures
forecast consistency, not absolute GPS accuracy or end-to-end client offset.
Longer captures across temperature changes remain useful before changing gains.

## Build and validation

ESP-IDF 6.0.1, warnings treated as errors, all four receiver/silicon variants:

| Variant | Application flash image | Actual DRAM BSS |
|---|---:|---:|
| UBX rev3 | 1,329,360 bytes | 36,808 bytes |
| UBX rev1 | 1,327,968 bytes | 36,808 bytes |
| L76K rev3 | 1,329,616 bytes | 35,768 bytes |
| L76K rev1 | 1,328,224 bytes | 35,768 bytes |

UBX rev3 SHA-256:
`1de0635abfed27c77a96fe7e53c98a6358d7c46679ab29b4c2a2cee43498644a`.
Only this variant is uploaded to the P4; no Pico is flashed.

Timezone sources were checked before compilation: embedded IANA **2026f**, local
IANA **2026f**, embedded boundaries **2026f**, upstream boundary release **2026f**.
No regeneration was necessary. Rules remain **2020–2050**, **301 zones**,
**73,617 points**, **1,374 rings**, **6,721 transitions**, with tables in flash/XIP.
Timezone call sites remain presentation-only, outside PPS/RTC/NTP/discipline.
Pico regression builds: L76K text/BSS **1,152,852 / 68,912 bytes**; UBX
**1,121,776 / 77,000 bytes**.

Passed validation includes:

- Full P4 host suite, C11 `-Wall -Wextra -Werror`, normal and ASan/UBSan modes.
- Actual startup calibration loop and actual MAC/PCNT adapter tests.
- Bounded-map fuzz/protocol, jitter improvement, outlier/step/reacquisition tests.
- Signed/valid/matched/one-use TIM-TP and exact early/late PPS edge tests.
- Forty synthetic hours of baseline comparison; existing model/continuity/fault tests.
- Actual C health formatter and embedded JavaScript, including dynamic app version.
- Host recorder causal/gap/reboot/qualification accounting.
- Shared RTC holdover and NTP uncertainty suites, including sanitizer runs.
- Required timezone, GPS validation and UBX tests; both Pico C firmware builds.
- Isolated real `chronyd -x` interoperability against the actual NTP engine.

Live OTA and measurement results are recorded below after verification.

## Physical P4 verification — 2026-11-25 UTC

Authenticated Ethernet OTA uploaded the UBX rev3 application above to
`10.254.0.11`. Version 0.8.0 booted in `ota_1` and confirmed startup
(`pending_verify=false`). The health/dashboard version now comes from the actual
application description, so it cannot drift from the OTA build version.

The 11-minute host recording captured **657 distinct PPS samples**, including
**299 dashboard-load samples**, all **LOCKED**. One host HTTP request failed and
two recording gaps were excluded from causal comparisons. There were no PPS
capture faults, rejected PPS intervals, UART errors, queue drops, HTTP error
increments, Ethernet timestamp faults or timestamp fallbacks in that recording.
The median clock allowance was **104.731 us**; startup/settling values reached
**3.786 ms**, so the steady-state allowance should not be presented as a bound
for every startup instant. Median MAC mapping bound was **1,771 ns**, largest
**5,421 ns**, median fitted residual **78.423 ns**. Bounds remain conservative.

Replaying the same intervals, after discarding 120 warmup samples per continuous
segment, scored **371 unseen intervals**: old integer forecast RMS **52.192 ns**,
new fraction-carry forecast RMS **51.248 ns**, approximately **1.8% lower**.
Across all 654 eligible live consecutive pairs the new baseline forecast RMS was
51.002 ns. On the same 547 model-valid pairs the learner forecast RMS was
51.237 ns versus baseline 51.785 ns; this small aggregate difference is not enough
to justify unconditional model use. The existing rolling validation gate remains.
These numbers include capture quantization/noise and do not measure UTC error.

The recorder detected **two RTC counter capture rejections**, at uptimes 259 and
486 seconds, both during dashboard-load periods. The aggregate IRQ/read/queue
counter does not identify the exact cause. Each rejection correctly invalidated
RTC qualification and forced fresh calibration; GPS/NTP stayed locked throughout.
This remains a known load-sensitive RTC capture limitation, also seen before
0.8.0. It is not hidden by raising the 100 us capture acceptance limit. At the
follow-up over one hour after boot, the RTC had requalified, the counter remained
two, and GPS/PPS/UART/MAC/HTTP fault counters remained zero. Physical GNSS-loss
holdover/recovery and failed-boot/power-loss rollback were not exercised.

Real isolated `chronyd -x` accepted **interleaved NTP**, GPS source, stratum 1.
The actual dashboard rendered the new fit and correction diagnostics at desktop,
390 px mobile and 320 px expanded-detail widths without overflow/clipped values.
The NEO-F10N still asserted qErrInvalid, so applied-correction count remained zero.
The shared API change also passed all native Rust/C reference parity host tests
with the repository's isolated Rust 1.100 toolchain; no Rust firmware was changed.

Raw recordings, health snapshots, screenshots, build manifest and image hashes
are retained under ignored `build/p4-080-*` files. Firmware outputs and the update
key remain excluded from Git. No continuous device-flash logging was added.

The RTC callback rejection behavior found in this run is addressed by the
[0.8.1 counter reconstruction/interrupt update](esp32-p4-rtc-capture-fix.md).
That handoff also clarifies why a receiver-invalid qErr cannot be enabled by
changing the host's validity checks.
