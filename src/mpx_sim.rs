// =============================================================================
// SYNWAVE - src/mpx_sim.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! A simulated FM multiplex signal: two audio tones or a programme that goes through the audio processor of `audio`,
//! stereo with both sidebands or only the lower one, the pilot, an RDS data stream and an optional SCA subcarrier.
//! It is made of numbers only; nothing here reaches a transmitter.

use std::collections::VecDeque;
use std::f64::consts::TAU;

use crate::audio::{Config, Limit, Limiter, Meters, Processor, INPUT_RATE};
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

/// Peak deviation of the emergency audio at full scale, in hertz.
const EMERGENCY_HZ: f64 = 45_000.0;

/// Audio that takes the place of both channels during an emergency warning.
#[derive(Debug, Clone, PartialEq)]
pub enum Emergency {
    /// Two tones in turn, 853 Hz and 960 Hz, half a second each, at two thirds of full scale.
    Tone,
    /// Mono samples at the rate of the signal, -1 to 1 being full scale; looped.
    Samples(Vec<f32>),
}

/// How the difference of the channels goes on its subcarrier of 38 kHz.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stereo {
    /// Both sidebands, as it has always been.
    #[default]
    Dsb,
    /// Only the lower sideband, at twice its level: an ordinary receiver gets the same channels and the signal takes
    /// less room above 38 kHz.
    Ssb,
}

/// The sound of the SCA subcarrier.
#[derive(Debug, Clone, PartialEq)]
pub enum ScaAudio {
    Silence,
    /// A tone of 1 kHz at full scale.
    Tone,
    /// Mono samples at 48 kHz, -1 to 1; looped.
    Samples(Vec<f32>),
}

/// A subcarrier of another programme above the RDS, frequency modulated.
#[derive(Debug, Clone, PartialEq)]
pub struct Sca {
    pub frequency_hz: f64,
    /// Peak deviation that the subcarrier gives to the main carrier.
    pub deviation_hz: f64,
    /// Peak deviation of the subcarrier by its own sound.
    pub fm_deviation_hz: f64,
    pub audio: ScaAudio,
}

struct ScaState {
    sca: Sca,
    cycles: f64,
    count: u64,
    /// Low pass of 5 kHz of the sound, two stages.
    smooth: [f64; 2],
}

impl ScaState {
    fn next(&mut self, rate: f64) -> f64 {
        let at = self.count as f64 / rate;
        self.count += 1;
        let audio = match &self.sca.audio {
            ScaAudio::Silence => 0.0,
            ScaAudio::Tone => (TAU * 1_000.0 * at).sin(),
            ScaAudio::Samples(all) => {
                let position = at * f64::from(INPUT_RATE);
                let index = position as u64 % all.len() as u64;
                let next = (index + 1) % all.len() as u64;
                let value = |i: u64| {
                    let v = f64::from(all[i as usize]);
                    if v.is_finite() {
                        v.clamp(-1.0, 1.0)
                    } else {
                        0.0
                    }
                };
                value(index) + (value(next) - value(index)) * position.fract()
            }
        };
        let follow = 1.0 - (-TAU * 8_000.0 / rate).exp();
        self.smooth[0] += follow * (audio - self.smooth[0]);
        self.smooth[1] += follow * (self.smooth[0] - self.smooth[1]);
        let value = self.sca.deviation_hz * (self.cycles * TAU).sin();
        let frequency =
            self.sca.frequency_hz + self.sca.fm_deviation_hz * self.smooth[1].clamp(-1.0, 1.0);
        self.cycles = (self.cycles + frequency / rate).fract();
        value
    }
}

/// Audio that goes through the processor before the multiplex.
pub struct Program {
    /// Interleaved left and right at 48 kHz, looped. `None`: tones of 1 kHz on the left and 400 Hz on the right.
    audio: Option<Vec<f32>>,
    next: u64,
    processor: Processor,
    ready: VecDeque<(f64, f64)>,
    /// Peak deviation of 1.0 of the processor.
    deviation_hz: f64,
    limit: Option<Limit>,
}

impl Program {
    /// `audio` holds whole frames of two channels.
    pub fn new(
        config: Config,
        rate: u32,
        audio: Option<Vec<f32>>,
        deviation_hz: f64,
    ) -> Result<Program, &'static str> {
        if audio
            .as_ref()
            .is_some_and(|a| a.len() < 2 || a.len() % 2 != 0)
        {
            return Err("the audio must hold whole frames of two channels");
        }
        Ok(Program {
            audio,
            next: 0,
            processor: Processor::new(config, rate)?,
            ready: VecDeque::new(),
            deviation_hz,
            limit: config.limiter,
        })
    }

    /// The next frame at the rate of the multiplex, in hertz of deviation.
    fn frame(&mut self) -> (f64, f64) {
        while self.ready.is_empty() {
            let (left, right) = match &self.audio {
                Some(all) => {
                    let at = (self.next % (all.len() as u64 / 2)) as usize * 2;
                    (all[at], all[at + 1])
                }
                None => {
                    let t = self.next as f64 / f64::from(INPUT_RATE);
                    (
                        (0.45 * (TAU * 1_000.0 * t).sin()) as f32,
                        (0.23 * (TAU * 400.0 * t).sin()) as f32,
                    )
                }
            };
            self.next += 1;
            self.processor.push(left, right, &mut self.ready);
        }
        let (left, right) = self.ready.pop_front().unwrap_or_default();
        (left * self.deviation_hz, right * self.deviation_hz)
    }
}

