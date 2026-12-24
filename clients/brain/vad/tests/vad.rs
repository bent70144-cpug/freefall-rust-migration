//! Rust mirrors of the Python VAD behavior oracles, with identical inputs:
//!
//! - `tests/test_vad_empty_frame.py` → `empty_frame_does_not_reset_speech_onset_or_repeat_partial`
//! - `tests/test_vad_noise_escape.py` → `a_fan_after_speech_ends_the_utterance`,
//!   `silence_still_ends_after_the_hangover`, `softer_speech_is_not_taken_for_noise`,
//!   `speech_loud_sound_never_escapes`, `recorded_speech_with_pauses_is_never_cut_before_it_ends`
//!
//! The noise the oracles synthesize comes from CPython's `random.Random`
//! (MT19937 plus the stdlib `gauss`), reimplemented here so `fan()` and the
//! recorded-speech room-noise mixes are byte-identical to the Python inputs.
//! `synthesized_streams_match_cpython_exactly` and
//! `recorded_noise_mixes_match_cpython_exactly` anchor that parity against
//! values observed from the Python oracle helpers on this checkout (CPython
//! 3.12.16; see the review for provenance).
//!
//! The `say` fixtures are read from `tests/fixtures/voice/` with a minimal
//! RIFF/PCM16-mono parser; all four are 16 kHz mono, so the oracle's
//! `resample(pcm, rate, 16000)` returns the PCM unchanged.

use freefall_vad::{EnergyVAD, rms_dbfs};
use std::path::{Path, PathBuf};

const RATE: i64 = 16000;

// ---------------------------------------------------------------- CPython RNG

/// CPython 3.12's `random.Random`: MT19937 plus `random.gauss` (Box-Muller
/// with a one-value cache, Lib/random.py). Only what the oracles use:
/// construction from a small non-negative int seed, `random()` and `gauss()`.
struct Mt19937 {
    mt: [u32; 624],
    index: usize,
    gauss_next: Option<f64>,
}

impl Mt19937 {
    /// `random.Random(seed)` for a small non-negative int seed: CPython seeds
    /// MT19937 through `init_by_array` with the seed's 32-bit words.
    fn with_seed(seed: u32) -> Self {
        let mut r = Self {
            mt: [0; 624],
            index: 624,
            gauss_next: None,
        };
        r.init_by_array(&[seed]);
        r
    }

    fn init_genrand(&mut self, s: u32) {
        self.mt[0] = s;
        for i in 1..624 {
            self.mt[i] = 1812433253u32
                .wrapping_mul(self.mt[i - 1] ^ (self.mt[i - 1] >> 30))
                .wrapping_add(i as u32);
        }
        self.index = 624;
    }

    fn init_by_array(&mut self, key: &[u32]) {
        self.init_genrand(19650218);
        let (mut i, mut j) = (1usize, 0usize);
        for _ in 0..624.max(key.len()) {
            self.mt[i] ^= (self.mt[i - 1] ^ (self.mt[i - 1] >> 30)).wrapping_mul(1664525);
            self.mt[i] = self.mt[i].wrapping_add(key[j]).wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= 624 {
                self.mt[0] = self.mt[623];
                i = 1;
            }
            if j >= key.len() {
                j = 0;
            }
        }
        for _ in 1..624 {
            self.mt[i] ^= (self.mt[i - 1] ^ (self.mt[i - 1] >> 30)).wrapping_mul(1566083941);
            self.mt[i] = self.mt[i].wrapping_sub(i as u32);
            i += 1;
            if i >= 624 {
                self.mt[0] = self.mt[623];
                i = 1;
            }
        }
        self.mt[0] = 0x8000_0000;
    }

    fn next_u32(&mut self) -> u32 {
        if self.index >= 624 {
            // The C twist. (The CPython "index == N+1" reseed branch is
            // unreachable: index is only ever set to N or reset to 0.)
            for kk in 0..227 {
                let y = (self.mt[kk] & 0x8000_0000) | (self.mt[kk + 1] & 0x7fff_ffff);
                self.mt[kk] = self.mt[kk + 397] ^ (y >> 1) ^ mag01(y);
            }
            for kk in 227..623 {
                let y = (self.mt[kk] & 0x8000_0000) | (self.mt[kk + 1] & 0x7fff_ffff);
                self.mt[kk] = self.mt[kk - 227] ^ (y >> 1) ^ mag01(y);
            }
            let y = (self.mt[623] & 0x8000_0000) | (self.mt[0] & 0x7fff_ffff);
            self.mt[623] = self.mt[396] ^ (y >> 1) ^ mag01(y);
            self.index = 0;
        }
        let mut y = self.mt[self.index];
        self.index += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }

