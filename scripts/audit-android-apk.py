#!/usr/bin/env python3
"""Fail the Android build when a native library's dependencies are not packaged.

libfoss_rdp_ffi.so compiles Cisco OpenH264's C++ sources through cc against
the NDK's shared C++ runtime. libc++_shared.so is not a system library on any
supported Android API, so it must ship beside the bridge inside the APK; a gap
otherwise surfaces only as a dlopen failure on the device.

This audit enforces the invariant where it is visible: every non-system
DT_NEEDED entry of every packaged lib/*.so must be packaged in the same APK,
and the Rust bridge must exist for each required ABI. Additions to the system
library allowlist are deliberate, reviewed code changes.

Self-test: `scripts/audit-android-apk.py --self-test`
"""
import argparse
from pathlib import Path
import posixpath
import io
import struct
import zipfile
import sys

SHT_DYNAMIC = 6
DT_NULL = 0
DT_NEEDED = 1

# Public NDK stable system libraries (bionic); these never need packaging.
# From the NDK "Public libraries" list (r19+ unified sysroot, API 24+).
SYSTEM_LIBRARIES = {
    "libaaudio.so",
    "libamidi.so",
    "libandroid.so",
    "libbinder_ndk.so",
    "libcamera2ndk.so",
    "libc.so",
    "libdl.so",
    "libdl_android.so",
    "libEGL.so",
    "libGLESv1_CM.so",
    "libGLESv2.so",
    "libGLESv3.so",
    "libjnigraphics.so",
    "liblog.so",
    "libmediandk.so",
    "libm.so",
    "libnativewindow.so",
    "libneuralnetworks.so",
    "libOpenMAXAL.so",
    "libOpenSLES.so",
    "libstdc++.so",
    "libvulkan.so",
    "libz.so",
}

ELF64_HEADERS = "<IIQQQQIIQQ"  # sh_name, sh_type, sh_flags, sh_addr, sh_offset, sh_size, sh_link, sh_info, sh_addralign, sh_entsize
DYNAMIC_ENTRY = "<qQ"  # d_tag, d_un


def _read_sections(data):
    if len(data) < 64 or data[:4] != b"\x7fELF":
        raise ValueError("not an ELF image")
    if data[4] != 2:
        raise ValueError("only 64-bit ELF images are audited")
    if data[5] != 1:
        raise ValueError("only little-endian ELF images are audited")
    (_e_type, _e_machine, _e_version, _e_entry, _e_phoff, e_shoff, _e_flags,
     _e_ehsize, _e_phentsize, _e_phnum, e_shentsize, e_shnum, _e_shstrndx) = struct.unpack_from("<HHIQQQIHHHHHH", data, 16)
    if e_shentsize != 64:
        raise ValueError(f"unexpected section header size {e_shentsize}")
    sections = []
    for index in range(e_shnum):
        base = e_shoff + index * e_shentsize
        if base + 64 > len(data):
            raise ValueError("section headers extend past the image")
        (sh_name, sh_type, _sh_flags, _sh_addr, sh_offset, sh_size, sh_link,
         sh_info, _sh_addralign, _sh_entsize) = struct.unpack_from(ELF64_HEADERS, data, base)
        sections.append({
            "name_offset": sh_name, "type": sh_type, "offset": sh_offset,
            "size": sh_size, "link": sh_link, "info": sh_info, "index": index,
        })
    return sections


def _cstring(data, offset):
    if offset > len(data):
        raise ValueError("string offset past the image")
    end = data.find(b"\x00", offset)
    if end < 0:
        raise ValueError("unterminated string")
    return data[offset:end].decode("utf-8", errors="replace")


def needed_libraries(elf):
    """DT_NEEDED library names of an ELF64 image, in declared order."""
    sections = _read_sections(elf)
    dynamic_sections = [s for s in sections if s["type"] == SHT_DYNAMIC]
    if not dynamic_sections:
        raise ValueError("no dynamic section (not a shared library?)")
    needed = []
    for dyn in dynamic_sections:
        dynamic = _slice(elf, dyn)
        try:
            strtab = _slice(elf, sections[dyn["link"]])
        except IndexError:
            raise ValueError("dynamic section links to no string table")
        for base in range(0, len(dynamic) - 15, 16):
            d_tag, d_un = struct.unpack_from(DYNAMIC_ENTRY, dynamic, base)
            if d_tag == DT_NULL:
                break
            if d_tag != DT_NEEDED:
                continue
            needed.append(_cstring(strtab, d_un))
    return needed


def _slice(data, section):
    if section["offset"] + section["size"] > len(data):
        raise ValueError("section extends past the image")
    return data[section["offset"]:section["offset"] + section["size"]]


