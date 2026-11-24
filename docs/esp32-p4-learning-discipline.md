# ESP32-P4 learning time discipline — 0.6.0

Version 0.6.0 adds an online supervised linear-regression frequency predictor
over the existing P4 UTC/PPS clock discipline. Both L76K and UBX receivers and
both supported silicon families build successfully. This request was to implement
and build; **no device was flashed for this update**. The connected UBX P4 remains
on its previously verified firmware until a flash is requested.

## Relationship to the Pico devices

The original baseline retains the Pico's alpha 1/8 and beta 1/64 gains, bounded
period/rate estimates, median/MAD rejection and accepted-PPS epoch association.
Shared four-good-pulse recovery, UTC continuity and maximum 500 ppm slewing,
RTC SQW qualification, holdover expiry, source/stratum selection and uncertainty
policies remain in place. All timing stays UTC; timezone rules are presentation
only. The ML model cannot set an epoch, qualify a GPS fix, bypass PPS validation,
promote stratum or turn an unqualified calendar into synchronized time.

The baseline servo keeps independent state. Learning never feeds corrected
values back into baseline training. RTC SQW phase/frequency and 32 kHz calibration
use the baseline PPS period, not the learned interpolation period.

## Model and validation

- Training accepts only good, qualified GNSS UTC/PPS intervals. UART sentence
  latency, network/client offsets and RTC temperature are not learning inputs.
  The DS3231 sensor is not assumed to measure the P4 oscillator temperature.
- Sixteen accepted intervals form a training block. A fixed 32-block rolling
  window fits block-mean period error against elapsed sample time. Recentered
  coordinates avoid large absolute timestamps in the regression. A model requires
  eight blocks and a finite, plausible period with drift no faster than
  100 ns/second per second.
- Each one-step prediction is scored against the next interval **before** that
  interval is incorporated into the model. The actual baseline alpha-beta
  one-step prediction is scored against exactly the same observation. Validation
  uses a rolling window of 64 forecasts. Activation requires all 64 fresh scores,
  positive baseline error and model MSE below 90% of baseline MSE. This is causal
  online validation of the evolving predictor, not a claim of a permanent
  independent training/test dataset or proven future performance.
- At most 25% of the learned difference is used. The predicted difference must
  be within 8,000 ns of the baseline; applied period correction is capped at
  ±2,000 ns per nominal second (nominal ±2 ppm). Ramp toward an active correction
  is limited to 25 ns per accepted interval. Implausible outputs are discarded.
- A prediction miss more than 2,000 ns worse than the baseline clears validation
  and removes the correction. Poor relative MSE also returns to the baseline.
  An invalid/non-finite prediction cannot activate learning. Model removal is
  immediate; the shared UTC continuity/slew logic protects served time.
- PPS/capture faults, invalid intervals, epoch discontinuities and reference
  loss reset learning. Sampling also expires the learner when PPS/UTC becomes
  stale, even if no new edge arrives. Learning never supplies a source during
  GNSS loss or extends the RTC holdover budget. At least about 3¼ minutes of
  qualified data are needed for initial training/validation, and it may never
  activate if the baseline is already as good or better.

The original raw-interval uncertainty and engineering floors remain. The exact
rate departure from baseline is added to the frequency/age allowance, including
integer rounding and a nanosecond rounding margin. Learning does not reduce the
advertised bound merely because a synthetic or validation error is smaller.

Training arrays, coefficients and validation state occupy bounded RAM. There
are no periodic flash writes, model downloads, cloud services or new TLS
requirements. State resets after reboot; existing battery-retained RTC trim
remains independent.

## Reporting

The dashboard has a **Time Discipline** section with Pico-style servo mode,
validity, baseline/served period, gains, slope/innovation, median/MAD and rejection
threshold. Learning states are `TRAINING`, `VALIDATING`, `BASELINE`, and `ACTIVE`.
It reports blocks, validation progress, model/baseline forecast RMSE, correction,
drift and session guard counts. A missing qualified source is shown explicitly.
These values are also in `/api/health`; prior health fields remain available.
A fitted/valid model is distinguished from one actively affecting time.

## Validation results