    /// `random.Random.random()`: the 53-bit draw from two 32-bit outputs.
    fn random(&mut self) -> f64 {
        let a = self.next_u32() >> 5;
        let b = self.next_u32() >> 6;
        (a as f64 * 67108864.0 + b as f64) * (1.0 / 9007199254740992.0)
    }

    /// `random.Random.gauss(mu, sigma)` (Lib/random.py): Box-Muller with the
    /// cached second value of each pair.
    fn gauss(&mut self, mu: f64, sigma: f64) -> f64 {
        let z = match self.gauss_next.take() {
            Some(z) => z,
            None => {
                let x2pi = self.random() * (2.0 * std::f64::consts::PI);
                let g2rad = (-2.0 * (1.0 - self.random()).ln()).sqrt();
                let z = x2pi.cos() * g2rad;
                self.gauss_next = Some(x2pi.sin() * g2rad);
                z
            }
        };
        mu + z * sigma
    }
}

fn mag01(y: u32) -> u32 {
    if y & 1 != 0 { 0x9908_b0df } else { 0 }
}

// ---------------------------------------------------------- oracle synthesizers

/// test_vad_noise_escape.tone(seconds, amp=8000.0, freq=220)
fn tone(seconds: f64, amp: f64, freq: i64) -> Vec<u8> {
    let n = (RATE as f64 * seconds) as i64;
    let mut out = Vec::with_capacity(n as usize * 2);
    for i in 0..n {
        // int(amp * math.sin(2 * math.pi * freq * i / RATE))
        let x = amp * (2.0 * std::f64::consts::PI * freq as f64 * i as f64 / RATE as f64).sin();
        out.extend_from_slice(&(x as i16).to_le_bytes());
    }
    out
}

/// test_vad_noise_escape.silence(seconds)
fn silence(seconds: f64) -> Vec<u8> {
    vec![0u8; 2 * (RATE as f64 * seconds) as usize]
}

/// test_vad_noise_escape.fan(seconds, level=600.0, seed=3)
fn fan(seconds: f64, level: f64, seed: u32) -> Vec<u8> {
    let mut rng = Mt19937::with_seed(seed);
    let mut out = Vec::new();
    let mut lp = 0.0f64;
    for _ in 0..(RATE as f64 * seconds) as i64 {
        lp = 0.9 * lp + 0.1 * rng.gauss(0.0, 1.0);
        // max(-32768, min(32767, int(lp * level * 4.4)))
        let v = (lp * level * 4.4) as i64;
        out.extend_from_slice(&(v.clamp(-32768, 32767) as i16).to_le_bytes());
    }
    out
}

/// test_vad_noise_escape.syllables(seconds, amp=8000.0)
fn syllables(seconds: f64, amp: f64) -> Vec<u8> {
    let n = (RATE as f64 * seconds) as i64;
    let mut out = Vec::with_capacity(n as usize * 2);
    for i in 0..n {
        // int(amp * (0.15 + 0.85 * abs(sin(pi * 4 * i / RATE))) * sin(2 * pi * 220 * i / RATE))
        let env = 0.15 + 0.85 * (std::f64::consts::PI * 4.0 * i as f64 / RATE as f64).sin().abs();
        let x = amp * env * (2.0 * std::f64::consts::PI * 220.0 * i as f64 / RATE as f64).sin();
        out.extend_from_slice(&(x as i16).to_le_bytes());
    }
    out
}

/// test_vad_noise_escape.boundaries(pcm, vad=None, chunk_ms=40): feed in 40 ms
/// chunks, report the start/end events with `round(e.t, 3)` (every t here is a
/// multiple of 40 ms, so the rounding never changes the value).
fn boundaries(pcm: &[u8]) -> Vec<(&'static str, f64)> {
    boundaries_with(pcm, EnergyVAD::new().rate(RATE))
}

fn boundaries_with(pcm: &[u8], mut vad: EnergyVAD) -> Vec<(&'static str, f64)> {
    let step = (RATE * 40 / 1000 * 2) as usize;
    let mut out = Vec::new();
    for chunk in pcm.chunks(step) {
        out.extend(
            vad.feed(chunk)
                .into_iter()
                .filter(|e| e.kind != "speech")
                .map(|e| (e.kind, (e.t * 1000.0).round() / 1000.0)),
        );
    }
    out
}