def audit_zip(apk_zip, required_abis):
    """Return a list of problems; an empty list means the APK is consistent."""
    problems = []
    names = set(apk_zip.namelist())
    native_entries = sorted(name for name in names if name.startswith("lib/") and name.endswith(".so"))
    packaged = {posixpath.basename(name) for name in native_entries}
    parsed = 0  # native libraries whose dependencies were checked
    for entry in native_entries:
        try:
            needed = needed_libraries(apk_zip.read(entry))
        except ValueError as error:
            problems.append(f"{entry}: unreadable native image: {error}")
            continue
        parsed += 1
        for library in needed:
            if library not in packaged and library not in SYSTEM_LIBRARIES:
                problems.append(
                    f"{entry}: needs {library}, which is neither packaged in the APK nor an Android system library")
    for abi in required_abis:
        bridge = f"lib/{abi}/libfoss_rdp_ffi.so"
        if bridge not in names:
            problems.append(f"missing {bridge} (Rust bridge not packaged for {abi})")
        elif bridge not in native_entries:
            problems.append(f"{bridge} is not a recognized native library")
    print(f"ANDROID_APK_AUDIT: native images parsed: {parsed}, packaged: "
          f"{', '.join(sorted(packaged)) or 'none'}", flush=True)
    return problems


def _elf64_with_needed(needed):
    strtab = b"\x00"
    offsets = {}
    for name in needed:
        offsets[name] = len(strtab)
        strtab += name.encode() + b"\x00"
    dynamic = b"".join(
        struct.pack(DYNAMIC_ENTRY, DT_NEEDED, offsets[name]) for name in needed
    ) + struct.pack(DYNAMIC_ENTRY, DT_NULL, 0)
    shoff = 64 + len(strtab) + len(dynamic)
    ident = b"\x7fELF" + bytes((2, 1, 1, 0)) + bytes(8)
    header = ident + struct.pack("<HHIQQQIHHHHHH", 3, 183, 1, 0, 0, shoff, 0,
                                 64, 0, 0, 64, 3, 0)
    def section(sh_type, offset, size, link, entsize, align):
        return struct.pack(ELF64_HEADERS, 0, sh_type, 0, 0, offset, size,
                           link, 0, align, entsize)
    headers = b''.join((
        bytes(64),  # SHT_NULL
        section(3, 64, len(strtab), 0, 0, 1),  # .dynstr
        section(SHT_DYNAMIC, 64 + len(strtab), len(dynamic), 1, 16, 8),
    ))
    return header + strtab + dynamic + headers


def _zip_bytes(entries):
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as apk:
        for name, data in entries.items():
            apk.writestr(name, data)
    return buffer.getvalue()


def self_test():
    bridge = "lib/arm64-v8a/libfoss_rdp_ffi.so"
    ok_elf = _elf64_with_needed(["libc.so", "libc++_shared.so"])
    cases = [
        ("runtime packaged", {bridge: ok_elf, "lib/arm64-v8a/libc++_shared.so": ok_elf}, [], ["arm64-v8a"]),
        ("runtime missing", {bridge: ok_elf}, ["libc++_shared.so"], ["arm64-v8a"]),
        ("unknown dependency", {bridge: _elf64_with_needed(["libmissing.so"])},
         ["libmissing.so"], ["arm64-v8a"]),
        ("bridge ABI missing", {bridge: ok_elf, "lib/arm64-v8a/libc++_shared.so": ok_elf},
         ["lib/x86_64/libfoss_rdp_ffi.so"], ["arm64-v8a", "x86_64"]),
        ("not an ELF", {bridge: b"<plain text>"}, ["not an ELF image"], ["arm64-v8a"]),
    ]
    for label, entries, expected_fragments, required in cases:
        problems = audit_zip(zipfile.ZipFile(io.BytesIO(_zip_bytes(entries))), required)
        for fragment in expected_fragments:
            if not any(fragment in problem for problem in problems):
                print(f"ANDROID_APK_AUDIT: SELF-TEST FAIL ({label}): expected a problem containing "
                      f"{fragment!r}, got {problems}", flush=True)
                return 1
        print(f"ANDROID_APK_AUDIT: SELF-TEST OK ({label})", flush=True)
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--apk", type=Path,
        default=Path("flutter/build/app/outputs/flutter-apk/app-release.apk"))
    parser.add_argument(
        "--required-abis", default="arm64-v8a,x86_64",
        help="comma-separated ABI directories that must contain the Rust bridge")
    parser.add_argument("--self-test", action="store_true", help="run the offline synthetic battery")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    required_abis = [abi.strip() for abi in args.required_abis.split(",") if abi.strip()]
    try:
        with zipfile.ZipFile(args.apk) as apk_zip:
            problems = audit_zip(apk_zip, required_abis)
    except (OSError, zipfile.BadZipFile) as error:
        print(f"ANDROID_APK_AUDIT: FAIL: cannot read APK {args.apk}: {error}", flush=True)
        return 1
    if problems:
        for problem in problems:
            print(f"ANDROID_APK_AUDIT: FAIL: {problem}", flush=True)
        return 1
    print(f"ANDROID_APK_AUDIT: OK: every native dependency is packaged or a "
          f"system library; bridge present for {args.required_abis}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
