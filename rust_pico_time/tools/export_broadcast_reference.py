#!/usr/bin/env python3
"""Extract deployed C CRC and JSON format strings for native-only regression."""
from pathlib import Path
import re
import sys

text = Path(sys.argv[1]).read_text()
body = text.split('static void health_broadcast_send(void) {', 1)[1]
formats = re.findall(r'len = snprintf\(\s*payload, sizeof\(payload\),\s*((?:"(?:\\.|[^"\\])*"\s*)+),', body)
assert len(formats) == 2, 'C full/compact health formats changed'
crc = re.search(r'static uint32_t crc32_ieee\([^\n]+\) \{.*?\n\}', text, re.S)
assert crc, 'C CRC helper missing'
source = '''#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
'''
source += crc[0].replace('static uint32_t crc32_ieee', 'uint32_t broadcast_crc_reference') + '\n'
source += 'const char *broadcast_full_format_reference(void) { return ' + formats[0] + '; }\n'
source += '''int broadcast_compact_reference(char *out, size_t capacity,
    const char *host, const char *source, const char *clock,
    const char *quality, const char *refid, const int64_t *v) {
    return snprintf(out, capacity,
'''
source += formats[1] + ''',
        host, (unsigned long)v[0], v[1] ? "true" : "false", source, clock,
        v[2] ? "true" : "false", v[3] ? "true" : "false", v[4] ? "true" : "false",
        (unsigned)v[5], quality, (unsigned)v[6], refid, (unsigned long)v[7],
        (long long)v[8], v[9] ? "true" : "false", (unsigned long)v[10],
        (unsigned long)v[11], (unsigned long)v[12], (unsigned long)v[13],
        (unsigned long)v[14]);
}
'''
Path(sys.argv[2]).write_text(source)
