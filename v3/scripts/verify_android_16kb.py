from __future__ import annotations

import argparse
from pathlib import Path
import struct
import sys
import zipfile

PAGE_SIZE = 16384
SUPPORTED_64BIT_ABIS = ("arm64-v8a", "x86_64")
ELF_MAGIC = b"\x7fELF"
PT_LOAD = 1


def infer_expected_abis(apk_path: Path, explicit_abi: str | None) -> tuple[str, ...]:
    if explicit_abi:
        return (explicit_abi,)
    name = apk_path.name.lower()
    for abi in SUPPORTED_64BIT_ABIS:
        if f"-{abi}-" in name or name.endswith(f"-{abi}.apk"):
            return (abi,)
    return SUPPORTED_64BIT_ABIS


def verify_elf64_16kb(so_bytes: bytes) -> tuple[bool, str]:
    if len(so_bytes) < 64 or so_bytes[:4] != ELF_MAGIC:
        return False, "not an ELF binary"
    ei_class = so_bytes[4]
    ei_data = so_bytes[5]
    if ei_class != 2:
        return False, f"expected 64-bit ELF (class=2), got class={ei_class}"
    endian = "<" if ei_data == 1 else ">"
    e_phoff = struct.unpack_from(f"{endian}Q", so_bytes, 32)[0]
    e_phentsize, e_phnum = struct.unpack_from(f"{endian}HH", so_bytes, 54)
    if e_phnum == 0 or e_phentsize < 56:
        return False, f"invalid program header table (phnum={e_phnum}, phentsize={e_phentsize})"

    pt_load_count = 0
    min_align: int | None = None
    for i in range(e_phnum):
        off = e_phoff + i * e_phentsize
        if off + 56 > len(so_bytes):
            return False, f"truncated program header {i}"
        p_type = struct.unpack_from(f"{endian}I", so_bytes, off)[0]
        if p_type != PT_LOAD:
            continue
        p_align = struct.unpack_from(f"{endian}Q", so_bytes, off + 48)[0]
        pt_load_count += 1
        min_align = p_align if min_align is None else min(min_align, p_align)
        if p_align < PAGE_SIZE or (p_align % PAGE_SIZE) != 0:
            return False, f"PT_LOAD #{pt_load_count} p_align={p_align} (< 16384 or non-multiple)"

    if pt_load_count == 0 or min_align is None:
        return False, "zero PT_LOAD segments"
    return True, f"OK ({pt_load_count} PT_LOAD, min p_align={min_align})"


def zip_entry_data_offset(apk_file, info: zipfile.ZipInfo) -> int:
    apk_file.seek(info.header_offset)
    lfh = apk_file.read(30)
    if len(lfh) != 30 or lfh[:4] != b"PK\x03\x04":
        raise ValueError(f"Invalid ZIP local file header at offset {info.header_offset} for {info.filename}")
    fname_len, extra_len = struct.unpack("<HH", lfh[26:30])
    return info.header_offset + 30 + fname_len + extra_len


def audit_apk(apk_path: Path, explicit_abi: str | None = None) -> int:
    if not apk_path.is_file():
        print(f"16 KB VERIFICATION FAILED:\n- APK not found: {apk_path}", file=sys.stderr)
        return 1

    expected_abis = infer_expected_abis(apk_path, explicit_abi)
    failures: list[str] = []
    report_lines: list[str] = []

    with apk_path.open("rb") as raw_f, zipfile.ZipFile(raw_f, "r") as zf:
        so_infos = sorted(
            (i for i in zf.infolist() if i.filename.startswith("lib/") and i.filename.endswith(".so")),
            key=lambda i: i.filename,
        )
        if not so_infos:
            failures.append("APK contains zero native .so libraries under lib/")

        present_names = {i.filename for i in so_infos}
        for abi in expected_abis:
            for req_lib in ("libflapguard_mobile.so", "libonnxruntime.so"):
                req_path = f"lib/{abi}/{req_lib}"
                if req_path not in present_names:
                    failures.append(f"Missing required native library inside APK: {req_path}")

        for info in so_infos:
            parts = info.filename.split("/")
            abi = parts[1] if len(parts) >= 3 else "unknown"
            if abi not in expected_abis:
                failures.append(
                    f"Unexpected ABI '{abi}' in {info.filename} (expected only {list(expected_abis)})"
                )

            stored = info.compress_type == zipfile.ZIP_STORED
            data_off = zip_entry_data_offset(raw_f, info)
            off_mod = data_off % PAGE_SIZE
            elf_ok, elf_msg = verify_elf64_16kb(zf.read(info))

            ok = stored and (off_mod == 0) and elf_ok and (abi in expected_abis)
            tag = "PASS" if ok else "FAIL"
            size_kb = info.file_size / 1024.0
            report_lines.append(
                f"  [{tag}] {info.filename:<48} {size_kb:7.1f} KB | ELF={elf_msg} | stored={stored} | zip_off%16K={off_mod}"
            )
            if not stored:
                failures.append(f"{info.filename}: compressed (must be ZIP_STORED for direct 16 KB mmap)")
            if off_mod != 0:
                failures.append(f"{info.filename}: ZIP data offset {data_off} not 16 KB aligned (mod={off_mod})")
            if not elf_ok:
                failures.append(f"{info.filename}: ELF 16 KB check failed ({elf_msg})")

    print(
        f"Auditing {len(so_infos)} native .so entries inside {apk_path.name} "
        f"(expected ABIs={list(expected_abis)}):"
    )
    for line in report_lines:
        print(line)

    if failures:
        print("\n16 KB VERIFICATION FAILED:", file=sys.stderr)
        for err in failures:
            print(f"- {err}", file=sys.stderr)
        return 1

    print(
        f"\n16 KB VERIFICATION PASSED: all {len(so_infos)} native .so libraries for "
        f"{list(expected_abis)} are ELF + ZIP 16 KB aligned."
    )
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Verify Android APK 16 KB ELF + ZIP page alignment.")
    parser.add_argument("apk", type=Path, help="Path to Android APK")
    parser.add_argument(
        "--abi",
        choices=SUPPORTED_64BIT_ABIS,
        default=None,
        help="Expected single ABI for split APKs (auto-detected from filename if omitted)",
    )
    args = parser.parse_args()
    return audit_apk(args.apk, args.abi)


if __name__ == "__main__":
    raise SystemExit(main())
