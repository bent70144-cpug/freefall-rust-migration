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
# The only Python allowed in the final tree: this bookkeeping kit itself.
GUARD_FILES = {"migration/guard.py", "migration/test_guard.py"}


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
                         and not (Path(directory) / d).is_symlink())
        for name in sorted(names):
            p = Path(directory) / name
            if not p.is_symlink():
                found.append(p)
    return sorted(found)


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


def split(value):
    return [s.strip() for s in (value or "").split(";") if s.strip()]


def read_csv(path):
    with path.open(encoding="utf-8", newline="") as handle:
        return list(csv.DictReader(handle))


def write_csv(path, rows, fields):
    with path.open("w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(handle, fieldnames=fields)
        writer.writeheader()
        writer.writerows(rows)


def inputs():
    """Map every repository build input (including migration/*.py) to its digest."""
    rows = {}
    for p in files():
        name = relative(p)
        if name.startswith("migration/") and p.suffix != ".py":
            continue
        rows[name] = digest(p)
    return rows


def snapshot(inputs_map):
    return hashlib.sha256(
        json.dumps(sorted(inputs_map.items()), separators=(",", ":")).encode()
    ).hexdigest()


def initialize(_args):
    WORK.mkdir(exist_ok=True)
    baseline = WORK / "baseline.csv"
    ledger = WORK / "ledger.csv"
    if baseline.exists() or ledger.exists():
        raise ValueError("Inventory already exists; refusing to overwrite migration history.")
    rows = [{"source": relative(p), "sha256": digest(p), "kind": kind(p)}
            for p in files() if not relative(p).startswith("migration/")]
    write_csv(baseline, rows, ["source", "sha256", "kind"])
    write_csv(ledger, [dict(r, status="pending", action="", rust_targets="",
                            rust_tests="", test_names="", receipts="",
                            review="", notes="") for r in rows], FIELDS)
    (WORK / "baseline.sha256").write_text(digest(baseline) + "\n", encoding="utf-8")
    print(f"Inventoried {len(rows)} files. No files are marked complete.")


def passing_line(text, name):
    return re.search(rf"^test {re.escape(name)} \.\.\. ok$",
                     text, re.MULTILINE) is not None


def ran_tests(text):
    return re.search(r"^test .+ \.\.\. ok$", text, re.MULTILINE) is not None


def receipt_evidence(row, names):
    """Validate receipts listed by a completed row.

    A receipt counts only when the command succeeded, its log is intact, and
    every file it tracked still has the digest recorded at run time. Coverage
    from valid receipts must include the row's Rust paths, and a valid log
    must show each named test passing. Scoped receipts stay valid across
    unrelated edits; a changed tracked input invalidates them.
    """
    covered, passed, problems = set(), set(), []
    receipt_paths = split(row["receipts"])
    if not receipt_paths:
        problems.append("receipts required")
    for value in receipt_paths:
        try:
            rp = resolve(value)
        except ValueError:
            problems.append(f"receipt path escapes repository: {value}")
            continue
        if not rp.is_file():
            problems.append(f"receipt missing: {value}")
            continue
        try:
            data = json.loads(rp.read_text(encoding="utf-8"))
            log = resolve(data["log"])
            log_ok = log.is_file() and digest(log) == data.get("log_sha256")
        except (OSError, ValueError, KeyError):
            problems.append(f"receipt unreadable: {value}")
            continue
        tracked = data.get("tracked") or {}
        stale = []
        for tracked_path, expected in tracked.items():
            try:
                tp = resolve(tracked_path)
            except ValueError:
                stale.append(tracked_path)
                continue
            if not tp.is_file() or digest(tp) != expected:
                stale.append(tracked_path)
        if data.get("exit_code") != 0:
            problems.append(f"receipt did not succeed: {value}")
        elif not log_ok:
            problems.append(f"receipt log missing or altered: {value}")
        elif stale:
            problems.append(f"receipt stale, rerun tests: {value} ({', '.join(stale)})")
        else:
            covered.update(tracked)
            text = log.read_text(encoding="utf-8", errors="replace")
            passed.update(n for n in names if passing_line(text, n))
    return covered, passed, problems


def final_gate_errors():
    errors = []
    for p in files():
        name = relative(p)
        if p.suffix.lower() in LEGACY and name not in GUARD_FILES:
            errors.append(f"Non-Rust executable source remains: {name}")
    # These are necessary local checks, not proof of three-platform readiness.
    current = snapshot(inputs())
    successful = set()
    for receipt in (WORK / "evidence").glob("*.json"):
        try:
            r = json.loads(receipt.read_text(encoding="utf-8"))
            log = resolve(r["log"])
        except (OSError, ValueError, KeyError):
            continue
        if not (r.get("exit_code") == 0 and r.get("snapshot") == current
                and r.get("system") == platform.system() and log.is_file()
                and digest(log) == r.get("log_sha256")):
            continue
        command = tuple(r["command"])
        if command[:2] == ("cargo", "test") and not ran_tests(
                log.read_text(encoding="utf-8", errors="replace")):
            continue
        successful.add(command)
    for command in required_commands():
        if tuple(command) not in successful:
            errors.append("Missing fresh successful host receipt: " + " ".join(command))
    return errors


def check(args):
    baseline_path = WORK / "baseline.csv"
    if digest(baseline_path) != (WORK / "baseline.sha256").read_text().strip():
        raise ValueError("Baseline changed. Restore it; do not reset it to hide source drift.")
    baseline = read_csv(baseline_path)
    ledger = read_csv(WORK / "ledger.csv")
    errors = []
    by_path = {r["source"]: r for r in ledger}
    if len(by_path) != len(ledger):
        errors.append("Duplicate ledger rows")
    if set(by_path) != {r["source"] for r in baseline}:
        errors.append("Ledger must contain exactly the baseline source paths")
    active = [r["source"] for r in ledger if r["status"] == "in_progress"]
    if len(active) > 1:
        errors.append("only one row may be in_progress at a time: " + ", ".join(active))
    for original in baseline:
        name = original["source"]
        row = by_path.get(name)
        if row is None:
            continue
        label = lambda msg: errors.append(f"{name}: {msg}")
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
        if action not in {"port", "reuse", "retire"}:
            continue
        required = ("rust_targets", "rust_tests") if action != "retire" else ("rust_tests",)
        for field in required:
            paths = split(row[field])
            if not paths:
                label(f"{field} required")
            for target in paths:
                try:
                    dest = resolve(target)
                except ValueError:
                    label(f"{field} path escapes repository: {target}")
                    continue
                if dest.suffix != ".rs" or not dest.is_file() or not dest.stat().st_size:
                    label(f"{field} must reference existing nonempty .rs files: {target}")
        names = split(row["test_names"])
        if not names:
            label("test_names required")
        covered, passed, problems = receipt_evidence(row, names)
        for problem in problems:
            label(problem)
        for field in required:
            for target in split(row[field]):
                if target not in covered:
                    label(f"receipts do not track {field}: {target}")
        for test_name in names:
            if test_name not in passed:
                label(f"no passing run for test: {test_name}")
    if args.final:
        errors.extend(final_gate_errors())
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


def required_commands():
    base = ["cargo"]
    manifest = ["--manifest-path", "clients/Cargo.toml"]
    return [base + ["fmt"] + manifest + ["--all", "--", "--check"],
            base + ["clippy"] + manifest + ["--workspace", "--all-targets", "--locked", "--", "-D", "warnings"],
            base + ["test"] + manifest + ["--workspace", "--all-targets", "--locked"],
            base + ["build"] + manifest + ["--workspace", "--release", "--locked"]]


def run(args):
    command = list(args.command)
    if command and command[0] == "--":
        command = command[1:]
    if not command:
        raise ValueError("Supply a command after --")
    tracked = {}
    for value in args.track or []:
        target = resolve(value)
        if not target.is_file():
            raise ValueError(f"tracked path is not a file: {value}")
        tracked[relative(target)] = digest(target)
    evidence = WORK / "evidence"
    evidence.mkdir(exist_ok=True)
    stamp = datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%S%fZ")
    logfile = evidence / f"{stamp}.log"
    before = snapshot(inputs())
    # No shell interpolation. Missing executables never create success receipts.
    with logfile.open("wb") as handle:
        try:
            result = subprocess.run(command, cwd=ROOT, stdout=handle,
                                    stderr=subprocess.STDOUT, check=False)
            code = result.returncode
        except FileNotFoundError:
            code = 127
            handle.write(f"guard: command not found: {command[0]}\n".encode())
    after = snapshot(inputs())
    receipt = dict(command=command, exit_code=code, snapshot=before,
                   source_unchanged=before == after, system=platform.system(),
                   machine=platform.machine(), utc=stamp, tracked=tracked,
                   log=relative(logfile), log_sha256=digest(logfile))
    if before != after:
        receipt["snapshot"] = "INVALID: build inputs changed while command ran"
    (evidence / f"{stamp}.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    print(f"exit={code}; log={relative(logfile)}; inputs_unchanged={before == after}")
    return code if before == after else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="operation", required=True)
    sub.add_parser("init").set_defaults(func=initialize)
    verify = sub.add_parser("check")
    verify.add_argument("--final", action="store_true")
    verify.add_argument("--all-errors", action="store_true")
    verify.set_defaults(func=check)
    execute = sub.add_parser("run")
    execute.add_argument("--track", action="append", default=[])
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
