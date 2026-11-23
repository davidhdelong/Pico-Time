#!/usr/bin/env python3
"""Read-only HTTP compatibility checks; never opens serial, resets or flashes."""
import argparse
import json
from pathlib import Path
import socket
import time
import urllib.request


def request(path='/', padding=0):
    return (f'GET {path} HTTP/1.1\r\nHost: appliance\r\nX-Compatibility-Probe: '
            + 'a' * padding + '\r\nConnection: close\r\n\r\n').encode()


def sized(size, path='/'):
    return request(path, size-len(request(path)))


def _probe(host, payload, expected, *, fragment=0, half_close=False, port=80):
    data = bytearray()
    failure = None
    with socket.create_connection((host, port), timeout=5) as client:
        client.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        try:
            if fragment:
                for at in range(0, len(payload), fragment):
                    client.sendall(payload[at:at+fragment])
                    time.sleep(0.002)
            else:
                client.sendall(payload)
            if half_close:
                client.shutdown(socket.SHUT_WR)
            while len(data) <= 65536:
                packet = client.recv(16384)
                if not packet:
                    break
                data.extend(packet)
                if b'\r\n\r\n' in data:
                    headers, body = data.split(b'\r\n\r\n', 1)
                    lengths = [line.split(b':', 1)[1].strip() for line in headers.split(b'\r\n')
                               if line.lower().startswith(b'content-length:')]
                    if lengths and len(body) >= int(lengths[0]):
                        break
            if len(data) > 65536:
                raise ValueError('HTTP response exceeds check limit')
        except (OSError, ValueError) as error:
            failure = f'{type(error).__name__}: {error}'
    status = bytes(data).split(b'\r\n', 1)[0].decode(errors='replace')
    if expected is None:
        valid = not data and failure is None
    else:
        valid = failure is None and b'\r\n\r\n' in data and status.startswith(f'HTTP/1.1 {expected} ')
        if valid:
            headers, body = data.split(b'\r\n\r\n', 1)
            lengths = [int(line.split(b':', 1)[1]) for line in headers.split(b'\r\n')
                       if line.lower().startswith(b'content-length:')]
            valid = len(lengths) == 1 and len(body) == lengths[0]
    return dict(ok=valid, request_bytes=len(payload), status=status,
                response_bytes=len(data), error=failure)


def probe(host, payload, expected, **options):
    try:
        return _probe(host, payload, expected, **options)
    except (OSError, ValueError) as error:
        return dict(ok=False, request_bytes=len(payload), status='', response_bytes=0,
                    error=f'{type(error).__name__}: {error}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('host')
    parser.add_argument('--port', type=int, default=80)
    parser.add_argument('--expect-version')
    parser.add_argument('--output', type=Path)
    args = parser.parse_args()
    if not 1 <= args.port <= 65535:
        parser.error('--port must be in 1..65535')
    def health():
        with urllib.request.urlopen(f'http://{args.host}:{args.port}/api/health', timeout=5) as response:
            return json.load(response)
    try:
        before = health()
    except (OSError, ValueError) as error:
        report = dict(host=args.host, port=args.port, complete=False, ok=False,
                      health_error=f'{type(error).__name__}: {error}')
        if args.output:
            args.output.write_text(json.dumps(report, indent=2)+'\n')
        raise SystemExit('Health endpoint unavailable: '+report['health_error']) from None
    version = before.get('version', before.get('firmware'))
    if args.expect_version and version != args.expect_version:
        raise SystemExit(f'Wrong firmware: expected {args.expect_version}, received {version}')
    cases = [
        ('small_dashboard', request(), 200, {}),
        ('original_1615_byte_failure', sized(1615), 200, {}),
        ('fragmented_health', sized(1615, '/api/health'), 200, {'fragment': 127}),
        ('largest_header', sized(4095), 200, {'fragment': 127}),
        ('header_at_rejection_limit', sized(4096), 400, {}),
        ('overlong_request_line', b'GET / '+b'x'*154+b'\r\n\r\n', 400, {}),
        ('half_closed_dashboard', request(), 200, {'half_close': True}),
        ('half_closed_health', request('/api/health'), 200, {'half_close': True}),
        ('unknown_path', request('/not-found'), 404, {}),
        ('empty_eof', b'', None, {'half_close': True}),
        ('incomplete_eof', b'GET / HTTP/1.1\r\nHost:', None, {'half_close': True}),
    ]
    results = {}
    for name, payload, expected, options in cases:
        results[name] = probe(args.host, payload, expected, port=args.port, **options)
        print(f"{'PASS' if results[name]['ok'] else 'FAIL'} {name}: {results[name]['status'] or 'no response'}", flush=True)
        if results[name]['error']:
            print(results[name]['error'], flush=True)
        if args.output:
            args.output.write_text(json.dumps(dict(host=args.host, port=args.port, version=version,
                cases=results, complete=False), indent=2)+'\n')
    final_health_error = None
    try:
        after = health()
        delta = after['http_errors'] - before['http_errors']
    except (OSError, ValueError) as error:
        delta = None
        final_health_error = f'{type(error).__name__}: {error}'
    report = dict(host=args.host, port=args.port, version=version, cases=results, complete=True,
                  http_errors_delta=delta, final_health_error=final_health_error,
                  ok=all(result['ok'] for result in results.values()) and delta == 0)
    if args.output:
        args.output.write_text(json.dumps(report, indent=2)+'\n')
    print(f'HTTP error delta: {delta} (includes any concurrent clients)')
    raise SystemExit(0 if report['ok'] else 1)


if __name__ == '__main__':
    main()
