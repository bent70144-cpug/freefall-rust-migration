//! Run each streamed line once: a port of the Python brain's
//! `src/freefall/brain/stream_guard.py`, guarded by the review at
//! `migration/reviews/src/freefall/brain/stream_guard.md`.
//!
//! A planner's reply reaches the brain as text deltas, and the brain runs
//! each command line as soon as it is complete. Transports can hand over the
//! same text twice: a chunk delivered again, chunks out of order, a
//! reconnect or a retried turn that starts the reply over. Without a guard
//! the parser would see `click 10 20` twice and click twice.
//!
//! Providers that can see repeats yield `providers.base.Delta`s (text plus
//! its offset in the reply and the attempt it belongs to). [`StreamGuard`]
//! turns them back into the reply's text, in order and once:
//!
//! - a chunk the brain already has (same offset, same text) is dropped;
//! - a chunk that arrives ahead of a gap waits until the gap is filled;
//! - a new attempt passes on only the text beyond what already ran, after
//!   checking that it starts with that text. A new attempt that disagrees
//!   with lines that already ran is a different plan: the guard says so
//!   (`diverged`) and the turn stops, so the planner looks at the screen
//!   again instead of running half of two plans.
//!
//! Plain `str` deltas carry no position and pass through unchanged: the
//! model may write the same line twice on purpose (scroll down, then scroll
//! down). Those arrive as [`Chunk::Plain`].
//!
//! # Python symbol → Rust symbol
//!
//! | Python (`brain/stream_guard.py`, `providers/base.py`) | Rust (this crate) |
//! | --- | --- |
//! | `MAX_PENDING` | [`MAX_PENDING`] |
//! | `StreamGuard` | [`StreamGuard`] |
//! | `StreamGuard()` | [`StreamGuard::new`] / [`StreamGuard::default`] |
//! | `StreamGuard.feed(chunk)` (any `str` or `Delta`) | [`StreamGuard::feed`] (any value of the [`Chunk`] union of Python's dynamic `str | Delta`) |
//! | `StreamGuard.missing` (property) | [`StreamGuard::missing`] |
//! | `StreamGuard.text` / `.attempt` / `.repeats` / `.reordered` / `.restarts` / `.diverged` | public fields of the same names; `diverged` is `Option<String>` for Python's `str | None` |
//! | `StreamGuard._got` / `._pending` / `._drain()` / `._emit()` / `._stop(why)` | private `got` / `pending` / [`StreamGuard::drain`] / [`StreamGuard::emit`] / [`StreamGuard::stop`] |
//! | `providers.base.Delta` (`str` subclass with `.offset`, `.attempt`) | [`Delta`] (local: the provider layer is not ported yet; the str value maps to the `text` field) |
//! | `str(chunk)` on either kind | [`Chunk::text`] |
//!
//! All offsets and lengths count code points, exactly like Python's `str`
//! indexing and slicing (`len(s)`, `s[a:b]`, `s[a:]`, `s[:b]`); the port
//! reads text through `freefall-pycompat`'s `text` helpers (`len`, `prefix`,
//! `suffix`), which slice by code point the way Python does.

use std::collections::BTreeMap;

use freefall_pycompat::text;

/// Chunks waiting for a gap; beyond this the stream is broken.
///
/// Python: `MAX_PENDING = 256` in `brain/stream_guard.py`.
pub const MAX_PENDING: usize = 256;

/// A text delta that says where it belongs: `offset` is its position in the
/// reply's text for this `attempt`, counted in code points like Python's
/// `str` indexing. A provider that starts the reply over (a retried turn, a
/// reconnect that resends) counts `attempt` up and starts again at offset 0.
///
/// Ported from `providers.base.Delta`: a `str` subclass whose text is the str
/// value itself, with `offset` and `attempt` attributes. This crate defines
/// the type locally because the provider layer is not ported yet; the str
/// value maps to the `text` field. `Delta(text, offset)` (the first attempt,
/// `attempt=0`) is [`Delta::new`]; `Delta(text, offset, attempt)` is
/// [`Delta::with_attempt`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delta {
    /// The delta's text: the `str` value of Python's `Delta`.
    pub text: String,
    /// This chunk's position in the reply's text for its attempt.
    pub offset: i64,
    /// The attempt this chunk belongs to; the first is 0.
    pub attempt: i64,
}

