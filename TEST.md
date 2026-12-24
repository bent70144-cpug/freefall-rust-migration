# Testing guide: Freefall Rust migration

Read this before writing or running a test. These commands come from `PROMPT.md`. Confirm them against the Makefile and CI, and report any mismatch.

## Result labels

| Label | Meaning |
| --- | --- |
| PASS | Ran, and the assertion was met |
| FAIL | Ran, and a mismatch was observed |
| SKIP | Excluded, filtered out or returned early |
| BLOCKED | A required prerequisite is missing |
| NOT RUN | Not executed |

Only PASS counts toward completing a file.

## Baseline (before porting)

```bash
python -m unittest discover -s migration -p test_guard.py
python migration/guard.py check
python -m pytest -p no:cacheprovider tests/test_protocol_spec.py tests/test_gate_parity_fixture.py tests/test_lines_parity_fixture.py
cargo test --locked --manifest-path clients/Cargo.toml -p freefall-protocol --test spec
cargo test --locked --manifest-path clients/Cargo.toml -p freefall-client-core --test spec
cargo test --locked --manifest-path clients/Cargo.toml -p freefall-pycompat -p freefall-lines
cargo test --locked --manifest-path clients/Cargo.toml -p freefall-gate
cargo test --locked --release --manifest-path clients/Cargo.toml -p freefall-gate --test backtracking
```

## For each file

1. List the original tests and assertions that cover it. If there are none, say so and derive cases from the source.
2. Write the Rust tests with expected values from the original, not from the Rust output.
3. Cover each applicable case: valid, malformed, boundary, timeout, disconnect, denial, cancellation and platform error.
4. Run the tests and check that the expected names actually executed.
5. Break one expected value, confirm the test fails, then restore it.
6. Record the run with the guard:

```bash
python migration/guard.py run --track <rust-impl-path> --track <rust-test-path> -- cargo test <args>
```

## Safety assertions

Where the file touches these, assert that the forbidden effect did **not** happen:

- denied, stale or unconfirmed commands never reach the executor;
- dry-run and Guide mode post no input;
- no frames or audio leave the device before consent;
- missing confirmation UI fails closed;
- logs contain no secrets;
- no events or playback after shutdown beyond the documented contract.

## Platform tests

- macOS: `make test-macos` and `make test-protocol`.
- Linux: `make e2e-linux`, plus the CI PipeWire build for Wayland. Runtime cases need a compatible compositor.
- Windows: the `e2e_windows` invocation from CI, on an isolated desktop.

Tests can return early when `FREEFALL_WINDOWS_E2E` or `FREEFALL_LINUX_E2E` is unset. Check the logs that the backend really ran. Cross-compiling is not a runtime test.

## Final checks

```bash
python migration/guard.py run -- cargo fmt --manifest-path clients/Cargo.toml --all -- --check
python migration/guard.py run -- cargo clippy --manifest-path clients/Cargo.toml --workspace --all-targets --locked -- -D warnings
python migration/guard.py run -- cargo test --manifest-path clients/Cargo.toml --workspace --all-targets --locked
python migration/guard.py run -- cargo build --manifest-path clients/Cargo.toml --workspace --release --locked
python migration/guard.py check --final
```

Also run doctests, platform feature tests and release-mode timing checks. These host checks alone do not prove the migration is complete.
