#!/usr/bin/env python3
"""Check every workspace crate and report all compile errors at once.

`cargo check --workspace` stops at the first failing crate, and the
`--keep-going` flag that would continue is nightly-only. This runs the
stable equivalent: `cargo check -p <crate> --all-targets` for each
workspace package in turn, never stopping on a failure, then prints
every distinct error grouped by file so a whole round can be fixed in
one patch instead of one error per CI run.

A dependent crate re-reports its dependency's errors; identical
diagnostics (same file, line, column, code and message) are shown
once. Warnings are counted, not listed. The full report, with the
rendered diagnostic for each error, is written to
check-all-errors.txt (uploaded as a CI artifact); the console and the
GitHub step summary get the grouped one-line list.

Exit status is 1 when any crate failed, 0 when all checked clean.

Usage: python scripts/check_all.py [--locked] [--release] [package ...]
With no packages named, every workspace package is checked. --release
checks in the release profile, as CI does so the check shares the
release build's target directory and native dependencies.
"""

import json
import os
import re
import subprocess
import sys
from collections import defaultdict

REPORT = "check-all-errors.txt"
ANSI = re.compile(r"\x1b\[[0-9;]*m")


def workspace_packages():
    out = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    meta = json.loads(out)
    members = set(meta["workspace_members"])
    return [p["name"] for p in meta["packages"] if p["id"] in members]


def check_package(name, locked, release):
    """One crate's errors: {(file, line, col, code, message): rendered}."""
    cmd = ["cargo", "check", "-p", name, "--all-targets",
           "--message-format=json"]
    if locked:
        cmd.append("--locked")
    if release:
        cmd.append("--release")
    env = dict(os.environ, CARGO_TERM_COLOR="never")
    proc = subprocess.run(cmd, capture_output=True, text=True, env=env)
    errors = {}
    warnings = 0
    for line in proc.stdout.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if event.get("reason") != "compiler-message":
            continue
        message = event["message"]
        if message["level"] == "warning":
            warnings += 1
            continue
        if message["level"] != "error":
            continue
        span = next((s for s in message["spans"] if s["is_primary"]), None)
        code = (message.get("code") or {}).get("code") or ""
        key = (
            span["file_name"] if span else "",
            span["line_start"] if span else 0,
            span["column_start"] if span else 0,
            code,
            message["message"],
        )
        rendered = ANSI.sub("", message.get("rendered") or message["message"])
        errors.setdefault(key, rendered.rstrip())
    # Build-script and linker failures arrive as plain stderr, not JSON.
    for line in proc.stderr.splitlines():
        text = ANSI.sub("", line).strip()
        if text.startswith("error") or "panicked at" in text:
            errors.setdefault(("", 0, 0, "", text), text)
    return proc.returncode, errors, warnings


def main(argv):
    locked = "--locked" in argv
    release = "--release" in argv
    named = [a for a in argv if not a.startswith("-")]
    packages = named or workspace_packages()

    all_errors = {}
    failed = []
    total_warnings = 0
    for name in packages:
        print(f"check {name} ...", flush=True)
        code, errors, warnings = check_package(name, locked, release)
        total_warnings += warnings
        for key, rendered in errors.items():
            all_errors.setdefault(key, rendered)
        if code != 0:
            failed.append(name)
            print(f"  FAILED ({len(errors)} errors in this crate's graph)")
        else:
            print("  ok")

    by_file = defaultdict(list)
    for key in sorted(all_errors):
        by_file[key[0] or "(no file: build script or linker)"].append(key)

    lines = [
        f"Checked {len(packages)} crates, {len(failed)} failed"
        + (f": {', '.join(failed)}" if failed else ""),
        f"{len(all_errors)} distinct errors in {len(by_file)} files, "
        f"{total_warnings} warnings (not listed).",
        "A failed crate may only be a dependent of the crate holding "
        "the real error; errors are grouped by file below.",
        "",
    ]
    for file in sorted(by_file):
        lines.append(f"## {file} ({len(by_file[file])})")
        for _, line, col, code, message in by_file[file]:
            where = f"{line}:{col}" if line else "-"
            tag = f" [{code}]" if code else ""
            lines.append(f"  {where}{tag} {message}")
        lines.append("")

    print("\n".join(lines))
    with open(REPORT, "w", encoding="utf-8") as report:
        report.write("\n".join(lines))
        report.write("\n# Full diagnostics\n\n")
        for file in sorted(by_file):
            for key in by_file[file]:
                report.write(all_errors[key] + "\n\n")
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a", encoding="utf-8") as handle:
            handle.write("## Check all crates\n\n```\n")
            handle.write("\n".join(lines))
            handle.write("```\n")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
