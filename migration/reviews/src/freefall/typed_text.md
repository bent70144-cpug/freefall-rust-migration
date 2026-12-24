# Review: `src/freefall/typed_text.py` → `freefall-typed-text`

Source path and symbol:
  `src/freefall/typed_text.py` (183 LOC, read in full before the port) — module
  globals `MAX_VALUES`, `MIN_VALUE_CHARS`, `WORD_ONLY_BELOW`, `KINDS`, `_lock`,
  `_values`, `_pattern`, `_QUOTES`, `_TYPE_LINE`, `_TYPE_BARE`, `_PLACEHOLDER`;
  functions `kind_of`, `_luhn`, `placeholder`, `_known_kind`, `remember`,
  `forget_all`, `_value_pattern`, `_line`, `scrub`, `scrub_obj`; classes
  `ScrubbedStream`; `scrub_console`.

Rust path and symbol:
  Crate `clients/brain/typed_text` (`freefall-typed-text`, workspace member
  registered by the orchestrator in `clients/Cargo.toml`; `Cargo.toml` here
  adds only `serde_json.workspace = true` for `scrub_obj`'s JSON values).
  `clients/brain/typed_text/src/lib.rs` — the crate header documents the
  Python-symbol→Rust-symbol map line by line: the module globals `_values` +
  `_lock` + `_pattern` are the `TypedText` struct (`Mutex` of `Values`);
  `type_line()`/`type_bare()`/`placeholder_pattern()` hold the `_TYPE_LINE`
  (re.I) / `_TYPE_BARE` (re.M) / `_PLACEHOLDER` patterns — the Python pattern
  text byte-for-byte, compiled through `freefall-pycompat`'s `PyRe`
  (Python `re` semantics on fancy-regex: the `(?<=: )`/`(?<=  )`/`(?<!\w)`
  lookbehinds, the groups, IGNORECASE including Python's `İ`/`ı` quirk on
  "wr**i**te", MULTILINE `^`); `closing_quote` is `_QUOTES`; `re_escape` is
  Python 3's `re.escape` (sre's `_special_chars_map`, so a remembered value
  full of metacharacters or a `\1` that would read as a backreference matches
  literally — OBSERVED against the Python module, see the cases table);
  `kind_of`/`luhn` are the free functions; `TypedText::{remember, forget_all,
  known_kind, placeholder, value_pattern, line_repl, scrub, scrub_obj,
  scrub_obj_keep}` are the module functions; `global()` + the free
  `remember`/`scrub`/`scrub_obj`/`scrub_obj_keep`/`forget_all`/`placeholder`
  are the process-wide module-level entry points; `ScrubbedStream<W>` is the
  `ScrubbedStream` text-stream wrapper (an `io::Write`), `inner()`/`into_inner()`
  its `__getattr__` delegation. `scrub_console` is not ported — see
  Unverified cases.

Contract or original observation:
  The module docstring and code (OBSERVED, `src/freefall/typed_text.py:1-183`):
  `scrub` replaces (1) the value of every `type`/`write` line — quoted
  (`type "..."`, `type #N "..."`, `write "..."`) anywhere, unquoted
  (`type x`, `type: x`, `type #3 x`) where a command line stands (line start
  after bullets, after ": ", after two spaces), also a line that was refused,
  and (2) every value this brain typed or was asked to type, wherever it
  appears — with `[typed N chars: kind]`. The kind is `password` for a
  password field, `credential`/`payment` for those gate rules, `card number`
  for 13–19 digits passing the Luhn checksum, `text` otherwise. Values are
  held in memory only, the newest `MAX_VALUES` (512; the oldest is dropped
  first — OBSERVED with the Python module), never written. Titles/notes
  storage is TaskStore's behavior (not this module — see Unverified cases).
  Telemetry (OBSERVED, `src/freefall/telemetry.py:45-47`) writes every event
  through `scrub_obj(fields)` and `scrub(str(o))`.

Test fixture and provenance:
  Python oracle `tests/test_typed_text_not_stored.py` (286 LOC, read in full).
  The unit-level assertions were executed against the original Python module
  itself before porting (Python 3.12.16, `PYTHONPATH=src python3` heredoc
  probes, commands and outputs recorded below); source-derived cases not in
  the oracle (the 512 cap eviction order, `scrub_obj`'s `keep`, multiline
  type lines, 13/19-digit card boundaries, the placeholder singular, a
  metachar/backref value, an NBSP-spaced card) were first OBSERVED by running
  the Python module and only then written as Rust expectations. No fixtures
  were generated; the Rust tests are the ported assertions.