// --------------------------------------------------------------- WAV fixtures

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../tests/fixtures/voice")
        .join(format!("{name}.wav"))
}

/// The slice of `src/freefall/audio/sources.py:read_wav` the oracle needs:
/// (mono PCM16 bytes, rate) from a RIFF file, walking chunks like the stdlib
/// `wave` reader (unknown chunks such as the fixtures' FLLR are skipped).
fn read_wav(path: &Path) -> (Vec<u8>, i64) {
    let b = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    assert!(
        b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WAVE",
        "not a RIFF/WAVE file: {}",
        path.display()
    );
    let (mut rate, mut data) = (None, None);
    let mut pos = 12;
    while pos + 8 <= b.len() {
        let tag = &b[pos..pos + 4];
        let size = u32::from_le_bytes([b[pos + 4], b[pos + 5], b[pos + 6], b[pos + 7]]) as usize;
        let body = pos + 8;
        assert!(body + size <= b.len(), "chunk {tag:?} overruns {}", path.display());
        if tag == b"fmt " as &[u8] {
            let f = &b[body..body + size];
            assert!(f.len() >= 16, "short fmt chunk in {}", path.display());
            let audio_format = u16::from_le_bytes([f[0], f[1]]);
            let channels = u16::from_le_bytes([f[2], f[3]]);
            let sr = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
            let bits = u16::from_le_bytes([f[14], f[15]]);
            assert_eq!(audio_format, 1, "only 16-bit PCM WAV is supported ({})", path.display());
            assert_eq!(channels, 1, "the voice fixtures are mono ({})", path.display());
            assert_eq!(bits, 16, "only 16-bit PCM WAV is supported ({})", path.display());
            rate = Some(sr as i64);
        } else if tag == b"data" as &[u8] {
            data = Some(b[body..body + size].to_vec());
        }
        pos = body + size + (size & 1);
    }
    (
        data.unwrap_or_else(|| panic!("no data chunk in {}", path.display())),
        rate.unwrap_or_else(|| panic!("no fmt chunk in {}", path.display())),
    )
}

fn pcm16(bytes: &[u8]) -> Vec<i16> {
    bytes
        .chunks_exact(2)
        .map(|p| i16::from_le_bytes([p[0], p[1]]))
        .collect()
}

