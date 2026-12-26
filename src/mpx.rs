// =============================================================================
// SYNWAVE - src/mpx.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! Measurements of an FM multiplex signal (MPX) given as samples: peak deviation, modulation power over 60 seconds
//! (the figure of ITU-R BS.412: 0 dBr is a sine of 19 kHz of deviation), the 19 kHz pilot, the level of each stereo
//! channel, what is in quadrature on the stereo subcarrier, an SCA subcarrier if asked, and the RDS carrier and data. A sample is the deviation in hertz. It runs on samples of a file or of the
//! simulator of `mpx_sim`; it has not been compared with a measuring instrument and it is not one.

use std::collections::VecDeque;
use std::f64::consts::{PI, TAU};

use crate::rds;

pub const DEVIATION_LIMIT_HZ: f64 = 75_000.0;
/// Lowest and highest sample rate: the RDS carrier at 57 kHz has to fit.
pub const RATE_MIN: u32 = 128_000;
pub const RATE_MAX: u32 = 768_000;
const PILOT_HZ: f64 = 19_000.0;
/// Where an SCA subcarrier may be, and the room it needs under half the sample rate.
pub const SCA_MIN_HZ: f64 = 60_000.0;
pub const SCA_MAX_HZ: f64 = 99_000.0;
pub const SCA_ROOM_HZ: f64 = 10_000.0;
/// A pilot of this deviation or more says stereo.
const PILOT_MIN_HZ: f64 = 3_000.0;
/// Below this the loop does not follow what it sees: it would follow noise.
const FOLLOW_MIN_HZ: f64 = 750.0;
/// Blocks of 100 ms in the window of the power.
const WINDOW_BLOCKS: usize = 600;
/// Tries of the start of an RDS bit; the one whose blocks come out right is read.
const CLOCKS: usize = 8;

/// A low pass of finite response (Blackman window) read every `step` samples.
struct LowPass {
    taps: Vec<f64>,
    history: Vec<f64>,
    at: usize,
}

impl LowPass {
    fn new(rate: f64, cutoff_hz: f64, transition_hz: f64) -> LowPass {
        let n = (5.5 * rate / transition_hz).ceil() as usize | 1;
        let middle = (n / 2) as f64;
        let mut taps: Vec<f64> = (0..n)
            .map(|i| {
                let t = i as f64 - middle;
                let x = TAU * cutoff_hz / rate * t;
                let sinc = if t == 0.0 { 1.0 } else { x.sin() / x };
                let w = TAU * i as f64 / (n - 1) as f64;
                sinc * (0.42 - 0.5 * w.cos() + 0.08 * (2.0 * w).cos())
            })
            .collect();
        let sum: f64 = taps.iter().sum();
        taps.iter_mut().for_each(|t| *t /= sum);
        LowPass {
            history: vec![0.0; n],
            taps,
            at: 0,
        }
    }

    fn push(&mut self, value: f64) {
        self.history[self.at] = value;
        self.at = (self.at + 1) % self.history.len();
    }

    fn output(&self) -> f64 {
        let (newer, older) = self.history.split_at(self.at);
        older
            .iter()
            .chain(newer)
            .zip(&self.taps)
            .map(|(a, b)| a * b)
            .sum()
    }

    fn delay(&self) -> usize {
        self.taps.len() / 2
    }
}

/// One try of the bit clock of the RDS.
#[derive(Default)]
struct Clock {
    bit: i64,
    sum: (f64, f64),
    last: bool,
    reader: rds::Reader,
}

/// The figures since the last report. `None`: not measured.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub deviation_peak_hz: f64,
    /// Time above the limit of 75 kHz since the start.
    pub over_limit_ms: f64,
    pub power_dbr: Option<f64>,
    /// How much of the 60 seconds the power covers.
    pub window_s: f64,
    pub stereo: bool,
    pub pilot_deviation_hz: f64,
    pub pilot_frequency_hz: Option<f64>,
    /// Left and right in dB, 0 being a sine of 75 kHz of deviation; only with a pilot.
    pub left_db: Option<f64>,
    pub right_db: Option<f64>,
    /// What is in quadrature on the 38 kHz subcarrier against what is in phase, in dB: very low with both sidebands,
    /// about 0 with a single one. Only with a pilot and a difference of the channels.
    pub quadrature_db: Option<f64>,
    /// Peak deviation of the SCA subcarrier asked for with `follow_sca`.
    pub sca_deviation_hz: Option<f64>,
    /// Peak deviation of the 57 kHz subcarrier; `None` without RDS blocks.
    pub rds_deviation_hz: Option<f64>,
    pub rds_synchronised: bool,
    pub rds_blocks_good: u64,
    pub rds_blocks_bad: u64,
    pub rds: rds::Data,
}

