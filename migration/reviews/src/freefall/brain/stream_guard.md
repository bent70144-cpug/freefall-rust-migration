Source path and symbol:

- `src/freefall/brain/stream_guard.py` — `StreamGuard` (public: `feed`, `missing` property, attributes `text`, `attempt`, `repeats`, `reordered`, `restarts`, `diverged`; private: `_got`, `_pending`, `_drain`, `_emit`, `_stop`) and `MAX_PENDING = 256` (line 29). Read in full (127 lines).
- Consumed type: `src/freefall/providers/base.py` — `Delta(str)` with `.offset`, `.attempt`, constructor `Delta(text, offset, attempt=0)` (lines 45–58). Only the `Delta` definition read, as instructed.
- One caller: `src/freefall/brain/loop.py` — `StreamGuard()` at 2220, `guard.feed(raw_chunk)` at 2229, `guard.diverged` printed/logged at 2230–2231, `guard.missing` at 2251–2254, `guard.text` at 2256, `guard.repeats/reordered/restarts` in telemetry at 2313–2315. That is the whole consumed surface.
- Test oracle: `tests/test_stream_repeats.py` (290 lines, read in full). Stream generator: `src/freefall/providers/fake.py` — `unreliable(text, chunk, seed, restart_after=None)` (lines 32–56).

Rust path and symbol:

