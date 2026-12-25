// =============================================================================
// SYNWAVE - src/mpx_sim.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! A simulated FM multiplex signal: two audio tones, the pilot and an RDS data stream. It is made of numbers only;
//! nothing here reaches a transmitter.

use std::collections::VecDeque;
use std::f64::consts::TAU;

use crate::rds;

/// What the simulated signal holds. Deviations in hertz.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Signal {
    pub left_hz: f64,
    pub right_hz: f64,
    pub left_tone_hz: f64,
    pub right_tone_hz: f64,
    pub pilot_hz: f64,
    pub pilot_frequency_hz: f64,
    pub rds_hz: f64,
    /// The RDS carrier in quadrature with the third harmonic of the pilot instead of in phase.
    pub rds_quadrature: bool,
}

impl Default for Signal {
    fn default() -> Self {
        Signal {
            left_hz: 30_000.0,
            right_hz: 15_000.0,
            left_tone_hz: 1_000.0,
            right_tone_hz: 400.0,
            pilot_hz: 6_750.0,
            pilot_frequency_hz: 19_000.0,
            rds_hz: 2_000.0,
            rds_quadrature: false,
        }
    }
}

pub struct Generator {
    pub signal: Signal,
    rate: f64,
    count: u64,
    cycles: f64,
    encoder: rds::Encoder,
    bits: VecDeque<bool>,
    bit: i64,
    level: bool,
}

impl Generator {
    pub fn new(rate: u32, signal: Signal) -> Generator {
        Generator {
            signal,
            rate: f64::from(rate.max(1)),
            count: 0,
            cycles: 0.0,
            encoder: rds::Encoder::default(),
            bits: VecDeque::new(),
            bit: -1,
            level: false,
        }
    }

