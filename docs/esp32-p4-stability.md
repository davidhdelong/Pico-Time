# ESP32-P4 measured stability and adaptive filtering — 0.10.0

Implements the requested stability measurement/adaptive-filtering improvement.
Version 0.10.0 is built and host-tested, ready for a requested P4 update. The
running P4 remains on 0.9.0; no device flash was performed for this request.

## What is measured

`p4_stability.c` computes overlapping Allan deviation (OADEV) of the **local
hardware timer compared with qualified GPS PPS**, at tau=1, 10, 100 and 1000 s.
It uses captured PPS phase, not the servo's smoothed frequency estimate. Thus
changing a filter cannot artificially improve the reported raw comparison.
GPS reference noise and 100 ns capture quantization remain in the measurement;
this is neither absolute UTC error nor end-to-end NTP client stability. TDEV is
not calculated.

Following [NIST SP 1065](https://tf.nist.gov/general/pdf/2220.pdf), for local phase
x in nominal counter nanoseconds and M overlapping second differences:

```
d[j] = x[j + 2*tau] - 2*x[j + tau] + x[j]
OADEV_ppb(tau) = sqrt(sum(d[j]^2) / (2*M)) / tau
```

The ns-to-seconds and fractional-frequency-to-ppb factors cancel. Constant
frequency offset cancels in the second difference; frequency drift does not.

A 4097-point RAM ring retains at most 4096 qualified GPS seconds. Each PPS adds
the new squared differences and removes the expired differences, with compensated
summation. Update/reset/status cost is bounded and independent of history length;
no full-history scan or allocation occurs in the timing path. Invalid source,
PPS gap, capture fault, UTC interruption or epoch discontinuity clears the run.
Rejected short glitches that preserve the genuine PPS baseline do not become
observations. Old data is never joined across an untrusted gap.

A value is withheld until 32 overlapping comparisons exist. Minimum continuous
history is 33, 51, 231 and 2031 seconds for the respective taus. JSON uses null
while warming or unavailable. The dashboard shows ppb, averaging time, retained
window and comparison counts. These comparisons overlap; they are **not** that
many independent samples, and no confidence interval/certification is claimed.
Long-tau values from a short window warrant particular caution. A zero can reflect
capture quantization, not a perfect oscillator. State is volatile; there are no
flash writes or timezone calculations in measurement or discipline.

## Bounded adaptive filtering

The original alpha-beta servo remains independent, with unchanged alpha=1/8,
beta=1/64, rejection/recovery rules and bounds. Two shadow candidates process the
same accepted intervals: slower alpha=1/16,beta=1/256 and faster alpha=1/4,beta=1/16.
RTC calibration continues to use the original baseline, preventing feedback.

Selection requires BOTH measured stability evidence and causal validation:

- A qualified 1/10 s profile with at least 64 tau=10 comparisons is required.
- Slow eligibility requires sigma(1)>2*sigma(10). Fast eligibility requires
  sigma(10)>1.5*sigma(1), or a sufficiently populated 100 s estimate greater than
  1.5*sigma(10). These are conservative selection heuristics, not a certified
  classification of oscillator noise.
- The last 128 unseen PPS intervals score the baseline interpolation period,
  existing learner output and each bounded shadow candidate. Predictions are
  scored BEFORE incorporating the new sample. Each stream uses the same cohort.
- A candidate needs at least 5% lower mean squared error than the baseline and,
  when the existing learner is active, at least 5% lower error than that output.
  It must satisfy eligibility for 32 consecutive evaluations before selection.
- A selected candidate contributes at most +/-500 ns per nominal second (about
  +/-0.5 ppm), ramping toward its target by at most 25 ns per accepted PPS.
  It replaces the learner contribution; the two corrections are never stacked.
- Lost eligibility returns to the established baseline/learner path. A prediction
  shock exceeding max(2 us,6*baseline RMS) clears adaptive validation. Source loss,
  stale UTC, faults and epoch jumps clear both adaptation and measurement state.

These guards qualify past behavior, not future guarantees. A slower filter is
not automatically better, and BASELINE is a valid steady operating state.
The GPS epoch/phase, UTC continuity, NTP stratum and 100 us engineering margin
are unchanged. The uncertainty calculation includes the exact final departure
from the baseline, so neither model can narrow the baseline uncertainty floor.
Health sampling also reads the current counter after acquiring the clock mutex,
so a PPS published while waiting cannot appear to be in the future.

`frequency_source` identifies actual use: BASELINE, LEARNING, ADAPTIVE_SLOW,
ADAPTIVE_FAST, RTC_HOLDOVER or UNQUALIFIED. `learning_eligible` distinguishes a
validated model in the background from `learning_applied`. Existing learning
active/mode fields now describe whether its contribution is actually selected.
The dashboard labels candidate corrections and baseline gains explicitly.

New health fields include `stability_tau_s`, `stability_adev_ppb`,
`stability_terms`, `stability_window_s`, `stability_observed_s`, `stability_resets`,
`stability_reference`, `frequency_source`, `adaptive_profile_ready`,
`adaptive_validation_samples`, four causal RMS scores, adaptive correction,
guard rejections and selection count. Counts reset with their qualified run.
The host recorder retains these fields; `timing_replay` supports
`--with-learning` to compare the new selection with the existing servo+learner.

## Tests and limits

Passed the complete P4 suite in C11 with `-Wall -Wextra -Werror`, normal and
ASan/UBSan/float-cast-overflow modes. New coverage includes:

- Exact constant-offset, alternating-phase and quadratic-phase OADEV vectors.
- Independent offline sums against 12000 observations with multiple ring wraps.
- Warm-up boundaries, gaps, reversal/invalid samples, stale reference and epoch resets.
- Twenty synthetic hours across three seeds: phase noise, thermal variation,
  frequency steps and white frequency noise. Slow and fast paths both activate
  when eligible; insufficient benefit stays on the baseline.
- Causal comparisons, superior-learner retention, no stacking, correction/ramp
  bounds, shock fallback, active-path monotonic UTC and uncertainty floors.
- Actual C health formatter with all taus ready and source loss clearing them.
- Embedded JS warm-up/zero/ppb formatting, filter source badges, holdover,
  historical data and reset states; desktop/mobile Chrome fixtures down to 320 px.
- Existing delayed RTC capture/holdover, hardware NTP, OTA and packet tests.
  Isolated real `chronyd -x` accepts interleaved replies from the new native engine.

In the thermal scenario, one seed's causal RMS changed from 129.515 to 128.505 ns;
its known underlying-period estimation RMS changed from 84.524 to 80.445 ns.
In the white-frequency-noise scenario, causal RMS changed from 612.957 to
607.354 ns. In the phase-noise-only scenario, the candidate failed the improvement
threshold and correctly stayed off. These are simulations, not hardware accuracy.

Real recorded qualified-PPS replay, with the existing learner enabled:

| Recording | Scored intervals after warmup | Existing servo+learner RMS | New selected RMS |
|---|---:|---:|---:|
| 0.8.1 load recording | 601 | 44.514 ns | 43.713 ns |
| 0.9.0 dashboard recording | 301 | 39.959 ns | 39.770 ns |

These are modest period-prediction gains, approximately 1.8% and 0.5%, not improved
absolute UTC or network accuracy. The first recording's OADEV was 50.621 ppb at
1 s, 4.855 ppb at 10 s and 3.690 ppb at 100 s. Its 1000 s value is withheld because
the recording is too short. An independent Python phase calculation matched the
C replay. The dashboard preview uses replayed values and explicitly synthetic
full-history cases; no new on-device stability readings are claimed.

Physical 0.10.0 startup, timing/heap behavior under load, long-tau acquisition and
GNSS-loss recovery remain to be checked after an authorized flash. The running
0.9.0 P4 was read-only checked LOCKED with zero RTC capture faults. No debug
logging or USB serial diagnostics were enabled.

## Build handoff

ESP-IDF 6.0.1; exact current 39790-byte dashboard verified in flash in all images.
The additional static RAM is 37144 bytes, primarily the phase ring and shadow
score history; no timezone database is copied into RAM. Only small status objects
are copied in HTTP/NTP views, not the phase buffer.

| Variant | Application flash image | DRAM BSS |
|---|---:|---:|
| UBX rev3 | 1362560 bytes | 73968 bytes |
| UBX rev1 | 1361168 bytes | 73968 bytes |
| L76K rev3 | 1362448 bytes | 72928 bytes |
| L76K rev1 | 1361056 bytes | 72928 bytes |

UBX rev3 SHA-256:
`bfd6b33c7120efef3517dbb7338bcdf2fadffb3b71f953b3a2d7b004a14f5321`.
Application: `build-p4-ubx-rev3/pico_time_p4.bin`. Do not substitute a factory image
for an OTA application update. No image was uploaded in this task.

Timezone checks: embedded/local IANA **2026f**, embedded/latest upstream boundary
**2026f**, unchanged. Rules **2020–2050**, **301 zones**, **73617 points**,
**1374 rings**, **6721 transitions**, in flash/XIP. Required timezone,
GPS-validation and UBX warning-as-error tests and both Pico C builds pass.
Pico L76K text/BSS **1152852/68912 bytes**; UBX **1121776/77000 bytes**.
Timezone call sites remain presentation-only, outside capture, RTC, NTP,
holdover and discipline. Build manifests/replays/logs are ignored `build/p4-010-*`.
Credentials, private settings, keys and firmware artifacts remain excluded from Git.
