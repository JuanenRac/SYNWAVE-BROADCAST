// =============================================================================
// SYNWAVE - src/audio.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! The FM audio processor: stereo at 48 kHz in, stereo at the rate of the multiplex out. Low cut, slow level control,
//! five band compressor, pre-emphasis and a look-ahead peak limiter, each one off unless set. 1.0 is the deviation
//! left for audio. It runs on samples only; its sound has not been judged by listening and it has not run on SYNWAVE
//! hardware. See `docs/PROCESSOR.md`.

use std::collections::VecDeque;
use std::f64::consts::{FRAC_1_SQRT_2, TAU};

/// The sample rate of the audio that goes in.
pub const INPUT_RATE: u32 = 48_000;
pub const BANDS: usize = 5;

/// Samples between two new gains of the compressors, and of the level control.
const COMPRESSOR_STEP: u32 = 8;
const AGC_STEP: u32 = 48;

/// Slow level control.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Agc {
    pub target_dbfs: f64,
    /// Most gain or attenuation, in dB.
    pub range_db: f64,
    pub up_db_s: f64,
    pub down_db_s: f64,
    /// Below this level the gain is kept as it is, so that noise is not brought up.
    pub gate_dbfs: f64,
}

impl Default for Agc {
    fn default() -> Self {
        Agc {
            target_dbfs: -18.0,
            range_db: 12.0,
            up_db_s: 1.0,
            down_db_s: 3.0,
            gate_dbfs: -45.0,
        }
    }
}

/// Five band compressor, both channels linked. The bands are listed from the lowest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Multiband {
    pub crossovers_hz: [f64; BANDS - 1],
    pub threshold_db: [f64; BANDS],
    pub ratio: [f64; BANDS],
    pub attack_ms: [f64; BANDS],
    pub release_ms: [f64; BANDS],
    /// Level of each band in the mix.
    pub gain_db: [f64; BANDS],
}

impl Default for Multiband {
    fn default() -> Self {
        Multiband {
            crossovers_hz: [120.0, 500.0, 2_000.0, 6_000.0],
            threshold_db: [-24.0; BANDS],
            ratio: [3.0; BANDS],
            attack_ms: [30.0, 20.0, 10.0, 5.0, 3.0],
            release_ms: [400.0, 300.0, 200.0, 120.0, 80.0],
            gain_db: [0.0; BANDS],
        }
    }
}

/// Look-ahead peak limiter, both channels linked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limit {
    pub lookahead_ms: f64,
    pub release_ms: f64,
}

impl Default for Limit {
    fn default() -> Self {
        Limit {
            lookahead_ms: 1.5,
            release_ms: 100.0,
        }
    }
}

/// What the processor does. The default does nothing but the change of sample rate.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Config {
    pub low_cut_hz: Option<f64>,
    pub agc: Option<Agc>,
    pub multiband: Option<Multiband>,
    /// Gain into the limiter, after the bands.
    pub drive_db: f64,
    pub preemphasis_us: Option<f64>,
    pub limiter: Option<Limit>,
}

/// What the processor did since the last time it was asked.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Meters {
    pub input_peak: f64,
    pub output_peak: f64,
    pub agc_gain_db: f64,
    /// Most gain reduction of each band.
    pub band_reduction_db: [f64; BANDS],
    pub limiter_reduction_db: f64,
    /// Input values that were not numbers, since the start.
    pub non_finite: u64,
}

