# Freefall Rust Migration Plan

Status: **PARTIAL — C0 complete, C1 in progress (5/795 rows complete).** This plan
tracks the evidence-driven migration of Freefall to Rust per
`migration/PROMPT.md`. The ledger is `migration/ledger.csv` (795 rows, one per
original file). The three new-crate ports were produced by three dedicated
agents working in parallel (each isolated to its own crate; the workspace
members list was pre-registered centrally), then bookkept sequentially with
recorded receipts.

## Revision and environment

| Item | Value |
| --- | --- |
| Repository | clone of `github.com/walidboulanouar/freefall`, branch `main` |
| Original revision | `9c4912d` ("Safety: risk words in Hindi typed in Latin script (Hinglish)") |
| Inventory | 795 files: 582 legacy (Python/Swift/shell), 85 rust, 128 resource |
| Host (this workspace) | Linux x86_64 sandbox |
| Python | 3.12.16 (`/home/z/.venv/bin/python3`, pytest 9.0.2, httpx/jsonschema/PIL/websockets present) |
| Rust | 1.100.1 via rustup (`~/.cargo/bin`), clippy + rustfmt installed; crates.io reachable |
| CI pins (reference) | Rust toolchain 1.98.1, Python 3.12 (MSI job 3.13) — see `.github/workflows/ci.yml` |

Notes on the supplied inventory (OBSERVED): `migration/baseline.csv`,
`baseline.sha256` and `ledger.csv` were supplied with the workspace. All 795
baseline hashes were independently re-verified against this checkout: 0
mismatches, 0 missing files, `baseline.csv` digest matches `baseline.sha256`.
The supplied ledger used the older 9-field schema; it was upgraded in place to
the v2 11-field schema (empty `test_names`/`receipts` columns added, all row
values preserved). `baseline.csv` bytes were NOT regenerated or modified. The
kit files installed here are the v2 kit (guard.py with `--track` receipts,
11-field ledger, checkpoints C0–C6) as provided in the task attachments; the
on-disk upload copies of `guard.py`/`PROMPT.md`/`README.md` were stale v1
files, so the v2 texts from the task message were installed verbatim
(verified: v2 `test_guard.py` requires the v2 guard API and passes only with it).

## Runtime entry points (from inspection)

- `pyproject.toml [project.scripts]`: `freefall = "freefall.cli:main"` — sole
  console script. `src/freefall/cli.py` (1956 LOC) builds subcommands
  run/doctor/models/replay/bench/serve/speech-model/mcp/update/notes;
  `__main__.py` adds `python -m freefall`.
- `freefall serve` (`server/__init__.py`) is the brain the native clients start
  (Windows packaging `freefall-brain.cmd`; macOS app bundles a venv brain).
- `freefall mcp` runs the MCP server (stdio or loopback HTTP + bearer token).
- Swift app (`app/Package.swift`), Rust clients (`clients/windows`,
  `clients/linux`) and the fixture app are separate build entry points.
- Rust workspace `clients/Cargo.toml`: members protocol, core, windows, linux,
  brain/pycompat, brain/gate, brain/lines; edition 2024, MSRV 1.85, exact
  `=x.y.z` pins only in `[workspace.dependencies]`.

## Checkpoint status

| Checkpoint | Status | Evidence |
| --- | --- | --- |
| C0 · Baseline and scope | **PASS** | Inventory verified (795/795 hashes), guard self-tests 23/23 OK, guard check OK, baseline receipts below |
| C1 · Protocol and shared behavior | **IN PROGRESS** | Baseline suites green; 5/795 rows complete: typed_text, audio/vad, brain/stream_guard (new crates) + act/mapping, act/keys (existing Rust verified) — receipts below |
| C2 · First Rust round trip | PENDING | needs Rust brain server process (later phase) |
| C3 · Brain and command line | PENDING | |
| C4 · Native clients | PENDING | |
| C5 · Cutover | PENDING | |
| C6 · Release candidate | PENDING | |

## Baseline results (this host, all recorded via `migration/guard.py run`)

