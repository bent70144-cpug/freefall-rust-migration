//! Energy VAD with adaptive noise floor and hangover: the Rust port of the
//! Python brain's `src/freefall/audio/vad.py` (module docstring carried over
//! verbatim below). The review that guards this port is
//! `migration/reviews/src/freefall/audio/vad.md`; the behavior oracles are
//! `tests/test_vad_empty_frame.py` and `tests/test_vad_noise_escape.py`,
//! mirrored by `clients/brain/vad/tests/vad.rs`.
//!
//! The utterance ends after `hangover_ms` of silence. A steady sound below the
//! speech level (a fan or a hum close to the mic) is not silence to an energy
//! gate, so on its own it would keep the utterance open until it stops or
//! `max_utterance_s`. Noise escape: once the sound after the speech has stayed
//! at least `noise_escape_db` under its loudest part and within
//! `noise_steady_db` of one level for `noise_escape_ms`, the utterance ends
//! anyway. Speech rises and falls by more than that from syllable to syllable,
//! so it is never taken for that noise.
//! A shorter hangover was measured and dropped: below 500 ms it cut off words
//! said after a short pause (docs/benchmarks.md, end-of-speech replay).
//!
//! Python symbol → Rust symbol (every other name is the same modulo the
//! underscore convention):
//!
//! | Python (`src/freefall/audio/vad.py`) | Rust (this crate) |
//! | --- | --- |
//! | `rms_dbfs(pcm: bytes) -> float` | `rms_dbfs(pcm: &[u8]) -> f64` |
//! | `VADEvent` dataclass (`kind`, `pcm`, `t`) | `VADEvent` (`kind`, `pcm`, `t`) |
//! | `EnergyVAD` dataclass + `__init__` defaults | `EnergyVAD::new` + one builder method per keyword argument |
//! | `feed(pcm, *, emit_speech=True)` | `EnergyVAD::feed` / `EnergyVAD::feed_with` |
//! | property `_t` | `EnergyVAD::t` (private) |
//! | `_steady` | `EnergyVAD::steady` (private) |
//! | `utterance()` / `flush()` | same names |
//! | `_voiced_samples` … `_total_samples`, `_buf`, `_pre` | private fields without the underscore |
//!
//! All float math is `f64` in the Python source's evaluation order (Python
//! floats are IEEE 754 binary64), and sample counting stays in integers.

/// Python `rms_dbfs(pcm: bytes) -> float`: RMS level of a PCM16 chunk in dBFS.
///
/// Trailing odd bytes are dropped (the Python `array("h")` slice), and an
/// empty or all-zero chunk reads as the -120 dBFS digital-silence floor.
/// Python's `array("h")` is native-endian; this port reads little-endian, which
/// is what `array("h")` is on every platform Freefall runs on.
pub fn rms_dbfs(pcm: &[u8]) -> f64 {
    // s.frombytes(pcm[: len(pcm) // 2 * 2])
    let whole = pcm.len() / 2 * 2;
    let n = (whole / 2) as i64;
    if n == 0 {
        return -120.0;
    }
    // acc = sum(x * x for x in s) / len(s): Python's exact int sum divided by
    // the count. i128 holds the sum exactly for any frame that fits in memory,
    // and both operands are far below 2^53, so the casts are exact and the one
    // IEEE division is as correctly rounded as Python's int true division.
    let mut sum: i128 = 0;
    for pair in pcm[..whole].chunks_exact(2) {
        let x = i16::from_le_bytes([pair[0], pair[1]]) as i64;
        sum += (x * x) as i128;
    }
    let acc = sum as f64 / n as f64;
    if acc <= 0.0 {
        return -120.0;
    }
    20.0 * (acc.sqrt() / 32768.0).log10()
}

/// Python `VADEvent`: one decision the VAD reports for a fed chunk.
#[derive(Clone, Debug, PartialEq)]
pub struct VADEvent {
    /// "start" | "speech" | "end" (Python's `kind: str`).
    pub kind: &'static str,
    /// Whole utterance so far ("speech") or final ("end"); empty on "start".
    pub pcm: Vec<u8>,
    /// Seconds since stream start.
    pub t: f64,
}

