Source path and symbol:
`src/freefall/audio/vad.py` (140 lines, sha256 `23500332aac68bec0857f7c38b206c19da6c990de9c8c0b924c1ce1f0c0a7517`, unchanged, matches the ledger) — module-level `rms_dbfs` (lines 22–30), `VADEvent` dataclass (lines 33–37), `EnergyVAD` dataclass with its state machine (defaults lines 42–61, property `_t` lines 63–65, `feed` lines 67–113, `utterance` lines 115–117, `_steady` lines 119–133, `flush` lines 135–140).

Rust path and symbol:
`clients/brain/vad/src/lib.rs` (337 lines, std-only, no crate dependencies) — `pub fn rms_dbfs(pcm: &[u8]) -> f64`, `pub struct VADEvent { kind: &'static str, pcm: Vec<u8>, t: f64 }`, `pub struct EnergyVAD` with `new()` (every dataclass default) plus one builder method per Python keyword argument (`rate`, `margin_db`, `min_db`, `start_ms`, `hangover_ms`, `noise_escape_ms`, `noise_escape_db`, `noise_steady_db`, `max_utterance_s`, `noise_db`), `feed`/`feed_with` (Python's keyword-only `emit_speech`), private `t()` (property `_t`), `steady()` (`_steady`), `utterance()`, `flush()`. The Python→Rust symbol table is in the crate's `//!` header. The private fields map one-to-one without the underscore (`voiced_samples`, `silent_samples`, `steady_samples`, `steady_lo`, `steady_hi`, `peak_db`, `active`, `buf`, `pre`, `total_samples`).

Contract or original observation:
- `rms_dbfs`: drop odd trailing bytes (`pcm[: len//2*2]`), empty or all-zero input → `-120.0`, otherwise `20 * log10(sqrt(sum(x²)/n) / 32768.0)`; OBSERVED from lines 22–30.
- `EnergyVAD.feed`: sample counting in integers (so fractional milliseconds survive across chunks); `voiced = db > max(min_db, noise_db + margin_db)`; noise-floor EMA `0.95*noise_db + 0.05*db` only while inactive and unvoiced; pre-roll keeps the last 10 fed chunks; onset at `voiced_samples*1000 >= start_ms*rate` opens the gate and snapshots the pre-roll; while active, hangover `silent_samples*1000 >= hangover_ms*rate`, noise escape `noise_escape_ms > 0 and steady_samples*1000 >= noise_escape_ms*rate` (which raises `noise_db` to `max(noise_db, steady_hi)`), and the 20 s cap `len(buf)/2/rate >= max_utterance_s` each close the utterance; `_steady` extends a quiet run only while voiced, within `noise_steady_db` of one level and at least `noise_escape_db` under the utterance peak; `flush` closes an open utterance. All constants ported exactly from lines 42–61: `rate=16000`, `margin_db=12.0`, `min_db=-45.0`, `start_ms=90`, `hangover_ms=500`, `noise_escape_ms=750`, `noise_escape_db=10.0`, `noise_steady_db=6.0`, `max_utterance_s=20.0`, `noise_db=-60.0`; plus the `-120.0` floor, the `0.95/0.05` EMA, the `[-10:]` pre-roll window, and `32768.0` full scale.
- Float parity: every float operation is f64 in the Python source's evaluation order (`_total_samples / rate` and `len(_buf)/2/rate` are Python int true divisions, mirrored as exact casts plus IEEE division; `20 * log10(sqrt(acc)/32768.0)` op-for-op). rms sum accumulates in i128 (exact like Python ints for any chunk that fits in memory; beyond 2⁵³ summed squares the pre-division rounding differs from Python's big-int true division — unreachable for audio frames, documented in the code).
- Python oracle baseline OBSERVED on this checkout: `PYTHONPATH=src python3 -m pytest -p no:cacheprovider tests/test_vad_empty_frame.py tests/test_vad_noise_escape.py` → `6 passed in 0.86s` (CPython 3.12.16).
- Cross-language differential OBSERVED: feeding the same synthesized inputs through both implementations produced identical event lists — Python/Python `[('start', 0.4), ('end', 2.08)]` etc. and Rust `[("start", 0.4), ("end", 2.08)]` for T1, T1b `[('start', 0.4), ('end', 2.08), ('start', 5.4), ('end', 6.84)]`, T1c `[('start', 0.4)]` (escape off), T2 `[('start', 0.4), ('end', 1.84)]`, T3/T4 `[('start', 0.4), ('end', 2.84)]`, and recorded ends 2.68 / 2.16 / 3.76 / 0.96 s for en_open_type / fr_open_type / ar_open_type / en_stop.

