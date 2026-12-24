# Follow-ups noticed during migration (not acted on; one line each)

- tests/test_gate_parity_fixture.py + tests/test_lines_parity_fixture.py docstrings reference `make parity-fixtures` and `clients/brain/gate/tests/pending_rust.json` regeneration flow — no such Makefile target exists in this checkout (dev-repo drift).
- The gate debug run ignores 2 timing tests (`every_deny_pattern_stays_linear_on_adversarial_repeats`, `the_growth_check_still_catches_a_quadratic_search`) that only run under `--release`; consider mirroring that gating in Rust CI docs.
- `clients/brain/lines/src/mapping.rs` doc comment claims `tests/parity.rs` checks the mapping — the parity suite actually covers parsing only; mapping is covered by its own unit tests (this session's review notes the distinction).
- Upstream moved from 9c4912d to 88520b2 between sessions; release notes said "version and release notes" — worth a diff pass before deep porting starts.