| Command | Result | Receipt |
| --- | --- | --- |
| `python -m unittest discover -s migration -p test_guard.py` | PASS — 23 tests OK | `migration/evidence/20261223T195313206087Z.json` |
| `python migration/guard.py check` | PASS — Ledger structure OK: 0/795 complete | `migration/evidence/20261223T195313676501Z.json` |
| `python -m pytest -p no:cacheprovider tests/test_protocol_spec.py tests/test_gate_parity_fixture.py tests/test_lines_parity_fixture.py` (PYTHONPATH=src) | PASS — 26 passed in 52.90s | `migration/evidence/20261223T194033594589Z.json` |
| `cargo test --locked -p freefall-protocol --test spec` | PASS — 5 passed | `migration/evidence/20261223T194134112876Z.json` |
| `cargo test --locked -p freefall-client-core --test spec` | PASS — 4 passed | `migration/evidence/20261223T194134371373Z.json` |
| `cargo test --locked -p freefall-pycompat -p freefall-lines` | PASS — 56 tests ok across targets (units 35, parity 6, act_parity 7, lines units 8) | `migration/evidence/20261223T194150341831Z.json` |
| `cargo test --locked -p freefall-gate` | PASS — 14 run ok (13 parity 117.93s + 1 backtracking 55.67s; 2 timing tests ignored in debug by design) | `migration/evidence/20261223T194237411391Z.json` |
| `cargo test --locked --release -p freefall-gate --test backtracking` | PASS — 3 passed in 373.17s (LTO build; timing thresholds met on this host) | `migration/evidence/20261223T194540768362Z.json` |

Environment details: cargo invocations used `~/.cargo/bin` on PATH; the pytest
run used `PYTHONPATH=src` (the brain is importable without `pip install -e .`).
`cargo test --workspace` (full final gate) will additionally build
`freefall-windows` (compiles on Linux; real backends are `cfg(windows)` stubs)
and `freefall-linux` (x11rb/zbus build without system libs; the optional
`pipewire` feature is OFF by default and needs libpipewire + clang — not
installed here).

## Already-ported Rust (reuse surface — verified by the baseline suites above)

- `clients/brain/pycompat`: Python `str`/`re` semantics (fancy-regex with
  backtrack limit, Python 3.13 Unicode 15.1.0 tables).
