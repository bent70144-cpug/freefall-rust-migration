# Rust migration kit

Give the coding agent [PROMPT.md](PROMPT.md). The kit records which source files have been mapped to Rust and what evidence supports each migration step.

The prompt includes seven checkpoints, per-file exit criteria, a test matrix tied to existing Freefall suites, baseline commands, and a review template. Record checkpoint status in `migration/PLAN.md` as you migrate and assemble the release evidence in `migration/ACCEPTANCE.md`.

From the repository directory containing `pyproject.toml` and `clients/`:

```powershell
python migration/guard.py check
python -m unittest discover -s migration -p test_guard.py
```

The inventory is already initialized for this supplied checkout. On a fresh copy without inventory, run `python migration/guard.py init` once. Initialization refuses to overwrite existing records. No Git metadata or third-party Python packages are needed; the helper requires Python 3.11+.

- `baseline.csv` / `baseline.sha256`: original file paths, SHA-256 hashes and classifications. Preserve both.
- `ledger.csv`: per-file status, disposition, Rust implementation/test paths, review and notes. Starts entirely `pending`.
- `guard.py check` verifies inventory identity, source preservation, at most one active file, and named passing tests for completed code rows. Pending rows are allowed.
- `guard.py run -- COMMAND ARGS` executes from the repo root and records combined output, exit status, OS, architecture, log hash and input fingerprint in `migration/evidence/`. Put repeatable `--track PATH` flags before `--` to attach hashes for the files a test covers.
- `guard.py check --final`: additionally requires all rows complete, no recognized legacy code extensions outside `migration/`, and fresh successful host fmt/clippy/test/release-build receipts using the exact commands in the prompt. It fails until the migration is done.

Checks print the first 25 issues by default; add `--all-errors` for the complete list.

Allowed statuses are `pending`, `in_progress`, `blocked`, and `complete`. Give blocked rows a concrete reason in `notes`. Allowed actions are `port`, `reuse`, `retain`, and `retire`. Every completed row needs a repository-relative `review` file and a disposition in `notes`.

For a code row, list repository-relative `.rs` files under `rust_targets` and `rust_tests`. A retired row requires only `rust_tests`. List exact Rust test names from the test output under `test_names` and repository-relative JSON receipt paths under `receipts`. Separate multiple entries in each field with semicolons. Include the original Rust file in the target list for `reuse`.

For example, this records the existing line parser parity tests with the two named files tracked. Add a `--track` flag for each additional implementation or test file in the row.

```powershell
python migration/guard.py run --track clients/brain/lines/src/commands.rs --track clients/brain/lines/tests/parity.rs -- cargo test --manifest-path clients/Cargo.toml -p freefall-lines --locked --test parity
```

Use the receipt path printed by the script and copy the applicable test names from the log. A test marked ignored or a filter matching zero tests cannot support a completed row. Each referenced receipt needs matching hashes for every mapped implementation and test file. Add `--track` flags for fixtures and other inputs whose changes must trigger a retest. Refresh receipts when tracked files change and rerun tests when other dependencies, features or fixtures affect their result. Cite the test target and its assertions in the review so a reader can verify the coverage.

The inventory includes dotfiles and excludes `migration/`, symlinks and the dependency, cache and build directories listed in `guard.py`. Review excluded paths and generated inputs manually. Preserve the original bytes of the baseline and legacy files when moving the checkout between operating systems, since line ending conversion changes hashes. New build inputs are fingerprinted and the original inventory remains fixed. Final scanning checks known legacy extensions, including under `migration/`, with an exception for the two guard helpers. Audit build commands and packages for extensionless, embedded or indirect legacy execution.

The temporary Python helpers are developer migration tooling and must not enter the final app, acceptance-test runtime or installation. They do not weaken the Rust-only application requirement.

The guard verifies local bookkeeping and command evidence. Human review and protected CI remain necessary to establish behavior parity, confirm the platform matrix and review changes to the guard itself.
