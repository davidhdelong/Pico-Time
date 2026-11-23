"""Extract the public C health JSON field types from its format strings."""
import re
import subprocess


def required(source, ubx):
    start = source.index('static int rtc_append_health_json(')
    end = source.index('\ntypedef struct {', source.index('static int http_build_health_json(', start))
    expanded = subprocess.run(['cc', '-E', '-P', '-x', 'c',
        f'-DGPS_PROTOCOL_UBX={int(ubx)}', '-'], input=source[start:end], text=True,
        stdout=subprocess.PIPE, check=True).stdout
    fields = {}
    for match in re.finditer(r'\\"([a-zA-Z_]\w*)\\":(\\")?', expanded):
        key, quoted = match.groups()
        tail = expanded[match.end():]
        fields[key] = 'string' if quoted else 'boolean' if tail.startswith('%s') else 'number'
    if not fields or 'rtc_phase_reject_count' not in fields or 'ntp_root_dispersion_ntp16_16' not in fields:
        raise ValueError('C health schema extraction failed')
    return fields


def validate(health, fields):
    missing = fields.keys() - health.keys()
    if missing:
        raise ValueError('Missing C health fields: ' + ', '.join(sorted(missing)))
    for key, kind in fields.items():
        value = health[key]
        valid = isinstance(value, str) if kind == 'string' else type(value) is bool if kind == 'boolean' else type(value) in (int, float)
        if not valid:
            raise ValueError(f'Incorrect JSON type for {key}: expected {kind}')
