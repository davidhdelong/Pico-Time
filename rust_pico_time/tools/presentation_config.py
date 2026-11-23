#!/usr/bin/env python3
"""Host-only presentation configuration. No timezone downloads at runtime."""
from pathlib import Path
import os
import re
import sys
import runtime_config

KEYS = (
    'PICO_TIMEZONE_MODE', 'PICO_TIMEZONE_MANUAL_NAME',
    'PICO_DISPLAY_TIME_MODE', 'PICO_TIMEZONE_MOVE_THRESHOLD_KM',
    'PICO_TIMEZONE_CANDIDATE_COUNT', 'PICO_TM1637_BRIGHTNESS',
    'PICO_HEALTH_BROADCAST_ENABLE', 'PICO_HEALTH_BROADCAST_PORT', 'PICO_HEALTH_BROADCAST_CRC',
    'PICO_WIFI_RSSI_ENABLE',
    'PICO_DEBUG_LOG',
)
DEFAULTS = dict(zip(KEYS, ('AUTO', 'UTC', 'LOCAL', '15', '3', '7', '0', '4040', '0', '1', '0')))
KEYS += tuple(runtime_config.DEFAULTS)
DEFAULTS.update(runtime_config.DEFAULTS)


def configuration(env):
    """Explicit allowlist for private build manifests; never include Wi-Fi keys."""
    return {key: env.get(key, DEFAULTS[key]) for key in KEYS}


def settings(env, source):
    env = configuration(env)
    mode = env.get('PICO_TIMEZONE_MODE', 'AUTO')
    display = env.get('PICO_DISPLAY_TIME_MODE', 'LOCAL')
    if mode not in ('AUTO', 'MANUAL', 'UTC'):
        raise ValueError('PICO_TIMEZONE_MODE must be AUTO, MANUAL or UTC')
    if display not in ('LOCAL', 'UTC'):
        raise ValueError('PICO_DISPLAY_TIME_MODE must be LOCAL or UTC')
    body = re.search(r'const tz_zone_t tz_zones\[\] = \{(.*?)\n\};', source, re.S)
    if body is None:
        raise ValueError('Missing offline timezone zone table')
    zones = {name: int(zone) for zone, name in re.findall(
        r'\{\s*(\d+),\s*\d+,\s*\d+,\s*"([^"]+)"\s*\}', body[1])}
    zones['UTC'] = 0
    manual = env.get('PICO_TIMEZONE_MANUAL_NAME', 'UTC')
    if manual not in zones:
        raise ValueError('PICO_TIMEZONE_MANUAL_NAME must name an embedded zone')

    def number(key, default, maximum, minimum=0):
        raw = env.get(key, str(default))
        if not re.fullmatch(r'[0-9]+', raw):
            raise ValueError(f'{key} must be an unsigned integer')
        value = int(raw)
        if not minimum <= value <= maximum:
            raise ValueError(f'{key} must be in {minimum}..{maximum}')
        return value

    movement = number('PICO_TIMEZONE_MOVE_THRESHOLD_KM', 15, 20000)
    confirmations = number('PICO_TIMEZONE_CANDIDATE_COUNT', 3, 255, 1)
    brightness = number('PICO_TM1637_BRIGHTNESS', 7, 7)
    health_enabled = number('PICO_HEALTH_BROADCAST_ENABLE', 0, 1)
    health_port = number('PICO_HEALTH_BROADCAST_PORT', 4040, 65535, 1)
    health_crc = number('PICO_HEALTH_BROADCAST_CRC', 0, 1)
    rssi_enabled = number('PICO_WIFI_RSSI_ENABLE', 1, 1)
    debug_enabled = number('PICO_DEBUG_LOG', 0, 1)
    variant = {'AUTO': 'Auto', 'MANUAL': f'Manual({zones[manual]})', 'UTC': 'Utc'}[mode]
    return (
        'const TIMEZONE_CONFIG: pico_time_core::timezone_policy::Config = '
        'pico_time_core::timezone_policy::Config {\n'
        f'    mode: pico_time_core::timezone_policy::Mode::{variant},\n'
        f'    movement_km: {movement}, confirmations: {confirmations},\n'
        '};\n'
        f'const DISPLAY_LOCAL: bool = {str(display == "LOCAL").lower()};\n'
        f'const TM1637_BRIGHTNESS: u8 = {brightness};\n'
        f'const HEALTH_BROADCAST_ENABLE: bool = {str(bool(health_enabled)).lower()};\n'
        f'const HEALTH_BROADCAST_PORT: u16 = {health_port};\n'
        f'const HEALTH_BROADCAST_CRC: bool = {str(bool(health_crc)).lower()};\n'
        f'const WIFI_RSSI_ENABLE: bool = {str(bool(rssi_enabled)).lower()};\n'
        f'const DEBUG_LOG: bool = {str(bool(debug_enabled)).lower()};\n'
    ) + runtime_config.settings(env)


if __name__ == '__main__':
    try:
        result = settings(os.environ, Path(sys.argv[1]).read_text())
        Path(sys.argv[2]).write_text(result)
    except ValueError as error:
        sys.exit(str(error))
