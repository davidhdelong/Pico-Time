#!/usr/bin/env python3
"""Build the same offline dashboard literal as the C receiver variant."""
import ast
import gzip
from html import escape
from pathlib import Path
import re
import subprocess
import sys


def declaration(source):
    start=source.index('static const char http_dashboard[] =')
    end=source.index('\n\nstatic int rtc_append_health_json',start)
    return source[start:end]


def render(source, ubx, wwvb=False, holdover_ui=False, trigger_ui=False, rtc_profile_ui=False):
    expanded=subprocess.run(['cc','-E','-P','-x','c',f'-DGPS_PROTOCOL_UBX={int(ubx)}',f'-DWWVB_ENABLE={int(wwvb)}',
                             f'-DWWVB_RTC_HOLDOVER_UI={int(holdover_ui)}',
                             f'-DPPS_TRIGGER_UI={int(trigger_ui)}',f'-DRTC_PROFILE_UI={int(rtc_profile_ui)}','-'],
                            input=declaration(source),text=True,stdout=subprocess.PIPE,check=True).stdout
    html=''.join(ast.literal_eval(token) for token in re.findall(r'"(?:\\.|[^"\\])*"',expanded))
    if not html.startswith('<!doctype html>') or not html.endswith('</html>'):
        raise ValueError('C dashboard extraction failed')
    return html


# Canonical zones covering individual US state/DST rules and inhabited territories.
US_TIMEZONES = (
    ("Eastern", "America/New_York"), ("Central", "America/Chicago"),
    ("Mountain", "America/Denver"), ("Pacific", "America/Los_Angeles"),
    ("Alaska", "America/Anchorage"), ("Hawaii", "Pacific/Honolulu"),
    ("Arizona · no DST", "America/Phoenix"), ("Aleutian Islands", "America/Adak"),
    ("Atlantic · Puerto Rico and US Virgin Islands", "America/Puerto_Rico"),
    ("Samoa · American Samoa and Midway", "Pacific/Pago_Pago"),
    ("Chamorro · Guam and Northern Mariana Islands", "Pacific/Guam"),
    ("Wake Island · UTC+12", "Pacific/Tarawa"),
)
US_REGIONAL = (
    "America/Detroit", "America/Kentucky/Louisville", "America/Kentucky/Monticello",
    "America/Indiana/Indianapolis", "America/Indiana/Vincennes", "America/Indiana/Winamac",
    "America/Indiana/Marengo", "America/Indiana/Petersburg", "America/Indiana/Vevay",
    "America/Indiana/Tell_City", "America/Indiana/Knox", "America/Menominee",
    "America/North_Dakota/Center", "America/North_Dakota/New_Salem",
    "America/North_Dakota/Beulah", "America/Boise", "America/Juneau", "America/Sitka",
    "America/Metlakatla", "America/Yakutat", "America/Nome",
)


def wwvb_client_dashboard(template, timezone_data):
    table = re.search(r'const tz_zone_t tz_zones\[\] = \{(.*?)\n\};', timezone_data, re.S)
    if table is None:
        raise ValueError('Missing offline timezone zone table')
    zones = set(re.findall(r'"([^"]+)"', table[1]))
    us = [*US_TIMEZONES, *((zone, zone) for zone in US_REGIONAL)]
    remaining = zones.difference(zone for _, zone in us) - {'UTC'}

    def opt(label, zone):
        if zone != 'UTC' and zone not in zones:
            raise ValueError('Missing embedded timezone: ' + zone)
        return f'<option value="{escape(zone)}">{escape(label)}</option>'

    groups = opt('UTC', 'UTC')
    groups += '<optgroup label="United States">' + ''.join(opt(*pair) for pair in us) + '</optgroup>'
    groups += '<optgroup label="Other timezones">' + ''.join(opt(z, z) for z in sorted(remaining)) + '</optgroup>'
    return template.replace('<!-- timezone options -->', groups).encode()


if __name__=='__main__':
    source,variant,output,*options=sys.argv[1:]
    assert set(options) <= {'--wwvb', '--holdover-ui', '--trigger-ui', '--rtc-profile-ui'}
    assert variant in ('l76k','ubx','wwvb-client')
    if variant == 'wwvb-client':
        root = Path(__file__).resolve().parents[2]
        html = wwvb_client_dashboard(
            (root / 'rust_pico_time/firmware/wwvb_client.html').read_text(),
            (root / 'generated/timezone_data.c').read_text(),
        )
    else:
        html = render(Path(source).read_text(), variant == 'ubx', '--wwvb' in options,
                  '--holdover-ui' in options, '--trigger-ui' in options, '--rtc-profile-ui' in options).encode()
    Path(output).write_bytes(html)
    Path(output + '.gz').write_bytes(gzip.compress(html, mtime=0))