/// A chain of all pass sections. Two of them, one with a sample of delay, are 90 degrees apart from about 200 Hz up at
/// 192 kHz (coefficients of the usual half band pair).
#[derive(Default)]
struct Quadrature {
    state: [[f64; 4]; 4],
}

const DIRECT: [f64; 4] = [
    0.6923878,
    0.936_065_432_295_9,
    0.988_229_522_686,
    0.998_748_845_273_7,
];
const SHIFTED: [f64; 4] = [
    0.402_192_116_242_6,
    0.856_171_088_242,
    0.972_290_954_565_1,
    0.995_288_479_127_8,
];

impl Quadrature {
    fn run(&mut self, coefficients: &[f64; 4], mut x: f64) -> f64 {
        // Each section: y[n] = a*a*(x[n] + y[n-2]) - x[n-2].
        for (a, s) in coefficients.iter().zip(&mut self.state) {
            let y = a * a * (x + s[3]) - s[1];
            *s = [x, s[0], y, s[2]];
            x = y;
        }
        x
    }
}

#[derive(Default)]
struct Ssb {
    main: Quadrature,
    direct: Quadrature,
    shifted: Quadrature,
    /// The direct chains are one sample behind.
    main_late: f64,
    direct_late: f64,
    /// Peak limiter of the audio part, the full scale in hertz and what waits for it: the lone sideband can pass the
    /// peak of the channels.
    limit: Option<(Limiter, f64, VecDeque<f64>)>,
}

