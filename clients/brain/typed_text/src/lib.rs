//! Typed text never reaches a file or a log: only its length and a kind.
//!
//! Line-for-line port of the Python brain's `src/freefall/typed_text.py`
//! (read in full before this port). The brain remembers the values it types
//! or is asked to type — passwords, card numbers, plain text — and every
//! string about to be written goes through [`TypedText::scrub`] first: type
//! lines and remembered values become `[typed 12 chars: password]`, the kind
//! named by the gate rule that asked for the value or by the value's own
//! shape (13 to 19 digits passing the Luhn checksum are a card number).
//! Nothing is ever written but the length and the kind.
//!
//! Python's module globals (`_values`, `_lock`, `_pattern`) become the
//! [`TypedText`] struct, plus the process-wide [`global`] instance that the
//! Python module-level functions address. The Python pattern strings are
//! kept byte-for-byte and compiled through `freefall-pycompat`'s `PyRe`, so
//! Python `re` semantics — lookbehinds, groups, IGNORECASE, MULTILINE — hold.
//!
//! Guarded by the review `migration/reviews/src/freefall/typed_text.md` and
//! by the tests in `clients/brain/typed_text/tests/typed_text.rs`, which
//! mirror the unit-level assertions of the Python oracle
//! `tests/test_typed_text_not_stored.py` (the oracle's integration-level
//! tests — telemetry files, TaskStore, the CLI run session, the FixtureApp
//! WebSocket session — are listed there as unported, with their blockers).
//!
//! Python symbol → Rust symbol:
//! - `MAX_VALUES` / `MIN_VALUE_CHARS` / `WORD_ONLY_BELOW` / `KINDS` — the same-name consts
//! - `_values` + `_lock` + `_pattern` — [`TypedText`] (a `Mutex` around [`Values`])
//! - `_QUOTES` — [`closing_quote`]
//! - `_TYPE_LINE` / `_TYPE_BARE` / `_PLACEHOLDER` — [`type_line`] / [`type_bare`] / [`placeholder_pattern`]
//! - `kind_of` / `_luhn` — [`kind_of`] / [`luhn`]
//! - `placeholder` / `_known_kind` — [`TypedText::placeholder`] / [`TypedText::known_kind`]
//! - `remember` / `forget_all` / `_value_pattern` / `scrub` / `scrub_obj` — same-named [`TypedText`] methods
//! - `_line` — [`TypedText::line_repl`]; `_TYPE_BARE`'s replacement lambda — the closure in [`TypedText::scrub`]
//! - the module-level `remember` / `scrub` / `scrub_obj` / `forget_all` / `placeholder` — the free functions on [`global`]
//! - `ScrubbedStream` — [`ScrubbedStream`] (an `io::Write` wrapper); `scrub_console` is not ported (see the review)

use std::cmp::Reverse;
use std::collections::VecDeque;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use freefall_pycompat::pattern::Flags;
use freefall_pycompat::re::{PyRe, group};
use freefall_pycompat::text::{digit_value, is_space, len as char_len, strip};
use serde_json::Value;

/// `MAX_VALUES`: how many of the newest remembered values are kept.
pub const MAX_VALUES: usize = 512;
/// `MIN_VALUE_CHARS`: values shorter than this are scrubbed only inside type
/// lines: a two-letter value ("ok", "42") would also scrub every ordinary
/// word or number like it.
const MIN_VALUE_CHARS: usize = 3;
/// `WORD_ONLY_BELOW`: values shorter than this are scrubbed only as a whole
/// word, so a typed "done" does not eat the middle of "undone". Longer ones
/// go wherever they are.
const WORD_ONLY_BELOW: usize = 6;
/// `KINDS`, weakest first: the stronger kind of an already-remembered value wins.
pub const KINDS: [&str; 5] = ["text", "payment", "credential", "password", "card number"];

/// `_TYPE_LINE` (`re.I`), the pattern text exactly as the Python module
/// compiles it: type / write, an optional element id, a space or a colon,
/// then a quote; the rest of the line is the value. The space or colon keeps
/// a JSON key (`"type": "object"`) out.
fn type_line() -> &'static PyRe {
    static R: OnceLock<PyRe> = OnceLock::new();
    R.get_or_init(|| {
        PyRe::new(
            r#"\b(type|write)(\s*#\s*\d+)?(?:\s+|\s*:\s*)(["'“”‘’`])([^\r\n]*)"#,
            Flags {
                ignore_case: true,
                ..Flags::default()
            },
        )
    })
}

