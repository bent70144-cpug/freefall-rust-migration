# Rust migration kit

Use [PROMPT.md](PROMPT.md) as the coding agent's task. This kit prepares and audits a conversion; it does not convert the app by itself.

From the repository directory containing `pyproject.toml` and `clients/`:

```powershell
python migration/guard.py check
python -m unittest discover -s migration -p test_guard.py
```

The inventory is already initialized for this supplied checkout. On a fresh copy without inventory, run `python migration/guard.py init` once. Initialization refuses to overwrite existing records. No Git metadata or third-party Python packages are needed; the helper requires Python 3.11+.

- `baseline.csv` / `baseline.sha256`: original file paths, SHA-256 hashes and classifications. Preserve both.
- `ledger.csv`: per-file status, disposition, Rust implementation/test paths, review and notes. Starts entirely `pending`.
- `guard.py check`: checks inventory identity, source preservation and completion references. Pending rows are allowed.
- `guard.py run [--track PATH]... -- COMMAND ARGS`: actually executes a command from the repo root, saves combined output in `migration/evidence/`, and records exit status, OS, log hash, input fingerprint and the digests of every `--track` path. Tracked paths make receipts scoped: a receipt stays valid while unrelated files change, and goes stale when a file it tracked changes, so rerun tests when a mapped implementation, test or fixture changes. Read the log; a receipt cannot interpret test quality or skipped tests. Commands run without shell interpolation; a missing executable is recorded as exit 127.
- `guard.py check --final`: additionally requires all rows complete, no recognized legacy code extensions anywhere (the two guard scripts themselves excepted), and fresh successful host fmt/clippy/test/release-build receipts using the exact commands in the prompt; a `cargo test` receipt whose log shows zero executed tests does not count. It fails until the migration is done.

Checks print the first 25 issues by default; add `--all-errors` for the complete list.

CSV fields `rust_targets` and `rust_tests` contain repository-relative `.rs` paths, separated by semicolons; `test_names` are the exact names the test runner prints (`test <name> ... ok`); `receipts` are the recorded JSON receipt paths whose tracked coverage must include the row's Rust paths and whose logs must show each named test passing. `review` is one repository-relative nonempty review file. Allowed statuses: `pending`, `in_progress`, `blocked`, `complete` (only one row may be `in_progress` at a time). Actions: `port`, `reuse`, `retain`, `retire`; legacy files must be `port`ed or `retire`d, existing Rust is `reuse`d after verification. A retained resource still needs a review and reason. Existing Rust requires verification and tests.

The inventory includes dotfiles. It excludes `migration/`, dependency/cache/build directories listed in `guard.py`, and symlinks. Review these exclusions and all generated-source/build inputs manually. New files are fingerprinted for command receipts but do not get fictitious original-file ledger rows. Final scanning detects new legacy files by known extensions; extensionless, embedded or indirect legacy execution requires manual/build/package auditing. Source changes outside the scan need separate CI evidence. Resource files may legitimately change during migration; legacy executable originals are held read-only until retirement. Existing Rust may be edited normally.

The temporary Python helpers are developer migration tooling and must not enter the final app, acceptance-test runtime or installation. They do not weaken the Rust-only application requirement.

These are accidental-error guardrails, not tamper-proof enforcement. A writable agent can change scripts, baselines and evidence. Keep the baseline and helper changes under human review/version control, protect CI checks externally, and verify native platform/semantic evidence. A mechanical pass does not certify correctness, security, crate availability or full migration completion.
