#!/usr/bin/env bash
set -euo pipefail
output="$(cd "${1:?output directory}" && pwd)"
# Keep the host bridge's runtime socket directory stable from Darling startup.
export XDG_RUNTIME_DIR="$(mktemp -d /tmp/foss-darwin-runtime.XXXXXX)"
chmod 700 "$XDG_RUNTIME_DIR"
# Genuine upstream compositor fallback: Vulkan/Metal render -> OpenGL layer
# composition, rather than a direct native-window swapchain under Xvfb.
# This preference only exists inside the disposable compatibility runtime.
darling shell defaults write org.darlinghq.QuartzCore CAMetalLayerForceOpenGL -bool YES
darling shell defaults read org.darlinghq.QuartzCore CAMetalLayerForceOpenGL > "$output/compositor-mode.txt"
timeout --kill-after=10 120 darling shell "/Volumes/SystemRoot$output/mps-resize-probe" > "$output/metal-positive-control.log" 2>&1 || {
  cat "$output/metal-positive-control.log"
  exit 1
}
cat "$output/metal-positive-control.log"
grep -Fx MPS_BILINEAR_REAL_PIXELS_48_CASES_SHARED_PRIVATE_OK_5_NEGATIVES_OK "$output/metal-positive-control.log"
python3 - "$output" <<'PY'
import json, pathlib, re, subprocess, sys
out=pathlib.Path(sys.argv[1])
root=pathlib.Path.cwd()
executables=[]
# No grant/prompt is issued by this isolated guest. Require the actual native
# CoreGraphics permission test to exercise its denied path.
import os
os.environ['FOSS_RDP_TEST_CAPTURE_DENIED']='1'
for relative in json.loads((out/'darwin-test-executables.json').read_text()):
    path=(root/relative).resolve()
    if root/'target/x86_64-apple-darwin' not in path.parents:
        raise RuntimeError('unexpected test executable path')
    executables.append(path)
assert len(set(executables)) >= 2, 'require actual CLI and shared session library suites'
suites=[]
for index,exe in enumerate(sorted(set(executables))):
    result=subprocess.run(['darling','shell','/Volumes/SystemRoot'+str(exe),'--test-threads=1','--show-output'],capture_output=True,text=True,timeout=150)
    text=result.stdout+result.stderr
    (out/f'darwin-suite-{index}.log').write_text(text)
    print(text,flush=True)
    counts=re.search(r'test result: ok\. ([1-9][0-9]*) passed; (0) failed; ([0-9]+) ignored;',text)
    if result.returncode!=0 or not counts:
        print('::error::Actual Darwin suite '+str(exe)+': '+text[-2500:].replace('%','%25').replace('\n','%0A').replace('\r','%0D'),flush=True)
    assert result.returncode==0 and counts, 'actual Darwin test suite did not pass'
    if exe.name.startswith('foss_rdp_core-'):
        for marker in ('CG_CAPTURE_NATIVE_DENIAL_CHECKED', 'INPUT_NATIVE_DENIAL_CHECKED', 'SCK_NATIVE_DENIAL_CHECKED', 'CG_EVENT_OBJECT_FIXTURES_CHECKED_NO_POSTING'):
            assert marker in text, 'missing native branch/fixture: ' + marker
        for name in ('unapproved_capture_fails_closed_before_display_enumeration',
                     'native_rgba_source_converts_to_bgra_without_swapping_rows',
                     'native_bitmap_conversion_preserves_rows_colors_and_odd_stride'):
            assert re.search(r'test .*' + name + r' \.\.\. ok', text), 'missing native capture test: ' + name
    suites.append({'executable':str(exe.relative_to(root)), 'passed':int(counts[1]), 'failed':int(counts[2]), 'ignored':int(counts[3])})
(out/'darwin-suite-summary.json').write_text(json.dumps({'execution_target':'x86_64-apple-darwin','host':'linux-x86_64','apple_hardware':False,'suites':suites},indent=2)+'\n')
for name in ('foss-rdp-client','foss-rdp-server'):
    exe='/Volumes/SystemRoot'+str(root/'target/x86_64-apple-darwin/release'/name)
    for option in ('--help','--version'):
        result=subprocess.run(['darling','shell',exe,option],capture_output=True,text=True,timeout=30)
        assert result.returncode==0 and name in result.stdout,(name,option,result.stdout,result.stderr)
print('::notice::Actual x86_64 Darwin CLI/shared-session suites and both native entrypoints passed under Darling; not ARM64 execution. '+json.dumps(suites),flush=True)
PY
python3 -u scripts/apple/test-darwin-cli.py "$output"
python3 -u scripts/apple/probe-appkit-presentation.py "$output"
export FOSS_RDP_METAL_DIAGNOSTICS=1
export FOSS_RDP_TEST_VIEWER_DISPLAY="$DISPLAY"
export FOSS_RDP_TEST_FRONTENDS=rust
export FOSS_RDP_TEST_RUST_COMMAND="[\"darling\",\"shell\",\"/Volumes/SystemRoot$PWD/target/x86_64-apple-darwin/release/foss-rdp-client\"]"
python3 -u scripts/test-client-reconnect.py
python3 -u scripts/test-client-reconnect.py --retain

python3 -u scripts/apple/test-darwin-server.py "$output"