/// `_TYPE_BARE` (`re.M`), the pattern text exactly as the Python module
/// compiles it: the unquoted forms the parser also takes (`type hunter2`,
/// `type: hunter2`, `type #3 hunter2`), lowercase like a command, where a
/// command line stands — at the start of a line (after bullets), after ": "
/// (a summary, an error) or after two spaces (a printed command, a table
/// column).
fn type_bare() -> &'static PyRe {
    static R: OnceLock<PyRe> = OnceLock::new();
    R.get_or_init(|| {
        PyRe::new(
            r#"(?:^|(?<=: )|(?<=  ))([\s>*`-]*)(type|write)(\s*#\s*\d+)?(?:\s*:\s*|\s+)(?![\[#"'“”‘’`])([^\r\n]+)"#,
            Flags {
                multiline: true,
                ..Flags::default()
            },
        )
    })
}

/// `_PLACEHOLDER`: what an already-scrubbed value looks like.
fn placeholder_pattern() -> &'static PyRe {
    static R: OnceLock<PyRe> = OnceLock::new();
    R.get_or_init(|| PyRe::plain(r"\[typed \d+ chars?: [a-z ]+\]"))
}

/// `_QUOTES`: the quote each opening quote closes with (curly closes curly).
fn closing_quote(quote: &str) -> &str {
    match quote {
        "“" | "”" => "”",
        "‘" | "’" => "’",
        _ => quote,
    }
}

/// `re.escape` as Python 3's `re` defines it (sre's `_special_chars_map`):
/// a backslash before exactly these characters, and nothing else.
fn re_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if matches!(
            c,
            '(' | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '?'
                | '*'
                | '+'
                | '-'
                | '|'
                | '^'
                | '$'
                | '\\'
                | '.'
                | '&'
                | '~'
                | '#'
                | ' '
                | '\t'
                | '\n'
                | '\r'
                | '\u{b}'
                | '\u{c}'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `kind_of(value, hint)`: the kind a placeholder names — `card number` for
/// 13 to 19 digits that pass the card checksum, else `hint`, or `text` when
/// the hint is not one of `KINDS`.
///
/// Python's `digits.isdigit()` also accepts superscript and subscript digits
/// (Numeric_Type=Digit, not decimal); for those Python's own `_luhn` then
/// raises on `int(ch)` (OBSERVED: `kind_of('²' * 13)` raises ValueError). This
/// port counts only decimal digits of any script, so such a value falls back
/// to the hint instead of crashing the scrubber; no oracle test covers it.
pub fn kind_of<'h>(value: &str, hint: &'h str) -> &'h str {
    // `re.sub(r"[\s-]", "", value)`: Python's `\s` class and a literal `-`.
    let digits: String = value.chars().filter(|c| *c != '-' && !is_space(*c)).collect();
    let n = char_len(&digits);
    if (13..=19).contains(&n) && digits.chars().all(|c| digit_value(c).is_some()) && luhn(&digits) {
        return "card number";
    }
    if KINDS.contains(&hint) { hint } else { "text" }
}

/// `_luhn`: the Luhn checksum of `digits`, a run of decimal digits.
fn luhn(digits: &str) -> bool {
    let mut total: u32 = 0;
    for (i, ch) in digits.chars().rev().enumerate() {
        // The caller has checked every character is a decimal digit, so
        // digit_value never fails here.
        let mut d = digit_value(ch).unwrap_or(0);
        if i % 2 == 1 {
            d = if d > 4 { d * 2 - 9 } else { d * 2 };
        }
        total += d;
    }
    total % 10 == 0
}

/// The Python module's globals behind `_lock`: `_values` (an OrderedDict of
/// value → kind, newest last) and `_pattern` (the compiled
/// remembered-values alternation, dropped by every `remember`/`forget_all`).
#[derive(Default)]
struct Values {
    values: VecDeque<(String, &'static str)>,
    pattern: Option<Arc<PyRe>>,
}

/// `typed_text`'s module state as one shareable struct: the remembered
/// values with their kinds, their compiled scrub pattern, and the lock that
/// guards both. The stateless helpers ([`kind_of`], the compiled regexes)
/// stay free.
pub struct TypedText {
    /// Python's `_lock`.
    lock: Mutex<Values>,
}

impl TypedText {
    /// A store with nothing remembered (a fresh `typed_text` module).
    pub fn new() -> TypedText {
        TypedText {
            lock: Mutex::new(Values::default()),
        }
    }

    /// Python's `with _lock:`. A lock poisoned by a panic in another thread
    /// still yields the data, as Python's `with` releases its lock on unwind.
    fn locked(&self) -> MutexGuard<'_, Values> {
        self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `remember(value, kind)`: scrub `value` from everything written from
    /// now on. A stronger kind (a password) replaces a weaker one (text) for
    /// the same value; only the newest `MAX_VALUES` values are kept (the
    /// oldest is dropped first).
    pub fn remember(&self, value: &str, kind: &str) {
        // Python: `if not isinstance(value, str) or not value: return`.
        if value.is_empty() {
            return;
        }
        let mut kind = normalize_kind(kind);
        let mut values = self.locked();
        let old = values
            .values
            .iter()
            .position(|(v, _)| v == value)
            .and_then(|i| values.values.remove(i));
        if let Some((_, old)) = old {
            // `KINDS.index(old) > KINDS.index(kind)`: keep the stronger kind.
            if kind_index(old) > kind_index(kind) {
                kind = old;
            }
        }
        values.values.push_back((value.to_owned(), kind));
        while values.values.len() > MAX_VALUES {
            values.values.pop_front();
        }
        values.pattern = None;
    }

