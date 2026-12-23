#!/usr/bin/env python3
"""Temporary, standard-library-only migration bookkeeping. Never ship with Freefall."""
import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
from datetime import datetime, timezone

ROOT = Path(__file__).resolve().parent.parent
WORK = ROOT / "migration"
SKIP = {".git", "target", ".build", "build", "dist", ".venv", "venv",
        "node_modules", "__pycache__", ".pytest_cache", ".mypy_cache",
        ".ruff_cache", ".scratch"}
LEGACY = {".py", ".swift", ".js", ".jsx", ".ts", ".tsx", ".c", ".cc",
          ".cpp", ".m", ".mm", ".sh", ".cmd", ".ps1", ".bat"}
FIELDS = ["source", "sha256", "kind", "status", "action", "rust_targets",
          "rust_tests", "test_names", "receipts", "review", "notes"]
HELPERS = {"migration/guard.py", "migration/test_guard.py"}
TEST_PASS = re.compile(r"^test (\S+) \.\.\. ok[ \t]*$", re.MULTILINE)


def digest(path):
    hasher = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            hasher.update(chunk)
    return hasher.hexdigest()


def files():
    """Include dotfiles; do not follow symlinks or scan generated dependency trees."""
    found = []
    for directory, dirs, names in os.walk(ROOT, followlinks=False):
        dirs[:] = sorted(d for d in dirs if d not in SKIP
                         and not linked(Path(directory) / d))
        for name in sorted(names):
            p = Path(directory) / name
            if not linked(p) and p.is_file():
                found.append(p)
    return sorted(found)


def linked(path):
    return path.is_symlink() or getattr(path, "is_junction", lambda: False)()


def relative(path):
    return path.relative_to(ROOT).as_posix()


def resolve(value):
    p = (ROOT / value).resolve()
    if not p.is_relative_to(ROOT.resolve()):
        raise ValueError(f"Path escapes repository: {value}")
    return p


def kind(path):
    if path.suffix == ".rs":
        return "rust"
    return "legacy" if path.suffix.lower() in LEGACY else "resource"


def read_csv(path):
    with path.open(encoding="utf-8", newline="") as handle:
        return list(csv.DictReader(handle))


