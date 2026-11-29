#!/usr/bin/env python3
"""Build the same offline dashboard literal as the C receiver variant."""
import ast
import gzip
from pathlib import Path
import re
import subprocess
import sys


def declaration(source):
    start=source.index('static const char http_dashboard[] =')
    end=source.index('\n\nstatic int rtc_append_health_json',start)
    return source[start:end]


def render(source, ubx, wwvb=False):
    expanded=subprocess.run(['cc','-E','-P','-x','c',f'-DGPS_PROTOCOL_UBX={int(ubx)}',f'-DWWVB_ENABLE={int(wwvb)}','-'],
                            input=declaration(source),text=True,stdout=subprocess.PIPE,check=True).stdout
    html=''.join(ast.literal_eval(token) for token in re.findall(r'"(?:\\.|[^"\\])*"',expanded))
    if not html.startswith('<!doctype html>') or not html.endswith('</html>'):
        raise ValueError('C dashboard extraction failed')
    return html


if __name__=='__main__':
    source,variant,output,*options=sys.argv[1:]
    assert options in ([], ['--wwvb'])
    assert variant in ('l76k','ubx')
    html = render(Path(source).read_text(), variant == 'ubx', bool(options)).encode()
    Path(output).write_bytes(html)
    Path(output + '.gz').write_bytes(gzip.compress(html, mtime=0))