- `clients/brain/gate`: safety-gate rule layer — deny patterns
  (`pypatterns.rs` byte-equal to Python's), verdicts, windows checks; guarded
  by 11 MB `gate_cases.json` parity fixture (44,349 text cases) +
  `backtracking.json`.
- `clients/brain/lines`: line grammar (`commands.py`), keys
  (`act/keys.py`), event planning (`act/events.py`), mapping
  (`act/mapping.py`), links (`open_links.py`), draw/elements parser halves;
  guarded by 6.5 MB `lines_cases.json` (21,037 lines) + `act_parity.rs`.
- `clients/protocol`: both sides of the v1 wire contract vs
  `protocol/freefall-protocol.v1.json`.
- `clients/core`: OS-neutral client (session, transport, consent, privacy,
  safety, media, lines, plan, backends, fakes, disclosure, owner, runner).

Gaps with no Rust counterpart yet (from crate inspection): the rest of
`safety/gate.py` (decider risk score, name floor, fast path), all of
`brain/loop.py`, `brain/prompt.py`, `brain/stream_guard.py`, `decide/*`,
`live/*`, `audio/*`, brain-side `capture/*`, `server/*`, `act` executor and OS
backends, `point/*`, `tasks/*`, `mcp/*`, and the Python top-level modules
(accounts, app_notes, app_status, catalog, cli, clock, config, console,
datadir, first_model, instant, platforms, privacy, providers, redact,
telemetry, tlds, typed_text, types, update).

## Dependency layers and ordered first queue (from import-graph analysis)

Layers (leaf → root): pure leaves (`types`, `tlds`, `platforms`, `clock`,
`console`, `typed_text`, `first_model`, `act/keys`, `audio/vad`,
`safety/killswitch`) → grammar/logic (`commands`↔`draw` (circular pair),
`instant`, `elements`, `act/events`, `act/mapping`, `open_links`,
`brain/stream_guard`, `telemetry`, `redact`) → OS/network adapters →
orchestration (`brain/loop`, `server/*`, `cli`).

Ordered queue for the next transactions (each gets a review under
`migration/reviews/`, a Rust crate or verified existing Rust, tests with
recorded receipts, and a ledger row):

1. `src/freefall/typed_text.py` → **COMPLETE** — crate `clients/brain/typed_text`
   (`freefall-typed-text`, 485-line port, 10 tests, receipt
   `migration/evidence/20261223T201225197567Z.json`, review
   `migration/reviews/src/freefall/typed_text.md`).
2. `src/freefall/audio/vad.py` → **COMPLETE** — crate `clients/brain/vad`
   (`freefall-vad`, 337-line port, 9 tests incl. real WAV fixtures and CPython
   RNG parity, receipt `migration/evidence/20261223T201225500307Z.json`, review
   `migration/reviews/src/freefall/audio/vad.md`).
3. `src/freefall/brain/stream_guard.py` → **COMPLETE** — crate
   `clients/brain/stream_guard` (`freefall-stream-guard`, 340-line port, 11
   tests incl. frozen oracle tables from the live Python module, receipt
   `migration/evidence/20261223T201225855035Z.json`, review
   `migration/reviews/src/freefall/brain/stream_guard.md`).
4. Reuse rows against existing Rust: `act/mapping.py` → **COMPLETE**
   (receipt `migration/evidence/20261223T201407320780Z.json`),
   `act/keys.py` → **COMPLETE** (receipt
   `migration/evidence/20261223T201423664786Z.json`), both verified by the
   lines parity fixtures. `open_links.py` and `tlds.py` **REMAIN OPEN**:
   OBSERVED by inspection that `clients/brain/lines/src/links.rs` ports only
   `link_error`; `instant_link` and the IANA TLD data have no Rust
   counterpart yet, so those rows stay pending until ported.
5. `console.py` (needs a Unicode-width strategy), `clock.py`,
   `audio/utterance.py`, `point/gestures.py`, `safety/killswitch.py`,
   `platforms.py`, `first_model.py`, `redact.py`, `decide/local.py`
   (coordinate with the existing `gate` crate), then the `commands`+`draw`
   pair, then the giants (`brain/loop.py` 3225, `safety/gate.py` 2897,
   `cli.py` 1956, `server/session.py` 1830) last.

Crate conventions for new members (mirroring `brain/lines`): `[package]` with
`name = "freefall-<x>"`, one-line description, the five
`*.workspace = true` inherited fields; deps referenced as
`foo.workspace = true`; exact pins only ever in the workspace table; rustfmt
`max_width = 120`; `//!` header naming the ported Python module(s) and guard
tests.

## Blockers and known gaps (honest record)

- No macOS host in this sandbox: Swift app build/tests (`make test-macos`),
  macOS GUI validation, `act/quartz`, `act/focus` runtime checks are BLOCKED
  here; native macOS CI evidence must come later from a capable host.
- No Windows desktop: `FREEFALL_WINDOWS_E2E` tests cannot run here
  (crate compiles on Linux; real backends are `cfg(windows)`).
- Linux X11/AT-SPI e2e (`make e2e-linux`) needs xvfb/at-spi2/dbus/GTK not
  installed here; the `pipewire` feature build needs libpipewire-0.3-dev +
  clang (not installed). These are NOT RUN, not failures.
- Final `cargo test --workspace --locked` includes the linux client — build
  works without system libs (x11rb/zbus are pure Rust), to be verified when
  the final gate is attempted.
- Live parity of anything needing a real screen/voice/provider is deferred
  to native CI per PROMPT rules (fakes/loopback only here).
- `clients/Cargo.toml` emits a pre-existing `unused workspace dependency
  'freefall-gate'` cargo warning (observed before any migration change).

## Resume protocol

1. `python3 migration/guard.py check` (must pass), read this plan and
   `migration/ledger.csv` (`grep in_progress migration/ledger.csv`).
2. Continue the queue above one file at a time; each transaction: set
   `in_progress`, write `migration/reviews/<source-path>.md`, port/verify,
   run `python3 migration/guard.py run --track <rs paths> -- cargo test
   --manifest-path clients/Cargo.toml -p <crate> --locked --test <t>`, fill
   the row (`action`, `rust_targets`, `rust_tests`, `test_names`,
   `receipts`, `review`, `notes`), set `complete`, re-run
   `python3 migration/guard.py check`.
3. Cargo is at `~/.cargo/bin` (add to PATH for guard runs); pytest needs
   `PYTHONPATH=src`.
4. Archive this file's checkpoint table as rows close; update the queue order
   when inspection corrects an assumption.
