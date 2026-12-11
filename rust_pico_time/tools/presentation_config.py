#!/usr/bin/env python3
"""Host-only presentation configuration. No timezone downloads at runtime."""
from pathlib import Path
import os
import re
import sys
import hardware_config
import runtime_config

KEYS = (
    'PICO_TIMEZONE_MODE', 'PICO_TIMEZONE_MANUAL_NAME',
    'PICO_DISPLAY_TIME_MODE', 'PICO_TIMEZONE_MOVE_THRESHOLD_KM',
    'PICO_TIMEZONE_CANDIDATE_COUNT', 'PICO_TM1637_BRIGHTNESS',
    'PICO_HEALTH_BROADCAST_ENABLE', 'PICO_HEALTH_BROADCAST_PORT', 'PICO_HEALTH_BROADCAST_CRC',
    'PICO_WIFI_RSSI_ENABLE',
    'PICO_DEBUG_LOG', 'PICO_WWVB_GPIO', 'PICO_WWVB_EEPROM_ADDR',
)
DEFAULTS = dict(zip(KEYS, ('AUTO', 'UTC', 'LOCAL', '15', '3', '7', '0', '4040', '0', '1', '0', '20', '0x57')))
KEYS += tuple(runtime_config.DEFAULTS) + tuple(runtime_config.CONTROL_DEFAULTS)
DEFAULTS.update(runtime_config.DEFAULTS)
DEFAULTS.update(runtime_config.CONTROL_DEFAULTS)
SIGNAL_PINS = {
    'PICO_GPS_PPS_PIN': '16',
    'PICO_RTC_SQW_PIN': '17',
    'PICO_RTC_32KHZ_GPIO': '22',
    'PICO_TM1637_CLK_PIN': '14',
    'PICO_TM1637_DIO_PIN': '15',
    'PICO_PPS_TRIGGER_GPIO': '-1',
}
KEYS += tuple(SIGNAL_PINS) + tuple(hardware_config.DEFAULTS)
DEFAULTS.update(SIGNAL_PINS)
DEFAULTS.update(hardware_config.DEFAULTS)


def configuration(env):
    """Explicit allowlist for private build manifests; never include Wi-Fi keys."""
    return {key: env.get(key, DEFAULTS[key]) for key in KEYS}


def settings(env, source):
    wwvb_enabled = 'CARGO_FEATURE_WWVB' in env
    ubx = 'CARGO_FEATURE_UBX' in env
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
    active_pins = {
        key: (-1 if key in ('PICO_RTC_32KHZ_GPIO', 'PICO_PPS_TRIGGER_GPIO') and env[key] == '-1'
              else number(key, default, 28))
        for key, default in SIGNAL_PINS.items()
    }
    pps, sqw, rtc32, clk, dio, trigger = active_pins.values()
    display_enabled = number('PICO_TM1637_ENABLE', 1, 1)
    if rtc32 < 0:
        del active_pins['PICO_RTC_32KHZ_GPIO']
    if trigger < 0:
        del active_pins['PICO_PPS_TRIGGER_GPIO']
    if not display_enabled:
        del active_pins['PICO_TM1637_CLK_PIN']
        del active_pins['PICO_TM1637_DIO_PIN']
    bus_pins, bus_settings = hardware_config.settings(
        env, lambda key, maximum, minimum=0: number(key, DEFAULTS[key], maximum, minimum), ubx)
    used = {}
    for name, pin in [*bus_pins, *active_pins.items()]:
        if pin in (23, 24, 25):
            raise ValueError(f'{name} selects unexposed GPIO{pin}')
        if pin in used:
            raise ValueError(f'{name} conflicts with {used[pin]} on GPIO{pin}')
        used[pin] = name
    wwvb_gpio = number('PICO_WWVB_GPIO', 20, 26)
    try:
        eeprom_addr = int(env['PICO_WWVB_EEPROM_ADDR'], 0)
    except ValueError:
        raise ValueError('PICO_WWVB_EEPROM_ADDR must be a 7-bit address from 0x50 to 0x57') from None
    if not 0x50 <= eeprom_addr <= 0x57:
        raise ValueError('PICO_WWVB_EEPROM_ADDR must be a 7-bit address from 0x50 to 0x57')
    if wwvb_gpio not in (2, 6, 8, 10, 12, 14, 16, 18, 20, 26):
        raise ValueError('PICO_WWVB_GPIO must start an exposed Pico PWM pin pair')
    if wwvb_enabled:
        for pin in (wwvb_gpio, wwvb_gpio + 1):
            if pin in used:
                raise ValueError(f'PICO_WWVB_GPIO conflicts with {used[pin]} on GPIO{pin}')
    if wwvb_enabled and not number('PICO_HTTP_SERVER_ENABLE', 1, 1):
        raise ValueError('WWVB scheduling requires PICO_HTTP_SERVER_ENABLE=1')
    display_pins = (f'Some(($p.PIN_{clk}, $p.PIN_{dio}))' if display_enabled else
                    'None::<(embassy_rp::Peri<embassy_rp::gpio::AnyPin>, '
                    'embassy_rp::Peri<embassy_rp::gpio::AnyPin>)>')
    rtc32_pin = (f'Some($p.PIN_{rtc32})' if rtc32 >= 0 else
                 'None::<embassy_rp::Peri<embassy_rp::peripherals::PIN_22>>')
    trigger_pin = (f'Some($p.PIN_{trigger})' if trigger >= 0 else
                   'None::<embassy_rp::Peri<embassy_rp::peripherals::PIN_18>>')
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
        f'const RTC_SQW_GPIO: usize = {sqw};\n'
        f'const GPS_PPS_GPIO: u8 = {pps};\n'
        f'const PPS_TRIGGER_GPIO: i8 = {trigger};\n'
        f'const RTC_32K_ENABLE: bool = {str(rtc32 >= 0).lower()};\n'
        f'macro_rules! signal_pins {{ ($p:ident) => {{ ($p.PIN_{pps}, $p.PIN_{sqw}, {rtc32_pin}) }}; }}\n'
        f'macro_rules! display_pins {{ ($p:ident) => {{ {display_pins} }}; }}\n'
        f'macro_rules! trigger_pin {{ ($p:ident) => {{ {trigger_pin} }}; }}\n'
        f'const WWVB_EEPROM_ADDR: u8 = {eeprom_addr};\n'
        '#[cfg(feature = "wwvb")]\n'
        'macro_rules! wwvb_pins { ($p:ident) => { '
        f'($p.PWM_SLICE{wwvb_gpio // 2 % 8}, $p.PIN_{wwvb_gpio}, $p.PIN_{wwvb_gpio + 1})'
        ' }; }\n'
    ) + bus_settings + runtime_config.settings(env) + runtime_config.deployment_settings(env, number)


if __name__ == '__main__':
    try:
        result = settings(os.environ, Path(sys.argv[1]).read_text())
        Path(sys.argv[2]).write_text(result)
    except ValueError as error:
        sys.exit(str(error))