Test fixture and provenance:
- `tests/fixtures/voice/{en_open_type,fr_open_type,ar_open_type,en_stop}.wav` — the oracle's `say` fixtures; identity and hashes are recorded in `migration/baseline.csv` and OBSERVED unchanged via sha256sum: `en_open_type` `9d95d707…f059ea8`, `fr_open_type` `333f8e96…31d203a`, `ar_open_type` `7808af49…e0bb6b`, `en_stop` `1b4df401…4155eab`. Format OBSERVED with the stdlib `wave` module: PCM16 mono 16 kHz, data chunks 70002/54168/104022/16810 bytes, with a 4044-byte `FLLR` chunk between `fmt ` and `data`. The Rust test loads them through its own minimal std-only RIFF walker (chunk walk mirrors the `wave` reader; `FLLR` skipped) at `clients/brain/vad/tests/vad.rs`, located via `env!("CARGO_MANIFEST_DIR") + ../../../`.
- The oracle's `resample(pcm, rate, RATE)` is the identity here (all four fixtures are 16 kHz; `sources.py` lines 52–53 return the input when `src == dst`); the Rust test asserts `rate == 16000` and feeds the PCM unchanged. The general resampler belongs to the future `sources.py` transaction.
- Synthesized noise: the oracle's `fan()`/recorded mixes draw from CPython's `random.Random` (MT19937 + `Lib/random.py` `gauss`); the test reimplements it (init_by_array seeding, `random()` 53-bit draw, Box-Muller with the one-value cache) and OBSERVED bit-exact anchors from this checkout's CPython 3.12.16: `Random(1).random()` first four values, `Random(3).gauss(0,1)` first six, `Random(1).gauss(0,30)` first four, plus whole-stream fingerprints (sample count, sample sum, first/last three samples) for `tone(1.0)`, `fan(4.0)`, `fan(2.0, seed=4)`, `syllables(1.5, amp=1600)`, `silence(0.3)` and the four noisy recorded mixes — all asserted in the tests, so the Rust inputs are byte-identical to the Python oracles' inputs.

Cases (input, expected result, actual result, exact test name):
| Input | Expected | Actual | Test |
| --- | --- | --- | --- |
| rate=1000, start_ms=20, `b"\x00\x20"*10`; empty frames between; flush at end | feed(pcm)→[], feed(b"")→[], second feed → one `("start", 0.02)`, feed(b"")→[], flush → end with `pcm*2` | as expected (start t exactly 0.02) | `empty_frame_does_not_reset_speech_onset_or_repeat_partial` (mirror of `test_empty_frame_does_not_reset_speech_onset_or_repeat_partial`) |
| silence(0.3)+tone(1.0)+fan(4.0) at 16 kHz, 40 ms chunks | kinds `[start, end]`, end ∈ [2.0, 2.2]; same + tone(1.0)+fan(2.0, seed=4) → `[start, end, start, end]`; with noise_escape_ms=0 → `[start]` only | observed [start 0.4, end 2.08] / second pass [start 5.4, end 6.84] / held [start 0.4] — identical to Python | `a_fan_after_speech_ends_the_utterance` |
| silence(0.3)+tone(1.0)+silence(1.5) | kinds `[start, end]`, end ∈ [1.78, 1.86] | end 1.84 (Python 1.84) | `silence_still_ends_after_the_hangover` |
| silence(0.3)+tone(0.5)+syllables(1.5, amp=1600)+silence(1.0) | kinds `[start, end]`, end ≥ 2.78 | end 2.84 (Python 2.84) | `softer_speech_is_not_taken_for_noise` |
| silence(0.3)+tone(2.0)+silence(1.0) | kinds `[start, end]`, end ≥ 2.78 | end 2.84 (Python 2.84) | `speech_loud_sound_never_escapes` |
| the four WAV fixtures + 1.5 s silence + `Random(1)` gauss(0,30) noise, 40 ms chunks | exactly one end event, after the last window over −40 dBFS (`last` = 2.12 / 1.6 / 3.2 / 0.42 s) | ends 2.68 / 2.16 / 3.76 / 0.96 s — identical to Python | `recorded_speech_with_pauses_is_never_cut_before_it_ends` |
| `feed_with(pcm, false)` (Python `emit_speech=False`) and `utterance()`/idle `flush()` | INFERRED from `vad.py` lines 90–96/115–117/135–140: no speech snapshot, start pcm empty, utterance = pre-roll while open, flush closes with full pcm, idle flush `[]` | as inferred | `feed_without_speech_snapshot_and_idle_flush_follow_the_source` |
| CPython RNG + synthesized stream anchors (see provenance) | bit-exact / fingerprint match | matches | `synthesized_streams_match_cpython_exactly`, `recorded_noise_mixes_match_cpython_exactly` |

