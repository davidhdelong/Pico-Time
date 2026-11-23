#!/usr/bin/env python3
"""Reject the RP2350 end-block linker bug before an image is handed off."""
import shutil
import subprocess

REQUIRED = ('__ebss', '__euninit', '__sheap', '_stack_end', '_stack_start')


def validate(symbols):
    if any(name not in symbols for name in REQUIRED):
        raise ValueError('missing RAM/stack linker symbols')
    bss, uninit, heap, limit, top = (symbols[name] for name in REQUIRED)
    if not 0x20000000 <= bss <= uninit <= heap == limit < top <= 0x20080000:
        raise ValueError('RAM/heap/stack bounds are invalid (possible flash end-block placement bug)')
    if limit % 8 or top % 8:
        raise ValueError('stack bounds must be eight-byte aligned')


def verify(elf_path):
    nm = shutil.which('arm-none-eabi-nm')
    if nm is None:
        raise ValueError('arm-none-eabi-nm is required to check stack bounds')
    output = subprocess.check_output([nm, '--defined-only', str(elf_path)], text=True)
    symbols = {}
    for line in output.splitlines():
        parts = line.split()
        if len(parts) == 3 and parts[2] in REQUIRED:
            symbols[parts[2]] = int(parts[0], 16)
    validate(symbols)
    return symbols