    /// `forget_all()`: drop every remembered value (tests).
    pub fn forget_all(&self) {
        let mut values = self.locked();
        values.values.clear();
        values.pattern = None;
    }

    /// `_known_kind`: the kind `placeholder` names when it is not given one.
    fn known_kind(&self, value: &str) -> &'static str {
        let hint = {
            let values = self.locked();
            values
                .values
                .iter()
                .find(|(v, _)| v == value)
                .map_or("text", |(_, k)| *k)
        };
        kind_of(value, hint)
    }

    /// `placeholder(value, kind)`: `[typed 12 chars: text]` — what is kept of
    /// a typed value. A `kind` of `None` or `""` (Python's `or`) falls back
    /// to the kind the value is remembered with; a non-empty `kind` is used
    /// verbatim, as in Python.
    pub fn placeholder(&self, value: &str, kind: Option<&str>) -> String {
        let n = char_len(value);
        let kind: &str = match kind {
            Some(kind) if !kind.is_empty() => kind,
            _ => self.known_kind(value),
        };
        format!("[typed {n} char{}: {kind}]", if n == 1 { "" } else { "s" })
    }

    /// `_value_pattern`: the compiled alternation of the remembered values,
    /// longest first so a value that holds a shorter one is replaced whole.
    /// `None` is Python's never-matching `(?!)` pattern: nothing remembered.
    fn value_pattern(&self) -> Option<Arc<PyRe>> {
        let mut values = self.locked();
        if values.pattern.is_none() {
            let parts: Vec<String> = {
                let mut remembered: Vec<&str> = values
                    .values
                    .iter()
                    .filter(|(v, _)| char_len(v) >= MIN_VALUE_CHARS)
                    .map(|(v, _)| v.as_str())
                    .collect();
                // Python's `sorted(key=len, reverse=True)`: stable, so
                // equal-length values keep their insertion order.
                remembered.sort_by_key(|v| Reverse(char_len(v)));
                remembered
                    .iter()
                    .map(|v| {
                        let e = re_escape(v);
                        if char_len(v) < WORD_ONLY_BELOW {
                            format!(r"(?<!\w){e}(?!\w)")
                        } else {
                            e
                        }
                    })
                    .collect()
            };
            values.pattern = (!parts.is_empty()).then(|| Arc::new(PyRe::plain(&parts.join("|"))));
        }
        values.pattern.clone()
    }

    /// `_line`: the `_TYPE_LINE` replacement. The rest of the line after the
    /// opening quote is the value, to its closing quote when there is one; a
    /// value that is already a placeholder leaves the line as it was.
    fn line_repl(&self, verb: &str, el: &str, quote: &str, body: &str, whole: &str) -> String {
        let closing = closing_quote(quote);
        let (value, tail) = match body.rfind(closing) {
            Some(end) => (&body[..end], &body[end + closing.len()..]),
            None => (body, ""),
        };
        if placeholder_pattern().is_full(strip(value)) {
            return whole.to_owned();
        }
        format!("{verb}{el} {}{tail}", self.placeholder(value, None))
    }

    /// `scrub(text)`: `text` with every type line's value and every
    /// remembered value replaced by its placeholder. (Python returns
    /// non-strings as they are; here the caller's types carry that, and
    /// `scrub_obj` keeps non-string values unchanged.)
    pub fn scrub(&self, text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        let out = type_line().sub(text, 0, |m| {
            self.line_repl(group(m, 1), group(m, 2), group(m, 3), group(m, 4), group(m, 0))
        });
        let out = type_bare().sub(&out, 0, |m| {
            // `_TYPE_BARE`'s replacement lambda: the matched prefix, verb and
            // element id, a space, and the value's placeholder — the separator
            // the pattern consumed is not written back.
            let (prefix, verb, el, value) = (group(m, 1), group(m, 2), group(m, 3), group(m, 4));
            format!("{prefix}{verb}{el} {}", self.placeholder(value, None))
        });
        match self.value_pattern() {
            Some(pattern) => pattern.sub(&out, 0, |m| self.placeholder(group(m, 0), None)),
            None => out,
        }
    }

