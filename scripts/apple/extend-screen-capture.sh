#!/usr/bin/env bash
# Enable real optional Darling capture code in a disposable x86_64 runtime.
# The pinned distribution disables ENABLE_PIPEWIRE; no capture frames/consent
# are fabricated here. Never ship these compatibility libraries in releases.
set -euo pipefail
output="$(cd "${1:?output directory}" && pwd)"
source_dir="$output/capture-source"
mkdir -p "$source_dir/include"
python3 - "$source_dir" <<'PY'
import base64, json, pathlib, subprocess, sys
root=pathlib.Path(sys.argv[1])
revision='3604bedb0c0263a9bff3bb1caccf4c0dda487f05'
def get(path):
    return json.loads(subprocess.check_output(['gh','api',f'repos/darlinghq/darling/contents/{path}?ref={revision}']))
def save(path, destination):
    data=get(path)
    destination.write_bytes(base64.b64decode(data['content']))
for directory in ('src/libpipewire/include','src/libdarlingdbus/include'):
    for row in get(directory):
        if row['type']=='file' and row['name'].endswith('.h'):
            save(row['path'],root/'include'/row['name'])
for name in ('camera_portal','portal_common','screencast_portal','screen_capture_backend','pipe_client','pipe_audio_info','pipe_volume'):
    save(f'src/libpipewire/{name}.c',root/(name+'.c'))
save('src/libpipewire/portal_common.h',root/'include/portal_common.h')
save('src/libdarlingdbus/darling_dbus.c',root/'darling_dbus.c')
save('src/startup/mldr/elfcalls/elfcalls.h',root/'include/elfcalls.h')
# The real xdpw SHM producer omits readable flags: current PipeWire then maps
# its MemFd with PROT_NONE. Validate the FD/range before read-only repair.
path=root/'pipe_client.c'
text=path.read_text()
needle='\t\tout->planes[i] = (uint8_t *) plane->data + offset;'
assert text.count(needle)==1
text=text.replace(needle, '\t\tif (stream->config.capture && plane->type == SPA_DATA_MemFd\n\t\t\t&& !(plane->flags & SPA_DATA_FLAG_READABLE)\n\t\t\t&& foss_capture_readable_memfd(plane->data, plane->maxsize, plane->fd, plane->mapoffset))\n\t\t\tcontinue;\n'+needle)
text='extern int foss_capture_readable_memfd(void *, unsigned int, long, unsigned int);\n'+text
# Use the authorized portal core, not new_simple's unrelated default core.
old='\tstream->stream = pw_stream_new_simple(pw_thread_loop_get_loop(stream->loop),\n\t\tname, props, &stream_events, stream);'
assert text.count(old)==1
text=text.replace('\tstruct pw_stream* stream;','\tstruct pw_stream* stream;\n\tstruct spa_hook listener;')
text=text.replace(old, '\tstream->stream = pw_stream_new(stream->core, name, props);\n\tif (stream->stream)\n\t\tpw_stream_add_listener(stream->stream, &stream->listener, &stream_events, stream);')
path.write_text(text)
# dup() is not a fresh PipeWire connection: disconnecting one snapshot consumes
# that socket. Request another remote FD on the SAME already-authorized session.
path=root/'screencast_portal.c'
with path.open('a') as file:
    file.write('\nint foss_capture_fresh_remote(const struct darling_screencast_session *session) {\n\tint fd = -1;\n\tif (!session || open_remote(&session->api, session->connection, session->handle, &fd) != DARLING_SCREENCAST_OK) return -1;\n\treturn fd;\n}\n')
path=root/'screen_capture_backend.c'
text=path.read_text()
old='fd = dup(darling_screencast_session_fd(portal_sessions[show_cursor ? 1 : 0].session));'
assert text.count(old)==1
text=text.replace(old, 'fd = foss_capture_fresh_remote(portal_sessions[show_cursor ? 1 : 0].session);')
text='struct darling_screencast_session;\nextern int foss_capture_fresh_remote(const struct darling_screencast_session *);\n'+text
path.write_text(text)
(root/'revision.txt').write_text(revision+'\n')
PY
cp "$source_dir/revision.txt" "$output/capture-runtime-source.txt"
# Host code uses the upstream real portal/PipeWire client and host DBus fallback.
cc -shared -fPIC -g -O1 -D_GNU_SOURCE -I "$source_dir/include" \
  "$source_dir/"*.c scripts/apple/screen-capture-host.c scripts/apple/capture-readable-memfd.c \
  $(pkg-config --cflags --libs libpipewire-0.3 dbus-1) -ldl -lpthread -lm \
  -Wl,-soname,"$output/libcapture-host.so" -Wl,-z,defs -o "$output/libcapture-host.so"
cc scripts/apple/capture-host-probe.c "$output/libcapture-host.so" -o "$output/capture-host-probe"
sysroot=/usr/libexec/darling
sdk="$output/sdk/MacOSX11.3.sdk"
llvm_bin="${LLVM_BIN:?}"
"$llvm_bin/clang" -target x86_64-apple-macos10.15 -isysroot "$sdk" -I "$source_dir/include" \
  -DCAPTURE_HOST_LIBRARY=\""$output/libcapture-host.so"\" \
  -c scripts/apple/capture-native-bridge.c -o "$source_dir/capture-bridge.o"
install_name=/System/Library/Frameworks/CoreGraphics.framework/Versions/A/CoreGraphics
original="$sysroot$install_name"
backend="$(dirname "$original")/CGOriginalBk"
test ! -e "$backend"
sha256sum "$original" > "$output/capture-original.sha256"
cp --preserve=mode "$original" "$backend"
python3 scripts/apple/rename-macho-id.py "$backend" "$install_name" "${install_name%/CoreGraphics}/CGOriginalBk"
"$llvm_bin/clang" -target x86_64-apple-macos10.15 -isysroot "$sdk" -Wall -Wextra -Werror \
  -c scripts/apple/coregraphics-capture.m -o "$source_dir/capture.o"
"$llvm_bin/ld64.lld" -w -dylib -arch x86_64 -platform_version macos 10.15 11.3 \
  -syslibroot "$sysroot" -F "$sysroot/System/Library/Frameworks" \
  -install_name "$install_name" -compatibility_version 64.0.0 -current_version 1070.22.0 \
  -reexport_library "$backend" -framework CoreFoundation -lSystem \
  "$source_dir/capture-bridge.o" "$source_dir/capture.o" -o "$source_dir/CoreGraphics.extended"
install -m755 "$source_dir/CoreGraphics.extended" "$original"
sha256sum "$original" "$backend" "$output/libcapture-host.so" > "$output/capture-runtime.sha256"
"$llvm_bin/llvm-objdump" --macho --dylibs-used "$original" > "$output/capture-runtime-dependencies.txt"