pub struct Analyzer {
    rate: f64,
    count: u64,
    // pilot loop
    cycles: f64,
    offset: f64,
    arm: [f64; 4],
    pole: f64,
    // stereo
    sum: LowPass,
    difference: LowPass,
    squares: (f64, f64, u64),
    shifted: LowPass,
    /// Squares of the difference in phase and in quadrature.
    sides: (f64, f64),
    // SCA: frequency, the two arms, sum of squares and count.
    sca: Option<(f64, LowPass, LowPass, f64, u64)>,
    // RDS
    in_phase: LowPass,
    quadrature: LowPass,
    past: VecDeque<f64>,
    axis: f64,
    second: (f64, f64),
    clocks: [Clock; CLOCKS],
    rds_square: (f64, u64),
    // levels
    peak: f64,
    over: u64,
    block: (f64, u64),
    blocks: VecDeque<f64>,
}

impl Analyzer {
    pub fn new(rate: u32) -> Result<Analyzer, &'static str> {
        if !(RATE_MIN..=RATE_MAX).contains(&rate) {
            return Err("the sample rate must be 128000 to 768000");
        }
        let rate = f64::from(rate);
        Ok(Analyzer {
            rate,
            count: 0,
            cycles: 0.0,
            offset: 0.0,
            arm: [0.0; 4],
            pole: 1.0 - (-TAU * 200.0 / rate).exp(),
            sum: LowPass::new(rate, 17_000.0, 4_000.0),
            difference: LowPass::new(rate, 17_000.0, 4_000.0),
            squares: (0.0, 0.0, 0),
            shifted: LowPass::new(rate, 17_000.0, 4_000.0),
            sides: (0.0, 0.0),
            sca: None,
            in_phase: LowPass::new(rate, 2_800.0, 2_000.0),
            quadrature: LowPass::new(rate, 2_800.0, 2_000.0),
            past: VecDeque::new(),
            axis: 0.0,
            second: (0.0, 0.0),
            clocks: Default::default(),
            rds_square: (0.0, 0),
            peak: 0.0,
            over: 0,
            block: (0.0, 0),
            blocks: VecDeque::new(),
        })
    }

    /// Measures a subcarrier at `hz` as well.
    pub fn follow_sca(&mut self, hz: f64) -> Result<(), &'static str> {
        if !(SCA_MIN_HZ..=SCA_MAX_HZ).contains(&hz) || hz + SCA_ROOM_HZ > self.rate / 2.0 {
            return Err(
                "the SCA must be at 60000 to 99000 Hz and 10000 Hz under half the sample rate",
            );
        }
        let arm = || LowPass::new(self.rate, 7_500.0, 4_000.0);
        self.sca = Some((hz, arm(), arm(), 0.0, 0));
        Ok(())
    }

    fn pilot(&self) -> f64 {
        2.0 * self.arm[1].hypot(self.arm[3])
    }

    /// Takes samples in hertz of deviation; one that is not a number counts as zero.
    pub fn push(&mut self, samples: &[f32]) {
        let stereo_step = (self.rate / 48_000.0).floor().max(1.0) as u64;
        let rds_step = (self.rate / 24_000.0).floor().max(1.0) as u64;
        let block = (self.rate / 10.0) as u64;
        for &sample in samples {
            let x = if sample.is_finite() {
                f64::from(sample)
            } else {
                0.0
            };
            self.count += 1;
            self.peak = self.peak.max(x.abs());
            self.over += u64::from(x.abs() > DEVIATION_LIMIT_HZ);
            self.block.0 += x * x;
            self.block.1 += 1;
            if self.block.1 >= block {
                self.blocks.push_back(self.block.0 / self.block.1 as f64);
                if self.blocks.len() > WINDOW_BLOCKS {
                    self.blocks.pop_front();
                }
                self.block = (0.0, 0);
            }

            // Phase locked loop on the pilot: sine and cosine arms, two poles each.
            // The phase of this sample; the loop moves it on for the next one.
            let phase = self.cycles;
            let (sin, cos) = (phase.fract() * TAU).sin_cos();
            let pole = self.pole;
            self.arm[0] += pole * (x * sin - self.arm[0]);
            self.arm[1] += pole * (self.arm[0] - self.arm[1]);
            self.arm[2] += pole * (x * cos - self.arm[2]);
            self.arm[3] += pole * (self.arm[2] - self.arm[3]);
            let error = if self.pilot() > FOLLOW_MIN_HZ {
                self.arm[3].atan2(self.arm[1])
            } else {
                0.0
            };
            let natural = TAU * 8.0;
            self.offset =
                (self.offset + natural * natural * error / self.rate / TAU).clamp(-20.0, 20.0);
            let advance = PILOT_HZ + self.offset + 2.0 * 0.707 * natural * error / TAU;
            self.cycles += advance / self.rate;

            let (two_sin, two_cos) = ((2.0 * phase).fract() * TAU).sin_cos();
            self.sum.push(x);
            self.difference.push(2.0 * x * two_sin);
            self.shifted.push(2.0 * x * two_cos);
            if let Some((hz, i, q, sum, count)) = &mut self.sca {
                let (sin, cos) = ((self.count as f64 * *hz / self.rate).fract() * TAU).sin_cos();
                i.push(2.0 * x * sin);
                q.push(2.0 * x * cos);
                if self.count.is_multiple_of(stereo_step) {
                    let (i, q) = (i.output(), q.output());
                    *sum += i * i + q * q;
                    *count += 1;
                }
            }
            if self.count.is_multiple_of(stereo_step) {
                let (m, s) = (self.sum.output(), self.difference.output());
                self.squares.0 += (m + s) * (m + s);
                self.squares.1 += (m - s) * (m - s);
                self.squares.2 += 1;
                let q = self.shifted.output();
                self.sides.0 += s * s;
                self.sides.1 += q * q;
            }

            let (three_sin, three_cos) = ((3.0 * phase).fract() * TAU).sin_cos();
            self.in_phase.push(2.0 * x * three_sin);
            self.quadrature.push(2.0 * x * three_cos);
            // The filter delays: the bit clock is read at the sample its output belongs to.
            self.past.push_back(phase);
            if self.past.len() > self.in_phase.delay() + 1 {
                self.past.pop_front();
            }
            if self.count.is_multiple_of(rds_step) {
                self.demodulate(rds_step);
            }
        }
    }

    fn demodulate(&mut self, step: u64) {
        let (i, q) = (self.in_phase.output(), self.quadrature.output());
        self.rds_square.0 += i * i + q * q;
        self.rds_square.1 += 1;
        // The carrier may sit in phase or in quadrature with the third harmonic of the pilot: follow its axis.
        let forget = 1.0 - step as f64 / self.rate;
        self.second.0 = forget * self.second.0 + (i * i - q * q);
        self.second.1 = forget * self.second.1 + 2.0 * i * q;
        let mut axis = 0.5 * self.second.1.atan2(self.second.0);
        axis += PI * ((self.axis - axis) / PI).round();
        self.axis = axis;
        let Some(&cycles) = self.past.front() else {
            return;
        };
        // One bit every sixteen cycles of the pilot.
        for (k, clock) in self.clocks.iter_mut().enumerate() {
            let position = cycles / 16.0 + k as f64 / CLOCKS as f64;
            let bit = position.floor() as i64;
            if bit != clock.bit {
                let value = clock.sum.0 * axis.cos() + clock.sum.1 * axis.sin() > 0.0;
                clock.reader.bit(value != clock.last);
                clock.last = value;
                clock.sum = (0.0, 0.0);
                clock.bit = bit;
            }
            let shape = (position.fract() * TAU).sin();
            clock.sum.0 += i * shape;
            clock.sum.1 += q * shape;
        }
    }

    /// The figures of what was taken since the last report; the data of the RDS and its counts go on.
    pub fn report(&mut self) -> Report {
        let pilot = self.pilot();
        let stereo = pilot >= PILOT_MIN_HZ;
        let full = DEVIATION_LIMIT_HZ * DEVIATION_LIMIT_HZ / 2.0;
        let level = |sum: f64, count: u64| {
            (stereo && count > 0 && sum > 0.0).then(|| 10.0 * (sum / count as f64 / full).log10())
        };
        let power = (!self.blocks.is_empty())
            .then(|| self.blocks.iter().sum::<f64>() / self.blocks.len() as f64)
            .filter(|&mean| mean > 0.0)
            .map(|mean| 10.0 * (mean / (19_000.0 * 19_000.0 / 2.0)).log10());
        let best = self
            .clocks
            .iter()
            .max_by_key(|c| {
                (
                    c.reader.synchronised(),
                    c.reader.good.saturating_sub(c.reader.bad),
                )
            })
            .map(|c| &c.reader);
        let reader = best.cloned().unwrap_or_default();
        let report = Report {
            deviation_peak_hz: self.peak,
            over_limit_ms: self.over as f64 * 1000.0 / self.rate,
            power_dbr: power,
            window_s: self.blocks.len() as f64 / 10.0,
            stereo,
            pilot_deviation_hz: pilot,
            pilot_frequency_hz: stereo.then_some(PILOT_HZ + self.offset),
            left_db: level(self.squares.0, self.squares.2),
            right_db: level(self.squares.1, self.squares.2),
            // Under a hertz of difference there is nothing to compare.
            quadrature_db: (stereo && self.sides.0 > self.squares.2 as f64)
                .then(|| 10.0 * (self.sides.1.max(1e-9) / self.sides.0).log10()),
            sca_deviation_hz: self
                .sca
                .as_ref()
                .filter(|s| s.4 > 0)
                .map(|s| (s.3 / s.4 as f64).sqrt()),
            // The shaped bits are sines, so the peak is the root of twice the mean square.
            rds_deviation_hz: (reader.synchronised() && self.rds_square.1 > 0)
                .then(|| (2.0 * self.rds_square.0 / self.rds_square.1 as f64).sqrt()),
            rds_synchronised: reader.synchronised(),
            rds_blocks_good: reader.good,
            rds_blocks_bad: reader.bad,
            rds: reader.data,
        };
        self.peak = 0.0;
        self.squares = (0.0, 0.0, 0);
        self.sides = (0.0, 0.0);
        if let Some(sca) = &mut self.sca {
            (sca.3, sca.4) = (0.0, 0);
        }
        self.rds_square = (0.0, 0);
        report
    }
}
