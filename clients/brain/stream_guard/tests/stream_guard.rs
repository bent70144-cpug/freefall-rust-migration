//! Rust mirror of the Python oracle `tests/test_stream_repeats.py`, its
//! "the guard alone" section: the same delta sequences, the same assertions,
//! guarded by the review at `migration/reviews/src/freefall/brain/stream_guard.md`.
//!
//! The unreliable delta streams are produced by a port of
//! `providers.fake.unreliable` (the fake provider module is not ported yet),
//! including Python's `random.Random` (MT19937 with CPython's seeding), so
//! the tests feed the same streams the Python oracle feeds. The frozen
//! `NO_RESTART` / `RESTART` tables below are those streams exactly as the
//! local Python produced them (provenance in the review), and
//! `unreliable_streams_match_the_python_oracle` holds the port to them.
//!
//! The oracle's other sections (through the brain, Live calls, Codex calls)
//! need the brain loop, the live agent and the Codex provider, which are
//! not ported yet; they stay unverified (see the review).

use freefall_pycompat::text;
use freefall_stream_guard::{Chunk, Delta, StreamGuard};

/// The oracle's PLAN (`tests/test_stream_repeats.py`).
const PLAN: &str = "click 100 200\ntype \"cats\"\nclick 300 400\npress return\ndone \"searched\"\n";

// ---------------------------------------------------------------- the streams

/// Python's `random.Random`: MT19937, seeded the way CPython seeds it
/// (`init_by_array` over the 32-bit words of the seed's absolute value).
/// The oracle's seeds are 0..=39, so one word.
struct PyRandom {
    state: [u32; 624],
    index: usize,
}

impl PyRandom {
    fn new(seed: u32) -> Self {
        // init_genrand(19650218)
        let mut state = [0u32; 624];
        state[0] = 19650218;
        for i in 1..624 {
            state[i] = 1812433253u32
                .wrapping_mul(state[i - 1] ^ (state[i - 1] >> 30))
                .wrapping_add(i as u32);
        }
        // init_by_array(&[seed])
        let key = [seed];
        let mut i = 1;
        let mut j = 0;
        for _ in 0..624.max(key.len()) {
            state[i] = (state[i] ^ ((state[i - 1] ^ (state[i - 1] >> 30)).wrapping_mul(1664525)))
                .wrapping_add(key[j])
                .wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= 624 {
                state[0] = state[623];
                i = 1;
            }
            if j >= key.len() {
                j = 0;
            }
        }
        for _ in 0..623 {
            state[i] =
                (state[i] ^ ((state[i - 1] ^ (state[i - 1] >> 30)).wrapping_mul(1566083941))).wrapping_sub(i as u32);
            i += 1;
            if i >= 624 {
                state[0] = state[623];
                i = 1;
            }
        }
        state[0] = 0x8000_0000;
        Self { state, index: 624 }
    }

