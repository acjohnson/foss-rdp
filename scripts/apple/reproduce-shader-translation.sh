#!/usr/bin/env bash
# Independently reproduce the real bundled Flutter AIR failure on native Linux,
# with pinned upstream source and diagnostic-only instrumentation. No shader fix
# or replacement is installed into the Darling guest by this script.
set -euo pipefail
output="${1:?output directory}"
binary="${2:?actual Flutter framework binary}"
output="$(cd "$output" && pwd)"
source_rev=a0c2ea82f35c63a0804954a012221f12da85f1ee
work="$(mktemp -d /tmp/foss-shader-repro.XXXXXX)"
trap 'rm -rf "$work"' EXIT
curl --fail --location --retry 2 --max-time 120 \
  "https://codeload.github.com/darlinghq/indium/tar.gz/$source_rev" -o "$work/source.tar.gz"
sha256sum "$work/source.tar.gz" > "$output/shader-repro-source.sha256"
mkdir "$work/source"
tar -xzf "$work/source.tar.gz" -C "$work/source" --strip-components=1
printf '%s\n' "$source_rev" > "$output/shader-repro-source-revision.txt"
# Only enrich diagnostics; preserve all rejection/translation behavior. The
# value name tells us whether kind 0 denotes an unbound function argument.
python3 - "$work/source/src/iridium/air.cpp" <<'PY'
from pathlib import Path
import sys
p = Path(sys.argv[1])
s = p.read_text()
old = '"unsupported LLVM value kind " + std::to_string((int)kind)'
new = ('"unsupported LLVM value kind " + std::to_string((int)kind) + '
       '" name=" + [&]() { size_t n = 0; auto p = DynamicLLVM::LLVMGetValueName2(llvmValue, &n); '
       'return p ? std::string(p, n) : std::string(); }()')
if s.count(old) != 2:
    raise SystemExit('Pinned diagnostic source changed')
p.write_text(s.replace(old, new))
PY
cmake -S "$work/source" -B "$work/build" -DCMAKE_BUILD_TYPE=Debug -DENABLE_TESTS=OFF \
  > "$output/shader-repro-build.log" 2>&1
cmake --build "$work/build" --target mtl2spv --parallel 2 >> "$output/shader-repro-build.log" 2>&1 || {
  tail -60 "$output/shader-repro-build.log"; exit 1;
}
llvm-config --version > "$output/shader-repro-llvm.txt"
python3 scripts/apple/extract-metallibs.py "$binary" "$work/libraries" "$output/shader-libraries.json"
python3 - "$work" "$output" <<'PY'
import json
from pathlib import Path
import subprocess
import sys
work, output = map(Path, sys.argv[1:])
results = []
for record in json.loads((output / 'shader-libraries.json').read_text()):
    name = record['file']
    try:
        result = subprocess.run([str(work / 'build/mtl2spv'), str(work / 'libraries' / name),
                                 str(work / (name + '.spv'))],
                                capture_output=True, text=True, errors='replace', timeout=30)
        code, log = result.returncode, result.stdout + result.stderr
    except subprocess.TimeoutExpired:
        code, log = 124, 'Native translator timeout'
    results.append({**record, 'exit_code': code, 'diagnostic': log[-12000:]})
(output / 'shader-translation-result.json').write_text(json.dumps(results, indent=2) + '\n')
with (output / 'shader-translation.log').open('w') as stream:
    for result in results:
        line = f"{result['sha256']} bytes={result['bytes']} exit={result['exit_code']}\n{result['diagnostic']}\n"
        stream.write(line)
        print(line)
# This diagnostic step must prove the specific blocker, not turn a failure into
# an engine success. The app's independent mandatory gate still runs/fails.
if not any('unsupported LLVM value kind 0' in r['diagnostic'] for r in results):
    raise SystemExit('Expected AIR blocker not independently reproduced; investigate evidence')
print('::notice::Native pinned Iridium independently reproduces the bundled Flutter AIR value-kind-0 failure; this is a compiler blocker, NOT a passing rendering gate.')
PY
