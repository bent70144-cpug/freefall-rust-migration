"""Exercise failure paths in the migration guard without touching app files."""
import contextlib
import importlib.util
import io
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest

spec = importlib.util.spec_from_file_location("guard", Path(__file__).with_name("guard.py"))
guard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guard)


class GuardTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.old_root, self.old_work = guard.ROOT, guard.WORK
        guard.ROOT = Path(self.temp.name)
        guard.WORK = guard.ROOT / "migration"
        self.put("src/original.py", "print('original')\n")
        self.put("clients/src/lib.rs", "pub fn value() -> u8 { 1 }\n")
        self.put("clients/tests/parity.rs", "#[test] fn parity() { assert_eq!(1, 1); }\n")
        self.put(".github/workflows/ci.yml", "name: fixture\n")
        with contextlib.redirect_stdout(io.StringIO()):
            guard.initialize(None)

    def tearDown(self):
        guard.ROOT, guard.WORK = self.old_root, self.old_work
        self.temp.cleanup()

    def put(self, name, text):
        p = guard.ROOT / name
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding="utf-8")
        return p

    def update(self, callback):
        rows = guard.read_csv(guard.WORK / "ledger.csv")
        callback(rows)
        guard.write_csv(guard.WORK / "ledger.csv", rows, guard.FIELDS)

    def check(self, final=False):
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            return guard.check(SimpleNamespace(final=final))

    def complete(self, rows):
        self.put("migration/reviews/example.md", "Fixture review, not production evidence.\n")
        tracked = {name: guard.inputs()[name]
                   for name in ("clients/src/lib.rs", "clients/tests/parity.rs")}
        self.make_receipt("file", ["cargo", "test"], "test parity ... ok\n", tracked)
        for row in rows:
            row.update(status="complete", notes="fixture", review="migration/reviews/example.md")
            if row["kind"] == "resource":
                row["action"] = "retain"
            else:
                row.update(action="port" if row["kind"] == "legacy" else "reuse",
                           rust_targets="clients/src/lib.rs", rust_tests="clients/tests/parity.rs",
                           test_names="parity", receipts="migration/evidence/file.json")
                if row["source"] == "clients/tests/parity.rs":
                    row["rust_targets"] += ";clients/tests/parity.rs"

    def make_receipt(self, name, command, output, tracked=None):
        # Synthetic receipts are fixture data only.
        log = self.put(f"migration/evidence/{name}.log", output)
        self.put(f"migration/evidence/{name}.json", json.dumps(dict(
            command=command, exit_code=0, snapshot=guard.snapshot(guard.inputs()),
            system=guard.platform.system(), machine=guard.platform.machine(),
            source_unchanged=True, tracked=tracked or {},
            log=guard.relative(log), log_sha256=guard.digest(log))))

    def test_initial_inventory_includes_hidden_files_and_passes_only_partial_gate(self):
        self.assertEqual(self.check(), 0)
        self.assertEqual(self.check(final=True), 1)
        paths = {r["source"] for r in guard.read_csv(guard.WORK / "baseline.csv")}
        self.assertIn(".github/workflows/ci.yml", paths)
        self.assertEqual(len(paths), 4)

    def test_initialization_refuses_to_reset_history(self):
        with self.assertRaises(ValueError):
            guard.initialize(None)

    def test_missing_row_fails(self):
        self.update(lambda rows: rows.pop())
        self.assertEqual(self.check(), 1)

    def test_duplicate_rows_fail(self):
        self.update(lambda rows: rows.append(dict(rows[0])))
        self.assertEqual(self.check(), 1)

    def test_source_drift_and_early_deletion_fail(self):
        p = self.put("src/original.py", "print('changed')\n")
        self.assertEqual(self.check(), 1)
        p.unlink()
        self.assertEqual(self.check(), 1)

    def test_hash_identity_cannot_be_changed_in_ledger(self):
        self.update(lambda rows: rows[0].update(sha256="fabricated"))
        self.assertEqual(self.check(), 1)

    def test_baseline_tampering_detected(self):
        p = guard.WORK / "baseline.csv"
        p.write_text(p.read_text() + "\n")
        with self.assertRaises(ValueError):
            self.check()

    def test_complete_requires_evidence_and_real_rust_paths(self):
        self.update(lambda rows: rows[0].update(status="complete"))
        self.assertEqual(self.check(), 1)
        self.update(self.complete)
        self.assertEqual(self.check(), 0)
        (guard.ROOT / "clients/tests/parity.rs").unlink()
        self.assertEqual(self.check(), 1)

    def test_only_one_file_is_active(self):
        def activate(rows):
            for row in rows[:2]:
                row["status"] = "in_progress"
        self.update(activate)
        self.assertEqual(self.check(), 1)

    def test_missing_receipt_blocks_completion(self):
        self.update(self.complete)
        (guard.WORK / "evidence" / "file.json").unlink()
        self.assertEqual(self.check(), 1)

    def test_zero_or_ignored_tests_cannot_complete_a_row(self):
        self.update(self.complete)
        tracked = guard.inputs()
        for output in ("running 0 tests", "test parity ... ignored", "test other ... ok"):
            with self.subTest(output=output):
                self.make_receipt("file", ["cargo", "test"], output, tracked)
                self.assertEqual(self.check(), 1)

    def test_passing_line_from_failed_test_run_cannot_complete_a_row(self):
        self.update(self.complete)
        path = guard.WORK / "evidence" / "file.json"
        receipt = json.loads(path.read_text(encoding="utf-8"))
        receipt["exit_code"] = 101
        path.write_text(json.dumps(receipt), encoding="utf-8")
        self.assertEqual(self.check(), 1)

    def test_edit_to_tracked_file_requires_new_receipt(self):
        self.update(self.complete)
        self.put("clients/src/unrelated.rs", "// Later migration step")
        self.assertEqual(self.check(), 0)
        self.put("clients/src/lib.rs", "pub fn value() -> u8 { 2 }\n")
        self.assertEqual(self.check(), 1)

    def test_edit_to_explicitly_tracked_fixture_requires_new_receipt(self):
        self.update(self.complete)
        fixture = "clients/tests/cases.json"
        self.put(fixture, "[1]")
        self.make_receipt("file", ["cargo", "test"], "test parity ... ok\n", guard.inputs())
        self.assertEqual(self.check(), 0)
        self.put(fixture, "[2]")
        self.assertEqual(self.check(), 1)

    def test_moving_legacy_code_into_migration_fails_final_gate(self):
        self.update(self.complete)
        original = guard.ROOT / "src/original.py"
        original.rename(guard.WORK / "original.py")
        for index, command in enumerate(guard.required_commands()):
            self.make_receipt(index, command, "test parity ... ok\n")
        self.assertEqual(self.check(final=True), 1)

    def test_legacy_cannot_be_retained(self):
        self.update(self.complete)
        def retain(rows):
            for row in rows:
                if row["kind"] == "legacy":
                    row["action"] = "retain"
        self.update(retain)
        self.assertEqual(self.check(), 1)

    def test_retirement_requires_existing_rust_tests(self):
        self.update(self.complete)
        def retire(rows):
            for row in rows:
                if row["kind"] == "legacy":
                    row.update(action="retire", rust_tests="not-present.rs")
        self.update(retire)
        self.assertEqual(self.check(), 1)

    def test_repository_escape_is_rejected(self):
        with self.assertRaises(ValueError):
            guard.resolve("../outside.rs")

    def test_recorder_records_actual_failure(self):
        with contextlib.redirect_stdout(io.StringIO()):
            status = guard.run(SimpleNamespace(
                command=[sys.executable, "-c", "print('failure'); raise SystemExit(7)"],
                track=["clients/src/lib.rs"]))
        self.assertEqual(status, 7)
        receipt = json.loads(next((guard.WORK / "evidence").glob("*.json")).read_text())
        self.assertEqual(receipt["exit_code"], 7)
        self.assertEqual(receipt["tracked"]["clients/src/lib.rs"], guard.inputs()["clients/src/lib.rs"])
        self.assertIn("failure", guard.resolve(receipt["log"]).read_text())

    def test_missing_executable_is_recorded_as_failure(self):
        with contextlib.redirect_stdout(io.StringIO()):
            status = guard.run(SimpleNamespace(
                command=[str(guard.ROOT / "missing-command")], track=[]))
        self.assertEqual(status, 127)
        receipt = json.loads(next((guard.WORK / "evidence").glob("*.json")).read_text())
        self.assertEqual(receipt["exit_code"], 127)

    def test_recorder_does_not_accept_changed_inputs(self):
        command = [sys.executable, "-c", "from pathlib import Path; Path('new.rs').write_text('// changed')"]
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(guard.run(SimpleNamespace(command=command, track=[])), 1)
        receipt = json.loads(next((guard.WORK / "evidence").glob("*.json")).read_text())
        self.assertFalse(receipt["source_unchanged"])

    def test_fresh_host_receipts_required_and_stale_or_edited_logs_rejected(self):
        self.update(self.complete)
        (guard.ROOT / "src/original.py").unlink()
        self.assertEqual(self.check(final=True), 1)
        for index, command in enumerate(guard.required_commands()):
            self.make_receipt(index, command, "test parity ... ok\n")
        self.assertEqual(self.check(final=True), 0)
        self.put("migration/evidence/0.log", "tampered")
        self.assertEqual(self.check(final=True), 1)
        self.put("migration/evidence/0.log", "test parity ... ok\n")
        self.put("clients/src/new.rs", "// new input\n")
        self.assertEqual(self.check(final=True), 1)

    def test_final_workspace_check_rejects_a_zero_test_run(self):
        self.update(self.complete)
        (guard.ROOT / "src/original.py").unlink()
        for index, command in enumerate(guard.required_commands()):
            self.make_receipt(index, command, "running 0 tests\n")
        self.assertEqual(self.check(final=True), 1)


if __name__ == "__main__":
    unittest.main()