    fn next_u32(&mut self) -> u32 {
        if self.index >= 624 {
            // Twist the whole state: N=624, M=397, MATRIX_A=0x9908b0df.
            let mut y;
            let mut kk = 0;
            while kk < 624 - 397 {
                y = (self.state[kk] & 0x8000_0000) | (self.state[kk + 1] & 0x7fff_ffff);
                self.state[kk] = self.state[kk + 397] ^ (y >> 1) ^ ((y & 1) * 0x9908_b0df);
                kk += 1;
            }
            while kk < 623 {
                y = (self.state[kk] & 0x8000_0000) | (self.state[kk + 1] & 0x7fff_ffff);
                self.state[kk] = self.state[kk + 397 - 624] ^ (y >> 1) ^ ((y & 1) * 0x9908_b0df);
                kk += 1;
            }
            y = (self.state[623] & 0x8000_0000) | (self.state[0] & 0x7fff_ffff);
            self.state[623] = self.state[396] ^ (y >> 1) ^ ((y & 1) * 0x9908_b0df);
            self.index = 0;
        }
        let mut y = self.state[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }

    /// `rng.random()`: two 32-bit draws (27 and 26 bits) over 2^53 — exact
    /// in f64, so the `< 0.25` / `< 0.5` draws decide exactly as Python's.
    fn random(&mut self) -> f64 {
        let a = f64::from(self.next_u32() >> 5);
        let b = f64::from(self.next_u32() >> 6);
        (a * 67108864.0 + b) / 9007199254740992.0
    }

    /// `rng.randrange(n)`: `_randbelow` — `getrandbits(n.bit_length())`
    /// rejection-sampled; `getrandbits(k)` for k <= 32 is one draw, `>> (32-k)`.
    fn randrange(&mut self, n: u32) -> u32 {
        let k = 32 - n.leading_zeros();
        loop {
            let r = self.next_u32() >> (32 - k);
            if r < n {
                return r;
            }
        }
    }
}

/// A port of `providers.fake.unreliable`: `text` cut into `Delta` chunks the
/// way a bad transport hands them over — about one chunk in four delivered
/// twice, neighbours swapped, a late copy of an early chunk, and with
/// `restart_after` the reply started over from the top (attempt 1) after that
/// many chunks. Seeded, so a test sees the same order every run — the same
/// order the Python oracle's `random.Random` produces.
fn unreliable(plan: &str, chunk: usize, seed: u32, restart_after: Option<usize>) -> Vec<Chunk> {
    let mut rng = PyRandom::new(seed);
    let mut parts: Vec<Delta> = Vec::new();
    let n = text::len(plan);
    let mut i = 0;
    while i < n {
        // Python: text[i : i + chunk]
        parts.push(Delta::new(text::suffix(text::prefix(plan, i + chunk), i), i as i64));
        i += chunk;
    }
    let mut out: Vec<Delta> = Vec::new();
    for p in &parts {
        out.push(p.clone());
        if rng.random() < 0.25 {
            out.push(Delta::with_attempt(p.text.clone(), p.offset, p.attempt));
        }
    }
    let mut i = 0;
    while i + 1 < out.len() {
        if rng.random() < 0.5 {
            out.swap(i, i + 1);
        }
        i += 3;
    }
    if parts.len() > 2 {
        let early = parts[rng.randrange((parts.len() / 2) as u32) as usize].clone();
        let at = out.len() - 1;
        out.insert(at, Delta::with_attempt(early.text.clone(), early.offset, early.attempt));
    }
    if let Some(after) = restart_after {
        let again: Vec<Delta> = parts
            .iter()
            .map(|p| Delta::with_attempt(p.text.clone(), p.offset, 1))
            .collect();
        out.truncate(after);
        out.extend(again);
    }
    out.into_iter().map(Chunk::from).collect()
}

// ------------------------------------------------------------------- the tests

/// The oracle's `_through`: feed every chunk; the joined emitted text and
/// the guard.
fn through(chunks: impl IntoIterator<Item: Into<Chunk>>) -> (String, StreamGuard) {
    let mut guard = StreamGuard::new();
    let mut out = String::new();
    for chunk in chunks {
        let chunk: Chunk = chunk.into();
        out.push_str(&guard.feed(chunk));
    }
    (out, guard)
}

/// The delta streams of `unreliable(PLAN, 4, seed)` for seeds 0..=39, as
/// (offset, attempt) per chunk — every chunk's text is `PLAN[o..o+4]`
/// clamped, as `unreliable` cuts it. Frozen from the local Python:
/// `PYTHONPATH=src python3` driving `freefall.providers.fake.unreliable`
/// (Python 3.12.16; provenance in the review). The
/// `unreliable_streams_match_the_python_oracle` test holds this port to them.
#[rustfmt::skip]
const NO_RESTART: &[(u32, &[(u8, u8)])] = &[
    (0, &[
        (0,0),(4,0),(8,0),(12,0),(16,0),(20,0),(28,0),(24,0),(32,0),(36,0),(40,0),(44,0),(48,0),(52,0),
        (56,0),(60,0),(64,0),(28,0),(68,0),
    ]),
    (1, &[
        (0,0),(0,0),(4,0),(12,0),(8,0),(16,0),(24,0),(20,0),(28,0),(32,0),(32,0),(36,0),(36,0),(40,0),(44,0),
        (52,0),(48,0),(52,0),(60,0),(56,0),(64,0),(68,0),(0,0),(64,0),
    ]),
    (2, &[
        (4,0),(0,0),(8,0),(12,0),(8,0),(12,0),(20,0),(16,0),(24,0),(32,0),(28,0),(36,0),(44,0),(40,0),(44,0),
        (52,0),(48,0),(56,0),(64,0),(60,0),(32,0),(68,0),
    ]),
    (3, &[
        (0,0),(0,0),(4,0),(8,0),(12,0),(16,0),(20,0),(20,0),(24,0),(28,0),(24,0),(32,0),(36,0),(36,0),(40,0),
        (44,0),(48,0),(52,0),(60,0),(56,0),(60,0),(68,0),(16,0),(64,0),
    ]),
    (4, &[
        (0,0),(0,0),(4,0),(8,0),(4,0),(12,0),(16,0),(12,0),(16,0),(20,0),(24,0),(28,0),(32,0),(36,0),(36,0),
        (40,0),(44,0),(48,0),(48,0),(52,0),(52,0),(56,0),(56,0),(60,0),(64,0),(24,0),(68,0),
    ]),
    (5, &[
        (4,0),(0,0),(8,0),(12,0),(16,0),(20,0),(24,0),(24,0),(28,0),(36,0),(32,0),(40,0),(44,0),(44,0),
        (48,0),(52,0),(52,0),(56,0),(60,0),(64,0),(64,0),(68,0),(0,0),(68,0),
    ]),
    (6, &[
        (0,0),(4,0),(8,0),(16,0),(12,0),(16,0),(20,0),(24,0),(28,0),(32,0),(36,0),(40,0),(44,0),(48,0),
        (52,0),(60,0),(56,0),(64,0),(68,0),(24,0),(64,0),
    ]),
    (7, &[
        (0,0),(4,0),(4,0),(12,0),(8,0),(12,0),(16,0),(20,0),(24,0),(28,0),(24,0),(32,0),(32,0),(36,0),(40,0),
        (44,0),(40,0),(44,0),(52,0),(48,0),(56,0),(60,0),(56,0),(60,0),(68,0),(8,0),(64,0),
    ]),
    (8, &[
        (0,0),(0,0),(4,0),(8,0),(8,0),(12,0),(16,0),(16,0),(20,0),(24,0),(20,0),(28,0),(32,0),(28,0),(36,0),
        (40,0),(44,0),(48,0),(52,0),(48,0),(56,0),(56,0),(60,0),(60,0),(64,0),(64,0),(0,0),(68,0),
    ]),
    (9, &[
        (0,0),(4,0),(8,0),(8,0),(12,0),(16,0),(16,0),(20,0),(24,0),(28,0),(28,0),(32,0),(40,0),(36,0),(40,0),
        (44,0),(48,0),(52,0),(60,0),(56,0),(60,0),(64,0),(64,0),(68,0),(12,0),(68,0),
    ]),
    (10, &[
        (0,0),(4,0),(8,0),(12,0),(12,0),(16,0),(20,0),(24,0),(28,0),(28,0),(32,0),(36,0),(40,0),(40,0),
        (44,0),(48,0),(52,0),(52,0),(56,0),(60,0),(64,0),(28,0),(68,0),
    ]),
    (11, &[
        (0,0),(4,0),(8,0),(12,0),(16,0),(20,0),(24,0),(24,0),(28,0),(36,0),(32,0),(40,0),(40,0),(44,0),
        (48,0),(52,0),(48,0),(56,0),(60,0),(60,0),(64,0),(12,0),(68,0),
    ]),
    (12, &[
        (4,0),(0,0),(8,0),(12,0),(12,0),(16,0),(20,0),(16,0),(24,0),(32,0),(28,0),(36,0),(40,0),(44,0),
        (48,0),(52,0),(48,0),(56,0),(60,0),(56,0),(64,0),(64,0),(32,0),(68,0),
    ]),
    (13, &[
        (4,0),(0,0),(8,0),(12,0),(16,0),(16,0),(20,0),(20,0),(24,0),(24,0),(28,0),(28,0),(32,0),(36,0),
        (36,0),(40,0),(44,0),(44,0),(48,0),(52,0),(56,0),(60,0),(64,0),(64,0),(16,0),(68,0),
    ]),
    (14, &[
        (0,0),(0,0),(4,0),(12,0),(8,0),(16,0),(20,0),(24,0),(28,0),(32,0),(36,0),(40,0),(48,0),(44,0),(48,0),
        (52,0),(52,0),(56,0),(64,0),(60,0),(20,0),(68,0),
    ]),
    (15, &[
        (0,0),(4,0),(4,0),(12,0),(8,0),(12,0),(16,0),(20,0),(20,0),(24,0),(28,0),(32,0),(40,0),(36,0),(40,0),
        (48,0),(44,0),(52,0),(60,0),(56,0),(60,0),(68,0),(20,0),(64,0),
    ]),
    (16, &[
        (0,0),(4,0),(8,0),(12,0),(16,0),(20,0),(28,0),(24,0),(32,0),(36,0),(32,0),(40,0),(44,0),(44,0),
        (48,0),(56,0),(52,0),(60,0),(68,0),(16,0),(64,0),
    ]),
    (17, &[
        (4,0),(0,0),(8,0),(12,0),(16,0),(20,0),(24,0),(28,0),(28,0),(32,0),(32,0),(36,0),(40,0),(44,0),
        (48,0),(52,0),(56,0),(60,0),(64,0),(12,0),(68,0),
    ]),
    (18, &[
        (0,0),(0,0),(4,0),(8,0),(12,0),(12,0),(20,0),(16,0),(24,0),(28,0),(32,0),(36,0),(40,0),(44,0),(48,0),
        (52,0),(56,0),(60,0),(64,0),(64,0),(68,0),(16,0),(68,0),
    ]),
    (19, &[
        (4,0),(0,0),(8,0),(12,0),(16,0),(20,0),(28,0),(24,0),(28,0),(32,0),(36,0),(40,0),(44,0),(48,0),
        (48,0),(56,0),(52,0),(60,0),(64,0),(64,0),(68,0),(24,0),(68,0),
    ]),
    (20, &[
        (0,0),(4,0),(8,0),(16,0),(12,0),(20,0),(28,0),(24,0),(32,0),(36,0),(36,0),(40,0),(44,0),(48,0),
        (48,0),(56,0),(52,0),(60,0),(64,0),(64,0),(12,0),(68,0),
    ]),
    (21, &[
        (0,0),(0,0),(4,0),(8,0),(12,0),(16,0),(16,0),(20,0),(24,0),(28,0),(32,0),(36,0),(40,0),(36,0),(40,0),
        (48,0),(44,0),(52,0),(56,0),(52,0),(60,0),(64,0),(60,0),(64,0),(68,0),(20,0),(68,0),
    ]),
    (22, &[
        (0,0),(4,0),(4,0),(8,0),(8,0),(12,0),(16,0),(16,0),(20,0),(24,0),(20,0),(28,0),(32,0),(36,0),(36,0),
        (40,0),(44,0),(48,0),(52,0),(56,0),(60,0),(64,0),(68,0),(0,0),(68,0),
    ]),
    (23, &[
        (4,0),(0,0),(8,0),(12,0),(12,0),(16,0),(20,0),(24,0),(28,0),(28,0),(32,0),(32,0),(36,0),(40,0),
        (40,0),(44,0),(48,0),(48,0),(52,0),(52,0),(56,0),(64,0),(60,0),(20,0),(68,0),
    ]),
    (24, &[
        (0,0),(4,0),(8,0),(12,0),(8,0),(16,0),(20,0),(16,0),(24,0),(24,0),(28,0),(32,0),(36,0),(32,0),(40,0),
        (44,0),(48,0),(52,0),(56,0),(60,0),(60,0),(68,0),(20,0),(64,0),
    ]),
    (25, &[
        (0,0),(4,0),(8,0),(12,0),(12,0),(16,0),(24,0),(20,0),(24,0),(32,0),(28,0),(36,0),(44,0),(40,0),
        (48,0),(48,0),(52,0),(56,0),(60,0),(64,0),(4,0),(68,0),
    ]),
    (26, &[
        (0,0),(4,0),(4,0),(8,0),(8,0),(12,0),(16,0),(16,0),(20,0),(24,0),(28,0),(28,0),(32,0),(36,0),(40,0),
        (44,0),(48,0),(52,0),(60,0),(56,0),(64,0),(68,0),(0,0),(68,0),
    ]),
    (27, &[
        (0,0),(4,0),(8,0),(12,0),(12,0),(16,0),(16,0),(20,0),(24,0),(32,0),(28,0),(36,0),(36,0),(40,0),
        (44,0),(48,0),(48,0),(52,0),(60,0),(56,0),(60,0),(64,0),(20,0),(68,0),
    ]),
    (28, &[
        (0,0),(0,0),(4,0),(4,0),(8,0),(12,0),(12,0),(16,0),(16,0),(20,0),(24,0),(28,0),(28,0),(32,0),(36,0),
        (40,0),(40,0),(44,0),(48,0),(44,0),(48,0),(52,0),(52,0),(56,0),(60,0),(56,0),(64,0),(0,0),(68,0),
    ]),
    (29, &[
        (4,0),(0,0),(8,0),(16,0),(12,0),(20,0),(28,0),(24,0),(32,0),(32,0),(36,0),(40,0),(40,0),(44,0),
        (48,0),(56,0),(52,0),(60,0),(64,0),(16,0),(68,0),
    ]),
    (30, &[
        (0,0),(4,0),(8,0),(8,0),(12,0),(16,0),(16,0),(20,0),(24,0),(32,0),(28,0),(36,0),(44,0),(40,0),(48,0),
        (48,0),(52,0),(52,0),(56,0),(56,0),(60,0),(64,0),(4,0),(68,0),
    ]),
    (31, &[
        (0,0),(0,0),(4,0),(8,0),(4,0),(12,0),(16,0),(16,0),(20,0),(24,0),(20,0),(24,0),(32,0),(28,0),(32,0),
        (36,0),(40,0),(44,0),(48,0),(44,0),(52,0),(60,0),(56,0),(64,0),(64,0),(68,0),(32,0),(68,0),
    ]),
    (32, &[
        (0,0),(0,0),(4,0),(4,0),(8,0),(12,0),(16,0),(20,0),(24,0),(28,0),(24,0),(32,0),(40,0),(36,0),(44,0),
        (52,0),(48,0),(52,0),(56,0),(60,0),(60,0),(64,0),(64,0),(8,0),(68,0),
    ]),
    (33, &[
        (4,0),(0,0),(8,0),(16,0),(12,0),(20,0),(24,0),(28,0),(28,0),(32,0),(36,0),(40,0),(48,0),(44,0),
        (52,0),(56,0),(60,0),(64,0),(20,0),(68,0),
    ]),
    (34, &[
        (4,0),(0,0),(8,0),(12,0),(16,0),(20,0),(24,0),(28,0),(32,0),(36,0),(36,0),(40,0),(44,0),(44,0),
        (48,0),(52,0),(56,0),(60,0),(64,0),(64,0),(68,0),(16,0),(68,0),
    ]),
    (35, &[
        (0,0),(4,0),(8,0),(16,0),(12,0),(20,0),(28,0),(24,0),(32,0),(36,0),(40,0),(44,0),(52,0),(48,0),
        (56,0),(64,0),(60,0),(68,0),(20,0),(68,0),
    ]),
    (36, &[
        (0,0),(4,0),(8,0),(16,0),(12,0),(20,0),(24,0),(24,0),(28,0),(32,0),(32,0),(36,0),(40,0),(44,0),
        (48,0),(52,0),(56,0),(60,0),(68,0),(20,0),(64,0),
    ]),
    (37, &[
        (0,0),(4,0),(4,0),(12,0),(8,0),(16,0),(24,0),(20,0),(28,0),(36,0),(32,0),(36,0),(44,0),(40,0),(48,0),
        (52,0),(56,0),(60,0),(64,0),(20,0),(68,0),
    ]),
    (38, &[
        (4,0),(0,0),(8,0),(12,0),(12,0),(16,0),(24,0),(20,0),(28,0),(32,0),(28,0),(36,0),(40,0),(44,0),
        (48,0),(52,0),(56,0),(60,0),(60,0),(64,0),(32,0),(68,0),
    ]),
    (39, &[
        (0,0),(0,0),(4,0),(8,0),(8,0),(12,0),(16,0),(20,0),(24,0),(32,0),(28,0),(32,0),(40,0),(36,0),(44,0),
        (48,0),(48,0),(52,0),(56,0),(52,0),(60,0),(64,0),(0,0),(68,0),
    ]),
];

/// The delta streams of `unreliable(PLAN, 4, seed, restart_after=6)` for
/// seeds 0..=19, same shape and provenance as `NO_RESTART`.
#[rustfmt::skip]
const RESTART: &[(u32, &[(u8, u8)])] = &[
    (0, &[
        (0,0),(4,0),(8,0),(12,0),(16,0),(20,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (1, &[
        (0,0),(0,0),(4,0),(12,0),(8,0),(16,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (2, &[
        (4,0),(0,0),(8,0),(12,0),(8,0),(12,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (3, &[
        (0,0),(0,0),(4,0),(8,0),(12,0),(16,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (4, &[
        (0,0),(0,0),(4,0),(8,0),(4,0),(12,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (5, &[
        (4,0),(0,0),(8,0),(12,0),(16,0),(20,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (6, &[
        (0,0),(4,0),(8,0),(16,0),(12,0),(16,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (7, &[
        (0,0),(4,0),(4,0),(12,0),(8,0),(12,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (8, &[
        (0,0),(0,0),(4,0),(8,0),(8,0),(12,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (9, &[
        (0,0),(4,0),(8,0),(8,0),(12,0),(16,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (10, &[
        (0,0),(4,0),(8,0),(12,0),(12,0),(16,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (11, &[
        (0,0),(4,0),(8,0),(12,0),(16,0),(20,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (12, &[
        (4,0),(0,0),(8,0),(12,0),(12,0),(16,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (13, &[
        (4,0),(0,0),(8,0),(12,0),(16,0),(16,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (14, &[
        (0,0),(0,0),(4,0),(12,0),(8,0),(16,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (15, &[
        (0,0),(4,0),(4,0),(12,0),(8,0),(12,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (16, &[
        (0,0),(4,0),(8,0),(12,0),(16,0),(20,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (17, &[
        (4,0),(0,0),(8,0),(12,0),(16,0),(20,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (18, &[
        (0,0),(0,0),(4,0),(8,0),(12,0),(12,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
    (19, &[
        (4,0),(0,0),(8,0),(12,0),(16,0),(20,0),(0,1),(4,1),(8,1),(12,1),(16,1),(20,1),(24,1),(28,1),(32,1),
        (36,1),(40,1),(44,1),(48,1),(52,1),(56,1),(60,1),(64,1),(68,1),
    ]),
];

/// The chunks `unreliable` would have to produce for the frozen (offset,
/// attempt) pairs: every chunk is `PLAN[o..o+4]` clamped, with the recorded
/// attempt.
fn chunks_of(pairs: &[(u8, u8)]) -> Vec<Chunk> {
    pairs
        .iter()
        .map(|&(o, a)| {
            let o = o as usize;
            Chunk::from(Delta::with_attempt(
                text::suffix(text::prefix(PLAN, o + 4), o),
                o as i64,
                a as i64,
            ))
        })
        .collect()
}

/// The ported generator reproduces the Python oracle's `unreliable` streams
/// exactly — every chunk, in order, for every seed the oracle parametrizes.
#[test]
fn unreliable_streams_match_the_python_oracle() {
    for &(seed, pairs) in NO_RESTART {
        assert_eq!(unreliable(PLAN, 4, seed, None), chunks_of(pairs), "seed {seed}");
    }
    for &(seed, pairs) in RESTART {
        assert_eq!(unreliable(PLAN, 4, seed, Some(6)), chunks_of(pairs), "seed {seed}");
    }
}

#[test]
fn unreliable_delivery_comes_out_once_and_in_order() {
    for seed in 0..40u32 {
        let chunks = unreliable(PLAN, 4, seed, None);
        // the fake really repeats or reorders
        let joined: String = chunks.iter().map(|c| c.text()).collect();
        assert_ne!(joined, PLAN, "seed {seed}");
        let (text, guard) = through(chunks);
        assert_eq!(text, PLAN, "seed {seed}");
        assert_eq!(guard.missing(), 0, "seed {seed}");
        assert!(guard.diverged.is_none(), "seed {seed}");
        assert!(guard.repeats + guard.reordered > 0, "seed {seed}");
    }
}

#[test]
fn a_reply_started_over_runs_only_what_is_new() {
    for seed in 0..20u32 {
        let chunks = unreliable(PLAN, 4, seed, Some(6));
        let (text, guard) = through(chunks);
        assert_eq!(text, PLAN, "seed {seed}");
        assert_eq!(guard.restarts, 1, "seed {seed}");
        assert!(guard.diverged.is_none(), "seed {seed}");
    }
}

#[test]
fn a_restart_with_other_lines_is_not_trusted() {
    let first = vec![Delta::new("click 100 200\n", 0), Delta::new("type ", 14)];
    let again = vec![Delta::with_attempt("click 999 999\n", 0, 1)];
    let (text, guard) = through(first.into_iter().chain(again));
    assert_eq!(text, "click 100 200\ntype "); // nothing of the second plan
    assert!(
        guard
            .diverged
            .as_ref()
            .is_some_and(|why| why.contains("different lines")),
        "{:?}",
        guard.diverged
    );
}

#[test]
fn the_same_offset_with_other_text_is_not_trusted() {
    let (text, guard) = through(vec![Delta::new("click 1 1\n", 0), Delta::new("click 2 2\n", 0)]);
    assert_eq!(text, "click 1 1\n");
    assert!(guard.diverged.is_some());
}

#[test]
fn a_gap_that_never_fills_holds_back_what_follows() {
    let (text, guard) = through(vec![Delta::new("click 1 1\n", 0), Delta::new("click 3 3\n", 20)]);
    assert_eq!(text, "click 1 1\n");
    assert_eq!(guard.missing(), 1);
}

#[test]
fn late_chunks_from_a_replaced_attempt_are_dropped() {
    let (text, guard) = through(vec![
        Delta::with_attempt("click 1 1\n", 0, 1),
        Delta::with_attempt("click 1 1\n", 0, 0),
    ]);
    assert_eq!(text, "click 1 1\n");
    assert_eq!(guard.repeats, 1);
}

#[test]
fn plain_text_passes_through_including_intended_repeats() {
    let (text, _) = through(vec!["scroll 1 1 0 300\n", "scroll 1 1 0 300\n"]);
    assert_eq!(text, "scroll 1 1 0 300\nscroll 1 1 0 300\n");
}

#[test]
fn pending_chunks_are_bounded() {
    let mut guard = StreamGuard::new();
    for i in 0..300u32 {
        guard.feed(Delta::new("x", 10 + i as i64));
    }
    assert_eq!(guard.diverged.as_deref(), Some("too many chunks out of order"));
}

// Two negative cases straight from the Python source's branches (the oracle
// does not exercise them directly; the review maps them to the source lines).

#[test]
fn a_chunk_with_a_negative_offset_is_not_trusted() {
    let (text, guard) = through(vec![Delta::new("click 1 1\n", 0), Delta::new("x", -5)]);
    assert_eq!(text, "click 1 1\n");
    assert_eq!(guard.diverged.as_deref(), Some("a chunk with a negative offset"));
}

#[test]
fn a_diverged_guard_passes_nothing_on() {
    let mut guard = StreamGuard::new();
    guard.feed(Delta::new("click 1 1\n", 0));
    guard.feed(Delta::new("click 2 2\n", 0)); // diverges
    assert_eq!(guard.feed(Delta::new("type x\n", 10)), "");
    assert_eq!(guard.feed("plain"), "");
    assert_eq!(guard.text, "click 1 1\n");
}