impl Delta {
    /// `Delta(text, offset)`: a chunk of the first attempt.
    pub fn new(text: impl Into<String>, offset: i64) -> Self {
        Self::with_attempt(text, offset, 0)
    }

    /// `Delta(text, offset, attempt)`.
    pub fn with_attempt(text: impl Into<String>, offset: i64, attempt: i64) -> Self {
        Self {
            text: text.into(),
            offset,
            attempt,
        }
    }
}

/// What a provider hands the guard: Python's stream yields `str | Delta`
/// dynamically and `StreamGuard.feed` branches on `isinstance(chunk, Delta)`;
/// this enum is that union as a static type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chunk {
    /// A plain `str` delta: no position, taken as it comes (the model may
    /// write the same line twice on purpose).
    Plain(String),
    /// A positioned delta.
    Delta(Delta),
}

impl Chunk {
    /// The chunk's text: Python reads either kind as `str(chunk)`.
    pub fn text(&self) -> &str {
        match self {
            Chunk::Plain(s) => s,
            Chunk::Delta(d) => &d.text,
        }
    }
}

impl From<&str> for Chunk {
    fn from(s: &str) -> Self {
        Chunk::Plain(s.to_string())
    }
}

impl From<String> for Chunk {
    fn from(s: String) -> Self {
        Chunk::Plain(s)
    }
}

impl From<Delta> for Chunk {
    fn from(d: Delta) -> Self {
        Chunk::Delta(d)
    }
}

/// Python `s[a:b]` by code point, for `a <= b`; both ends clamp the way
/// Python slicing does (the callers only ever slice inside `got`, whose
/// length bounds both).
fn slice_cp(s: &str, a: usize, b: usize) -> &str {
    text::suffix(text::prefix(s, b), a)
}

/// Turns a provider's unreliable deltas back into the reply's text, in
/// order and once, so each streamed line runs once.
///
/// Python: `StreamGuard` in `brain/stream_guard.py`.
pub struct StreamGuard {
    /// What was passed on: the reply as the parser sees it. Python: `self.text`.
    pub text: String,
    /// The attempt the guard is reading. Python: `self.attempt`.
    pub attempt: i64,
    /// This attempt's text, contiguous from offset 0. Python: `self._got`.
    got: String,
    /// Offset -> text, ahead of a gap. Python: `self._pending: dict[int, str]`
    /// (a `BTreeMap`, whose keys iterate in the sorted order `_drain` uses).
    pending: BTreeMap<usize, String>,
    /// Chunks dropped as already seen. Python: `self.repeats`.
    pub repeats: u64,
    /// Chunks that waited for an earlier one. Python: `self.reordered`.
    pub reordered: u64,
    /// Attempts after the first. Python: `self.restarts`.
    pub restarts: u64,
    /// Why the stream cannot be trusted. Python: `self.diverged: str | None`.
    pub diverged: Option<String>,
}

impl StreamGuard {
    /// Python: `StreamGuard()` — no text, the first attempt, every counter 0.
    pub fn new() -> Self {
        Self {
            text: String::new(),
            attempt: 0,
            got: String::new(),
            pending: BTreeMap::new(),
            repeats: 0,
            reordered: 0,
            restarts: 0,
            diverged: None,
        }
    }

    /// Chunks still waiting for a gap that was never filled.
    /// Python: the `missing` property (`len(self._pending)`).
    pub fn missing(&self) -> usize {
        self.pending.len()
    }

