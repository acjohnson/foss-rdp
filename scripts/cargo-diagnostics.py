#!/usr/bin/env python3
"""Run Cargo without a pipe and surface structured rustc failures as GH annotations."""

import json
import subprocess
import sys


def main() -> int:
    if len(sys.argv) < 2:
        print("usage: cargo-diagnostics.py COMMAND [ARGS...]", file=sys.stderr)
        return 2

    # Cargo's JSON is UTF-8, irrespective of the Windows console code page.
    # Other subprocess output may not be valid UTF-8; replacement preserves
    # the command's exit status and the rest of its diagnostics in that case.
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    result = subprocess.run(
        sys.argv[1:],
        text=True,
        encoding="utf-8",
        errors="replace",
        capture_output=True,
        check=False,
    )
    diagnostics = []
    for line in result.stdout.splitlines():
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            continue
        if message.get("reason") != "compiler-message":
            continue
        compiler_message = message.get("message", {})
        if compiler_message.get("level") != "error":
            continue
        rendered = compiler_message.get("rendered") or compiler_message.get("message", "Cargo error")
        diagnostics.append(rendered.rstrip())
        for span in compiler_message.get("spans", []):
            if not span.get("is_primary"):
                continue
            path = span.get("file_name", "")
            line = span.get("line_start", 1)
            rendered = compiler_message.get("rendered") or compiler_message.get("message", "Cargo error")
            text = " | ".join(rendered.splitlines())
            text = text.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
            print(f"::error file={path},line={line}::{text}")

    if result.returncode == 0:
        print("Cargo completed successfully.")
        return 0

    if diagnostics:
        print("\n".join(diagnostics))
    else:
        tail = (result.stdout + "\n" + result.stderr).splitlines()[-100:]
        print("\n".join(tail))
        # The stderr compiler/runner chatter can otherwise hide test panics
        # from annotations when the full job log is unavailable.
        stdout_tail = "\n".join(result.stdout.splitlines()[-50:])[-3000:]
        detail = stdout_tail + "\n" + "\n".join(tail)[-500:]
        detail = detail.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")
        print("::error::Cargo command failed; diagnostic tail: " + detail)
    return result.returncode


if __name__ == "__main__":
    raise SystemExit(main())