- All P4 normal and ASan/UBSan/float-cast-overflow tests pass with
  `-std=c11 -Wall -Wextra -Werror`. Existing RTC, GNSS, NTP, MAC adapter, parser,
  interleave, update/upload, startup and dashboard tests also pass.
- New tests cover causal validation, bounded correction/ramp, no activation
  when the baseline is perfect, excessive model drift, non-finite predictions,
  sudden frequency changes, return to baseline, PPS/UTC expiry, capture faults,
  epoch changes, uncertainty allowance, monotonic UTC immediately around PPS
  edges and unsynchronized NTP after source loss.
- Three deterministic 2,400-second slow-drift/noise simulations quantize captured
  edges to 100 ns. For the final 1,800 seconds, baseline versus blended period
  RMS errors are **74.341/60.366 ns**, **74.846/60.957 ns**, and
  **74.726/60.713 ns**: approximately 19% lower period-estimation RMS in these
  tested profiles. This is neither absolute UTC accuracy nor a measured change
  in a real client's NTP offset. Prediction RMSE used for gating is separately
  reported by the tests and dashboard.
- A real isolated chronyd 4.8 using `-x` passes the host NTP engine fixture:
  interleaved NTP, basic=1/interleaved=3. The host clock is never adjusted.
- The actual page with actual formatter fixtures passes Chrome tests for all
  four learning states, source loss, desktop/mobile widths and expanded details,
  without horizontal overflow or clipped values. This browser test uses local
  fixtures; it is not a device-flash test.
- Required Pico timezone, GPS validation and UBX host tests pass, and both
  `build-l76k-webfix` and `build-ubx-webfix` build successfully. No Pico source
  changes or flashes were required. Pico L76K ELF text/BSS is
  1,152,804/68,912 bytes; Pico UBX is 1,121,728/77,000 bytes.

## Firmware handoff

Upstream timezone-boundary-builder latest release was checked before compiling.
Boundary release, embedded boundaries, local IANA and embedded IANA versions are
all **2026f**; no regeneration was needed. The data covers **2020–2050** with
**301 zones**, **73,617 points**, **1,374 rings**, **6,721 transitions**.
ELF symbol checks confirm all tables remain read-only in flash/XIP. The only P4
coordinate/offset lookups are in presentation formatting, outside the timing
mutex; none occur in PPS capture, NTP timestamps, RTC, holdover or servo/learning.

| Application | Flash image bytes | Actual `.dram0.bss` bytes |
|---|---:|---:|
| UBX rev1 (0.x/1.x) | 1,323,968 | 38,984 |
| UBX rev3 (3.x) | 1,325,360 | 38,984 |
| L76K rev1 (0.x/1.x) | 1,324,432 | 37,944 |
| L76K rev3 (3.x) | 1,325,824 | 37,944 |

All applications fit the 1,966,080-byte OTA slot. The P4 BSS figure excludes
`.flash_rodata_dummy`, which GNU size otherwise includes in aggregate BSS.
The learner adds 1,384 BSS bytes compared with 0.5.1. RAM response buffers remain
bounded; the larger JSON is covered by formatter capacity and UI tests.

The connected UBX rev3.2 board uses:
`build-p4-ubx-rev3/pico_time_p4.bin` (application, for authenticated OTA).
Its SHA-256 is
`2ea6ce95b02ae660169fb5fe8de48fd3950974a0a3ed9541428155284dd5d646`.
Use the application image for OTA, not the merged factory image. Each build
folder has a release JSON with image hashes, receiver/layout and silicon range.
UART IRAM reception, Ethernet transmit serialization and OTA rollback settings
were verified in all four configurations. TLS transport stays disabled.

Ignored evidence: `build/p4-060-build-manifest.json`, browser fixture/screenshots,
and `/tmp/p4-060-*` test/build logs. No credentials or firmware artifacts are
included in tracked documentation.

## Hardware checks after an authorized flash

Verify OTA startup confirmation and normal GNSS/PPS acquisition; then observe
at least 10–20 minutes of training, validation, baseline/active transitions,
UART/capture/queue/HTTP errors and NTP interleaving. Compare phase residuals and
client behavior across realistic temperature/load changes against baseline,
using an independent timing reference where available. Staying in `BASELINE`
is expected when the model cannot demonstrate a predictive gain. An improvement
on the actual board, network or holdover is **not yet established**.
