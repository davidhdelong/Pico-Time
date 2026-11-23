#!/usr/bin/env python3
"""Check every flash byte in the UF2 against the ELF load segments."""
from pathlib import Path
import struct
import sys
from verify_memory import verify
from verify_gpio_irq import verify as verify_gpio_irq

elf_path, uf2_path = map(Path, sys.argv[1:])
ram_symbols = verify(elf_path)
elf = elf_path.read_bytes()
assert elf[:7] == b'\x7fELF\x01\x01\x01', 'expected ELF32 little endian'
phoff = struct.unpack_from('<I', elf, 28)[0]
phsize, phnum = struct.unpack_from('<HH', elf, 42)
expected = {}
for i in range(phnum):
    typ, offset, _virt, physical, size, _memsz, _flags, _align = struct.unpack_from('<8I', elf, phoff + i * phsize)
    if typ == 1 and size:
        assert 0x10000000 <= physical < physical + size <= 0x10400000, 'non-flash load segment'
        expected.update((physical + j, byte) for j, byte in enumerate(elf[offset:offset+size]))
raw = uf2_path.read_bytes()
gpio_vector = verify_gpio_irq(elf_path, expected)
assert raw and len(raw) % 512 == 0
seen = {}
numbers = set()
family = None
for i in range(0, len(raw), 512):
    block = raw[i:i+512]
    magic1, magic2, flags, address, size, number, total, ident = struct.unpack_from('<8I', block)
    assert (magic1, magic2) == (0x0a324655, 0x9e5d5157)
    assert struct.unpack_from('<I', block, 508)[0] == 0x0ab16f30
    assert flags & 0x2000 and not flags & 1
    assert size == 256 and total == len(raw)//512 and number not in numbers
    assert family is None or family == ident
    family = ident
    numbers.add(number)
    assert 0x10000000 <= address < address + size <= 0x10400000
    for j, byte in enumerate(block[32:32+size]):
        assert address+j not in seen, 'overlapping flash payload'
        seen[address+j] = byte
assert family == 0xe48bff59, f'expected RP2350 ARM secure UF2, got {family:#x}'
assert expected and all(seen.get(addr) == value for addr, value in expected.items())
print(f'UF2 verified: {len(numbers)} blocks, {len(expected)} ELF flash bytes, family {family:#x}')
print(f'GPIO IRQ vector/forwarding verified: {gpio_vector:#x}')
print(f"RAM bounds verified: heap/stack limit {ram_symbols['_stack_end']:#x}, stack top {ram_symbols['_stack_start']:#x}")
