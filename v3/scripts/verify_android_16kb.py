from __future__ import annotations

import struct
import sys
import zipfile
from pathlib import Path

PAGE_16K = 16384
PT_LOAD = 1
REQUIRED_LIBS = {
    "lib/arm64-v8a/libflapguard_mobile.so",
    "lib/x86_64/libflapguard_mobile.so",
}
ALLOWED_ABIS = {"arm64-v8a", "x86_64"}


def check_elf64_16kb(data: bytes) -> tuple[bool, int, str]:
    if len(data) < 64 or data[:4] != b"\x7fELF":
        return False, 0, "Not an ELF file"
    ei_class = data[4]
    ei_data = data[5]
    if ei_class != 2:
        return False, 0, f"Expected ELF64 (class=2), got class={ei_class}"
    endian = "<" if ei_data == 1 else ">"

    e_phoff = struct.unpack_from(f"{endian}Q", data, 32)[0]
    e_phentsize, e_phnum = struct.unpack_from(f"{endian}HH", data, 54)
    if e_phnum == 0 or e_phentsize < 56:
        return False, 0, "Missing ELF64 program headers"

    min_align = None
    load_count = 0
    for i in range(e_phnum):
        off = e_phoff + i * e_phentsize
        p_type, _p_flags, p_offset, p_vaddr, _p_paddr, _p_filesz, _p_memsz, p_align = struct.unpack_from(
            f"{endian}IIQQQQQQ", data, off
        )
        if p_type != PT_LOAD:
            continue
        load_count += 1
        min_align = p_align if min_align is None else min(min_align, p_align)
        if p_align < PAGE_16K or (p_align % PAGE_16K) != 0:
            return False, p_align, f"PT_LOAD p_align={p_align} (< 16384)"
        if (p_offset % PAGE_16K) != (p_vaddr % PAGE_16K):
            return False, p_align, f"PT_LOAD offset/vaddr mod 16KB mismatch ({p_offset:#x} vs {p_vaddr:#x})"

    if load_count == 0 or min_align is None:
        return False, 0, "No PT_LOAD segments found"
    return True, min_align, f"OK ({load_count} PT_LOAD, min p_align={min_align})"


def zip_data_offset(apk_bytes: bytes, info: zipfile.ZipInfo) -> int:
    lh = info.header_offset
    if apk_bytes[lh : lh + 4] != b"PK\x03\x04":
        raise ValueError(f"Invalid local ZIP header for {info.filename}")
    fname_len, extra_len = struct.unpack_from("<HH", apk_bytes, lh + 26)
    return lh + 30 + fname_len + extra_len


def main() -> int:
    if len(sys.argv) != 2:
        print("Usage: python verify_android_16kb.py <path-to-apk>", file=sys.stderr)
        return 2

    apk_path = Path(sys.argv[1])
    if not apk_path.exists():
        print(f"ERROR: APK not found: {apk_path}", file=sys.stderr)
        return 1

    apk_bytes = apk_path.read_bytes()
    failures: list[str] = []
    found_so: set[str] = set()

    with zipfile.ZipFile(apk_path, "r") as zf:
        so_infos = [i for i in zf.infolist() if i.filename.startswith("lib/") and i.filename.endswith(".so")]
        print(f"Auditing {len(so_infos)} native .so entries inside {apk_path.name}:")
        for info in sorted(so_infos, key=lambda x: x.filename):
            found_so.add(info.filename)
            parts = info.filename.split("/")
            abi = parts[1] if len(parts) >= 3 else "unknown"
            if abi not in ALLOWED_ABIS:
                failures.append(f"Unexpected ABI directory in APK: {info.filename}")

            raw = zf.read(info)
            elf_ok, min_align, elf_msg = check_elf64_16kb(raw)
            uncompressed = info.compress_type == zipfile.ZIP_STORED
            data_off = zip_data_offset(apk_bytes, info)
            zip_aligned = (data_off % PAGE_16K) == 0

            size_kb = len(raw) / 1024.0
            status = "PASS" if (elf_ok and uncompressed and zip_aligned) else "FAIL"
            print(
                f"  [{status}] {info.filename:<48} {size_kb:7.1f} KB | "
                f"ELF={elf_msg} | stored={uncompressed} | zip_off%16K={data_off % PAGE_16K}"
            )
            if not elf_ok:
                failures.append(f"{info.filename}: ELF check failed ({elf_msg})")
            if not uncompressed:
                failures.append(f"{info.filename}: compressed in APK (compress_type={info.compress_type})")
            if not zip_aligned:
                failures.append(f"{info.filename}: APK data offset {data_off:#x} not 16 KB aligned")

    missing = sorted(REQUIRED_LIBS - found_so)
    for m in missing:
        failures.append(f"Missing required Rust library inside APK: {m}")

    if failures:
        print("\n16 KB VERIFICATION FAILED:", file=sys.stderr)
        for f in failures:
            print(f"  - {f}", file=sys.stderr)
        return 1

    print("\n16 KB VERIFICATION PASSED: all 64-bit native .so libraries (including arm64-v8a & x86_64 Rust UniFFI) are ELF + ZIP 16 KB aligned.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
