"""Host-only C-compatible service and RTC aging settings; no credentials."""
import math
import re

DEFAULTS = {
    'PICO_TM1637_ENABLE':'1', 'PICO_HTTP_SERVER_ENABLE':'1',
    'PICO_HTTP_SERVER_PORT':'80', 'PICO_SNTP_MAX_REQUESTS_PER_SECOND':'20',
    'PICO_RTC_AGING_ENABLE':'1', 'PICO_RTC_AGING_INVERT':'0',
    'PICO_RTC_AGING_WINDOW_SEC':'21600', 'PICO_RTC_AGING_MIN_SAMPLES':'6',
    'PICO_RTC_AGING_MAX_STEP':'4', 'PICO_RTC_AGING_PPM_PER_LSB':'0.1',
    'PICO_RTC_AGING_MAX_UNCERTAINTY_PPM':'0.05',
}


def settings(env):
    def integer(key, maximum, minimum=0):
        raw=env.get(key,DEFAULTS[key])
        if not re.fullmatch(r'[0-9]+',raw):
            raise ValueError(f'{key} must be an unsigned integer')
        value=int(raw)
        if not minimum<=value<=maximum:
            raise ValueError(f'{key} must be in {minimum}..{maximum}')
        return value
    def real(key, positive=False):
        try:
            value=float(env.get(key,DEFAULTS[key]))
        except ValueError:
            raise ValueError(f'{key} must be a finite number') from None
        if not math.isfinite(value) or value<0 or (positive and value==0):
            raise ValueError(f'{key} must be finite and '+('positive' if positive else 'nonnegative'))
        return value
    display=integer('PICO_TM1637_ENABLE',1)
    http=integer('PICO_HTTP_SERVER_ENABLE',1)
    port=integer('PICO_HTTP_SERVER_PORT',65535,1)
    rate=integer('PICO_SNTP_MAX_REQUESTS_PER_SECOND',4294967295)
    enabled=integer('PICO_RTC_AGING_ENABLE',1)
    invert=integer('PICO_RTC_AGING_INVERT',1)
    window=integer('PICO_RTC_AGING_WINDOW_SEC',4294967295)
    samples=integer('PICO_RTC_AGING_MIN_SAMPLES',4294967295)
    step=integer('PICO_RTC_AGING_MAX_STEP',255)
    sensitivity=real('PICO_RTC_AGING_PPM_PER_LSB',positive=True)
    uncertainty=real('PICO_RTC_AGING_MAX_UNCERTAINTY_PPM')
    boolean=lambda value:str(bool(value)).lower()
    return (
        f'const TM1637_ENABLE: bool = {boolean(display)};\n'
        f'const HTTP_SERVER_ENABLE: bool = {boolean(http)};\n'
        f'const HTTP_SERVER_PORT: u16 = {port};\n'
        f'const SNTP_MAX_REQUESTS_PER_SECOND: u32 = {rate};\n'
        'const AGING_CONFIG: pico_time_core::aging::Config = pico_time_core::aging::Config {\n'
        f'    enabled: {boolean(enabled)}, invert: {boolean(invert)},\n'
        f'    window_seconds: {window}, min_samples: {samples}, max_step: {step},\n'
        f'    ppm_per_lsb: {sensitivity!r}, max_uncertainty_ppm: {uncertainty!r},\n'
        '};\n'
    )


# key suffix, default, inclusive minimum and maximum
CONTROL_LIMITS = (
    ('PPS_AB_ALPHA_SHIFT', 3, 1, 15),
    ('PPS_AB_BETA_SHIFT', 6, 1, 15),
    ('RTC_HOLDOVER_MAX_DURATION_S', 86400, 1, 0xffffffff),
    ('RTC_HOLDOVER_MAX_ERROR_NS', 100000000, 1, 0xffffffffffffffff),
    ('RTC_HOLDOVER_MARGIN_NS', 2000000, 0, 0xffffffffffffffff),
    ('RTC_SYNC_INTERVAL_MS', 1000, 1, 0xffffffff),
    ('RTC_SYNC_EXTENDED_MS', 1000, 1, 0xffffffff),
    ('RTC_SYNC_FORCE_SET_SEC', 5, 1, 0xffffffff),
    ('WIFI_CONNECT_TIMEOUT_MS', 30000, 1000, 600000),
    ('WIFI_RETRY_MIN_MS', 30000, 100, 3600000),
    ('WIFI_RETRY_MAX_MS', 600000, 100, 3600000),
    ('WATCHDOG_TIMEOUT_MS', 8000, 1000, 8388),
)
CONTROL_DEFAULTS = {f'PICO_{key}': str(default) for key, default, _, _ in CONTROL_LIMITS}
CONTROL_DEFAULTS.update(PICO_WIFI_AUTH='WPA2_AES', PICO_WIFI_NO_POWERSAVE='1')


def deployment_settings(env, number):
    values = {name: number(f'PICO_{name}', str(default), maximum, minimum)
              for name, default, minimum, maximum in CONTROL_LIMITS}
    if values['WIFI_RETRY_MIN_MS'] > values['WIFI_RETRY_MAX_MS']:
        raise ValueError('PICO_WIFI_RETRY_MIN_MS must not exceed PICO_WIFI_RETRY_MAX_MS')
    if values['RTC_HOLDOVER_MARGIN_NS'] >= values['RTC_HOLDOVER_MAX_ERROR_NS']:
        raise ValueError('PICO_RTC_HOLDOVER_MARGIN_NS must be smaller than the maximum error')
    if values['RTC_SYNC_INTERVAL_MS'] > values['RTC_SYNC_EXTENDED_MS']:
        raise ValueError('PICO_RTC_SYNC_INTERVAL_MS must not exceed PICO_RTC_SYNC_EXTENDED_MS')
    auth = env['PICO_WIFI_AUTH']
    if auth not in ('OPEN', 'WPA2_AES', 'WPA3', 'WPA2_WPA3'):
        raise ValueError('PICO_WIFI_AUTH must be OPEN, WPA2_AES, WPA3 or WPA2_WPA3')
    no_power_save = bool(number('PICO_WIFI_NO_POWERSAVE', '1', 1))
    return (
        ''.join(f'const {name}: {"u32" if name.endswith("_SHIFT") else "u64"} = {value};\n'
                for name, value in values.items())
        + f'const WIFI_AUTH_NAME: &str = "{auth}";\n'
        + f'const WIFI_NO_POWERSAVE: bool = {str(no_power_save).lower()};\n'
    )
