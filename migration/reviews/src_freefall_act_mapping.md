# Review: src/freefall/act/mapping.py

Source path and symbol: `src/freefall/act/mapping.py` — `Mapping` (dataclass),
`Mapping.for_frame`, `Mapping.to_global`, `Mapping.to_shot`, `Mapping.scale_delta`.
Read in full: 48 of 48 lines (2026-12-24, revision 88520b2).

Rust path and symbol: `clients/brain/lines/src/mapping.rs` — `Mapping` (struct),
`Mapping::for_size`, `Mapping::to_global`, `Mapping::to_shot`, `Mapping::scale_delta`,
`round1`. Read in full: 107 of 107 lines.

Contract or original observation (OBSERVED from the Python source, lines 33-48):

- `to_global(x, y)`: clamps x to [0, shot_w-1], y to [0, shot_h-1]; returns
  `origin + (v + 0.5) * size_pt / shot`, each coordinate rounded to 1 decimal
  (`round(g, 1)`). The +0.5 is the pixel-centre convention.
- `to_shot(gx, gy)`: local = global - origin; returns `None` unless
  `0 <= lx < width_pt and 0 <= ly < height_pt`; otherwise truncating `int()`.
- `scale_delta(dx, dy)`: `dx * width_pt / shot_w`, `dy * height_pt / shot_h`, no rounding.
- `for_frame`: copies the frame's `DisplayGeometry` (or the 1:1 default when absent).

Test fixture and provenance: the Rust crate's own unit tests
(`round1_is_pythons_round`, `a_retina_secondary_display`) plus the Python oracle
tests `tests/test_act.py::test_retina_mapping_to_points`,
`test_secondary_display_with_negative_origin`, `test_mapping_from_frame`
(Python 3.12.16, project .venv). The lines parity fixture
(`clients/brain/lines/tests/fixtures/lines_cases.json`) covers the crate's parser
surfaces, not the coordinate math, so parity for this file is demonstrated by the
oracle tests plus a differential run below, not by parity.rs.

Differential experiment (2026-12-24, same host, identical inputs into both
implementations; Python via `.venv`, Rust via a /tmp probe crate linking
`freefall-lines`):

| input (both sides) | Python output | Rust output |
| --- | --- | --- |
| RETINA(1280,831,0,0,1512,982).to_global(640,415) | (756.6, 491.0) | (756.6, 491.0) |
| RETINA.to_global(0,0) | (0.6, 0.6) | (0.6, 0.6) |
| RETINA.to_global(5000,-5) | (1511.4, 0.6) | (1511.4, 0.6) |
| RETINA.to_shot(back) | (1279, 0) | Some((1279, 0)) |
| secondary(1280,720,-1920,-200,1920,1080).to_global(0,0) | (-1919.2, -199.2) | (-1919.2, -199.2) |
| secondary.to_shot(back) | (0, 0) | Some((0, 0)) |
| secondary.to_shot(10,10) | None | None |
| for_frame(DisplayGeometry(7,100,50,1000,500,2.0), Frame 500x250).to_global(250,125) | (601.0, 301.0) | (601.0, 301.0) |
| RETINA.scale_delta(10,20) | (11.8125, 23.634175691937426) | (11.8125, 23.634175691937426) |
| round(x,1) x in {0.25, 0.35, 2.675} | 0.2 / 0.3 / 2.7 | 0.2 / 0.3 / 2.7 |

12 of 12 outputs value-identical. The only textual difference is Rust's
`Some(...)` Option wrapper around tuples Python prints bare; values and `None`
agree. `round1` reproduces Python `round(x, 1)` ties-to-even on the shared inputs
(Rust unit test also asserts the negative-zero case).

Cases (exact test names):

- `mapping::tests::round1_is_pythons_round` — round(0.25,1)=0.2, round(0.35,1)=0.3,
  round(2.675,1)=2.7, round(-0.04,1)=-0.0 — PASS (cargo).
- `mapping::tests::a_retina_secondary_display` — clamping, negative secondary
  origin, to_shot round trip and off-display None — PASS (cargo).
- `tests/test_act.py::test_retina_mapping_to_points` — RETINA clamping + points — PASS (pytest).
- `tests/test_act.py::test_secondary_display_with_negative_origin` — negative origin — PASS (pytest).
- `tests/test_act.py::test_mapping_from_frame` — for_frame field copy — PASS (pytest).

Mutation check: `a_retina_secondary_display`'s expected `(-1439.5, 0.5)` was
deliberately changed to `(-1438.5, 0.5)`; the run failed
(receipt 20261224T112344370977Z, exit 101, `test result: FAILED. 0 passed; 1 failed`).
Value restored; rerun passed (receipt 20261224T112349362393Z, exit 0). The tests
observe the production path, not a mock.

Invocation and environment: Linux x86_64 sandbox; Python 3.12.16 (project .venv,
exact pyproject pins); Rust 1.98.1 via rustup (RUSTUP_HOME=/home/z/my-project/.rustup,
CARGO_HOME=/home/z/my-project/.cargo); repository at revision 88520b2.

Receipts:

- `migration/evidence/20261224T112353967380Z.json` — `cargo test --manifest-path clients/Cargo.toml -p freefall-lines` (tracks mapping.rs; 10+7+6 passing; both named unit tests ok) — PASS.
- `migration/evidence/20261224T112414099167Z.json` — Python oracle `pytest` of the three mapping tests (3 passed) — PASS.
- Mutation evidence: `migration/evidence/20261224T112344370977Z.json` (fails as intended), `migration/evidence/20261224T112349362393Z.json` (restored, passes).

Scope and result: PASS — reuse of existing Rust for every behavior of this file.

Unverified cases, reason, and next runnable check: none for the arithmetic itself.
The `for_frame` constructor path is exercised with real geometry via the
differential experiment and the Python test; Rust's `for_size` covers the
display-less default. Live display-manager integration (who constructs real
DisplayGeometry) belongs to the capture/act port rows, not this file.

Deviations: none.
