"""Fails unless a built physics library has the interface version of cpp/fv_shim/fv_shim.h.

  python3 scripts/release/fv_abi.py <fv_shim.dll | libfv_shim.so | libfv_shim.dylib>...

Reads the number `fv_abi_version` returns out of the machine code (x86-64, ARM64), so libraries for other systems are
checked too; the header next to a library only says what its folder was meant for.
"""
from __future__ import annotations

import re
import struct
import sys
from pathlib import Path

NAME = b"fv_abi_version"


def pe(d: bytes) -> bytes:
    at = struct.unpack_from("<I", d, 0x3C)[0]
    count, opt_size = struct.unpack_from("<H", d, at + 6)[0], struct.unpack_from("<H", d, at + 20)[0]
    sections = [struct.unpack_from("<IIII", d, at + 24 + opt_size + 40 * i + 8) for i in range(count)]

    def off(rva: int) -> int:
        return next(rva - va + raw for size, va, raw_size, raw in sections if va <= rva < va + max(size, raw_size))

    exports = off(struct.unpack_from("<I", d, at + 24 + 112)[0])
    names, funcs_rva, names_rva, ords_rva = struct.unpack_from("<IIII", d, exports + 24)
    for i in range(names):
        n = off(struct.unpack_from("<I", d, off(names_rva) + 4 * i)[0])
        if d[n:d.index(b"\0", n)] == NAME:
            o = struct.unpack_from("<H", d, off(ords_rva) + 2 * i)[0]
            f = off(struct.unpack_from("<I", d, off(funcs_rva) + 4 * o)[0])
            return d[f:f + 32]
    raise ValueError("no fv_abi_version")


def elf(d: bytes) -> bytes:
    shoff, (shsize, shnum) = struct.unpack_from("<Q", d, 0x28)[0], struct.unpack_from("<HH", d, 0x3A)
    sh = [struct.unpack_from("<IIQQQQIIQQ", d, shoff + shsize * i) for i in range(shnum)]
    for s in (s for s in sh if s[1] == 11):  # SHT_DYNSYM
        strings = sh[s[6]][4]
        for p in range(s[4], s[4] + s[5], 24):
            name, _, _, index, value, _ = struct.unpack_from("<IBBHQQ", d, p)
            if index and d.startswith(NAME + b"\0", strings + name):
                f = value - sh[index][3] + sh[index][4]
                return d[f:f + 32]
    raise ValueError("no fv_abi_version")


def macho(d: bytes) -> bytes:
    at, segments, symtab = 32, [], None
    for _ in range(struct.unpack_from("<I", d, 16)[0]):
        cmd, size = struct.unpack_from("<II", d, at)
        if cmd == 0x19:  # LC_SEGMENT_64
            segments.append(struct.unpack_from("<QQQQ", d, at + 24))
        elif cmd == 2:  # LC_SYMTAB
            symtab = struct.unpack_from("<IIII", d, at + 8)
        at += size
    symoff, count, stroff, _ = symtab or (0, 0, 0, 0)
    for i in range(count):
        name, kind, _, _, value = struct.unpack_from("<IBBHQ", d, symoff + 16 * i)
        if kind & 0x0E == 0x0E and d.startswith(b"_" + NAME + b"\0", stroff + name):
            f = next(value - va + off for va, size, off, _ in segments if va <= value < va + size)
            return d[f:f + 32]
    raise ValueError("no fv_abi_version")


def returned(code: bytes) -> int:
    for i in range(0, 16, 4):  # movz w0, #n
        w = struct.unpack_from("<I", code, i)[0]
        if w & 0xFFE0001F == 0x52800000:
            return w >> 5 & 0xFFFF
    m = re.match(rb"(?:\xf3\x0f\x1e\xfa)?(?:\x55\x48\x89\xe5)?\xb8(....)[\x5d\xc3]", code, re.S)  # mov eax, n
    if m:
        return struct.unpack("<I", m[1])[0]
    raise ValueError("fv_abi_version does not just return a number: " + code.hex())


def abi(path: Path) -> int:
    d = path.read_bytes()
    if d[:2] == b"MZ":
        return returned(pe(d))
    if d[:4] == b"\x7fELF":
        return returned(elf(d))
    if d[:4] == b"\xcf\xfa\xed\xfe":
        return returned(macho(d))
    raise ValueError("neither a DLL, nor an ELF, nor a (single) Mach-O library")


def main() -> None:
    header = (Path(__file__).resolve().parents[2] / "cpp/fv_shim/fv_shim.h").read_text(encoding="utf-8")
    want = int(re.search(r"#define FV_SHIM_ABI_VERSION (\d+)u", header)[1])
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    for p in map(Path, sys.argv[1:]):
        try:
            got = abi(p)
        except (OSError, ValueError, IndexError, StopIteration, struct.error) as e:
            sys.exit(f"{p}: interface version not readable: {e or type(e).__name__}")
        if got != want:
            sys.exit(f"{p}: physics interface {got}, this source needs {want}; build the library again (scripts/build-fv*)")
        print(f"{p}: physics interface {got}")


if __name__ == "__main__":
    main()