pub struct Generator {
    pub signal: Signal,
    program: Option<Program>,
    ssb: Option<Box<Ssb>>,
    sca: Option<ScaState>,
    emergency: Option<Emergency>,
    /// Samples of emergency audio given since it started.
    warned: u64,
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
            program: None,
            ssb: None,
            sca: None,
            emergency: None,
            warned: 0,
            rate: f64::from(rate.max(1)),
            count: 0,
            cycles: 0.0,
            encoder: rds::Encoder::default(),
            bits: VecDeque::new(),
            bit: -1,
            level: false,
        }
    }

    /// Puts a programme in the place of the two tones of the settings.
    pub fn set_program(&mut self, program: Program) {
        self.program = Some(program);
    }

    /// What the processor did since the last call; `None` without a programme.
    pub fn take_meters(&mut self) -> Option<Meters> {
        self.program.as_mut().map(|p| p.processor.take_meters())
    }

    /// Chooses the stereo sidebands. With `Ssb` and a programme with a limiter, the audio part of the multiplex is
    /// limited too.
    pub fn set_stereo(&mut self, stereo: Stereo) {
        self.ssb = (stereo == Stereo::Ssb).then(|| {
            let limit = self.program.as_ref().and_then(|p| {
                let limiter = Limiter::new(p.limit?, self.rate as u32);
                let waiting = std::iter::repeat_n(0.0, limiter.delay()).collect();
                Some((limiter, p.deviation_hz, waiting))
            });
            Box::new(Ssb {
                limit,
                ..Ssb::default()
            })
        });
    }

    /// Adds or takes away the SCA subcarrier. An audio without samples is silence.
    pub fn set_sca(&mut self, sca: Option<Sca>) {
        self.sca = sca.map(|mut sca| {
            if matches!(&sca.audio, ScaAudio::Samples(s) if s.is_empty()) {
                sca.audio = ScaAudio::Silence;
            }
            ScaState {
                sca,
                cycles: 0.0,
                count: 0,
                smooth: [0.0; 2],
            }
        });
    }

    /// Whether emergency audio is in the place of the channels.
    pub fn warns(&self) -> bool {
        self.emergency.is_some()
    }

    /// Puts emergency audio in the place of both channels, or gives them back with `None`. An audio without samples is
    /// taken as `None`.
    pub fn set_emergency(&mut self, audio: Option<Emergency>) {
        let audio = audio.filter(|a| !matches!(a, Emergency::Samples(s) if s.is_empty()));
        if audio != self.emergency {
            self.warned = 0;
            self.emergency = audio;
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
            let (mut left, mut right) = match &mut self.program {
                Some(program) => program.frame(),
                None => (
                    s.left_hz * (TAU * s.left_tone_hz * t).sin(),
                    s.right_hz * (TAU * s.right_tone_hz * t).sin(),
                ),
            };
            if let Some(audio) = &self.emergency {
                let level = match audio {
                    Emergency::Tone => {
                        let seconds = self.warned as f64 / self.rate;
                        let tone = if ((seconds * 2.0) as u64).is_multiple_of(2) {
                            853.0
                        } else {
                            960.0
                        };
                        (TAU * tone * seconds).sin() * 2.0 / 3.0
                    }
                    Emergency::Samples(all) => {
                        let value = f64::from(all[(self.warned % all.len() as u64) as usize]);
                        if value.is_finite() {
                            value.clamp(-1.0, 1.0)
                        } else {
                            0.0
                        }
                    }
                };
                left = level * EMERGENCY_HZ;
                right = left;
                self.warned += 1;
            }
            let pilot = (self.cycles.fract() * TAU).sin();
            let (double, double_cos) = ((2.0 * self.cycles).fract() * TAU).sin_cos();
            let (mut third, cosine) = ((3.0 * self.cycles).fract() * TAU).sin_cos();
            if s.rds_quadrature {
                third = cosine;
            }
            // Biphase: one period of a sine for each bit, upright or inverted.
            let shape = (position.fract() * TAU).sin() * if self.level { 1.0 } else { -1.0 };
            let (main, side) = ((left + right) / 2.0, (left - right) / 2.0);
            let mut others = s.pilot_hz * pilot + s.rds_hz * shape * third;
            if let Some(sca) = &mut self.sca {
                others += sca.next(self.rate);
            }
            let value = match &mut self.ssb {
                None => main + side * double + others,
                Some(ssb) => {
                    let m = std::mem::replace(&mut ssb.main_late, ssb.main.run(&DIRECT, main));
                    let i = std::mem::replace(&mut ssb.direct_late, ssb.direct.run(&DIRECT, side));
                    let q = ssb.shifted.run(&SHIFTED, side);
                    let mut audio = m + i * double + q * double_cos;
                    if let Some((limiter, full, waiting)) = &mut ssb.limit {
                        audio = limiter.run(audio / *full, 0.0).0 * *full;
                        // The rest waits as long as the limiter, so the pilot stays in step with the subcarrier.
                        waiting.push_back(others);
                        others = waiting.pop_front().unwrap_or(0.0);
                    }
                    audio + others
                }
            };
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
    fn the_emergency_tones_take_the_place_of_both_channels() {
        let mut generator = Generator::new(
            192_000,
            Signal {
                pilot_hz: 0.0,
                rds_hz: 0.0,
                ..Signal::default()
            },
        );
        generator.set_emergency(Some(Emergency::Tone));
        let mut samples = Vec::new();
        generator.produce(&rds::Data::default(), 192_000, &mut samples);
        // Both channels carry the same audio, so there is no difference signal: the peak is two thirds of 45 kHz.
        let peak = samples.iter().fold(0.0f32, |p, v| p.max(v.abs()));
        assert!((peak - 30_000.0).abs() < 100.0, "{peak}");
        // 853 Hz in the first half second, 960 Hz in the second: count the rises through zero.
        let rises = |part: &[f32]| {
            part.windows(2)
                .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
                .count()
        };
        assert!((425..=428).contains(&rises(&samples[..96_000])));
        assert!((478..=481).contains(&rises(&samples[96_000..])));
        generator.set_emergency(Some(Emergency::Samples(Vec::new())));
        samples.clear();
        generator.produce(&rds::Data::default(), 19_200, &mut samples);
        assert!(samples.iter().any(|v| v.abs() > 20_000.0));
    }

    /// The level at `hz` of the signal of a generator, after it has settled.
    fn level_at(samples: &[f32], hz: f64) -> f64 {
        let n = samples.len() as f64;
        let (mut s, mut c, mut weight) = (0.0, 0.0, 0.0);
        for (i, v) in samples.iter().enumerate() {
            let window = 0.5 - 0.5 * (TAU * i as f64 / n).cos();
            let (sin, cos) = (TAU * hz * i as f64 / 192_000.0).sin_cos();
            s += f64::from(*v) * sin * window;
            c += f64::from(*v) * cos * window;
            weight += window;
        }
        2.0 * s.hypot(c) / weight
    }

    #[test]
    fn ssb_leaves_the_lower_sideband_and_an_ordinary_receiver_gets_the_same_channels() {
        for tone in [1_000.0, 10_000.0] {
            let signal = Signal {
                left_hz: 30_000.0,
                right_hz: 0.0,
                left_tone_hz: tone,
                right_tone_hz: tone,
                ..Signal::default()
            };
            let mut generator = Generator::new(192_000, signal);
            generator.set_stereo(Stereo::Ssb);
            let mut samples = Vec::new();
            generator.produce(&data(), 96_000, &mut samples);
            samples.clear();
            generator.produce(&data(), 96_000, &mut samples);
            let (lower, upper) = (
                level_at(&samples, 38_000.0 - tone),
                level_at(&samples, 38_000.0 + tone),
            );
            // S is 15 kHz: all of it in the lower sideband, the upper one more than 40 dB under it.
            assert!((lower - 15_000.0).abs() < 100.0, "{tone} {lower}");
            assert!(upper < lower / 100.0, "{tone} {upper}");

            let mut analyzer = Analyzer::new(192_000).unwrap();
            let mut all = Vec::new();
            generator.produce(&data(), 2 * 192_000, &mut all);
            analyzer.push(&all);
            analyzer.report();
            all.clear();
            generator.produce(&data(), 192_000, &mut all);
            analyzer.push(&all);
            let report = analyzer.report();
            assert!(near(report.left_db, -7.96, 0.3), "{tone} {report:?}");
            assert!(
                report.right_db.is_some_and(|v| v < -45.0),
                "{tone} {report:?}"
            );
            assert!(near(report.quadrature_db, 0.0, 0.5), "{tone} {report:?}");
            assert_eq!(report.rds.ps, *b"SYNWAVE ", "{report:?}");
        }
        let report = measure(Signal::default(), &data(), 1.0);
        assert!(
            report.quadrature_db.is_some_and(|v| v < -30.0),
            "{report:?}"
        );
    }

    #[test]
    fn an_sca_is_added_measured_and_does_not_disturb_the_rest() {
        let sca = Sca {
            frequency_hz: 67_000.0,
            deviation_hz: 5_000.0,
            fm_deviation_hz: 4_000.0,
            audio: ScaAudio::Tone,
        };
        let mut generator = Generator::new(192_000, Signal::default());
        generator.set_sca(Some(sca));
        let mut analyzer = Analyzer::new(192_000).unwrap();
        analyzer.follow_sca(67_000.0).unwrap();
        let mut samples = Vec::new();
        generator.produce(&data(), 192_000, &mut samples);
        analyzer.push(&samples);
        analyzer.report();
        samples.clear();
        generator.produce(&data(), 192_000, &mut samples);
        analyzer.push(&samples);
        let report = analyzer.report();
        assert!(near(report.sca_deviation_hz, 5_000.0, 250.0), "{report:?}");
        assert!(near(report.left_db, -7.96, 0.3), "{report:?}");
        assert!(near(report.rds_deviation_hz, 2_000.0, 200.0), "{report:?}");
        assert_eq!(report.rds, data());
        // Without the subcarrier there is next to nothing at its place.
        let mut plain = Generator::new(192_000, Signal::default());
        samples.clear();
        plain.produce(&data(), 192_000, &mut samples);
        analyzer.push(&samples);
        analyzer.report();
        samples.clear();
        plain.produce(&data(), 192_000, &mut samples);
        analyzer.push(&samples);
        let report = analyzer.report();
        assert!(
            report.sca_deviation_hz.is_some_and(|v| v < 100.0),
            "{report:?}"
        );
        assert!(analyzer.follow_sca(90_000.0).is_err());
    }

    #[test]
    fn a_processed_programme_stays_within_its_deviation_with_either_stereo() {
        use crate::audio::{Agc, Multiband};
        // A square wave of full scale that moves between the channels, the hardest to keep in.
        let audio: Vec<f32> = (0..48_000u32)
            .flat_map(|i| {
                let v = if (i / 37) % 2 == 0 { 1.0f32 } else { -1.0 };
                if (i / 4_800) % 2 == 0 {
                    [v, -v]
                } else {
                    [v, 0.0]
                }
            })
            .collect();
        let config = Config {
            agc: Some(Agc::default()),
            multiband: Some(Multiband::default()),
            preemphasis_us: Some(50.0),
            limiter: Some(Limit::default()),
            drive_db: 10.0,
            ..Config::default()
        };
        for stereo in [Stereo::Dsb, Stereo::Ssb] {
            let mut generator = Generator::new(192_000, Signal::default());
            generator
                .set_program(Program::new(config, 192_000, Some(audio.clone()), 66_250.0).unwrap());
            generator.set_stereo(stereo);
            let mut samples = Vec::new();
            generator.produce(&data(), 192_000, &mut samples);
            let peak = samples.iter().fold(0.0f32, |p, v| p.max(v.abs()));
            // 66.25 kHz of audio, 6.75 of pilot and 2 of RDS.
            assert!(peak <= 75_000.5 && peak > 60_000.0, "{stereo:?} {peak}");
            let meters = generator.take_meters().unwrap();
            assert!(meters.limiter_reduction_db > 3.0, "{meters:?}");
        }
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
