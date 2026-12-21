#!/usr/bin/env bash
# Copy the MSVC runtime DLLs that the Windows binaries import into the archive
# staging directory.
#
# The x86_64-pc-windows-msvc target links the C runtime dynamically and the
# vendored OpenH264 is C++ built with /MD, so the executables import
# vcruntime140.dll and msvcp140.dll. Those are redistributable files, not
# Windows components, so an archive without them fails on a clean machine with
# "VCRUNTIME140.dll was not found" while passing every smoke test on a runner
# that has Visual Studio installed.
#
# Usage: scripts/bundle-windows-msvc-runtime.sh [--pkg DIR] [--scan DIR]
#                                               [--system32 DIR] [--list FILE]
#                                               [--dumpbin PATH]
#
# Without --scan the two Rust release executables in --pkg are inspected. With
# --scan every .exe and .dll in that directory is inspected instead, which is
# how the Flutter bundle (runner exe, engine DLL, FFI DLL) is handled.
#
# The dependency list comes from the toolchain's own dumpbin rather than a
# hand-maintained allowlist, so a newly pulled-in runtime cannot be forgotten.
set -euo pipefail
shopt -s nullglob

pkg=pkg
scan=
system32=/c/Windows/System32
list=
dumpbin=

while [ "$#" -gt 0 ]; do
    case "$1" in
        --pkg) pkg="$2"; shift 2 ;;
        --scan) scan="$2"; shift 2 ;;
        --system32) system32="$2"; shift 2 ;;
        --list) list="$2"; shift 2 ;;
        --dumpbin) dumpbin="$2"; shift 2 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

fail() {
    echo "::error::$*" >&2
    exit 1
}

# Runtime files the VC++ redistributable installs. These must travel with the
# binaries because no Windows installation provides them.
is_redistributable() {
    case "$1" in
        vcruntime*|msvcp*|concrt*|vcomp*|msvcr[0-9]*) return 0 ;;
    esac
    return 1
}

find_dumpbin() {
    if [ -n "$dumpbin" ]; then
        echo "$dumpbin"
        return 0
    fi
    shopt -s nullglob
    local candidates=(
        "/c/Program Files/Microsoft Visual Studio"/*/*/VC/Tools/MSVC/*/bin/Hostx64/x64/dumpbin.exe
        "/c/Program Files (x86)/Microsoft Visual Studio"/*/*/VC/Tools/MSVC/*/bin/Hostx64/x64/dumpbin.exe
    )
    [ "${#candidates[@]}" -gt 0 ] || return 1
    echo "${candidates[0]}"
}

dumpbin_bin="$(find_dumpbin)" || fail "dumpbin.exe not found; the import tables cannot be read"
echo "import tables read with $dumpbin_bin"

if [ -z "$list" ]; then
    list="$(mktemp)"
fi
: > "$list"

record() {
    grep -qxF "$1" "$list" || echo "$1" >> "$list"
}

if [ -n "$scan" ]; then
    targets=("$scan"/*.exe "$scan"/*.dll)
else
    targets=("$pkg/foss-rdp-server.exe" "$pkg/foss-rdp-client.exe")
fi
[ "${#targets[@]}" -gt 0 ] || fail "no PE files to inspect in ${scan:-$pkg}"

for exe in "${targets[@]}"; do
    [ -f "$exe" ] || fail "$exe is missing"
    output="$("$dumpbin_bin" //nologo //dependents "$exe")" || fail "dumpbin failed on $exe"
    # Only the block under "Image has the following dependencies:" is the
    # import list; the header line names the file being inspected and would
    # otherwise make a DLL its own dependency.
    deps="$(printf '%s\n' "$output" | awk '
        /Image has the following dependencies:/ { grab = 1; next }
        /^[[:space:]]*Summary[[:space:]]*$/ { grab = 0 }
        grab
    ' | tr -d '\r' | grep -oiE '[A-Za-z0-9_.+-]+\.dll' | tr 'A-Z' 'a-z' | sort -u || true)"
    [ -n "$deps" ] || fail "no imports were read from $exe; the check did not run"
    echo "$exe imports:"
    for dep in $deps; do
        case "$dep" in
            # API sets are resolved by the OS loader from the system directory.
            api-ms-win-*|ext-ms-*) echo "  $dep (api set)"; continue ;;
        esac
        if [ -f "$pkg/$dep" ]; then
            echo "  $dep (already staged)"
            record "$dep"
            continue
        fi
        if is_redistributable "$dep"; then
            [ -f "$system32/$dep" ] || fail "$exe imports $dep, which is not present in $system32"
            cp "$system32/$dep" "$pkg/$dep"
            echo "  $dep (bundled)"
            record "$dep"
            continue
        fi
        # Anything else has to come from Windows itself; a dependency that is
        # not in the system directory would have to be shipped explicitly.
        [ -f "$system32/$dep" ] || fail "$exe imports $dep, which is neither part of Windows nor bundled with the archive"
        echo "  $dep (windows component)"
    done
done

echo "runtime DLLs added to the archive:"
if [ -s "$list" ]; then
    sed 's/^/  /' "$list"
else
    echo "  none"
fi
