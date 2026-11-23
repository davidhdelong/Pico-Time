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