All six Python oracle test functions from the two files are covered by mirrors with the same inputs and the same assertion expressions. Oracle cases NOT covered, with reasons: none from these two files. Other Python tests that import this module — `tests/test_voice_snapshots.py`, `tests/test_audio_cli.py`, `tests/test_voice_e2e.py` and the other voice/audio tests — exercise `voice.py`/`sources.py`/the audio CLI, not `vad.py` alone; they belong to those files' own transactions.

Invocation and environment (OS, architecture, toolchain, target/features):
Linux x86_64 (kernel 5.10.134), rustc/cargo 1.100.1 (2026-11-25), clippy 0.1.100, edition 2024; CPython 3.12.16 (uv build) for the Python oracle baseline and RNG anchors. Commands run from the repo root, all OBSERVED:
- `PYTHONPATH=src python3 -m pytest -p no:cacheprovider tests/test_vad_empty_frame.py tests/test_vad_noise_escape.py` → 6 passed.
- `cargo test --manifest-path clients/Cargo.toml -p freefall-vad` (first run without `--locked`; it added the `freefall-vad v0.3.0` entry to `clients/Cargo.lock` — no dependencies, so no lock dependencies changed) → 8/8, later 9/9 passed.
- `cargo test --locked --manifest-path clients/Cargo.toml -p freefall-vad` → 9 passed, 0 failed.
- `cargo fmt --manifest-path clients/Cargo.toml -p freefall-vad` and `-- --check` → clean.
- `cargo clippy --manifest-path clients/Cargo.toml -p freefall-vad -- -D warnings` and `--all-targets` → exit 0 (the only warning shown is the pre-existing workspace-root `unused workspace dependency freefall-gate` note, not from this crate).
- Mutation check OBSERVED: corrupting one anchor (`64000` → `64001` in the `fan(4.0)` fingerprint) made `synthesized_streams_match_cpython_exactly` fail (`left: 64000, right: 64001`); restored and re-run green.

Receipt or native CI link:
recorded by orchestrator after this report.

Scope and result (PASS / FAIL / SKIP / BLOCKED / NOT RUN):
PASS (OBSERVED) — 9/9 named Rust tests green under `--locked`, fmt and clippy clean; all six Python oracle cases mirrored with byte-identical inputs (CPython RNG reproduced exactly) and identical event outcomes; originals untouched (hashes re-verified against the ledger/baseline).

Unverified cases, reason, and next runnable check:
- `emit_speech=False`, `utterance()` and idle `flush()` have no Python oracle test; covered only by the source-derived test above (INFERRED from `vad.py`). Next runnable check: the voice-pipeline transaction's port of `tests/test_voice_partial_cancel.py` / `tests/test_voice_e2e.py`, which drive `feed(pcm, emit_speech=partial_due)`, `utterance` and `flush` at the real boundary.
- `rms_dbfs`'s `-120.0` silence floor and odd-byte truncation are exercised implicitly (silence chunks stay unvoiced; empty frames return `[]`) but no oracle asserts the numeric value directly. Next runnable check: the `utterance.py` transaction (`SILENCE_DBFS = -55.0` windows over `rms_dbfs`) and `early.py` transaction, which call `rms_dbfs` directly.
- The `-120.0`-vs-`log10` domain edge (`math.log10(0)` raises in Python, Rust yields −∞) is unreachable for PCM16 input because the `acc <= 0` guard returns first (INFERRED); no test constructs it.
- Chunks whose squared-sample sum exceeds 2⁵³ (> ~8.4 M samples, i.e. > ~16.8 MB single feed) would round in Rust before the division while Python's big-int true division stays exact (documented in `rms_dbfs`); not reachable with real audio frames — no test.
- `resample` (used by the recorded-speech oracle) is ported only as the identity branch the fixtures hit; the full resampler stays unported. Next runnable check: the `sources.py` transaction, guarded by `tests/test_audio_resample.py`.
- `array("h")` is native-endian in Python and the port reads little-endian; identical on every platform Freefall targets (OBSERVED on this x86_64 host); a big-endian host would need revisiting.
- Observed caller quirk for the future `voice.py` port (not a `vad.py` behavior): `src/freefall/audio/voice.py:202` passes `vad.utterance` (the bound method object) where `utterance()` the call is clearly intended; flagged so the voice transaction doesn't blindly mirror it.

Re-verification 2026-12-24 (merge at 88520b2): the 2026-12-23 receipt's log
file was never committed by session 1 (`*.log` was gitignored then), so it
cannot be re-checked from the repository. The suite was rerun on the merged
tree under the upgraded guard with `--track` on this row's Rust paths:
receipt `migration/evidence/20261224T113027179447Z.json`, all named tests passing, inputs
unchanged.
