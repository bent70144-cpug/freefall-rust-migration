//! The unit-level assertions of the Python oracle
//! `tests/test_typed_text_not_stored.py`: the scrubber, the kind detection,
//! the remembered-values store, and the console wrapper. The oracle's
//! integration-level tests (the telemetry file scan, TaskStore checks, the
//! CLI run session, the FixtureApp WebSocket session) need modules that are
//! not ported yet; they are listed with their blockers in
//! `migration/reviews/src/freefall/typed_text.md`.
//!
//! Each test runs against a private `TypedText`, mirroring the `remember`
//! calls its Python counterpart makes; no assertion there depends on values
//! remembered by an earlier test function. Expectations not covered by the
//! oracle (the 512-value cap, `scrub_obj`'s `keep`, multiline type lines)
//! were OBSERVED by running the Python module (`PYTHONPATH=src python3`,
//! Python 3.12.16) before being written here.

use std::io::Write;

use freefall_typed_text::{MAX_VALUES, ScrubbedStream, TypedText, kind_of};
use serde_json::json;

const PASSWORD: &str = "Tr0ub4dor&3-horse";
const CARD: &str = "4111 1111 1111 1111";

#[test]
fn type_lines_keep_only_length_and_kind() {
    let tt = TypedText::new();
    assert_eq!(tt.scrub("type \"hunter2\""), "type [typed 7 chars: text]");
    assert_eq!(
        tt.scrub("type #3 \"hunter2\" (ok)"),
        "type #3 [typed 7 chars: text] (ok)"
    );
    assert_eq!(tt.scrub("write: “smart quotes”"), "write [typed 12 chars: text]");
    assert_eq!(
        tt.scrub("cmd 1.2  type \"unterminated"),
        "cmd 1.2  type [typed 12 chars: text]"
    );
    assert_eq!(
        tt.scrub(&format!("type \"{CARD}\"")),
        "type [typed 19 chars: card number]"
    );
    assert_eq!(
        tt.scrub("rejected: 'type \"abc\"' (too long)"),
        "rejected: 'type [typed 3 chars: text]' (too long)"
    );
    assert_eq!(tt.scrub("press cmd+t"), "press cmd+t");
    assert_eq!(tt.scrub(""), "");
    // Already scrubbed text stays as it is.
    assert_eq!(tt.scrub("type [typed 7 chars: text]"), "type [typed 7 chars: text]");
}

#[test]
fn unquoted_type_lines_are_scrubbed_where_a_command_stands() {
    let tt = TypedText::new();
    assert_eq!(tt.scrub("type hunter2x"), "type [typed 8 chars: text]");
    assert_eq!(tt.scrub("type: hunter2x"), "type [typed 8 chars: text]");
    assert_eq!(tt.scrub("type #3 hunter2x"), "type #3 [typed 8 chars: text]");
    assert_eq!(
        tt.scrub("confirm: type hunter2x"),
        "confirm: type [typed 8 chars: text]"
    );
    assert_eq!(tt.scrub("cmd 1.2  type ok"), "cmd 1.2  type [typed 2 chars: text]");
    assert_eq!(tt.scrub("- write hi"), "- write [typed 2 chars: text]");
    // Prose and an already scrubbed line stay.
    for kept in [
        "Type the query into the box",
        "the type of field is unknown",
        "type [typed 7 chars: text]",
    ] {
        assert_eq!(tt.scrub(kept), kept);
    }
}

#[test]
fn remembered_value_scrubbed_wherever_it_appears() {
    let tt = TypedText::new();
    tt.remember(PASSWORD, "password");
    let out = tt.scrub(&format!("done: signed in with {PASSWORD}, then {PASSWORD}!"));
    assert!(!out.contains(PASSWORD));
    assert_eq!(out.matches("[typed 17 chars: password]").count(), 2);
    // A weaker kind never replaces a stronger one for the same value.
    tt.remember(PASSWORD, "text");
    assert_eq!(tt.scrub(PASSWORD), "[typed 17 chars: password]");
    // Short values only as a whole word; one or two characters only in type lines.
    tt.remember("done", "text");
    tt.remember("ok", "text");
    assert_eq!(tt.scrub("undone, done."), "undone, [typed 4 chars: text].");
    assert_eq!(tt.scrub("ok then"), "ok then");
    assert_eq!(tt.scrub("type \"ok\""), "type [typed 2 chars: text]");
    // A value full of regex metacharacters (re.escape parity), and one holding
    // what would read as a backreference in the pattern.
    tt.remember("(a|b)* . [x] {2}", "text");
    tt.remember("code\\1and\\2", "text");
    assert_eq!(tt.scrub("see (a|b)* . [x] {2} now"), "see [typed 16 chars: text] now");
    assert_eq!(tt.scrub("x code\\1and\\2 y"), "x [typed 11 chars: text] y");
    // scrub_obj scrubs every string in nested structures; other values stay.
    // (Python's tuple comes back as a list; JSON has only arrays.)
    assert_eq!(
        tt.scrub_obj(&json!({"a": [PASSWORD, 3, ["x", PASSWORD]]})),
        json!({"a": ["[typed 17 chars: password]", 3, ["x", "[typed 17 chars: password]"]]})
    );
}