/// Python `EnergyVAD`: the energy gate with the adaptive noise floor.
///
/// Construct it like the dataclass: [`EnergyVAD::new()`] is `EnergyVAD()`, and
/// the builder methods carry the keyword arguments
/// (`EnergyVAD(rate=16000, noise_escape_ms=0)` →
/// `EnergyVAD::new().rate(16000).noise_escape_ms(0)`).
#[derive(Clone, Debug)]
pub struct EnergyVAD {
    pub rate: i64,
    /// Above the noise floor.
    pub margin_db: f64,
    /// Absolute floor for speech.
    pub min_db: f64,
    /// Speech needed to open.
    pub start_ms: i64,
    /// Silence needed to close.
    pub hangover_ms: i64,
    /// Steady noise this long after speech closes too (0: off).
    pub noise_escape_ms: i64,
    /// At least this far below the loudest speech.
    pub noise_escape_db: f64,
    /// And within this range of levels the whole time.
    pub noise_steady_db: f64,
    pub max_utterance_s: f64,
    /// The learned room level (EMA while nothing is active).
    pub noise_db: f64,
    voiced_samples: i64,
    silent_samples: i64,
    /// How long the sound has been steady and quiet.
    steady_samples: i64,
    /// The range of levels in that run.
    steady_lo: f64,
    steady_hi: f64,
    /// Loudest chunk of this utterance.
    peak_db: f64,
    active: bool,
    buf: Vec<u8>,
    pre: Vec<Vec<u8>>,
    total_samples: i64,
}

impl EnergyVAD {
    /// Python `EnergyVAD()` with every dataclass default.
    pub fn new() -> Self {
        Self {
            rate: 16000,
            margin_db: 12.0,
            min_db: -45.0,
            start_ms: 90,
            hangover_ms: 500,
            noise_escape_ms: 750,
            noise_escape_db: 10.0,
            noise_steady_db: 6.0,
            max_utterance_s: 20.0,
            noise_db: -60.0,
            voiced_samples: 0,
            silent_samples: 0,
            steady_samples: 0,
            steady_lo: 0.0,
            steady_hi: 0.0,
            peak_db: -120.0,
            active: false,
            buf: Vec::new(),
            pre: Vec::new(),
            total_samples: 0,
        }
    }

    /// `EnergyVAD(rate=...)`.
    pub fn rate(mut self, rate: i64) -> Self {
        self.rate = rate;
        self
    }

    /// `EnergyVAD(margin_db=...)`.
    pub fn margin_db(mut self, margin_db: f64) -> Self {
        self.margin_db = margin_db;
        self
    }

    /// `EnergyVAD(min_db=...)`.
    pub fn min_db(mut self, min_db: f64) -> Self {
        self.min_db = min_db;
        self
    }

    /// `EnergyVAD(start_ms=...)`.
    pub fn start_ms(mut self, start_ms: i64) -> Self {
        self.start_ms = start_ms;
        self
    }

    /// `EnergyVAD(hangover_ms=...)`.
    pub fn hangover_ms(mut self, hangover_ms: i64) -> Self {
        self.hangover_ms = hangover_ms;
        self
    }

    /// `EnergyVAD(noise_escape_ms=...)`.
    pub fn noise_escape_ms(mut self, noise_escape_ms: i64) -> Self {
        self.noise_escape_ms = noise_escape_ms;
        self
    }

    /// `EnergyVAD(noise_escape_db=...)`.
    pub fn noise_escape_db(mut self, noise_escape_db: f64) -> Self {
        self.noise_escape_db = noise_escape_db;
        self
    }

    /// `EnergyVAD(noise_steady_db=...)`.
    pub fn noise_steady_db(mut self, noise_steady_db: f64) -> Self {
        self.noise_steady_db = noise_steady_db;
        self
    }

    /// `EnergyVAD(max_utterance_s=...)`.
    pub fn max_utterance_s(mut self, max_utterance_s: f64) -> Self {
        self.max_utterance_s = max_utterance_s;
        self
    }

    /// `EnergyVAD(noise_db=...)`.
    pub fn noise_db(mut self, noise_db: f64) -> Self {
        self.noise_db = noise_db;
        self
    }

    /// Python `feed(pcm)` with the default `emit_speech=True`.
    pub fn feed(&mut self, pcm: &[u8]) -> Vec<VADEvent> {
        self.feed_with(pcm, true)
    }

