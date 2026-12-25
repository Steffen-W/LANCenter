"""Prüft, ob Windows ein Programm an jede Adresse laden kann.

Windows lädt Programme an zufällige Adressen und passt dabei alle Stellen an, die in
der Relokationstabelle stehen. In 64-Bit-Programmen dürfen das nur 64-Bit-Adressen sein.
GNU ld 2.41.90 (mingw-w64 aus Ubuntu 24.04) trägt dort auch die Abstände thread-lokaler
Daten ein. Windows verfälscht sie dann, und das Programm stürzt sofort mit 0xC0000005
ab. Unter Wine fällt das nicht auf.
"""

import struct
import sys
from pathlib import Path

ABSOLUTE, DIR64 = 0, 10  # Füllwert und 64-Bit-Adresse
PE32_PLUS = 0x20B
RELOCATION_DIRECTORY = 5


def relocation_types(data: bytes) -> set[int]:
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    if data[:2] != b"MZ" or data[pe : pe + 4] != b"PE\0\0":
        raise ValueError("kein Windows-Programm")
    section_count, optional_size = (
        struct.unpack_from("<H", data, pe + offset)[0] for offset in (6, 20)
    )
    optional = pe + 24
    if struct.unpack_from("<H", data, optional)[0] != PE32_PLUS:
        raise ValueError("kein 64-Bit-Programm")
    table, size = struct.unpack_from("<II", data, optional + 112 + 8 * RELOCATION_DIRECTORY)

    for index in range(section_count):
        section = optional + optional_size + 40 * index
        address, raw_size, raw = struct.unpack_from("<III", data, section + 12)
        if address <= table < address + raw_size:
            position = raw + table - address
            break
    else:
        raise ValueError("keine Relokationstabelle")

    types = set()
    end = position + size
    while position < end:
        block_size = struct.unpack_from("<I", data, position + 4)[0]
        if block_size < 8:
            raise ValueError("beschädigte Relokationstabelle")
        entries = struct.unpack_from(f"<{(block_size - 8) // 2}H", data, position + 8)
        types.update(entry >> 12 for entry in entries)
        position += block_size
    return types


def main() -> int:
    path = Path(sys.argv[1])
    try:
        wrong = relocation_types(path.read_bytes()) - {ABSOLUTE, DIR64}
    except (ValueError, struct.error) as error:
        print(f"{path}: {error}", file=sys.stderr)
        return 1
    if wrong:
        print(f"{path}: Relokationen vom Typ {sorted(wrong)}, stürzt unter Windows ab",
              file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