#[test]
fn luhn_card_number_detected_as_card() {
    assert_eq!(kind_of(CARD, "text"), "card number");
    assert_eq!(kind_of("4111 1111 1111 1112", "text"), "text"); // fails the card checksum
    // 13 and 19 digits are cards when the checksum passes; 12, 18 or 20 are not.
    assert_eq!(kind_of("4222222222222", "text"), "card number");
    assert_eq!(kind_of("4111111111111111110", "text"), "card number");
    assert_eq!(kind_of("422222222222", "text"), "text");
    assert_eq!(kind_of("411111111111111111", "text"), "text");
    // Not digit-shaped: the hint decides, and an unknown hint is "text".
    assert_eq!(kind_of("lunch with Priya", "payment"), "payment");
    assert_eq!(kind_of("lunch with Priya", "bogus"), "text");
    // Python's \s (not only the ASCII space) separates the digit groups.
    assert_eq!(kind_of("4111\u{a0}1111\u{a0}1111\u{a0}1111", "text"), "card number");
    // A card-shaped value is named a card number even inside a type line.
    let tt = TypedText::new();
    assert_eq!(
        tt.scrub(&format!("type \"{CARD}\"")),
        "type [typed 19 chars: card number]"
    );
}

#[test]
fn typed_values_scrubbed_with_kind_and_length() {
    let tt = TypedText::new();
    // The placeholder holds the character length (singular for one) and the kind.
    assert_eq!(tt.placeholder("x", None), "[typed 1 char: text]");
    assert_eq!(tt.placeholder("hunter2", None), "[typed 7 chars: text]");
    assert_eq!(tt.placeholder("hunter2", Some("payment")), "[typed 7 chars: payment]");
    // A non-empty explicit kind is used verbatim, as in Python.
    assert_eq!(tt.placeholder("xy", Some("bogus")), "[typed 2 chars: bogus]");
    // Each kind is named in the scrubbed output, with the value's length.
    tt.remember("pay phrase", "payment");
    tt.remember("cred phrase", "credential");
    assert_eq!(
        tt.scrub("pay phrase and cred phrase"),
        "[typed 10 chars: payment] and [typed 11 chars: credential]"
    );
    // The kind strength order: a weaker kind never wins for the same value.
    tt.remember("pay phrase", "text");
    assert_eq!(tt.scrub("pay phrase"), "[typed 10 chars: payment]");
}

#[test]
fn multiline_type_lines_are_scrubbed_on_every_line() {
    let tt = TypedText::new();
    assert_eq!(
        tt.scrub("type one\ntype: two\nwrite three"),
        "type [typed 3 chars: text]\ntype [typed 3 chars: text]\nwrite [typed 5 chars: text]"
    );
}

#[test]
fn scrubbed_console_passes_text_on_without_values() {
    let plain = "lunch with Priya at noon";
    let mut out = ScrubbedStream::new(Vec::new());
    out.write_all(format!("cmd 1.1  type \"{plain}\"\n").as_bytes())
        .unwrap();
    assert_eq!(out.inner().as_slice(), b"cmd 1.1  type [typed 24 chars: text]\n");
}

#[test]
fn remember_drops_oldest_value_beyond_512() {
    let tt = TypedText::new();
    for i in 0..MAX_VALUES {
        tt.remember(&format!("value{i:03}x"), "text");
    }
    tt.remember("value513x", "text");
    // The oldest value was dropped; the rest — and the newest — are scrubbed.
    assert_eq!(tt.scrub("value000x"), "value000x");
    assert_eq!(tt.scrub("value001x"), "[typed 9 chars: text]");
    assert_eq!(tt.scrub("value513x"), "[typed 9 chars: text]");
    // forget_all drops every value.
    tt.forget_all();
    assert_eq!(tt.scrub("value001x"), "value001x");
}

#[test]
fn scrub_obj_keeps_values_of_kept_keys() {
    let tt = TypedText::new();
    tt.remember("sekret", "text");
    let obj = json!({"k": "sekret", "a": ["sekret", 3, {"n": "sekret"}]});
    assert_eq!(
        tt.scrub_obj_keep(&obj, &["k"]),
        json!({"k": "sekret", "a": ["[typed 6 chars: text]", 3, {"n": "[typed 6 chars: text]"}]})
    );
    // Without keep, every string is scrubbed; numbers pass through unchanged.
    assert_eq!(
        tt.scrub_obj(&obj),
        json!({"k": "[typed 6 chars: text]", "a": ["[typed 6 chars: text]", 3, {"n": "[typed 6 chars: text]"}]})
    );
}

#[test]
fn global_instance_shares_remembered_values_like_the_python_module() {
    freefall_typed_text::remember("modulewide", "password");
    assert_eq!(freefall_typed_text::scrub("modulewide"), "[typed 10 chars: password]");
    assert_eq!(
        freefall_typed_text::scrub_obj(&json!([json!({"note": "modulewide"})])),
        json!([{"note": "[typed 10 chars: password]"}])
    );
    freefall_typed_text::forget_all();
    assert_eq!(freefall_typed_text::scrub("modulewide"), "modulewide");
}