def write_csv(path, rows, fields):
    with path.open("w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(handle, fieldnames=fields)
        writer.writeheader()
        writer.writerows(rows)


def inputs():
    rows = {}
    for p in files():
        name = relative(p)
        if name in {"migration/ledger.csv", "migration/PLAN.md", "migration/ACCEPTANCE.md"}:
            continue
        if name.startswith(("migration/evidence/", "migration/reviews/")):
            continue
        rows[name] = digest(p)
    return rows


def snapshot(rows):
    data = json.dumps(rows, sort_keys=True, separators=(",", ":"))
    return hashlib.sha256(data.encode()).hexdigest()


def values(value):
    return [entry.strip() for entry in value.split(";") if entry.strip()]


def load_receipt(path):
    folder = WORK / "evidence"
    if path.parent != folder or path.suffix != ".json":
        raise ValueError(f"Receipt must be a JSON file in {relative(folder)}")
    receipt = json.loads(path.read_text(encoding="utf-8"))
    log = resolve(receipt["log"])
    if log != path.with_suffix(".log") or digest(log) != receipt["log_sha256"]:
        raise ValueError(f"Log does not match receipt: {relative(path)}")
    return receipt, log


def cargo_test(command):
    return (len(command) >= 2
            and Path(command[0]).name.lower() in {"cargo", "cargo.exe"}
            and command[1] == "test")


def initialize(_args):
    WORK.mkdir(exist_ok=True)
    baseline = WORK / "baseline.csv"
    ledger = WORK / "ledger.csv"
    if baseline.exists() or ledger.exists():
        raise ValueError("Inventory already exists; refusing to overwrite migration history.")
    rows = [{"source": relative(p), "sha256": digest(p), "kind": kind(p)}
            for p in files() if not relative(p).startswith("migration/")]
    write_csv(baseline, rows, ["source", "sha256", "kind"])
    write_csv(ledger, [dict.fromkeys(FIELDS, "") | r | {"status": "pending"}
                       for r in rows], FIELDS)
    (WORK / "baseline.sha256").write_text(digest(baseline) + "\n", encoding="utf-8")
    print(f"Inventoried {len(rows)} files. No files are marked complete.")


def check(args):
    baseline_path = WORK / "baseline.csv"
    if digest(baseline_path) != (WORK / "baseline.sha256").read_text().strip():
        raise ValueError("Baseline changed. Restore it; do not reset it to hide source drift.")
    baseline = read_csv(baseline_path)
    ledger = read_csv(WORK / "ledger.csv")
    errors = []
    if any(set(row) != set(FIELDS) or None in row.values() for row in ledger):
        raise ValueError("Ledger columns do not match the documented schema")
    by_path = {r["source"]: r for r in ledger}
    if len(by_path) != len(ledger):
        errors.append("Duplicate ledger rows")
    if set(by_path) != {r["source"] for r in baseline}:
        errors.append("Ledger must contain exactly the baseline source paths")
    if sum(row["status"] == "in_progress" for row in ledger) > 1:
        errors.append("Only one source file can be in_progress")
    receipts = {}
    current_inputs = inputs() if args.final or any(r["status"] == "complete" for r in ledger) else {}
    for original in baseline:
        name = original["source"]
        row = by_path.get(name)
        if row is None:
            continue
        def label(message):
            errors.append(f"{name}: {message}")

        if any(row[k] != original[k] for k in ("sha256", "kind")):
            label("baseline identity changed")
        status, action = row["status"], row["action"]
        if status not in {"pending", "in_progress", "blocked", "complete"}:
            label("invalid status")
        if action not in {"", "port", "reuse", "retain", "retire"}:
            label("invalid action")
        p = resolve(name)
        if p.exists() and original["kind"] == "legacy" and digest(p) != original["sha256"]:
            label("legacy source changed; preserve the behavior oracle")
        if not p.exists() and not (status == "complete" and action in {"port", "retire"}):
            label("source missing before documented completion")
        if args.final and status != "complete":
            label(f"unfinished ({status})")
        if status == "blocked" and not row["notes"].strip():
            label("blocked status requires a specific blocker in notes")
        if status != "complete":
            continue
        if not row["notes"].strip():
            label("completion requires a behavior/disposition explanation")
        if not action:
            label("completion requires an action")
        if original["kind"] == "legacy" and action not in {"port", "retire"}:
            label("non-Rust executable logic must be ported or explicitly retired")
        if original["kind"] == "rust" and action not in {"reuse", "port", "retire"}:
            label("existing Rust needs verification, not automatic retention")
        if action == "retain" and not p.is_file():
            label("retained resource does not exist")
        # Every completion has a written review, including retained assets.
        review = resolve(row["review"]) if row["review"] else None
        if review is None or not review.is_file() or not review.stat().st_size:
            label("missing nonempty review file")
        if action in {"port", "reuse", "retire"}:
            tracked = set()
            required = ("rust_targets", "rust_tests") if action != "retire" else ("rust_tests",)
            for field in required:
                paths = values(row[field])
                if not paths:
                    label(f"{field} required")
                for target in paths:
                    dest = resolve(target)
                    canonical = relative(dest)
                    if dest.suffix != ".rs" or canonical not in current_inputs or not dest.stat().st_size:
                        label(f"{field} must reference a nonempty Rust file within the input scan: {target}")
                    else:
                        tracked.add(canonical)
            if action == "reuse" and name not in tracked.intersection(values(row["rust_targets"])):
                label("reuse must include the original Rust file as an implementation target")
            verify_tests(row, tracked, current_inputs, receipts, label)
    if args.final:
        for p in files():
            name = relative(p)
            if name not in HELPERS and p.suffix.lower() in LEGACY:
                errors.append(f"Non-Rust executable source remains: {name}")
        # These are necessary local checks, not proof of three-platform readiness.
        current = snapshot(current_inputs)
        successful = set()
        for receipt in (WORK / "evidence").glob("*.json"):
            try:
                r, log = load_receipt(receipt)
            except (OSError, ValueError, KeyError, TypeError):
                continue
            if (r.get("exit_code") == 0 and r.get("snapshot") == current
                    and r.get("system") == platform.system() and r.get("machine") == platform.machine()
                    and r.get("source_unchanged") is True
                    and (not cargo_test(r["command"]) or passing_tests(log))):
                successful.add(tuple(r["command"]))
        for command in required_commands():
            if tuple(command) not in successful:
                errors.append("Missing fresh successful host receipt: " + " ".join(command))
    if errors:
        limit = len(errors) if getattr(args, "all_errors", False) else 25
        for error in errors[:limit]:
            print("FAIL:", error, file=sys.stderr)
        if len(errors) > limit:
            print(f"FAIL: {len(errors)} total issues; use --all-errors to see every issue.", file=sys.stderr)
        return 1
    print(f"Ledger structure OK: {sum(r['status'] == 'complete' for r in ledger)}/{len(baseline)} complete.")
    if args.final:
        print("Host mechanical gate passed. Review platform CI, packaging and behavior evidence separately.")
    return 0


def passing_tests(log):
    return set(TEST_PASS.findall(log.read_text(encoding="utf-8", errors="replace")))


def verify_tests(row, tracked, current_inputs, receipts, label):
    expected = set(values(row["test_names"]))
    if not expected:
        label("test_names must name the Rust tests that exercise this file")
    references = values(row["receipts"])
    if not references:
        label("receipts must reference a recorded cargo test invocation")
    observed = set()
    for reference in references:
        if reference not in receipts:
            try:
                receipt, log = load_receipt(resolve(reference))
                receipts[reference] = receipt, passing_tests(log)
            except (OSError, ValueError, KeyError, TypeError) as error:
                receipts[reference] = str(error)
        evidence = receipts[reference]
        if isinstance(evidence, str):
            label(f"{reference}: {evidence}")
            continue
        receipt, tests = evidence
        if (receipt.get("exit_code") != 0 or receipt.get("source_unchanged") is not True
                or not cargo_test(receipt.get("command", []))):
            label(f"{reference}: expected a successful cargo test with unchanged inputs")
            continue
        recorded = receipt.get("tracked", {})
        stale = sorted(p for p in tracked | recorded.keys()
                       if p not in recorded or recorded[p] != current_inputs.get(p))
        if stale:
            label(f"{reference}: absent or changed tracked files: {', '.join(stale)}")
            continue
        observed.update(tests)
    if expected - observed:
        label(f"No passing result for Rust test(s): {', '.join(sorted(expected - observed))}")


def required_commands():
    base = ["cargo"]
    manifest = ["--manifest-path", "clients/Cargo.toml"]
    return [base + ["fmt"] + manifest + ["--all", "--", "--check"],
            base + ["clippy"] + manifest + ["--workspace", "--all-targets", "--locked", "--", "-D", "warnings"],
            base + ["test"] + manifest + ["--workspace", "--all-targets", "--locked"],
            base + ["build"] + manifest + ["--workspace", "--release", "--locked"]]


def run(args):
    command = args.command
    if command and command[0] == "--":
        command = command[1:]
    if not command:
        raise ValueError("Supply a command after --")
    evidence = WORK / "evidence"
    evidence.mkdir(exist_ok=True)
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    logfile = evidence / f"{stamp}.log"
    before = inputs()
    tracked = {relative(resolve(value)) for value in args.track}
    if tracked - before.keys():
        raise ValueError("Cannot track paths outside scanned inputs: " + ", ".join(sorted(tracked - before.keys())))
    # No shell interpolation. Record launch failures as well as command failures.
    with logfile.open("wb") as handle:
        try:
            result = subprocess.run(command, cwd=ROOT, stdout=handle, stderr=subprocess.STDOUT, check=False)
            exit_code = result.returncode
        except OSError as error:
            handle.write(f"Could not start command: {error}\n".encode())
            exit_code = 127
    after = inputs()
    receipt = dict(command=command, exit_code=exit_code, snapshot=snapshot(before),
                   source_unchanged=before == after, system=platform.system(),
                   machine=platform.machine(), utc=stamp, log=relative(logfile),
                   log_sha256=digest(logfile), tracked={p: before[p] for p in sorted(tracked)})
    receipt_path = evidence / f"{stamp}.json"
    receipt_path.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    print(f"exit={exit_code}; receipt={relative(receipt_path)}; log={relative(logfile)}; "
          f"inputs_unchanged={before == after}")
    return exit_code if before == after else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="operation", required=True)
    sub.add_parser("init").set_defaults(func=initialize)
    verify = sub.add_parser("check")
    verify.add_argument("--final", action="store_true")
    verify.add_argument("--all-errors", action="store_true")
    verify.set_defaults(func=check)
    execute = sub.add_parser("run")
    execute.add_argument("--track", action="append", default=[], metavar="PATH")
    execute.add_argument("command", nargs=argparse.REMAINDER)
    execute.set_defaults(func=run)
    args = parser.parse_args()
    try:
        return args.func(args) or 0
    except (OSError, ValueError, KeyError, csv.Error) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