    /// Adds `samples` samples in hertz of deviation, with the RDS groups made from `data`.
    pub fn produce(&mut self, data: &rds::Data, samples: usize, out: &mut Vec<f32>) {
        let s = self.signal;
        out.reserve(samples);
        for _ in 0..samples {
            let position = self.cycles / 16.0;
            if position.floor() as i64 != self.bit {
                self.bit = position.floor() as i64;
                if self.bits.is_empty() {
                    for block in self.encoder.group(data) {
                        self.bits
                            .extend((0..26).rev().map(|i| block & (1 << i) != 0));
                    }
                }
                // Differential code: a one changes the level.
                self.level ^= self.bits.pop_front().unwrap_or(false);
            }
            let t = self.count as f64 / self.rate;
            let left = s.left_hz * (TAU * s.left_tone_hz * t).sin();
            let right = s.right_hz * (TAU * s.right_tone_hz * t).sin();
            let pilot = (self.cycles.fract() * TAU).sin();
            let double = ((2.0 * self.cycles).fract() * TAU).sin();
            let (mut third, cosine) = ((3.0 * self.cycles).fract() * TAU).sin_cos();
            if s.rds_quadrature {
                third = cosine;
            }
            // Biphase: one period of a sine for each bit, upright or inverted.
            let shape = (position.fract() * TAU).sin() * if self.level { 1.0 } else { -1.0 };
            let value = (left + right) / 2.0
                + (left - right) / 2.0 * double
                + s.pilot_hz * pilot
                + s.rds_hz * shape * third;
            out.push(value as f32);
            self.count += 1;
            self.cycles += s.pilot_frequency_hz / self.rate;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mpx::{Analyzer, Report};

    fn measure(signal: Signal, data: &rds::Data, seconds: f64) -> Report {
        let rate = 192_000;
        let mut generator = Generator::new(rate, signal);
        let mut analyzer = Analyzer::new(rate).unwrap();
        let mut samples = Vec::new();
        // The first second lets the loop lock.
        generator.produce(data, rate as usize, &mut samples);
        analyzer.push(&samples);
        analyzer.report();
        samples.clear();
        generator.produce(data, (f64::from(rate) * seconds) as usize, &mut samples);
        analyzer.push(&samples);
        analyzer.report()
    }

    fn data() -> rds::Data {
        rds::Data {
            pi: Some(0xE2F4),
            ps: *b"SYNWAVE ",
            rt: b"Simulated".to_vec(),
            pty: 10,
            tp: true,
            music: true,
            ..rds::Data::default()
        }
    }

    fn near(value: Option<f64>, expected: f64, tolerance: f64) -> bool {
        value.is_some_and(|v| (v - expected).abs() <= tolerance)
    }

    #[test]
    fn the_figures_of_the_simulated_signal_are_measured() {
        let report = measure(Signal::default(), &data(), 2.0);
        assert!(report.stereo);
        assert!(
            (report.pilot_deviation_hz - 6_750.0).abs() < 100.0,
            "{report:?}"
        );
        assert!(near(report.pilot_frequency_hz, 19_000.0, 0.2), "{report:?}");
        // 30 kHz and 15 kHz against 75 kHz.
        assert!(near(report.left_db, -7.96, 0.3), "{report:?}");
        assert!(near(report.right_db, -13.98, 0.3), "{report:?}");
        assert!(near(report.rds_deviation_hz, 2_000.0, 200.0), "{report:?}");
        // The same signal and figures as the comparison test of SYNWAVE-RF-ANALYZER.
        assert!(near(report.power_dbr, 1.14, 0.1), "{report:?}");
        assert!(
            report.deviation_peak_hz > 30_000.0 && report.deviation_peak_hz < 40_000.0,
            "{report:?}"
        );
        assert_eq!(report.over_limit_ms, 0.0);
        assert!(report.rds_synchronised, "{report:?}");
        assert_eq!(report.rds, data());
    }

    #[test]
    fn a_pilot_a_little_off_and_an_rds_carrier_in_quadrature_are_followed() {
        let signal = Signal {
            pilot_frequency_hz: 19_001.5,
            rds_quadrature: true,
            ..Signal::default()
        };
        let report = measure(signal, &data(), 2.0);
        assert!(near(report.pilot_frequency_hz, 19_001.5, 0.3), "{report:?}");
        assert_eq!(report.rds.ps, *b"SYNWAVE ", "{report:?}");
    }

    #[test]
    fn a_tone_of_19_khz_of_deviation_is_0_dbr_and_without_pilot_there_is_no_stereo() {
        let signal = Signal {
            left_hz: 19_000.0,
            right_hz: 19_000.0,
            left_tone_hz: 1_000.0,
            right_tone_hz: 1_000.0,
            pilot_hz: 0.0,
            rds_hz: 0.0,
            ..Signal::default()
        };
        let report = measure(signal, &rds::Data::default(), 0.5);
        assert!(near(report.power_dbr, 0.0, 0.05), "{report:?}");
        assert!(!report.stereo && !report.rds_synchronised);
        assert_eq!((report.left_db, report.right_db), (None, None));
    }

    #[test]
    fn what_goes_over_the_limit_is_timed() {
        let signal = Signal {
            left_hz: 90_000.0,
            right_hz: 90_000.0,
            right_tone_hz: 1_000.0,
            pilot_hz: 0.0,
            rds_hz: 0.0,
            ..Signal::default()
        };
        let report = measure(signal, &rds::Data::default(), 0.2);
        assert!(
            report.over_limit_ms > 100.0 && report.deviation_peak_hz > 89_000.0,
            "{report:?}"
        );
    }

    #[test]
    fn nothing_and_wrong_samples_measure_nothing() {
        let mut analyzer = Analyzer::new(192_000).unwrap();
        analyzer.push(&vec![f32::NAN; 192_000]);
        let report = analyzer.report();
        assert_eq!(
            (report.deviation_peak_hz, report.power_dbr, report.stereo),
            (0.0, None, false)
        );
        assert!(Analyzer::new(48_000).is_err());
    }
}