/// The recorded-speech room-noise mix from the oracle: every sample (the
/// trailing silence included) plus `int(rng.gauss(0, 30))`, clamped.
fn noisy(pcm: &[u8], tail: &[u8], rng: &mut Mt19937) -> Vec<u8> {
    let mut full = pcm.to_vec();
    full.extend_from_slice(tail);
    pcm16(&full)
        .into_iter()
        .map(|x| {
            let v = x as i64 + rng.gauss(0.0, 30.0) as i64;
            v.clamp(-32768, 32767) as i16
        })
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

// ---------------------------------------------------------------------- tests

/// tests/test_vad_empty_frame.py:test_empty_frame_does_not_reset_speech_onset_or_repeat_partial
#[test]
fn empty_frame_does_not_reset_speech_onset_or_repeat_partial() {
    let mut vad = EnergyVAD::new().rate(1000).start_ms(20);
    let pcm = [0x00u8, 0x20].repeat(10);

    assert!(vad.feed(&pcm).is_empty());
    assert!(vad.feed(b"").is_empty());
    let start = vad.feed(&pcm);
    assert_eq!(start.len(), 1);
    assert_eq!(start[0].kind, "start");
    assert_eq!(start[0].t, 0.02);
    assert!(vad.feed(b"").is_empty());
    let flushed = vad.flush();
    assert_eq!(flushed.len(), 1);
    assert_eq!(flushed[0].pcm, pcm.repeat(2));
}

/// tests/test_vad_noise_escape.py:test_a_fan_after_speech_ends_the_utterance
#[test]
fn a_fan_after_speech_ends_the_utterance() {
    let pcm: Vec<u8> = [silence(0.3), tone(1.0, 8000.0, 220), fan(4.0, 600.0, 3)].concat();
    let events = boundaries(&pcm);
    let kinds: Vec<&str> = events.iter().map(|(k, _)| *k).collect();
    assert_eq!(kinds, vec!["start", "end"]);
    let end = events[1].1;
    assert!((1.3 + 0.7..=1.3 + 0.9).contains(&end), "{events:?}"); // the escape (750 ms), not the 20 s cap

    // The fan is the room now: a request over it starts and ends again.
    let events = boundaries(&[pcm.clone(), tone(1.0, 8000.0, 220), fan(2.0, 600.0, 4)].concat());
    let kinds: Vec<&str> = events.iter().map(|(k, _)| *k).collect();
    assert_eq!(kinds, vec!["start", "end", "start", "end"], "{events:?}");

    // Without the escape it never ends while the fan runs: the old behaviour.
    let held = boundaries_with(&pcm, EnergyVAD::new().rate(RATE).noise_escape_ms(0));
    let kinds: Vec<&str> = held.iter().map(|(k, _)| *k).collect();
    assert_eq!(kinds, vec!["start"]);
}

/// tests/test_vad_noise_escape.py:test_silence_still_ends_after_the_hangover
#[test]
fn silence_still_ends_after_the_hangover() {
    let events = boundaries(&[silence(0.3), tone(1.0, 8000.0, 220), silence(1.5)].concat());
    let kinds: Vec<&str> = events.iter().map(|(k, _)| *k).collect();
    assert_eq!(kinds, vec!["start", "end"]);
    assert!(1.3 + 0.48 <= events[1].1 && events[1].1 <= 1.3 + 0.56, "{events:?}");
}

/// tests/test_vad_noise_escape.py:test_softer_speech_is_not_taken_for_noise
#[test]
fn softer_speech_is_not_taken_for_noise() {
    // A loud word, then 1.5 s of softer speech (about 14 dB down) that rises
    // and falls like syllables: not steady, so nothing ends until the silence.
    let events = boundaries(
        &[
            silence(0.3),
            tone(0.5, 8000.0, 220),
            syllables(1.5, 1600.0),
            silence(1.0),
        ]
        .concat(),
    );
    let kinds: Vec<&str> = events.iter().map(|(k, _)| *k).collect();
    assert_eq!(kinds, vec!["start", "end"]);
    assert!(events[1].1 >= 0.3 + 0.5 + 1.5 + 0.48, "{events:?}");
}

/// tests/test_vad_noise_escape.py:test_speech_loud_sound_never_escapes
#[test]
fn speech_loud_sound_never_escapes() {
    // Steady but as loud as the speech (a held vowel): only silence ends it.
    let events = boundaries(&[silence(0.3), tone(2.0, 8000.0, 220), silence(1.0)].concat());
    let kinds: Vec<&str> = events.iter().map(|(k, _)| *k).collect();
    assert_eq!(kinds, vec!["start", "end"]);
    assert!(events[1].1 >= 2.3 + 0.48, "{events:?}");
}

/// tests/test_vad_noise_escape.py:test_recorded_speech_with_pauses_is_never_cut_before_it_ends
#[test]
fn recorded_speech_with_pauses_is_never_cut_before_it_ends() {
    // The `say` fixtures with natural pauses between words end only after the
    // last voiced sound, with room noise mixed in.
    let mut rng = Mt19937::with_seed(1);
    for name in ["en_open_type", "fr_open_type", "ar_open_type", "en_stop"] {
        let (pcm, rate) = read_wav(&fixture(name));
        assert_eq!(rate, RATE); // resample(pcm, rate, RATE): identity for these 16 kHz fixtures
        let noisy_pcm = noisy(&pcm, &silence(1.5), &mut rng);
        let step = (RATE / 50 * 2) as usize;
        let last = (0..pcm.len())
            .step_by(step)
            .filter(|&i| rms_dbfs(&pcm[i..(i + step).min(pcm.len())]) > -40.0)
            .max()
            .unwrap_or_else(|| panic!("no window over -40 dBFS in {name}")) as f64
            / 2.0
            / RATE as f64;
        let events = boundaries(&noisy_pcm);
        let ends: Vec<f64> = events.iter().filter(|(k, _)| *k == "end").map(|(_, t)| *t).collect();
        assert!(
            ends.len() == 1 && ends[0] > last,
            "{name}: events={events:?}, last={last}"
        );
    }
}

/// Not an oracle case: `feed(pcm, emit_speech=False)` (what voice.py calls
/// between partial transcripts) and `utterance()`/`flush()` outside the
/// covered paths have no dedicated Python test; these expectations come
/// straight from `src/freefall/audio/vad.py` (feed lines 90-96, `utterance`
/// lines 115-117, `flush` lines 135-140) and are marked INFERRED in the review.
#[test]
fn feed_without_speech_snapshot_and_idle_flush_follow_the_source() {
    let mut vad = EnergyVAD::new().rate(1000).start_ms(20);
    let pcm = [0x00u8, 0x20].repeat(10);

    assert!(vad.feed_with(&pcm, false).is_empty());
    let start = vad.feed_with(&pcm, false);
    assert_eq!(start.len(), 1);
    assert_eq!(start[0].kind, "start");
    assert!(start[0].pcm.is_empty()); // VADEvent("start", t=...): pcm defaults to b""
    assert_eq!(vad.utterance(), pcm.repeat(2)); // pre-roll included once the gate opens
    let end = vad.flush();
    assert_eq!(end.len(), 1);
    assert_eq!(end[0].kind, "end");
    assert_eq!(end[0].pcm, pcm.repeat(2));
    assert!(vad.utterance().is_empty()); // b"" between utterances
    assert!(vad.flush().is_empty());
}

/// Anchors the CPython RNG and the synthesized PCM against values observed by
/// running the Python oracle helpers (`random.Random(...).random()/gauss()`,
/// tone/fan/syllables/silence fingerprints) on this checkout — CPython 3.12.16.
#[test]
fn synthesized_streams_match_cpython_exactly() {
    // random.Random(1).random(), first four:
    let mut r = Mt19937::with_seed(1);
    assert_eq!(r.random(), 0.13436424411240122);
    assert_eq!(r.random(), 0.8474337369372327);
    assert_eq!(r.random(), 0.763774618976614);
    assert_eq!(r.random(), 0.2550690257394217);
    // random.Random(3).gauss(0, 1), first six:
    let mut g = Mt19937::with_seed(3);
    assert_eq!(g.gauss(0.0, 1.0), 0.09470803828730423);
    assert_eq!(g.gauss(0.0, 1.0), 1.2500243810835503);
    assert_eq!(g.gauss(0.0, 1.0), -0.931378367720707);
    assert_eq!(g.gauss(0.0, 1.0), 0.9923772805192402);
    assert_eq!(g.gauss(0.0, 1.0), -0.25915453769343405);
    assert_eq!(g.gauss(0.0, 1.0), -0.26151098398117395);
    // random.Random(1).gauss(0, 30), first four:
    let mut g2 = Mt19937::with_seed(1);
    assert_eq!(g2.gauss(0.0, 30.0), 38.64554259466389);
    assert_eq!(g2.gauss(0.0, 30.0), 43.483368260993124);
    assert_eq!(g2.gauss(0.0, 30.0), 1.9900742681478572);
    assert_eq!(g2.gauss(0.0, 30.0), -22.936309529148954);

    // (sample count, sample sum, first three, last three) per stream.
    assert_fingerprint(
        &tone(1.0, 8000.0, 220),
        16000,
        0,
        &[0, 690, 1375],
        &[-2050, -1375, -690],
    );
    assert_fingerprint(&fan(4.0, 600.0, 3), 64000, -428229, &[25, 352, 71], &[-837, -346, 79]);
    assert_fingerprint(&fan(2.0, 600.0, 4), 32000, 647394, &[10, 132, -2], &[-333, -422, -442]);
    assert_fingerprint(&syllables(1.5, 1600.0), 24000, 0, &[0, 20, 41], &[-62, -41, -20]);
    assert_fingerprint(&silence(0.3), 4800, 0, &[0, 0, 0], &[0, 0, 0]);
}

/// Anchors the four recorded-speech noise mixes (sample count, sum, first and
/// last samples) against the values the Python oracle produced on this
/// checkout, with the RNG stream continuing across the files like the test does.
#[test]
fn recorded_noise_mixes_match_cpython_exactly() {
    let mut rng = Mt19937::with_seed(1);
    let cases = [
        ("en_open_type", 59001, -323018, [69, 93, 46], [-31, -16, 36]),
        ("fr_open_type", 51084, -62698, [43, 27, 29], [37, 0, 23]),
        ("ar_open_type", 76011, -26712, [36, -21, 42], [34, -38, 1]),
        ("en_stop", 32405, -47772, [43, 40, -27], [-7, 11, 32]),
    ];
    for (name, samples, sum, first, last) in cases {
        let (pcm, rate) = read_wav(&fixture(name));
        assert_eq!(rate, RATE);
        let mixed = noisy(&pcm, &silence(1.5), &mut rng);
        assert_fingerprint(&mixed, samples, sum, &first, &last);
    }
}

fn assert_fingerprint(pcm: &[u8], samples: usize, sum: i64, first: &[i16], last: &[i16]) {
    let s = pcm16(pcm);
    assert_eq!(s.len(), samples);
    assert_eq!(s.iter().map(|&x| x as i64).sum::<i64>(), sum);
    assert_eq!(&s[..first.len()], first);
    assert_eq!(&s[s.len() - last.len()..], last);
}
