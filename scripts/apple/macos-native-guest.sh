#!/usr/bin/env bash
set -euo pipefail
output="$(cd "${1:?output directory}" && pwd)"
python3 - "$output" <<'PY'
import json, pathlib, re, subprocess, sys
out=pathlib.Path(sys.argv[1])
root=pathlib.Path.cwd()
executables=[]
for line in (out/'darwin-tests.jsonl').read_text().splitlines():
    row=json.loads(line)
    if row.get('reason')=='compiler-artifact' and row.get('profile',{}).get('test') and row.get('executable'):
        path=pathlib.Path(row['executable']).resolve()
        if root/'target/x86_64-apple-darwin' not in path.parents:
            raise RuntimeError('unexpected test executable path')
        executables.append(path)
assert len(set(executables)) >= 2, 'require actual CLI and shared session library suites'
for index,exe in enumerate(sorted(set(executables))):
    result=subprocess.run(['darling','shell','/Volumes/SystemRoot'+str(exe),'--test-threads=1'],capture_output=True,text=True,timeout=150)
    text=result.stdout+result.stderr
    (out/f'darwin-suite-{index}.log').write_text(text)
    print(text,flush=True)
    assert result.returncode==0 and re.search(r'test result: ok\. [1-9][0-9]* passed;',text)
for name in ('foss-rdp-client','foss-rdp-server'):
    exe='/Volumes/SystemRoot'+str(root/'target/x86_64-apple-darwin/release'/name)
    for option in ('--help','--version'):
        result=subprocess.run(['darling','shell',exe,option],capture_output=True,text=True,timeout=30)
        assert result.returncode==0 and name in result.stdout,(name,option,result.stdout,result.stderr)
print('::notice::Actual x86_64 Darwin CLI/shared-session suites and both native entrypoints passed under Darling; not ARM64 execution.',flush=True)
PY
export FOSS_RDP_TEST_FRONTENDS=rust
export FOSS_RDP_TEST_RUST_COMMAND="[\"darling\",\"shell\",\"/Volumes/SystemRoot$PWD/target/x86_64-apple-darwin/release/foss-rdp-client\"]"
python3 -u scripts/test-client-reconnect.py
python3 -u scripts/test-client-reconnect.py --retain
