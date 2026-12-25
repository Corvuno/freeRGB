#!/usr/bin/env python3
"""Fail if a Windows program needs the Visual C++ runtime, which many PCs lack.

Usage: check-windows-imports.py <file or directory>...
Reads the normal and the delayed import table of every .exe and .dll.
"""

import struct
import sys
from pathlib import Path

FORBIDDEN = ("vcruntime", "msvcp", "vcomp", "concrt")


def imports(data: bytes) -> list[str]:
    """Names of the DLLs that a PE file imports."""
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[:2] != b"MZ" or data[pe : pe + 4] != b"PE\0\0":
        raise ValueError("not a Windows program")
    sections, optional_size = struct.unpack_from("<H12xH", data, pe + 6)
    optional = pe + 24
    magic = struct.unpack_from("<H", data, optional)[0]
    directories = optional + {0x10B: 96, 0x20B: 112}[magic]
    table = [
        struct.unpack_from("<IIII", data, optional + optional_size + 40 * i + 8)
        for i in range(sections)
    ]

    def offset(rva: int) -> int:
        for virtual_size, address, raw_size, raw in table:
            if address <= rva < address + max(virtual_size, raw_size):
                return raw + rva - address
        raise ValueError(f"address {rva:#x} is outside every section")

    names = []
    # (data directory, descriptor size, position of the DLL name)
    for directory, size, name_at in ((1, 20, 12), (13, 32, 4)):
        rva = struct.unpack_from("<I", data, directories + 8 * directory)[0]
        if not rva:
            continue
        entry = offset(rva)
        while name := struct.unpack_from("<I", data, entry + name_at)[0]:
            start = offset(name)
            names.append(data[start : data.index(b"\0", start)].decode("ascii"))
            entry += size
    return names


def main(arguments: list[str]) -> int:
    files = []
    for argument in map(Path, arguments):
        if argument.is_dir():
            files += [p for p in argument.rglob("*") if p.suffix.lower() in (".exe", ".dll")]
        else:
            files.append(argument)
    if not files:
        print("No Windows programs found", file=sys.stderr)
        return 1
    failed = False
    for file in sorted(files):
        needed = [n for n in imports(file.read_bytes()) if n.lower().startswith(FORBIDDEN)]
        if needed:
            failed = True
            print(f"{file} needs {', '.join(needed)}", file=sys.stderr)
    if not failed:
        print(f"PASS: {len(files)} Windows programs need no Visual C++ runtime")
    return int(failed)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
