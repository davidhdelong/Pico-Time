#!/usr/bin/env python3
"""Translate the existing generated const database, without regenerating it."""
import pathlib
import re
import sys

source, header, output = map(pathlib.Path, sys.argv[1:])
text = source.read_text()
h = header.read_text()
lines = ["// Generated offline from the project's timezone tables."]
for name in ("TZDB_VERSION", "TZ_BOUNDARY_VERSION"):
    value = re.search(rf'#define {name} "([^"]+)"', h)[1]
    lines.append(f'pub const {name}: &str = "{value}";')
types = {
    "points": "(i32,i32)",
    "rings": "(u16,u16,u32,i32,i32,i32,i32,u8)",
    "transitions": "(u32,i32,u8)",
    "zones": "(u16,u32,u16,&str)",
}
for name, typ in types.items():
    body = re.search(rf'const tz_\w+_t tz_{name}\[\] = \{{(.*?)\n\}};', text, re.S)[1]
    rows = re.findall(r'\{([^{}]+)\}', body)
    assert rows, name
    lines.append(f'pub static {name.upper()}: [{typ}; {len(rows)}] = [')
    lines.extend('(' + re.sub(r'(?<=\d)[uU]\b', '', row) + '),' for row in rows)
    lines.append('];')
output.write_text('\n'.join(lines) + '\n')