    /// The new text to pass on ("" when the chunk adds nothing yet).
    ///
    /// Python: `feed(self, chunk: str) -> str`, with `chunk` either a plain
    /// `str` or a `Delta`. The `why` strings recorded in `diverged` are the
    /// Python source's exact words; the brain prints and logs them
    /// (`brain/loop.py`: "reply not trusted: {guard.diverged}").
    pub fn feed(&mut self, chunk: impl Into<Chunk>) -> String {
        if self.diverged.is_some() {
            return String::new();
        }
        let delta = match chunk.into() {
            Chunk::Plain(s) => {
                // A plain str delta: no position, taken as it comes.
                self.got.push_str(&s);
                return self.emit();
            }
            Chunk::Delta(delta) => delta,
        };
        let Delta {
            text: s,
            offset,
            attempt,
        } = delta;
        if attempt < self.attempt {
            self.repeats += 1; // a late chunk from an attempt that was replaced
            return String::new();
        }
        if attempt > self.attempt {
            self.attempt = attempt;
            self.restarts += 1;
            self.got.clear();
            self.pending.clear();
        }
        if offset < 0 {
            return self.stop("a chunk with a negative offset");
        }
        // `offset >= 0` was just checked, so this cannot fail on this
        // workspace's 64-bit targets (reviewed: unreachable by construction).
        let o = usize::try_from(offset).expect("offset checked non-negative");
        let end = o + text::len(&s);
        let have = text::len(&self.got);
        if end <= have {
            // The chunk is entirely inside what the guard already holds.
            if slice_cp(&self.got, o, end) != s {
                return self.stop("the same part of the reply arrived with different text");
            }
            self.repeats += 1;
            return String::new();
        }
        if o > have {
            // A chunk ahead of a gap waits until the gap is filled.
            // Python: `if self._pending.get(o, s) != s: stop`.
            if self.pending.get(&o).is_some_and(|held| *held != s) {
                return self.stop("the same part of the reply arrived with different text");
            }
            // Python: `if o in self._pending: repeats += 1`.
            if self.pending.contains_key(&o) {
                self.repeats += 1;
                return String::new();
            }
            if self.pending.len() >= MAX_PENDING {
                return self.stop("too many chunks out of order");
            }
            self.pending.insert(o, s);
            self.reordered += 1;
            return String::new();
        }
        // `o <= have < end`: the chunk starts inside what the guard holds.
        if text::suffix(&self.got, o) != text::prefix(&s, have - o) {
            return self.stop("the same part of the reply arrived with different text");
        }
        self.got.push_str(text::suffix(&s, have - o));
        self.drain();
        self.emit()
    }

    /// Fold chunks that waited for a gap into `got`.
    ///
    /// Python: `_drain`: `while self._pending: have = len(self._got);
    /// ready = [o for o in self._pending if o <= have]; if not ready:
    /// return; for o in sorted(ready): ...` — one pass over the ready
    /// offsets per outer round, `len(self._got)` re-read for every chunk.
    /// A `BTreeMap`'s keys already iterate in the sorted order of Python's
    /// `sorted(ready)`, and the smallest key bounds the pass: every key at
    /// or before `have` precedes the first one that is not.
    fn drain(&mut self) {
        while !self.pending.is_empty() {
            let have = text::len(&self.got);
            // Python's `if not ready: return`: nothing is ready once even
            // the smallest pending offset is past the gap.
            if self.pending.first_key_value().is_none_or(|(o, _)| *o > have) {
                return;
            }
            // One pass of Python's `for o in sorted(ready)`; a key beyond
            // `have` goes back where it was and waits for the next round.
            while let Some((o, s)) = self.pending.pop_first() {
                if o > have {
                    self.pending.insert(o, s);
                    break;
                }
                // Python re-reads `len(self._got)` for every chunk in the pass.
                let got_len = text::len(&self.got);
                if o + text::len(&s) <= got_len {
                    // Entirely inside `got` by now: it only had to agree.
                    if slice_cp(&self.got, o, o + text::len(&s)) != s {
                        self.stop("the same part of the reply arrived with different text");
                        return;
                    }
                    continue;
                }
                if text::suffix(&self.got, o) != text::prefix(&s, got_len - o) {
                    self.stop("the same part of the reply arrived with different text");
                    return;
                }
                self.got.push_str(text::suffix(&s, got_len - o));
            }
        }
    }

    /// The part of this attempt beyond what already ran, once this attempt
    /// agrees with everything that ran.
    ///
    /// Python: `_emit`.
    fn emit(&mut self) -> String {
        if self.diverged.is_some() {
            return String::new();
        }
        let n = text::len(&self.text);
        let got_len = text::len(&self.got);
        if got_len <= n {
            if text::prefix(&self.text, got_len) != self.got {
                return self.stop("the model started its reply over with different lines");
            }
            return String::new();
        }
        if text::prefix(&self.got, n) != self.text {
            return self.stop("the model started its reply over with different lines");
        }
        let new = text::suffix(&self.got, n).to_string();
        self.text = self.got.clone();
        new
    }

    /// Record why the stream cannot be trusted and drop every waiting chunk.
    /// Python: `_stop(why)`, which also always returns "".
    fn stop(&mut self, why: &str) -> String {
        self.diverged = Some(why.to_string());
        self.pending.clear();
        String::new()
    }
}

impl Default for StreamGuard {
    fn default() -> Self {
        Self::new()
    }
}
