#!/usr/bin/env python3
"""Verify the linked vector actually captures SQW before forwarding to the HAL."""
import re
import subprocess

REQUIRED = ('__INTERRUPTS', '__wrap_IO_IRQ_BANK0', 'IO_IRQ_BANK0')


def validate(symbols, vector, assembly):
    if any(name not in symbols for name in REQUIRED):
        raise ValueError('missing GPIO interrupt wrapper/link symbols')
    wrapper = symbols['__wrap_IO_IRQ_BANK0']
    original = symbols['IO_IRQ_BANK0']
    if wrapper == original or vector != wrapper | 1:
        raise ValueError('GPIO vector does not point to the SQW capture wrapper')
    if not re.search(r'\b(?:bl|b(?:\.w)?)\s+[0-9a-f]+\s+<IO_IRQ_BANK0>', assembly):
        raise ValueError('SQW wrapper does not forward to the original GPIO dispatcher')


def verify(elf_path, flash):
    output = subprocess.check_output(['arm-none-eabi-nm', '--defined-only', str(elf_path)], text=True)
    symbols = {}
    for line in output.splitlines():
        parts = line.split()
        if len(parts) == 3 and parts[2] in REQUIRED:
            symbols[parts[2]] = int(parts[0], 16)
    if '__INTERRUPTS' not in symbols:
        raise ValueError('missing interrupt vector table')
    # RP2350 IO_IRQ_BANK0 is external IRQ21; __INTERRUPTS excludes 16 core entries.
    address = symbols['__INTERRUPTS'] + 21 * 4
    try:
        vector = int.from_bytes(bytes(flash[address + i] for i in range(4)), 'little')
    except KeyError as error:
        raise ValueError('GPIO vector is outside flash load segments') from error
    assembly = subprocess.check_output(['arm-none-eabi-objdump', '-d',
        '--disassemble=__wrap_IO_IRQ_BANK0', str(elf_path)], text=True)
    validate(symbols, vector, assembly)
    return vector
