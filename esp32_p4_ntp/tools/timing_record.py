#!/usr/bin/env python3
"""Record volatile timing diagnostics on the HOST; never writes device flash.

Records each distinct PPS at most once. Analyze reports causal next-interval
forecast errors, not independently measured UTC accuracy. No GPS position,
update key, or other private configuration is recorded.
"""
import argparse
import concurrent.futures
import json
import math
from pathlib import Path
import statistics
import time
import urllib.request

FIELDS = ('version', 'uptime_s', 'clock_state', 'pps_sequence', 'pps_raw_edge_ns',
          'pps_last_interval_ns', 'ab_period_ns', 'ab_rate_ns_per_sec',
          'pps_period_ns', 'ab_innovation_ns', 'learning_mode',
          'learning_prediction_ns', 'learning_model_valid', 'learning_active',
          'learning_ml_rmse_ns', 'learning_ab_rmse_ns', 'learning_correction_ns',
          'pps_qerr_active', 'pps_qerr_correction_ns', 'pps_qerr_applied',
          'ntp_clock_map_bound_ns', 'ntp_map_residual_ns', 'ntp_map_samples',
          'ntp_map_rejected', 'ntp_map_resets', 'clock_uncertainty_us',
          'pps_capture_faults', 'pps_rejected', 'queue_drops', 'uart_errors',
          'http_errors', 'ntp_timestamp_faults', 'ntp_timestamp_fallbacks',
          'rtc_capture_faults', 'rtc_qualified', 'rtc_counter_read_errors',
          'rtc_aging', 'rtc_temperature_c', 'rtc_aging_adjustments', 'rtc_aging_failures',
          'rtc_trim_test_samples', 'rtc_trim_test_observed_s', 'rtc_trim_test_fit_span_s',
          'rtc_trim_test_ppm', 'rtc_trim_test_uncertainty_ppm', 'rtc_trim_test_ready',
          'rtc_trim_test_candidate_delta',
          'rtc_counter_bound_rejections', 'rtc_counter_queue_overflows',
          'rtc_counter_max_lag_cycles', 'rtc_counter_compensated_reports',
          'pps_qerr_state', 'pps_qerr_unavailable', 'frequency_source',
          'stability_tau_s', 'stability_adev_ppb', 'stability_terms',
          'stability_window_s', 'stability_observed_s', 'stability_resets',
          'frequency_period_ns', 'frequency_innovation_ns', 'regression_ready',
          'regression_fit_samples', 'regression_prunes', 'regression_rate_sigma_ppb',
          'regression_residual_sigma_ns', 'pps_interval_mad_ns',
          'pps_phase_active', 'pps_phase_residual_ns', 'pps_phase_displacement_ns',
          'pps_phase_frequency_trim_ppb', 'pps_phase_samples', 'pps_phase_rejected',
          'pps_phase_reacquisitions', 'pps_phase_resets')


def fetch(url):
    with urllib.request.urlopen(url, timeout=4) as response:
        return response.read()


def record(args):
    base = args.url.rstrip('/')
    deadline = time.monotonic() + args.duration
    last = None
    count = errors = 0
    with Path(args.output).open('x') as out, concurrent.futures.ThreadPoolExecutor(max_workers=2) as pool:
        while time.monotonic() < deadline:
            started = time.monotonic()
            # Alternate quiet and modest dashboard traffic every 60 seconds.
            loaded = args.load and int((args.duration-(deadline-started))/60) % 2 == 1
            jobs = [pool.submit(fetch, base + '/') for _ in range(2)] if loaded else []
            try:
                data = json.loads(fetch(base + '/api/health'))
                if 'pps_sequence' not in data:
                    raise SystemExit('Firmware does not expose PPS recording fields')
                key = (data['version'], data['pps_sequence'], data['pps_raw_edge_ns'])
                if key != last:
                    row = {k: data.get(k) for k in FIELDS}
                    row.update(host_time=time.time(), http_ms=(time.monotonic()-started)*1000,
                               dashboard_load=bool(loaded))
                    out.write(json.dumps(row, allow_nan=False) + '\n')
                    out.flush()
                    count += 1
                    last = key
            except (OSError, ValueError) as error:
                errors += 1
                out.write(json.dumps({'host_time': time.time(), 'error': str(error)}) + '\n')
                out.flush()
            for job in jobs:
                try:
                    job.result()
                except OSError:
                    errors += 1
            time.sleep(max(0, args.interval-(time.monotonic()-started)))
    print(json.dumps({'samples': count, 'request_errors': errors, 'file': args.output}))


def analyze(path):
    rows = [json.loads(line) for line in Path(path).read_text().splitlines()]
    scores = {'baseline': [], 'baseline_when_model_valid': [], 'learned_model': [],
              'regression': [], 'served_period': []}
    gaps = 0
    previous = None
    good = [r for r in rows if 'error' not in r]
    for row in good:
        if previous and row['version'] == previous['version'] and row['pps_sequence'] == previous['pps_sequence']+1 and row['pps_raw_edge_ns'] > previous['pps_raw_edge_ns']:
            if row['clock_state'] == previous['clock_state'] == 'LOCKED':
                actual = row['pps_last_interval_ns']
                scores['served_period'].append(actual-previous['pps_period_ns'])
                if previous.get('regression_ready') and previous.get('frequency_period_ns') is not None:
                    scores['regression'].append(actual-previous['frequency_period_ns'])
                if previous.get('ab_period_ns') is not None and previous.get('ab_rate_ns_per_sec') is not None:
                    baseline = actual-(previous['ab_period_ns']+previous['ab_rate_ns_per_sec'])
                    scores['baseline'].append(baseline)
                    if previous.get('learning_model_valid'):
                        scores['learned_model'].append(actual-previous['learning_prediction_ns'])
                        scores['baseline_when_model_valid'].append(baseline)
        elif previous:
            gaps += 1
        previous = row
    result = {'samples': len(good), 'gaps_or_restarts': gaps,
              'http_failures': len(rows)-len(good), 'interpretation': 'PPS forecast residuals; not absolute UTC error'}
    for name, errors in scores.items():
        result[name] = {'samples': len(errors), 'rmse_ns': math.sqrt(statistics.mean(x*x for x in errors)) if errors else None}
    for field in ('ntp_clock_map_bound_ns', 'ntp_map_residual_ns', 'clock_uncertainty_us'):
        values = [r[field] for r in good if isinstance(r.get(field), (int, float))]
        result[field] = {'median': statistics.median(values), 'max': max(values)} if values else None
    result['loaded_samples'] = sum(bool(r.get('dashboard_load')) for r in good)
    result['locked_samples'] = sum(r['clock_state'] == 'LOCKED' for r in good)
    print(json.dumps(result, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest='command', required=True)
    rec = sub.add_parser('record')
    rec.add_argument('url')
    rec.add_argument('output')
    rec.add_argument('--duration', type=float, default=3600)
    rec.add_argument('--interval', type=float, default=0.4)
    rec.add_argument('--load', action='store_true')
    ana = sub.add_parser('analyze')
    ana.add_argument('input')
    args = parser.parse_args()
    if args.command == 'record':
        if args.duration <= 0 or args.interval < 0.2:
            parser.error('duration must be positive; interval must be at least 0.2 seconds')
        record(args)
    else:
        analyze(args.input)

if __name__ == '__main__':
    main()