- `clients/brain/stream_guard/src/lib.rs` — `MAX_PENDING`, `Delta { text, offset, attempt }` (+`Delta::new`/`Delta::with_attempt`), `Chunk { Plain, Delta }` (+`Chunk::text()`, `From<&str>/<String>/<Delta>`), `StreamGuard` (public fields `text`, `attempt`, `repeats`, `reordered`, `restarts`, `diverged`; private `got`, `pending`; methods `new`, `missing`, `feed`, private `drain`, `emit`, `stop`). The crate header documents the full Python-symbol→Rust-symbol table.
- Tests: `clients/brain/stream_guard/tests/stream_guard.rs` — ports of the oracle's `_through` helper and `providers.fake.unreliable`, including Python's `random.Random` (MT19937 with CPython's `init_by_array` seeding, `random()`, `randrange`) so the tests feed the oracle's exact streams; frozen `NO_RESTART`/`RESTART` tables pin them.

Contract or original observation (all OBSERVED by reading the cited files):

- Each streamed line runs once: repeats dropped, out-of-order buffered, restart handled, divergence flagged (`stream_guard.py` module docstring, lines 1–23).
- `feed` on a plain `str` chunk appends to `_got` and emits (lines 52–54) — intended repeats pass through.
- A chunk whose `attempt` is older than the current one is dropped as a repeat (55–57); a newer attempt restarts: `attempt` updated, `restarts += 1`, `_got = ""`, `_pending.clear()` (58–62).
- Negative offset → stop "a chunk with a negative offset" (63–65).
- Fully-covered chunk (same offset span) must agree text-wise, else stop "the same part of the reply arrived with different text"; agreement counts as a repeat (66–73).
- Chunk ahead of a gap: stored in `_pending` (offset→text) unless already there (then repeat), capped at `MAX_PENDING` ("too many chunks out of order"), `reordered += 1` (74–83).
- Overlapping chunk must extend `_got` textually, then `_drain`, then `_emit` (84–88).
- `_drain` (90–106): per outer round, `ready = [o for o in _pending if o <= have]`, `if not ready: return`, walk `sorted(ready)`, re-reading `len(self._got)` for every chunk; disagreement stops.
- `_emit` (108–122): the new part of this attempt beyond `self.text`, only if this attempt's text starts with everything already passed on; otherwise stop "the model started its reply over with different lines".
- `_stop` (124–127) records `diverged`, clears `_pending`, returns ""; once diverged, `feed` returns "" (50–51). These exact `why` strings are observable (loop.py 2231 prints and logs `guard.diverged`; the oracle asserts `"different lines" in g.diverged` and `g.diverged == "too many chunks out of order"`).
- All offsets/lengths are Python `str` code points (`len(s)`, `s[a:b]`, `s[a:]`, `s[:b]`); the port uses `freefall-pycompat::text::{len, prefix, suffix}` (OBSERVED: `clients/brain/pycompat/src/text.rs` lines 85–104 slice by code point, clamping like Python).

Test fixture and provenance:

- Oracle assertions: `tests/test_stream_repeats.py`, read in full; every guard-alone case mirrored below with the same delta sequences and expected values.
- Frozen `NO_RESTART`/`RESTART` tables in `tests/stream_guard.rs`: produced 2026-12-23 (19:5xZ) by `PYTHONPATH=src python3` driving the checkout's own `freefall.providers.fake.unreliable(PLAN, 4, seed[, restart_after=6])` for seeds 0..=39 and 0..=19 (Python 3.12.16, Linux x86_64), emitted as (offset, attempt) pairs — every chunk's text is `PLAN[o..o+4]` clamped, as `unreliable` cuts it. `unreliable_streams_match_the_python_oracle` compares the Rust generator's full `Vec<Chunk>` against them, so the MT19937/`unreliable` port is pinned to the oracle's exact streams.
- Dev-time differential probe (not committed): 4000 randomized chunk streams (mixed plain/`Delta`, gaps, back-overlaps, restarts, negative-offset cases, one 260-chunk MAX_PENDING case) generated with the live Python `StreamGuard` (`random.Random(20231223)`) and replayed through the Rust guard comparing `out`, `text`, `repeats`, `reordered`, `restarts`, `missing`, `diverged`. Probe test `python_guard_agrees_on_every_case`: 1 passed (4000/4000 cases agree; 1599 cases diverged, 675 with held-back chunks, 5414 reordered events, 1263 restarts). The generated probe file (1.3 MB) was deleted after the run; committed evidence stays the oracle tables.
- Mutation check (OBSERVED): with `"click 1 1\n"` → `"click 1 2\n"` in one expected value and one frozen offset `(0,0)` → `(4,0)` changed, `the_same_offset_with_other_text_is_not_trusted` and `unreliable_streams_match_the_python_oracle` both FAILED (assertion output read); restored, suite green again.

Cases (input, expected result, actual result, exact test name). All Rust results below are OBSERVED from the passing `cargo test` run; expected values are the oracle's own assertions (OBSERVED from `tests/test_stream_repeats.py`):

- Oracle `test_unreliable_delivery_comes_out_once_and_in_order` (seeds 0..40): `unreliable(PLAN, 4, seed)` — joined chunks ≠ PLAN; guard emits exactly PLAN; `missing == 0`; `diverged` none; `repeats + reordered > 0`. Same assertions, seeds 0..40, one loop. PASS — `unreliable_delivery_comes_out_once_and_in_order`.
- Oracle `test_a_reply_started_over_runs_only_what_is_new` (seeds 0..20): `unreliable(PLAN, 4, seed, restart_after=6)` — emits PLAN, `restarts == 1`, no divergence. PASS — `a_reply_started_over_runs_only_what_is_new`.
- Oracle `test_a_restart_with_other_lines_is_not_trusted`: `[Delta("click 100 200\n",0), Delta("type ",14), Delta("click 999 999\n",0,attempt=1)]` — emits `"click 100 200\ntype "`, `diverged` contains "different lines". PASS — `a_restart_with_other_lines_is_not_trusted`.
- Oracle `test_the_same_offset_with_other_text_is_not_trusted`: `[Delta("click 1 1\n",0), Delta("click 2 2\n",0)]` — emits `"click 1 1\n"`, diverged. PASS — `the_same_offset_with_other_text_is_not_trusted`.
- Oracle `test_a_gap_that_never_fills_holds_back_what_follows`: `[Delta("click 1 1\n",0), Delta("click 3 3\n",20)]` — emits `"click 1 1\n"`, `missing == 1`. PASS — `a_gap_that_never_fills_holds_back_what_follows`.
- Oracle `test_late_chunks_from_a_replaced_attempt_are_dropped`: `[Delta("click 1 1\n",0,1), Delta("click 1 1\n",0,0)]` — emits `"click 1 1\n"`, `repeats == 1`. PASS — `late_chunks_from_a_replaced_attempt_are_dropped`.
- Oracle `test_plain_text_passes_through_including_intended_repeats`: `["scroll 1 1 0 300\n", "scroll 1 1 0 300\n"]` — both lines pass. PASS — `plain_text_passes_through_including_intended_repeats`.
- Oracle `test_pending_chunks_are_bounded`: 300× `Delta("x", 10+i)` — `diverged == "too many chunks out of order"` (MAX_PENDING=256, read from source line 29). PASS — `pending_chunks_are_bounded`.
- Source-derived negative cases (branches at stream_guard.py lines 50–51 and 63–65; the oracle does not name them): negative offset stops with the exact message; post-divergence feeds return "" and state is frozen. PASS — `a_chunk_with_a_negative_offset_is_not_trusted`, `a_diverged_guard_passes_nothing_on`.
- Generator parity: Rust `unreliable` reproduces the Python oracle's streams for all 60 seeds. PASS — `unreliable_streams_match_the_python_oracle`.

Invocation and environment (all OBSERVED, run from the repo root):

- Linux x86_64, rustc 1.100.1 (20ddd0171 2026-11-25), cargo 1.100.1 (3acc79c0c 2026-11-05), workspace `clients/Cargo.toml` (edition 2024, MSRV 1.85), package `freefall-stream-guard` v0.3.0, no features, no dependencies beyond `freefall-pycompat`.
- `$HOME/.cargo/bin/cargo test --manifest-path clients/Cargo.toml -p freefall-stream-guard` (first run without `--locked` so `clients/Cargo.lock` gained the new member — `freefall-stream-guard` now at Cargo.lock line 539) → 11 passed, 0 failed (`tests/stream_guard.rs` target; lib and doc-test targets report 0 tests, as the crate has no inline tests).
- `$HOME/.cargo/bin/cargo test --manifest-path clients/Cargo.toml -p freefall-stream-guard --locked` → 11 passed, 0 failed (re-run after the lock update and again after fmt).
- `$HOME/.cargo/bin/cargo fmt --manifest-path clients/Cargo.toml -p freefall-stream-guard` then `-- --check` → clean.
- `$HOME/.cargo/bin/cargo clippy --manifest-path clients/Cargo.toml -p freefall-stream-guard --all-targets --locked -- -D warnings` → exit 0. Cargo emits one pre-existing workspace-root warning ("unused workspace dependency `freefall-gate`", clients/Cargo.toml line 21) that belongs to the workspace manifest, not this crate; it is outside the files this transaction may edit.
- Oracle-side provenance runs: Python 3.12.16 (`/home/z/.venv/bin/python3`) via `PYTHONPATH=src`, importing the untouched `freefall.providers.fake`/`freefall.brain.stream_guard`.

Receipt: recorded by orchestrator after this report.

Scope and result:

- Scope: the "the guard alone" section of `tests/test_stream_repeats.py` and every branch of `src/freefall/brain/stream_guard.py`, plus the exact `unreliable` streams the oracle's other sections feed through the brain.
- Result: PASS (OBSERVED) — 11/11 tests green under `--locked`, fmt clean, clippy `-D warnings` exit 0, Cargo.lock updated. The Python original is untouched and remains the oracle.
- Ambiguities resolved (with source citations):
  - Python's dynamic `str | Delta` argument → Rust `enum Chunk` + `impl Into<Chunk> for &str/String/Delta`, so `feed` stays one entry point like Python's single `feed` (stream_guard.py lines 48–54).
  - `MAX_PENDING = 256` taken from stream_guard.py line 29, not guessed.
  - Counters `u64` (Python unbounded ints; no reachable overflow — 2^64 feeds).
  - `_pending: dict[int, str]` → `BTreeMap<usize, String>`: Python's drain iterates `sorted(ready)` and `get`/`in` are order-independent, so sorted key order is the exact behaviour.
  - One `expect` (`usize::try_from(offset)` after the `offset < 0` check, lib.rs): unreachable by construction on the workspace's 64-bit targets (reviewed per the prompt's unwrap rule); a hypothetical offset > `usize::MAX` (32-bit target only) would panic where Python's big ints continue — out of reach for real replies.
  - `diverged` messages copied byte-for-byte (they reach logs, feedback and the oracle's substring/equality assertions).
  - The oracle's delta streams are ASCII, so code-point vs byte indexing cannot diverge there; the port still counts code points everywhere via pycompat, and the dev-time differential probe used ASCII text — non-ASCII code-point paths rest on pycompat's own tests (OBSERVED: pycompat text.rs lines 227–228 assert code-point `prefix`/`suffix` on "héllo"). INFERRED from those: code-point handling is faithful for non-ASCII streams; no non-ASCII case is pinned in this crate's oracle.

Unverified cases, reason, and next runnable check (each maps to an oracle test NOT yet covered):

- `test_the_brain_runs_each_line_once_from_an_unreliable_provider` (seeds 0..12), `test_a_reply_that_starts_over_does_not_click_again`, `test_a_reply_that_starts_over_with_another_plan_stops_the_turn`, `test_lines_after_a_lost_chunk_never_run` — need the brain turn loop and FakeProvider wiring (`brain/loop.py`, not ported). The guard-level semantics they exercise are covered by the cases above (same `unreliable` streams, restart and gap behavior); the integration is not. Next check: port the brain loop's turn loop, then re-drive these through a scripted unreliable Rust provider and assert the same clicks/typed/timings.
- Live calls: `test_a_live_tool_call_delivered_again_runs_once` — exercises `freefall.live.agent` LiveAgent tool-call dedup, not this module (it never touches StreamGuard); belongs to a future live-agent transaction.
- Codex calls: `test_a_codex_tool_call_delivered_again_runs_once`, `test_a_codex_retry_continues_the_reply_and_a_second_press_tab_still_runs`, `test_a_new_line_after_a_codex_retry_does_not_end_the_turn`, `test_a_call_codex_delivers_again_after_a_retry_still_runs_once`, `test_chat_text_from_a_failed_codex_attempt_is_dropped` — need `providers/chatgpt.py`'s Codex adapter (Delta emission, willRetry continuation), which is not ported. The guard behaviors involved (attempt restart continuing the reply, same-offset dedup) are covered by the guard-alone cases; the adapter is not. Next check: port the Codex adapter and re-run those delta sequences through it into a Rust `StreamGuard`.
- Nothing was left as a placeholder: no `todo!()`, `unimplemented!()`, or fake-success paths exist in the crate (OBSERVED by reading the final lib.rs).

Re-verification 2026-12-24 (merge at 88520b2): the 2026-12-23 receipt's log
file was never committed by session 1 (`*.log` was gitignored then), so it
cannot be re-checked from the repository. The suite was rerun on the merged
tree under the upgraded guard with `--track` on this row's Rust paths:
receipt `migration/evidence/20261224T113028048575Z.json`, all named tests passing, inputs
unchanged.
