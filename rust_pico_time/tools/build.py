#!/usr/bin/env python3
"""Host-only reproducible build. Never opens or flashes an attached device."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import urllib.request
import urllib.error

ROOT = Path(__file__).resolve().parents[2]
WORK = ROOT / 'rust_pico_time'
BUILD = ROOT / 'build' / 'rust-pico-time'
TARGET = 'thumbv8m.main-none-eabihf'
REV = '0bf016d305431fcf6fb00be248ab608dca009168'
ASSETS = {
    '43439A0.bin': '5555e0261da2610a500d68c18d895cace0152bbefbf76f4aa683ebce77e3d7eb',
    '43439A0_clm.bin': 'e712b3d218e8b1e2747b092e03b8b0afcb8c8c8e355d2a4a0d47b493800f3f89',
    'nvram_rp2040.bin': '4904bdbb0c937bd0ac2eb2a1d62f2da4dd90e32082384e02874e8d671b0f330d',
}

def download(url):
    request = urllib.request.Request(url, headers={'User-Agent': 'Pico-Time-Rust-host-build'})
    try:
        with urllib.request.urlopen(request, timeout=15) as response:
            return response.read()
    except (urllib.error.URLError, TimeoutError):
        # Host-only fallback for networks with a broken IPv6/TLS route. Never
        # bypass HTTPS or skip a required upstream timezone version check.
        curl = shutil.which('curl')
        if curl is None:
            raise
        return subprocess.run([curl, '-4', '--retry', '1', '--connect-timeout', '10',
                               '--max-time', '20', '--fail', '--silent', '--show-error', url],
                              check=True, stdout=subprocess.PIPE).stdout

def check_timezones():
    header = (ROOT / 'generated/timezone_data.h').read_text()
    versions = {key: re.search(rf'#define {key} "([^"]+)"', header)[1]
                for key in ['TZDB_VERSION', 'TZ_BOUNDARY_VERSION']}
    latest = json.loads(download('https://api.github.com/repos/evansiroky/timezone-boundary-builder/releases/latest'))['tag_name']
    zi = Path('/usr/share/zoneinfo/tzdata.zi')
    iana = re.search(r'^# version (\S+)', zi.read_text())[1] if zi.exists() else None
    if latest > versions['TZ_BOUNDARY_VERSION'] or (iana and iana > versions['TZDB_VERSION']):
        raise SystemExit('Timezone regeneration required by AGENTS.md before building. Update pinned inputs, run tools/timezone_generator/generate.py, then rebuild both C variants and Rust.')
    print(f"Timezone check: IANA {versions['TZDB_VERSION']}, boundaries {versions['TZ_BOUNDARY_VERSION']}, host IANA {iana}, upstream boundary {latest}; unchanged.", flush=True)
    return versions

def environment():
    env = dict(os.environ)
    isolated = ROOT / 'build/rust-tools'
    if (isolated / 'cargo/bin/rustup').exists():
        env['RUSTUP_HOME'] = str(isolated / 'rustup')
        env['CARGO_HOME'] = str(isolated / 'cargo')
        env['PATH'] = str(isolated / 'cargo/bin') + os.pathsep + env['PATH']
    env['CARGO_TARGET_DIR'] = str(BUILD / 'target')
    env['PICO_CYW43_ASSETS'] = str(BUILD / 'assets')
    # Reuse only this project's already-private CMake settings, never print them.
    cache = ROOT / 'build-l76k-webfix/CMakeCache.txt'
    if cache.exists():
        text = cache.read_text()
        for key in ['SSID', 'PASSWORD']:
            setting = 'PICO_WIFI_' + key
            if setting not in env:
                match = re.search(rf'^WIFI_{key}:\w+=(.*)$', text, re.M)
                if match:
                    env[setting] = cmake_string(match[1])
    return env

def cmake_string(value):
    """CMake passes these settings as C string literals; decode that layer once."""
    if value.startswith('"'):
        try:
            decoded = json.loads(value)
        except (ValueError, TypeError):
            raise SystemExit('Cannot decode quoted private CMake Wi-Fi setting; use PICO_WIFI_SSID/PICO_WIFI_PASSWORD instead.') from None
        if not isinstance(decoded, str):
            raise SystemExit('Private CMake Wi-Fi setting must be a string.')
        return decoded
    return value

def run(args, env):
    subprocess.run(args, cwd=WORK, env=env, check=True)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--variant', choices=['l76k', 'ubx', 'wwvb-client', 'both'], default='both')
    parser.add_argument('--wwvb', action='store_true', help='include the optional WWVB transmitter')
    parser.add_argument('--tests-only', action='store_true')
    args = parser.parse_args()
    BUILD.mkdir(parents=True, exist_ok=True)
    versions = check_timezones()
    env = environment()
    if args.variant == 'wwvb-client':
        if env.get('PICO_TIMEZONE_MODE', 'AUTO').upper() == 'AUTO':
            env['PICO_TIMEZONE_MODE'] = 'UTC'
        env.setdefault('PICO_WIFI_HOSTNAME', 'pico-wwvb')
        env.setdefault('PICO_WWVB_NTP_SERVER', '10.251.0.11')
    env['RUSTFLAGS'] = '-D warnings'
    run([sys.executable, 'tools/test_build.py'], env)
    run(['cargo', 'test', '-p', 'pico-time-core', '--locked'], env)
    if args.tests_only:
        return
    required = ['PICO_WIFI_SSID']
    if env.get('PICO_WIFI_AUTH') != 'OPEN':
        required.append('PICO_WIFI_PASSWORD')
    for setting in required:
        if setting not in env:
            raise SystemExit(f'Set {setting} in your environment; credentials are never tracked.')
    assets = BUILD / 'assets'
    assets.mkdir(exist_ok=True)
    for name, expected in ASSETS.items():
        path = assets / name
        if not path.exists():
            path.write_bytes(download(f'https://raw.githubusercontent.com/embassy-rs/embassy/{REV}/cyw43-firmware/{name}'))
        if hashlib.sha256(path.read_bytes()).hexdigest() != expected:
            raise SystemExit(f'CYW43 asset checksum mismatch: {name}')
    license_name = 'LICENSE-permissive-binary-license-1.0.txt'
    license_path = assets / license_name
    if not license_path.exists():
        license_path.write_bytes(download(f'https://raw.githubusercontent.com/embassy-rs/embassy/{REV}/cyw43-firmware/{license_name}'))
    picotool = shutil.which('picotool') or str(ROOT / 'build/_deps/picotool/picotool')
    variants = ['l76k', 'ubx'] if args.variant == 'both' else [args.variant]
    from presentation_config import configuration
    manifest = {'timezone': versions, 'target': TARGET, 'experimental': True,
                'configuration': configuration(env), 'wwvb': args.wwvb or args.variant == 'wwvb-client', 'images': {}}
    if args.variant == 'wwvb-client':
        manifest['ntp_server'] = env['PICO_WWVB_NTP_SERVER']
    for variant in variants:
        run(['cargo', 'build', '-p', 'pico-time-rust', '--release', '--locked', '--target', TARGET,
             '--no-default-features', '--features', variant + (',wwvb' if args.wwvb else '')], env)
        suffix = '-wwvb' if args.wwvb and variant != 'wwvb-client' else ''
        elf = BUILD / f'pico-time-rust-{variant}{suffix}.elf'
        uf2 = elf.with_suffix('.uf2')
        shutil.copyfile(BUILD / 'target' / TARGET / 'release/pico-time-rust', elf)
        run([picotool, 'uf2', 'convert', str(elf), str(uf2)], env)
        run(['python3', 'tools/verify_uf2.py', str(elf), str(uf2)], env)
        manifest['images'][variant] = {'elf': str(elf.relative_to(ROOT)), 'uf2': str(uf2.relative_to(ROOT)),
                                      'sha256': hashlib.sha256(uf2.read_bytes()).hexdigest()}
        print(f'Ready to test: {uf2}', flush=True)
    (BUILD / ('manifest-wwvb-client.json' if args.variant == 'wwvb-client' else 'manifest-wwvb.json' if args.wwvb else 'manifest.json')).write_text(json.dumps(manifest, indent=2) + '\n')

if __name__ == '__main__':
    main()