Cases (input, expected result, actual result, exact test name) — all actual
results OBSERVED from `cargo test` output below, expectations OBSERVED from
the Python module unless marked INFERRED (from reading the port's source):

| Input | Expected (source) | Actual | Test |
| --- | --- | --- | --- |
| `type "hunter2"` → `type [typed 7 chars: text]` (oracle L60) | same | same | `type_lines_keep_only_length_and_kind` |
| `type #3 "hunter2" (ok)`, `write: “smart quotes”`, `cmd 1.2  type "unterminated`, `type "4111 1111 1111 1111"` → card number, `rejected: 'type "abc"' (too long)`, `press cmd+t` unchanged, `""`, already-scrubbed line unchanged (oracle L61-68) | same | same | `type_lines_keep_only_length_and_kind` |
| `type hunter2x` / `type: hunter2x` / `type #3 hunter2x` / `confirm: type hunter2x` / `cmd 1.2  type ok` / `- write hi`; prose and an already scrubbed line stay (oracle L151-159) | same | same | `unquoted_type_lines_are_scrubbed_where_a_command_stands` |
| `remember(PASSWORD, "password")`; scrub a done-summary mentioning it twice (oracle L72-74) | both occurrences `[typed 17 chars: password]` | same | `remembered_value_scrubbed_wherever_it_appears` |
| weaker kind never wins: `remember(PASSWORD, "text")` after `password` (oracle L76-77) | stays `[typed 17 chars: password]` | same | `remembered_value_scrubbed_wherever_it_appears` (also `typed_values_scrubbed_with_kind_and_length`: payment re-remembered as text stays payment) |
| short values: `undone, done.` → word-only; `ok then` unchanged; `type "ok"` scrubbed (oracle L79-82) | `undone, [typed 4 chars: text].` etc. | same | `remembered_value_scrubbed_wherever_it_appears` |
| `scrub_obj({"a": [PASSWORD, 3, ("x", PASSWORD)]})` (oracle L83-85; tuple→list) | nested scrub, `3` stays | same (as JSON arrays) | `remembered_value_scrubbed_wherever_it_appears` |
| value `(a|b)* . [x] {2}` and `code\1and\2` remembered (source: `_value_pattern`'s `re.escape`; Python probe) | `see [typed 16 chars: text] now`, `x [typed 11 chars: text] y` | same | `remembered_value_scrubbed_wherever_it_appears` |
| `kind_of("4111 1111 1111 1111")`, `kind_of("4111 1111 1111 1112")` (oracle L95) | `card number`, `text` (checksum fails) | same | `luhn_card_number_detected_as_card` |
| 13/19-digit Luhn-valid `4222222222222`, `4111111111111111110`; 12/18-digit `422222222222`, `411111111111111111` (Python probes) | card number / text | same | `luhn_card_number_detected_as_card` |
| hint handling: `kind_of("lunch with Priya", "payment"/"bogus")`; NBSP-spaced card (Python probes) | payment / text / card number | same | `luhn_card_number_detected_as_card` |
| `placeholder` singular/plural, explicit kind verbatim (Python probes; oracle L146-147 exercises 1 char via OSEvent only) | `[typed 1 char: text]`, `[typed 7 chars: payment]`, `[typed 2 chars: bogus]` | same | `typed_values_scrubbed_with_kind_and_length` |
| scrub naming payment/credential kinds (source) | `[typed 10 chars: payment] and [typed 11 chars: credential]` | same | `typed_values_scrubbed_with_kind_and_length` |
| `type one\ntype: two\nwrite three` (Python probe; MULTILINE `^`) | every line scrubbed, `type:` colon not written back | same | `multiline_type_lines_are_scrubbed_on_every_line` |
| `ScrubbedStream.write('cmd 1.1  type "PLAIN"\n')` (oracle L162-168) | inner holds `cmd 1.1  type [typed 24 chars: text]\n` | same | `scrubbed_console_passes_text_on_without_values` |
| 512 values + 1 (Python probe; `MAX_VALUES`, `popitem(last=False)`) | oldest dropped, 2nd and newest scrubbed; `forget_all` clears | same | `remember_drops_oldest_value_beyond_512` |
| `scrub_obj(obj, keep={"k"})` (source L174-183; Python probe) | kept key's value raw, others scrubbed | same | `scrub_obj_keeps_values_of_kept_keys` |
| module-level global store (source: module functions on `_values`) | remember/scrub/scrub_obj share one process store; `forget_all` clears | same | `global_instance_shares_remembered_values_like_the_python_module` |

Mismatch demonstration (OBSERVED, required check): the first `cargo test` run
failed `typed_values_scrubbed_with_kind_and_length` with
`left: "[typed 10 chars: payment] and [typed 11 chars: credential]" /
right: "...[typed 12 chars: credential]"` — the expected value was miscounted
by the port's author (the Rust side was right; `len("cred phrase") == 11`
confirmed with Python). Fixed to 11; rerun green.

Invocation and environment (OS, architecture, toolchain, target/features):
  Linux 5.10.134 x86_64; rustc 1.100.1 (20ddd0171 2026-11-25); cargo 1.100.1;
  edition 2024 (workspace), no features. From the repository root:
  1. `cargo test --manifest-path clients/Cargo.toml -p freefall-typed-text`
     (first run without `--locked`, so `clients/Cargo.lock` gained the
     `freefall-typed-text` member — OBSERVED: `Cargo.lock` now lists
     `name = "freefall-typed-text"`; the lockfile is updated, not committed —
     the orchestrator commits): 10 passed, 0 failed.
  2. `cargo test --locked --manifest-path clients/Cargo.toml -p
     freefall-typed-text`: 10 passed, 0 failed.
  3. `cargo fmt --manifest-path clients/Cargo.toml -p freefall-typed-text`
     and `-- --check`: clean (max_width 120 per `clients/rustfmt.toml`).
  4. `cargo clippy --manifest-path clients/Cargo.toml -p freefall-typed-text
     -- -D warnings` (also with `--all-targets`): exit 0, no warnings from
     this crate. (Cargo emits one pre-existing workspace-manifest warning
     `unused workspace dependency freefall-gate` from `clients/Cargo.toml`,
     which this transaction must not edit; it also appears for unrelated
     crates such as `freefall-lines`, so it is not a regression of this port.)
  Python oracle probes: `PYTHONPATH=src python3` (3.12.16), heredoc scripts,
  outputs quoted in the table above.

Receipt or native CI link:
  recorded by orchestrator after this report.

Scope and result (PASS / FAIL / SKIP / BLOCKED / NOT RUN):
  PASS (OBSERVED: commands 1–4 above ran and passed on this machine, Linux
  x86_64, rustc 1.100.1) for the unit-level scrubber, kind detection,
  remembered-values store, `scrub_obj`, `ScrubbedStream` and the module-global
  equivalent. Integration-level oracle checks are NOT RUN here (see below);
  they belong to the still-unmigrated callers. No fakes, no `todo!()`, no
  placeholder success: every branch of the Python module is ported except the
  ones listed below, each with its reason.

Unverified cases, reason, and next runnable check:
  - `scrub_console` (Python L165-171, called by `src/freefall/cli.py:1237,1822`):
    replaces `sys.stdout`/`sys.stderr` with a `ScrubbedStream` — a
    Python-interpreter-global swap with no direct Rust equivalent (Rust's
    `std::io::stdout` cannot be swapped process-wide). The Rust CLI port must
    wrap its own writers explicitly. Next runnable check: when
    `src/freefall/cli.py` is ported, assert its console output path goes
    through `ScrubbedStream` (e.g. an integration test writing a type line to
    the CLI's stdout handle).
  - Oracle `test_telemetry_and_task_store_write_no_value` (needs `Telemetry`,
    `read_run`, `TaskStore`): telemetry writes events through `scrub_obj` and
    `scrub` — the Rust telemetry port must call this crate the way
    `src/freefall/telemetry.py:45-47` does. Next runnable check: after
    `src/freefall/telemetry.py` and `src/freefall/tasks/__init__.py` are
    ported, run the oracle's scenario (event fields incl. a nested dict and
    an object's `str()`, a task note) and assert the run file and the sqlite
    file hold only placeholders.
  - Oracle `test_titles_are_never_scrubbed_with_typed_values` (needs
    `TaskStore`): titles are stored as asked — that is TaskStore's contract
    (`src/freefall/tasks/__init__.py:150`), not `scrub`'s; `scrub` itself has
    no title concept (OBSERVED: the Python oracle's own title text goes
    through `store.add` unscrubbed). Next runnable check: with the TaskStore
    port, assert `store.get(id).title == title` and the note round-trip.
  - Oracle `test_typed_events_print_as_their_length` (needs
    `freefall.act.events.OSEvent`): `OSEvent.describe()` prints
    `unicode(20 chars)` — that is the events module's behavior, not this
    module's. Next runnable check: with the `act/events` port, mirror the two
    describe() assertions.
  - Oracle `test_the_kind_comes_from_the_gate_reason` (needs
    `freefall.brain.loop.typed_kind`): `typed_kind(verdict.reason)` maps the
    gate's reason string to password/credential/payment. Only the
    `kind_of("4111 1111 1111 1112") == "text"` assertion of that oracle test
    is ported (in `luhn_card_number_detected_as_card`). Next runnable check:
    with the `brain/loop.py` port, mirror the four `typed_kind` assertions.
  - Oracle `test_recovery_hint_tells_the_planner_how_to_type_into_a_password_field`
    (needs `server.dispatch.RECOVERY_HINTS`): a constant check on an
    unmigrated module. Next runnable check: with the server dispatch port.
  - Oracle `test_cli_run_writes_no_typed_value` (needs the CLI run session,
    `run_request`): end-to-end file/output leak scan. Next runnable check:
    after the CLI port, run the script session and scan outputs/files.
  - Oracle `test_app_session_writes_no_typed_value` (needs the WebSocket
    `Hub`/session and FixtureApp element table): end-to-end leak scan.
    Next runnable check: after the server/session port, the same session flow.
  - `scrub(None) is None` / `remember(non-str)` (oracle L66; Python
    duck-typing guards): not representable in the typed Rust API (`&str`,
    `Value`); the ported equivalent is `scrub_obj`'s non-string values pass
    through unchanged (asserted in `scrub_obj_keeps_values_of_kept_keys` and
    `remembered_value_scrubbed_wherever_it_appears` — `3` stays `3`).
    INFERRED N/A, no runtime difference reachable through the Rust types.
  - Python's `str.isdigit()` in `kind_of` also accepts Numeric_Type=Digit
    characters (superscript/subscript digits) beyond Nd; for a 13–19-char
    value of those Python's `_luhn` raises `ValueError` on `int(ch)`
    (OBSERVED: `kind_of('²' * 13)` raises). The Rust port counts only decimal
    digits of any script, so such a value falls back to the hint kind instead
    of crashing the scrubber; no oracle test covers the input. Deliberate,
    documented deviation (privacy-safe direction: the value is still
    scrubbed as plain text).
  - `ScrubbedStream.write`'s return value: Python returns `len(s)` in
    characters (TextIO contract); the Rust `io::Write::write` returns the
    byte count of `buf` (Rust contract) and refuses invalid UTF-8 where
    Python's TextIO refuses bytes. Documented in the code; no oracle
    assertion observes the count.
  - `scrub_obj` on Python tuples returns lists; JSON values have only arrays,
    so the Rust port cannot observe the distinction. INFERRED N/A.
  - Concurrency: Python's `_lock` is a `threading.Lock` held per function;
    the Rust `Mutex` mirrors each function's critical section, and a
    poisoned lock (a panic in another thread while holding it) recovers the
    data instead of panicking — Python's `with` releases on unwind. No oracle
    test exercises threads here; the multi-threaded brain will when its loop
    is ported. INFERRED equivalent, recorded for the future integration.

Re-verification 2026-12-24 (merge at 88520b2): the 2026-12-23 receipt's log
file was never committed by session 1 (`*.log` was gitignored then), so it
cannot be re-checked from the repository. The suite was rerun on the merged
tree under the upgraded guard with `--track` on this row's Rust paths:
receipt `migration/evidence/20261224T113041551574Z.json`, all named tests passing, inputs
unchanged.