    /// Python `feed(pcm, *, emit_speech)`: process every sample. Callers can
    /// skip the growing speech snapshot between partials.
    pub fn feed_with(&mut self, pcm: &[u8], emit_speech: bool) -> Vec<VADEvent> {
        // Count PCM16 samples so fractional milliseconds survive across chunks.
        if pcm.is_empty() {
            return Vec::new();
        }
        let samples = (pcm.len() / 2) as i64;
        self.total_samples += samples;
        let db = rms_dbfs(pcm);
        let voiced = db > self.min_db.max(self.noise_db + self.margin_db);
        if !voiced && !self.active {
            self.noise_db = 0.95 * self.noise_db + 0.05 * db;
        }
        let mut out: Vec<VADEvent> = Vec::new();
        if !self.active {
            // self._pre = (self._pre + [pcm])[-10:]
            self.pre.push(pcm.to_vec());
            if self.pre.len() > 10 {
                self.pre.drain(..self.pre.len() - 10);
            }
            self.voiced_samples = if voiced { self.voiced_samples + samples } else { 0 };
            self.peak_db = if voiced { self.peak_db.max(db) } else { -120.0 };
            if self.voiced_samples * 1000 >= self.start_ms * self.rate {
                self.active = true;
                self.silent_samples = 0;
                self.steady_samples = 0;
                self.buf = self.pre.concat();
                out.push(VADEvent {
                    kind: "start",
                    pcm: Vec::new(),
                    t: self.t(),
                });
            }
            return out;
        }
        self.buf.extend_from_slice(pcm);
        if voiced {
            self.peak_db = self.peak_db.max(db);
        }
        self.silent_samples = if voiced { 0 } else { self.silent_samples + samples };
        self.steady(db, voiced, samples);
        if emit_speech {
            out.push(VADEvent {
                kind: "speech",
                pcm: self.buf.clone(),
                t: self.t(),
            });
        }
        let escaped = self.noise_escape_ms > 0 && self.steady_samples * 1000 >= self.noise_escape_ms * self.rate;
        if escaped {
            // That steady sound is the room now: the next request has to rise
            // above it, and the noise alone opens nothing.
            self.noise_db = self.noise_db.max(self.steady_hi);
        }
        if self.silent_samples * 1000 >= self.hangover_ms * self.rate
            || escaped
            || self.buf.len() as f64 / 2.0 / self.rate as f64 >= self.max_utterance_s
        {
            out.push(VADEvent {
                kind: "end",
                pcm: self.buf.clone(),
                t: self.t(),
            });
            self.active = false;
            self.voiced_samples = 0;
            self.peak_db = -120.0;
            self.buf = Vec::new();
            self.pre.clear();
        }
        out
    }

    /// Python property `_t`: seconds since stream start (`_total_samples / rate`).
    fn t(&self) -> f64 {
        self.total_samples as f64 / self.rate as f64
    }

    /// Python `utterance()`: the open utterance so far (pre-roll included), or
    /// empty between utterances.
    pub fn utterance(&self) -> Vec<u8> {
        if self.active { self.buf.clone() } else { Vec::new() }
    }

    /// Python `_steady(db, voiced, samples)`: track the run of quiet, steady
    /// sound (see the module doc). Silence neither extends nor breaks it: the
    /// hangover handles silence.
    fn steady(&mut self, db: f64, voiced: bool, samples: i64) {
        if !voiced {
            return;
        }
        if db > self.peak_db - self.noise_escape_db {
            self.steady_samples = 0; // speech-loud: not noise
            return;
        }
        let lo = self.steady_lo.min(db);
        let hi = self.steady_hi.max(db);
        if self.steady_samples != 0 && hi - lo <= self.noise_steady_db {
            self.steady_lo = lo;
            self.steady_hi = hi;
            self.steady_samples += samples;
        } else {
            // The first quiet chunk, or the level moved: a new run starts here.
            self.steady_lo = db;
            self.steady_hi = db;
            self.steady_samples = samples;
        }
    }

    /// Python `flush()`: close the open utterance at stream end.
    pub fn flush(&mut self) -> Vec<VADEvent> {
        if self.active && !self.buf.is_empty() {
            self.active = false;
            let pcm = std::mem::take(&mut self.buf);
            return vec![VADEvent {
                kind: "end",
                pcm,
                t: self.t(),
            }];
        }
        Vec::new()
    }
}

impl Default for EnergyVAD {
    fn default() -> Self {
        Self::new()
    }
}