    /// `scrub_obj(obj)` (no kept keys): `scrub` on every string in nested
    /// objects, arrays and tuples (Python tuples come back as lists; JSON
    /// arrays are the only container here). Dict keys stay as they are.
    pub fn scrub_obj(&self, obj: &Value) -> Value {
        self.scrub_obj_keep(obj, &[])
    }

    /// `scrub_obj(obj, keep)`: as `scrub_obj`, with the values of the keys in
    /// `keep` also left as they are.
    pub fn scrub_obj_keep(&self, obj: &Value, keep: &[&str]) -> Value {
        match obj {
            Value::String(text) => Value::String(self.scrub(text)),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(k, v)| {
                        let v = if keep.contains(&k.as_str()) {
                            v.clone()
                        } else {
                            self.scrub_obj_keep(v, keep)
                        };
                        (k.clone(), v)
                    })
                    .collect(),
            ),
            Value::Array(items) => Value::Array(items.iter().map(|v| self.scrub_obj_keep(v, keep)).collect()),
            other => other.clone(),
        }
    }
}

impl Default for TypedText {
    fn default() -> Self {
        Self::new()
    }
}

/// `kind if kind in KINDS else "text"`: `remember`'s kind normalization.
fn normalize_kind(kind: &str) -> &'static str {
    KINDS.into_iter().find(|k| *k == kind).unwrap_or("text")
}

/// `KINDS.index(kind)`: both arguments are KINDS members here (`remember`
/// normalizes and the store only holds members), so this never fails — as
/// Python's `.index` would raise for a non-member.
fn kind_index(kind: &str) -> usize {
    KINDS.into_iter().position(|k| k == kind).expect("kind is one of KINDS")
}

/// The process-wide instance the Python module-level functions address: one
/// remembered-values store per process, shareable as an `Arc`.
pub fn global() -> Arc<TypedText> {
    static GLOBAL: OnceLock<Arc<TypedText>> = OnceLock::new();
    GLOBAL.get_or_init(|| Arc::new(TypedText::new())).clone()
}

/// `typed_text.remember(value, kind)` on the process-wide store.
pub fn remember(value: &str, kind: &str) {
    global().remember(value, kind);
}

/// `typed_text.scrub(text)` on the process-wide store.
pub fn scrub(text: &str) -> String {
    global().scrub(text)
}

/// `typed_text.scrub_obj(obj)` on the process-wide store.
pub fn scrub_obj(obj: &Value) -> Value {
    global().scrub_obj(obj)
}

/// `typed_text.scrub_obj(obj, keep)` on the process-wide store.
pub fn scrub_obj_keep(obj: &Value, keep: &[&str]) -> Value {
    global().scrub_obj_keep(obj, keep)
}

/// `typed_text.forget_all()` on the process-wide store (tests).
pub fn forget_all() {
    global().forget_all();
}

/// `typed_text.placeholder(value, kind)` on the process-wide store.
pub fn placeholder(value: &str, kind: Option<&str>) -> String {
    global().placeholder(value, kind)
}

/// `ScrubbedStream`: a writer that scrubs what is written to it, then passes
/// it on. Python wraps a `TextIO` and delegates every other attribute to it
/// (`__getattr__`); here `inner()`/`into_inner()` are the delegation, and the
/// scrubber is shared (Python's stream calls the module-level `scrub`).
pub struct ScrubbedStream<W> {
    scrubber: Arc<TypedText>,
    inner: W,
}

impl<W: Write> ScrubbedStream<W> {
    /// Wrap `inner` with the process-wide scrubber, as Python's
    /// `ScrubbedStream(inner)` scrubs through the module functions.
    pub fn new(inner: W) -> ScrubbedStream<W> {
        ScrubbedStream {
            scrubber: global(),
            inner,
        }
    }

    /// Wrap `inner` with a private scrubber (tests, isolated brains).
    pub fn with_scrubber(scrubber: Arc<TypedText>, inner: W) -> ScrubbedStream<W> {
        ScrubbedStream { scrubber, inner }
    }

    /// The wrapped writer — Python's `__getattr__` delegation.
    pub fn inner(&self) -> &W {
        &self.inner
    }

    /// The wrapped writer, unwrapped.
    pub fn into_inner(self) -> W {
        self.inner
    }
}

impl<W: Write> Write for ScrubbedStream<W> {
    /// Python writes `scrub(s)` to the inner text stream and returns
    /// `len(s)` in characters. Rust's `io::Write` counts bytes: the text
    /// written is `buf` scrubbed (as UTF-8; invalid UTF-8 is refused, as
    /// Python's `TextIO.write` refuses bytes) and the count returned is
    /// `buf`'s bytes.
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let text = std::str::from_utf8(buf)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "ScrubbedStream writes UTF-8 text"))?;
        self.inner.write_all(self.scrubber.scrub(text).as_bytes())?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}
