# P4 PPS phase tracking (0.11.0)

The P4 previously filtered frequency but placed each UTC second directly on
its captured GPS PPS. This update also filters PPS phase before it reaches the
served UTC model. It includes the stability and adaptive frequency work built
in 0.10.0, which had not previously been deployed to the appliance.

## Control and safety

`main/p4_phase.c` predicts the next ideal local-counter edge using the period
saved on the previous PPS. Accepted phase residuals drive a PI loop: proportional
1/16, integral 1/256. Proportional corrections are limited to 250 ns per PPS;
integral changes to 25 ns per PPS and total integral trim to 500 ns per nominal
second. Fractional correction carry prevents integer dead bands. The clock
bounds the combined learning, adaptive and phase frequency departure from the
original baseline to 2,000 ns per nominal second, with integral anti-windup.
The approximate proportional smoothing time is 16 seconds; full response also
depends on the frequency estimator and integral term.

Phase residuals over 2 us coast on prediction. Three successive residuals
consistent within 1 us reacquire the reference; the existing UTC continuity
layer slews a backwards target change instead of stepping time backwards.
Separately, interval forecast outliers over max(2 us, 8 times interval MAD)
are excluded from frequency training, as is the following contaminated
interval. Three consistent intervals permit a genuine oscillator-rate change
to train again. This prevents the spike guard from freezing frequency learning.
Frequency learner and adaptive validation restart when an interval is skipped.
These guards supplement the existing interval acceptance, UTC association and
four-PPS recovery checks; they do not replace source qualification.

Hardware PPS captures remain intact. Freshness uses the physical raw edge,
while the signed UTC phase is derived from the filtered ideal edge. Thus an
early pulse does not briefly demote GPS lock. Valid receiver qErr is applied
before phase filtering; receiver-invalid qErr remains unused. Loss of UTC/PPS,
capture faults and epoch changes reset phase tracking. RTC calibration retains
the independent baseline period and raw PPS reference. No shared timing ABI or
Pico phase behavior changes.

Uncertainty retains the existing engineering margin and baseline allowance.
The absolute raw-to-filtered phase displacement is added to the phase budget;
the actual served-period departure is included in age growth. A smoother
reported phase is not grounds to reduce the advertised UTC uncertainty.

Raw PPS Allan deviation remains measured before phase filtering. Tests compare
all four raw Allan outputs against a separate raw-only accumulator. These
statistics describe the timer against GPS, not an independent measurement of
the filtered UTC output or of a client's clock.

## Observability

The dashboard's Clock & discipline section shows phase-filter state, raw phase
residual, raw-minus-filtered displacement, integral frequency trim, phase spike
count and reference reacquisitions. The health endpoint exposes matching
`pps_phase_*` fields. The host timing recorder includes these fields. All model
and diagnostic state remains in RAM; there is no periodic flash logging.

## Validation

Host tests run with C11 warnings as errors and again with address, undefined
behavior and float-cast sanitizers. They cover isolated phase spikes, persistent
positive and negative reference steps, a 10 ppm oscillator step, gaps, resets,
monotonic served UTC, correction bounds, uncertainty and unchanged raw Allan
statistics. Existing qErr, RTC capture/holdover, hardware timestamps, NTP
interleaving, OTA, formatter and dashboard tests are also retained.

Six known-truth, 6,000-second synthetic clock runs use independent seeds and
both constant and sinusoidally changing oscillator rates. Raw phase RMS is
115.5–116.4 ns; filtered edge RMS is 43.1–46.3 ns. A standalone phase-loop test
also reduces white phase noise. These are simulated phase results, not a claim
of measured absolute UTC accuracy or improvement in client network jitter.

Timezone source check: embedded IANA and boundaries 2026f, upstream boundary
release 2026f, host IANA 2026f. Data unchanged: 2020–2050, 301 zones, 73,617
points, 1,374 rings and 6,721 transitions. P4 timezone calls remain confined to
health/dashboard local-time formatting; data remains in flash. Required root
timezone/GPS/UBX tests and both Pico C firmware builds are regression checks;
only the requested P4 UBX application is deployed. Regression Pico C image
sizes: L76K text 1,152,852 / BSS 68,912 bytes; UBX text 1,121,776 / BSS 77,000 bytes.

## Build sizes

| Receiver / silicon | Application flash bytes | `.dram0.bss` bytes |
| --- | ---: | ---: |
| UBX / rev3 (deployed) | 1,365,632 | 74,064 |
| UBX / rev1 | 1,364,240 | 74,064 |
| L76K / rev3 | 1,365,664 | 73,024 |
| L76K / rev1 | 1,364,272 | 73,024 |

The phase and interval-guard state add 96 B of BSS relative to 0.10.0.
The dashboard's exact null-terminated bytes are verified inside all four
application images. Deployed UBX/rev3 application SHA-256:
`93a0138ac1f410a921d30ad1acefaf4315347541254f6884739dc9ac0b692f39`.

## Live deployment verification

Authenticated OTA installed the UBX/rev3 application on the P4. `/api/update`
reports 0.11.0 in `ota_1`, `pending_verify: false`; the application confirmed its
startup. The previous image remains available in the other OTA slot.

A seven-minute recording collected 420 distinct PPS snapshots, all GPS LOCKED
with phase tracking active. Of these, 179 were under alternating modest dashboard
load (two concurrent dashboard downloads per 400 ms poll). There were no host
request failures. PPS and RTC capture faults, queue drops, UART errors, HTTP
errors, NTP timestamp faults/fallbacks, phase rejections and phase reacquisitions
all stayed zero. RTC qualification completed at uptime 348 s and remained valid.
Post-warmup UTC uncertainty ranged 101.497–114.046 us (median 104.761 us), including the
unchanged 100 us engineering margin. Startup intentionally uses a larger
frequency uncertainty until 60 accepted intervals.

400 additional basic NTP probes all returned valid UTC/GPS stratum-1 replies,
normal leap status, matching originate cookies and increasing transmit stamps.
An isolated real chronyd client (`-x`, no host-clock changes) accepted interleaved
replies. Actual Chrome testing of the served dashboard passed at desktop and
390/320-pixel mobile widths, including expanded diagnostics, with phase and
stability data rendered and no clipped values or horizontal overflow.
America/Chicago and timezone version 2026f were verified. At the final snapshot,
raw Allan deviation was 36.626 / 6.022 / 5.056 ppb at 1 / 10 / 100 s; the 1,000 s
statistic was correctly still warming. These raw stability values include GPS
and capture noise and do not establish absolute UTC accuracy.

GPS-loss/recovery, reference steps and oscillator changes were tested on the
host. No physical GPS disconnection or deliberately failing OTA boot was
performed during this deployment. A longer run and an independent timing
reference are needed to quantify physical served-time improvement.