fn linear(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// The share of the way to a new value taken in each step, for a time constant.
fn coefficient(ms: f64, steps_per_second: f64) -> f64 {
    1.0 - (-1000.0 / (ms.max(0.01) * steps_per_second)).exp()
}

#[derive(Debug, Clone, Copy, Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

#[derive(Clone, Copy)]
enum Kind {
    Low,
    High,
    All,
}

impl Biquad {
    /// Second order Butterworth low pass, high pass or all pass.
    fn new(kind: Kind, hz: f64, rate: f64) -> Biquad {
        let w = TAU * hz / rate;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        let b = match kind {
            Kind::Low => [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0],
            Kind::High => [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
            Kind::All => [1.0 - alpha, -2.0 * cos, 1.0 + alpha],
        };
        Biquad {
            b: b.map(|v| v / a0),
            a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
            z: [0.0; 2],
        }
    }

    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        // Very small numbers cost a lot on some processors.
        for z in &mut self.z {
            if z.abs() < 1e-30 {
                *z = 0.0;
            }
        }
        y
    }
}

/// The five bands of one channel: Linkwitz-Riley of fourth order, with the all passes that make the sum flat.
#[derive(Clone)]
struct Split {
    low: [[Biquad; 2]; BANDS - 1],
    high: [[Biquad; 2]; BANDS - 1],
    all: [Vec<Biquad>; BANDS - 1],
}

impl Split {
    fn new(crossovers: [f64; BANDS - 1], rate: f64) -> Split {
        Split {
            low: crossovers.map(|hz| [Biquad::new(Kind::Low, hz, rate); 2]),
            high: crossovers.map(|hz| [Biquad::new(Kind::High, hz, rate); 2]),
            all: std::array::from_fn(|band| {
                crossovers[band + 1..]
                    .iter()
                    .map(|&hz| Biquad::new(Kind::All, hz, rate))
                    .collect()
            }),
        }
    }

    fn run(&mut self, x: f64) -> [f64; BANDS] {
        let mut out = [0.0; BANDS];
        let mut rest = x;
        for (band, value) in out.iter_mut().enumerate().take(BANDS - 1) {
            let mut low = rest;
            for filter in &mut self.low[band] {
                low = filter.run(low);
            }
            for filter in &mut self.high[band] {
                rest = filter.run(rest);
            }
            for filter in &mut self.all[band] {
                low = filter.run(low);
            }
            *value = low;
        }
        out[BANDS - 1] = rest;
        out
    }
}

struct Compressor {
    split: [Split; 2],
    settings: Multiband,
    attack: [f64; BANDS],
    release: [f64; BANDS],
    envelope: [f64; BANDS],
    gain: [f64; BANDS],
    count: u32,
    worst: [f64; BANDS],
}

impl Compressor {
    fn new(settings: Multiband) -> Compressor {
        let rate = f64::from(INPUT_RATE);
        let split = Split::new(settings.crossovers_hz, rate);
        Compressor {
            split: [split.clone(), split],
            attack: settings.attack_ms.map(|ms| coefficient(ms, rate)),
            release: settings.release_ms.map(|ms| coefficient(ms, rate)),
            envelope: [0.0; BANDS],
            gain: settings.gain_db.map(linear),
            count: 0,
            worst: [0.0; BANDS],
            settings,
        }
    }

    fn run(&mut self, left: f64, right: f64) -> (f64, f64) {
        let l = self.split[0].run(left);
        let r = self.split[1].run(right);
        let update = self.count.is_multiple_of(COMPRESSOR_STEP);
        self.count = self.count.wrapping_add(1);
        let (mut out_l, mut out_r) = (0.0, 0.0);
        for band in 0..BANDS {
            let peak = l[band].abs().max(r[band].abs());
            let envelope = &mut self.envelope[band];
            let step = if peak > *envelope {
                self.attack[band]
            } else {
                self.release[band]
            };
            *envelope += step * (peak - *envelope);
            if update {
                let over = 20.0 * envelope.max(1e-12).log10() - self.settings.threshold_db[band];
                let reduction = over.max(0.0) * (1.0 - 1.0 / self.settings.ratio[band]);
                self.worst[band] = self.worst[band].max(reduction);
                self.gain[band] = linear(self.settings.gain_db[band] - reduction);
            }
            out_l += l[band] * self.gain[band];
            out_r += r[band] * self.gain[band];
        }
        (out_l, out_r)
    }
}

struct Level {
    settings: Agc,
    power: f64,
    follow: f64,
    gain_db: f64,
    gain: f64,
    count: u32,
}

impl Level {
    fn run(&mut self, left: f64, right: f64) -> (f64, f64) {
        let power = (left * left + right * right) / 2.0;
        self.power += self.follow * (power - self.power);
        if self.count.is_multiple_of(AGC_STEP) {
            let s = self.settings;
            let level = 10.0 * self.power.max(1e-20).log10();
            if level > s.gate_dbfs {
                let want = (s.target_dbfs - level).clamp(-s.range_db, s.range_db);
                let seconds = f64::from(AGC_STEP) / f64::from(INPUT_RATE);
                self.gain_db +=
                    (want - self.gain_db).clamp(-s.down_db_s * seconds, s.up_db_s * seconds);
                self.gain = linear(self.gain_db);
            }
        }
        self.count = self.count.wrapping_add(1);
        (left * self.gain, right * self.gain)
    }
}

/// Change of rate by a whole number, with a low pass that passes 15 kHz and stops 19 kHz, where the pilot is.
struct Upsampler {
    /// The taps of each of the output phases.
    phases: Vec<Vec<f64>>,
    history: [Vec<f64>; 2],
    at: usize,
}

impl Upsampler {
    fn new(rate: u32) -> Upsampler {
        let factor = (rate / INPUT_RATE) as usize;
        let rate = f64::from(rate);
        let n = (5.5 * rate / 4_000.0).ceil() as usize | 1;
        let middle = (n / 2) as f64;
        let mut taps: Vec<f64> = (0..n)
            .map(|i| {
                let t = i as f64 - middle;
                let x = TAU * 17_000.0 / rate * t;
                let sinc = if t == 0.0 { 1.0 } else { x.sin() / x };
                let w = TAU * i as f64 / (n - 1) as f64;
                sinc * (0.42 - 0.5 * w.cos() + 0.08 * (2.0 * w).cos())
            })
            .collect();
        let sum: f64 = taps.iter().sum();
        taps.iter_mut().for_each(|t| *t *= factor as f64 / sum);
        let length = n.div_ceil(factor);
        let phases = (0..factor)
            .map(|phase| {
                (0..length)
                    .map(|k| taps.get(k * factor + phase).copied().unwrap_or(0.0))
                    .collect()
            })
            .collect();
        Upsampler {
            phases,
            history: [vec![0.0; length], vec![0.0; length]],
            at: 0,
        }
    }

    /// Takes one input frame and calls `out` with each output frame.
    fn run(&mut self, left: f64, right: f64, mut out: impl FnMut(f64, f64)) {
        let length = self.history[0].len();
        // The newest sample is at `at`, older ones follow it.
        self.at = (self.at + length - 1) % length;
        self.history[0][self.at] = left;
        self.history[1][self.at] = right;
        let dot = |history: &[f64], taps: &[f64], at: usize| -> f64 {
            let (older, newer) = history.split_at(at);
            newer
                .iter()
                .chain(older)
                .zip(taps)
                .map(|(a, b)| a * b)
                .sum()
        };
        for taps in &self.phases {
            out(
                dot(&self.history[0], taps, self.at),
                dot(&self.history[1], taps, self.at),
            );
        }
    }
}

/// First order boost of 50 or 75 microseconds: the reverse of the filter of the receiver.
struct Preemphasis {
    a: f64,
    last: (f64, f64),
}

impl Preemphasis {
    fn run(&mut self, left: f64, right: f64) -> (f64, f64) {
        let scale = 1.0 / (1.0 - self.a);
        let out = (
            (left - self.a * self.last.0) * scale,
            (right - self.a * self.last.1) * scale,
        );
        self.last = (left, right);
        out
    }
}

/// Peak limiter that looks ahead: no sample leaves above 1. The gain needed is held for the length of the look ahead
/// and smoothed over the same length, so it comes down before the peak without a step.
pub struct Limiter {
    window: usize,
    release: f64,
    /// Candidates of the smallest gain needed in the last `window` samples: index and gain.
    least: VecDeque<(u64, f64)>,
    held: f64,
    smooth: VecDeque<f64>,
    sum: f64,
    delay: VecDeque<(f64, f64)>,
    count: u64,
    /// The smallest gain used since it was asked.
    lowest: f64,
}

impl Limiter {
    pub fn new(settings: Limit, rate: u32) -> Limiter {
        let window = ((settings.lookahead_ms * f64::from(rate) / 1000.0) as usize).max(1);
        Limiter {
            window,
            release: coefficient(settings.release_ms, f64::from(rate)),
            least: VecDeque::with_capacity(window + 1),
            held: 1.0,
            smooth: std::iter::repeat_n(1.0, window).collect(),
            sum: window as f64,
            delay: std::iter::repeat_n((0.0, 0.0), window - 1).collect(),
            count: 0,
            lowest: 1.0,
        }
    }

    /// Samples by which the output is behind the input.
    pub fn delay(&self) -> usize {
        self.window - 1
    }

    pub fn run(&mut self, left: f64, right: f64) -> (f64, f64) {
        let peak = left.abs().max(right.abs());
        let needed = if peak > 1.0 { 1.0 / peak } else { 1.0 };
        while self.least.back().is_some_and(|&(_, g)| g >= needed) {
            self.least.pop_back();
        }
        self.least.push_back((self.count, needed));
        if self
            .least
            .front()
            .is_some_and(|&(i, _)| i + (self.window as u64) <= self.count)
        {
            self.least.pop_front();
        }
        self.count += 1;
        let least = self.least.front().map_or(1.0, |&(_, g)| g);
        self.held = if least < self.held {
            least
        } else {
            self.held + self.release * (least - self.held)
        };
        self.sum += self.held - self.smooth.pop_front().unwrap_or(1.0);
        self.smooth.push_back(self.held);
        let gain = self.sum / self.window as f64;
        self.lowest = self.lowest.min(gain);
        self.delay.push_back((left, right));
        let (l, r) = self.delay.pop_front().unwrap_or((0.0, 0.0));
        // The clamp only takes away the rounding of the running sum.
        ((l * gain).clamp(-1.0, 1.0), (r * gain).clamp(-1.0, 1.0))
    }

    /// Most reduction since the last call, in dB.
    pub fn take_reduction_db(&mut self) -> f64 {
        let reduction = -20.0 * self.lowest.max(1e-9).log10();
        self.lowest = 1.0;
        reduction.max(0.0)
    }
}

pub struct Processor {
    low_cut: Option<[Biquad; 2]>,
    agc: Option<Level>,
    multiband: Option<Compressor>,
    drive: f64,
    up: Upsampler,
    preemphasis: Option<Preemphasis>,
    limiter: Option<Limiter>,
    meters: Meters,
}

impl Processor {
    /// `rate` is that of the output, a multiple of 48000.
    pub fn new(config: Config, rate: u32) -> Result<Processor, &'static str> {
        if rate < 3 * INPUT_RATE || !rate.is_multiple_of(INPUT_RATE) {
            return Err("the sample rate must be a multiple of 48000, 144000 or more");
        }
        let input = f64::from(INPUT_RATE);
        Ok(Processor {
            low_cut: config
                .low_cut_hz
                .map(|hz| [Biquad::new(Kind::High, hz, input); 2]),
            agc: config.agc.map(|settings| Level {
                settings,
                power: 0.0,
                follow: coefficient(300.0, input),
                gain_db: 0.0,
                gain: 1.0,
                count: 0,
            }),
            multiband: config.multiband.map(Compressor::new),
            drive: linear(config.drive_db),
            up: Upsampler::new(rate),
            preemphasis: config.preemphasis_us.map(|us| Preemphasis {
                a: (-1.0 / (f64::from(rate) * us * 1e-6)).exp(),
                last: (0.0, 0.0),
            }),
            limiter: config.limiter.map(|settings| Limiter::new(settings, rate)),
            meters: Meters::default(),
        })
    }

    /// Takes one frame at 48 kHz and adds the frames it makes at the output rate to `out`.
    pub fn push(&mut self, left: f32, right: f32, out: &mut VecDeque<(f64, f64)>) {
        let meters = &mut self.meters;
        let mut clean = |v: f32| {
            if v.is_finite() {
                f64::from(v).clamp(-8.0, 8.0)
            } else {
                meters.non_finite += 1;
                0.0
            }
        };
        let (mut l, mut r) = (clean(left), clean(right));
        meters.input_peak = meters.input_peak.max(l.abs()).max(r.abs());
        if let Some([first, second]) = &mut self.low_cut {
            (l, r) = (first.run(l), second.run(r));
        }
        if let Some(agc) = &mut self.agc {
            (l, r) = agc.run(l, r);
        }
        if let Some(multiband) = &mut self.multiband {
            (l, r) = multiband.run(l, r);
        }
        let (preemphasis, limiter) = (&mut self.preemphasis, &mut self.limiter);
        let peak = &mut meters.output_peak;
        self.up.run(l * self.drive, r * self.drive, |mut l, mut r| {
            if let Some(filter) = preemphasis {
                (l, r) = filter.run(l, r);
            }
            if let Some(limiter) = limiter {
                (l, r) = limiter.run(l, r);
            }
            *peak = peak.max(l.abs()).max(r.abs());
            out.push_back((l, r));
        });
    }

    /// The figures since the last call.
    pub fn take_meters(&mut self) -> Meters {
        let mut meters = self.meters;
        meters.agc_gain_db = self.agc.as_ref().map_or(0.0, |a| a.gain_db);
        if let Some(multiband) = &mut self.multiband {
            meters.band_reduction_db = multiband.worst;
            multiband.worst = [0.0; BANDS];
        }
        if let Some(limiter) = &mut self.limiter {
            meters.limiter_reduction_db = limiter.take_reduction_db();
        }
        self.meters.input_peak = 0.0;
        self.meters.output_peak = 0.0;
        meters
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 192_000;

    /// The output of the processor for a signal given as a function of the time, the same on both channels.
    fn process(config: Config, seconds: f64, signal: impl Fn(f64) -> f64) -> Vec<f64> {
        let mut processor = Processor::new(config, RATE).unwrap();
        let mut out = VecDeque::new();
        for i in 0..(seconds * f64::from(INPUT_RATE)) as u32 {
            let v = signal(f64::from(i) / f64::from(INPUT_RATE)) as f32;
            processor.push(v, v, &mut out);
        }
        out.into_iter().map(|(l, _)| l).collect()
    }

    /// Amplitude of the part of `samples` at `hz`, under a Hann window.
    fn amplitude(samples: &[f64], hz: f64, rate: f64) -> f64 {
        let n = samples.len() as f64;
        let (mut s, mut c, mut weight) = (0.0, 0.0, 0.0);
        for (i, v) in samples.iter().enumerate() {
            let window = 0.5 - 0.5 * (TAU * i as f64 / n).cos();
            let (sin, cos) = (TAU * hz * i as f64 / rate).sin_cos();
            s += v * sin * window;
            c += v * cos * window;
            weight += window;
        }
        2.0 * s.hypot(c) / weight
    }

    fn tone(hz: f64, level: f64) -> impl Fn(f64) -> f64 {
        move |t| level * (TAU * hz * t).sin()
    }

    fn gain_db(config: Config, hz: f64, level: f64) -> f64 {
        let out = process(config, 1.0, tone(hz, level));
        let settled = &out[out.len() / 2..];
        20.0 * (amplitude(settled, hz, f64::from(RATE)) / level).log10()
    }

    /// Noise from a fixed seed, -1 to 1.
    fn noise(seed: u64) -> impl Fn(f64) -> f64 {
        move |t| {
            let mut x = seed ^ ((t * f64::from(INPUT_RATE)).round() as u64);
            x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((x ^ (x >> 31)) as f64 / u64::MAX as f64) * 2.0 - 1.0
        }
    }

    #[test]
    fn with_everything_off_only_the_rate_changes() {
        for hz in [50.0, 1_000.0, 10_000.0, 15_000.0] {
            let gain = gain_db(Config::default(), hz, 0.5);
            assert!(gain.abs() < 0.1, "{hz} {gain}");
        }
        // Nothing of the audio is left where the pilot goes.
        let out = process(Config::default(), 0.5, tone(20_000.0, 0.5));
        let part = &out[out.len() / 2..];
        assert!(amplitude(part, 20_000.0, f64::from(RATE)) < 0.5e-3);
    }

    #[test]
    fn the_bands_add_up_flat() {
        let multiband = Multiband {
            threshold_db: [20.0; BANDS],
            ..Multiband::default()
        };
        let config = Config {
            multiband: Some(multiband),
            ..Config::default()
        };
        for hz in [
            30.0, 120.0, 300.0, 500.0, 2_000.0, 3_500.0, 6_000.0, 12_000.0, 15_000.0,
        ] {
            let gain = gain_db(config, hz, 0.5);
            assert!(gain.abs() < 0.2, "{hz} {gain}");
        }
    }

    #[test]
    fn a_loud_tone_is_compressed_in_its_band_only() {
        let config = Config {
            multiband: Some(Multiband {
                release_ms: [2_000.0; BANDS],
                ..Multiband::default()
            }),
            ..Config::default()
        };
        // 0 dBFS, 24 dB over the threshold at 3:1: up to 16 dB in the band of 500 Hz to 2 kHz. The little that the
        // neighbouring bands carry of 1 kHz stays under their threshold, so the whole comes down less.
        let loud = gain_db(config, 1_000.0, 1.0);
        assert!((-16.0..-10.0).contains(&loud), "{loud}");
        let quiet = gain_db(config, 1_000.0, 0.01);
        assert!(quiet.abs() < 0.3, "{quiet}");
        let mut processor = Processor::new(config, RATE).unwrap();
        let mut out = VecDeque::new();
        for i in 0..48_000 {
            let v = (TAU * 1_000.0 * f64::from(i) / 48_000.0).sin() as f32;
            processor.push(v, v, &mut out);
        }
        let reduction = processor.take_meters().band_reduction_db;
        assert!((13.0..16.1).contains(&reduction[2]), "{reduction:?}");
        assert!(reduction[0] < 0.1 && reduction[4] < 0.1, "{reduction:?}");
    }

    #[test]
    fn the_level_control_reaches_its_target_and_holds_in_silence() {
        let agc = Agc {
            up_db_s: 20.0,
            down_db_s: 20.0,
            ..Agc::default()
        };
        let config = Config {
            agc: Some(agc),
            ..Config::default()
        };
        // A sine of -27 dBFS of level is brought to -18: 9 dB.
        let level = 10f64.powf(-27.0 / 20.0) * 2f64.sqrt();
        let out = process(config, 2.0, tone(1_000.0, level));
        let part = &out[out.len() - 19_200..];
        let gain = 20.0 * (amplitude(part, 1_000.0, f64::from(RATE)) / level).log10();
        assert!((gain - 9.0).abs() < 0.5, "{gain}");
        // Far below the gate nothing is brought up.
        let quiet = gain_db(config, 1_000.0, 0.001);
        assert!(quiet.abs() < 0.1, "{quiet}");
        // The range is the limit of the gain.
        let far = 10f64.powf(-40.0 / 20.0) * 2f64.sqrt();
        let out = process(config, 2.0, tone(1_000.0, far));
        let part = &out[out.len() - 19_200..];
        let gain = 20.0 * (amplitude(part, 1_000.0, f64::from(RATE)) / far).log10();
        assert!((gain - 12.0).abs() < 0.2, "{gain}");
    }

    #[test]
    fn pre_emphasis_follows_the_analogue_curve() {
        for us in [50.0, 75.0] {
            let config = Config {
                preemphasis_us: Some(us),
                ..Config::default()
            };
            for hz in [400.0, 3_183.0, 10_000.0, 15_000.0] {
                let analogue = 10.0 * (1.0 + (TAU * hz * us * 1e-6).powi(2)).log10();
                let gain = gain_db(config, hz, 0.1);
                assert!(
                    (gain - analogue).abs() < 0.35,
                    "{us} {hz} {gain} {analogue}"
                );
            }
        }
    }

    #[test]
    fn no_sample_passes_the_limiter() {
        for us in [50.0, 75.0] {
            let config = Config {
                preemphasis_us: Some(us),
                limiter: Some(Limit::default()),
                drive_db: 12.0,
                ..Config::default()
            };
            for seed in [1, 2] {
                let out = process(config, 0.5, noise(seed));
                let peak = out.iter().fold(0.0f64, |p, v| p.max(v.abs()));
                assert!(peak <= 1.0 && peak > 0.9, "{us} {peak}");
            }
            // A burst after silence: the gain is already down when it arrives.
            let out = process(config, 0.2, |t| {
                if t < 0.1 {
                    0.0
                } else {
                    (TAU * 9_000.0 * t).sin()
                }
            });
            assert!(out.iter().all(|v| v.abs() <= 1.0));
        }
    }

    #[test]
    fn the_limiter_keeps_19_khz_clean_and_leaves_quiet_signals_alone() {
        let config = Config {
            preemphasis_us: Some(50.0),
            limiter: Some(Limit::default()),
            ..Config::default()
        };
        let out = process(config, 1.0, |t| {
            0.6 * (TAU * 5_000.0 * t).sin() + 0.4 * (TAU * 11_000.0 * t).sin()
        });
        let part = &out[out.len() / 2..];
        let at_pilot = amplitude(part, 19_000.0, f64::from(RATE));
        assert!(at_pilot < 0.003, "{at_pilot}");
        let quiet = gain_db(config, 1_000.0, 0.1);
        let analogue = 10.0 * (1.0 + (TAU * 1_000.0 * 50e-6f64).powi(2)).log10();
        assert!((quiet - analogue).abs() < 0.1, "{quiet}");
    }

    #[test]
    fn wrong_values_become_silence_and_the_rate_is_checked() {
        for rate in [96_000, 200_000, 128_000] {
            assert!(Processor::new(Config::default(), rate).is_err());
        }
        let config = Config {
            low_cut_hz: Some(30.0),
            agc: Some(Agc::default()),
            multiband: Some(Multiband::default()),
            limiter: Some(Limit::default()),
            ..Config::default()
        };
        let mut processor = Processor::new(config, 384_000).unwrap();
        let mut out = VecDeque::new();
        processor.push(f32::NAN, f32::INFINITY, &mut out);
        processor.push(0.5, 0.5, &mut out);
        assert_eq!(out.len(), 16);
        assert!(out.iter().all(|(l, r)| l.is_finite() && r.is_finite()));
        assert_eq!(processor.take_meters().non_finite, 2);
    }
}
