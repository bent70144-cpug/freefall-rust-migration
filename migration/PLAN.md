# Migration plan: Freefall → Rust

Working record for the conversion defined by `PROMPT.md`. Every claim below is
either OBSERVED this session (with the command or path) or explicitly marked
INFERRED / UNKNOWN / BLOCKED. Revision of record: `88520b2` ("Release 0.3.1:
version and release notes"), cloned 2026-12-24, clean tree. An earlier session
worked from `9c4912d`; upstream moved, so this baseline supersedes it and the
inventory was initialized fresh against `88520b2`.

## C0 · Baseline and scope (status: PASS on this host)

- Inventory: 798 files (`guard.py init`), 0 complete at baseline; now 1
  complete (`src/freefall/act/mapping.py`). Ledger structure OK (`guard.py check`).
- Guard self-tests: 23/23 PASS (`python -m unittest discover -s migration -p test_guard.py`).
- Platform/toolchain matrix (this host): Linux x86_64 sandbox; Python 3.12.16
  (project `.venv`, exact `pyproject.toml` pins); Rust 1.98.1 pinned per
  `Makefile` `RUST_TOOLCHAIN`, installed via rustup with
  `RUSTUP_HOME=/home/z/my-project/.rustup`, `CARGO_HOME=/home/z/my-project/.cargo`
  (export these for every cargo command; receipts record the command, the review
  records the environment). No macOS and no Windows host is available here.
- Scale (OBSERVED): Python brain `src/freefall/` 31,466 lines; Swift app 102
  files / 25,262 lines; existing Rust `clients/` 98 files / 33,908 lines;
  241 Python test files; packaging + scripts + CI prose throughout.
- Runtime entry points (OBSERVED): console script `freefall = freefall.cli:main`
  (`pyproject.toml`) with routes run | doctor | replay | bench | serve | mcp |
  update (`src/freefall/cli.py` docstring); the brain server runs over
  uvicorn/websockets; `clients/windows`, `clients/linux` are native clients;
  the macOS GUI is `app/` (Swift). First Rust round trip target (C2) is a Rust
  brain + existing Rust client over loopback with fake media.
- Baseline commands (receipts in `migration/evidence/`, all PASS on 2026-12-24):

| command | result | receipt |
| --- | --- | --- |
| `.venv/bin/python -m pytest -p no:cacheprovider tests/test_protocol_spec.py tests/test_gate_parity_fixture.py tests/test_lines_parity_fixture.py` | 26 passed | `20261224T110710778176Z.json` |
| `cargo test --locked -p freefall-protocol --test spec` | 5 passed | `20261224T110948337777Z.json` |
| `cargo test --locked -p freefall-client-core --test spec` | 4 passed | `20261224T111001869203Z.json` |
| `cargo test --locked -p freefall-pycompat -p freefall-lines` | 10+7 passed | `20261224T111014057982Z.json` |
| `cargo test --locked -p freefall-gate` | 35 passed; 1 passed 2 ignored (timing tests, release-only by design) | `20261224T111100372830Z.json` |
| `cargo test --locked --release -p freefall-gate --test backtracking` | 3 passed in 377s | `20261224T111404152434Z.json` |

- Known gaps / BLOCKED: no macOS host → Swift suite and macOS app runtime
  validation are BLOCKED (recorded per-row when reached); Windows/Linux runtime
  e2e return early without `FREEFALL_WINDOWS_E2E` / `FREEFALL_LINUX_E2E` (NOT
  RUN here); full Python suite beyond the three baseline files is NOT RUN in
  this session (next step: `.venv/bin/python -m pytest -p no:cacheprovider`
  full run to freeze the orange/red baseline); Swift tests NOT RUN (no macOS).

## Inventory map (OBSERVED line counts)

Python `src/freefall/` (31,466 total): brain/ 3,746 (loop.py 3,225, prompt.py 379);
safety/ 3,232 (gate.py 2,897); server/ 2,999 (session.py 1,830, dispatch.py 718);
providers/ 3,850 (chatgpt.py 962, gemini_live.py 784, gemini_computer_use.py 569);
live/ 2,468; act/ 1,701; audio/ 1,714; decide/ 1,148; point/ 904; mcp/ 224;
tasks/ 375; capture/ 698; cli.py 1,956; commands.py 720; draw.py 656;
config.py 628; update.py 595; bench_live.py 712; instant.py 444; plus 27 root
modules. Swift `app/`: 102 files / 25,262 lines (GUI, core/client libs, CLI
client, fixture app, tests). Existing Rust `clients/`: protocol, core, windows,
linux, brain/pycompat, brain/gate, brain/lines (98 files / 33,908 lines).

## Dependency graph and queue strategy

Layer order derived from imports and the parity fixtures (OBSERVED in
`clients/brain/lines/tests/parity.rs`, `tests/test_lines_parity_fixture.py`,
`tests/test_gate_parity_fixture.py`, `tests/test_protocol_spec.py`):

1. Already ported and fixture-verified (reuse rows, highest confidence):
   text/re compat (`brain/pycompat`), line parsing/commands/draw/keys/elements/
   links/events/mapping (`brain/lines`), safety gate (`brain/gate`), wire
   protocol (`protocol`, `core` specs).
2. Next dependency-light rows: `act/` input planning around mapping (events,
   backends), `decide/` policy wrappers, `tasks/`, `privacy.py`, `redact.py`,
   `console.py`, `clock.py`, `platforms.py`, `typed_text.py` — each verified
   against ported Python tests.
3. Then config/state (`config.py`, `datadir.py`, `accounts.py`), provider
   adapters (each behind a scripted loopback server per `tests/test_providers.py`
   patterns), session/dispatch (`server/`), brain loop (largest single file,
   3,225 lines; slice after providers+decide exist), live/audio (device seams),
   capture, CLI, updater, telemetry/bench, MCP.
4. macOS GUI (`app/`) after the brain boundary is Rust: prove a small compiled
   Rust+OS-API slice on a macOS host before the full UI (BLOCKED until a
   macOS host exists; do not placeholder it).
5. Build/release: port imperative release scripts to a Rust `xtask`; packaging
   and CI get their own rows at cutover.

Queue rule (from PROMPT.md): one `in_progress` row at a time; pick each next
row by actual imports of the pending set; blocked rows record the exact missing
prerequisite.

## Crate layout (keep `clients/` canonical)

Keep the workspace at `clients/` (no move observed to justify otherwise). New
brain code lands as additional `clients/brain/*` crates (or members inside the
existing ones where cohesive): `brain/act`, `brain/decide`, `brain/providers`,
`brain/server`, `brain/loop`, `brain/cli`, `brain/config`, plus a top-level
`freefall` binary crate wiring the CLI. Reuse `protocol`, `core`, `pycompat`,
`gate`, `lines` as-is. Lockfile stays committed; new deps must be pinned and
justified per row review.

## Test strategy

- Python tests are the oracle: keep them read-only; port their assertions into
  Rust tests at the same boundaries (fake transports, loopback servers, temp
  dirs — never real credentials, screens, or input).
- Differential evidence pattern proven this session for `mapping.py`: same
  inputs through Python and Rust, value-identical outputs, plus mutation check
  (break one expected value → test fails → restore → passes).
- Parity fixtures (`gate_cases.json`, `lines_cases.json`) are frozen oracles;
  never regenerate to hide a mismatch; `pending_rust.json` exceptions only
  shrink.
- Receipts: `guard.py run --track <impl.rs> --track <test.rs> -- cargo test ...`
  so receipts scope to the row's files.

## Release/CI changes (planned, not yet started)

- Port `scripts/` imperative build/release logic to a Rust `xtask` crate with
  documented commands; keep declarative YAML/plists/Makefile-style metadata.
- Replace `FREEFALL_PYTHON`-dependent transitional tests with explicit Rust
  fixtures; make native CI jobs fail on missing prerequisites instead of
  skipping silently.
- Final host checks per `TEST.md` (fmt/clippy/test/build receipts) gate C6.

## Checkpoints

| Checkpoint | Status | Evidence |
| --- | --- | --- |
| C0 baseline/scope | PASS (this host) | receipts above; matrix and gaps recorded |
| C1 protocol & shared behavior | IN PROGRESS — existing parity suites green; remaining parity exceptions to be reconciled row-by-row | baseline receipts |
| C2 first Rust round trip | NOT RUN | needs brain server slice + fake provider |
| C3 brain & CLI | NOT RUN | queue layers 2-3 |
| C4 native clients | NOT RUN | macOS BLOCKED (no host) |
| C5 cutover | NOT RUN | |
| C6 release candidate | NOT RUN | |

## Completed rows so far (5/798)

Session 1 (2026-12-23, merged from `bent70144-cpug/freefall-rust-migration`
`598fe76`, re-verified under this session's guard after the merge):

- `src/freefall/typed_text.py` — port to `clients/brain/typed_text` (10 tests) — review `migration/reviews/src/freefall/typed_text.md`.
- `src/freefall/audio/vad.py` — port to `clients/brain/vad` (9 tests, WAV fixtures, CPython RNG parity) — review `migration/reviews/src/freefall/audio/vad.md`.
- `src/freefall/brain/stream_guard.py` — port to `clients/brain/stream_guard` (11 tests, frozen oracle tables) — review `migration/reviews/src/freefall/brain/stream_guard.md`.
- `src/freefall/act/keys.py` — port verified against existing `clients/brain/lines/src/keys.rs` + `tests/act_parity.rs` — review `migration/reviews/src/freefall/act/keys.md`.

Session 2 (2026-12-24, this checkout at `88520b2`):

- `src/freefall/act/mapping.py` — port (Rust already present, verified this
  session): review `migration/reviews/src_freefall_act_mapping.md`; receipts
  `20261224T112353967380Z.json` (cargo, tracks mapping.rs),
  `20261224T112414099167Z.json` (Python oracle, 3 passed); differential run
  12/12 value-identical; mutation check failed-then-passed.

Open rows carried from session 1: `src/freefall/open_links.py` (only
`link_error` is ported in `links.rs`; `instant_link` and the TLD list are not)
and `src/freefall/tlds.py`. Both stay `pending` until ported.

## Deviations and environment notes

- Merge reconciliation (2026-12-24): session 1's commits (kit + 4 completed rows
  with new Rust crates) were merged into this session's checkout at `88520b2`;
  ledger = session 2's 798-row baseline + session 1's four grafted dispositions;
  both mapping reviews kept; grafted receipts re-validated under this session's
  guard before the merge commit.
- Kit reconciliation (reported): the uploaded `guard.py` predated the uploaded
  `test_guard.py` and `PROMPT.md` (which document `--track`, scoped receipts,
  `test_names`/`receipts` ledger fields, one-`in_progress`, zero-test
  rejection). `guard.py` was upgraded to that contract; all 23 self-tests now
  pass. The ledger was initialized once against the unchanged source tree.
- Sandbox was recycled between sessions: repo re-cloned at `88520b2`; toolchain
  and `.venv` rebuilt; no prior receipts survived, so the baseline above is the
  current record of truth.
- Bookkeeping note: `.gitignore` gained `!migration/evidence/*.log` so receipt
  digests stay verifiable in git.
