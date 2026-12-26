// =============================================================================
// SYNWAVE - src/chain.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! The settings of what makes the simulated multiplex: the audio processor, the stereo sidebands and the SCA. Each
//! part is off unless its own switch turns it on. See `docs/PROCESSOR.md`.

use std::path::{Path, PathBuf};

use crate::audio::{Agc, Config, Limit, Multiband, BANDS, INPUT_RATE};
use crate::mpx;
use crate::mpx_sim::{Program, Sca, ScaAudio, Signal, Stereo};

/// Peak deviation of the multiplex that nothing here may be set to pass.
const TOTAL_HZ: f64 = mpx::DEVIATION_LIMIT_HZ;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScaInput {
    Silence,
    Tone,
    /// Mono samples of 32 bits at 48 kHz, looped.
    File(PathBuf),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScaSettings {
    pub frequency_hz: f64,
    pub deviation_hz: f64,
    pub fm_deviation_hz: f64,
    pub audio: ScaInput,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chain {
    /// Stereo samples of 32 bits at 48 kHz, looped. `None`: two tones.
    pub audio_file: Option<PathBuf>,
    pub processor: Config,
    /// Peak deviation of the audio at full scale of the processor.
    pub audio_deviation_hz: f64,
    pub stereo: Stereo,
    pub sca: Option<ScaSettings>,
}

impl Default for Chain {
    fn default() -> Self {
        Chain {
            audio_file: None,
            processor: Config::default(),
            audio_deviation_hz: TOTAL_HZ - Signal::default().pilot_hz - Signal::default().rds_hz,
            stereo: Stereo::Dsb,
            sca: None,
        }
    }
}

impl Chain {
    /// Whether the audio goes through the processor in the place of the two tones of the simulator.
    fn processes(&self) -> bool {
        self.audio_file.is_some() || self.processor != Config::default()
    }

    /// Whether anything of this is switched on.
    pub fn is_used(&self) -> bool {
        self.processes() || self.stereo != Stereo::Dsb || self.sca.is_some()
    }

    /// The programme of the generator, or `None` when nothing of the processor is on. `read` gives the samples of a
    /// file.
    pub fn program(
        &self,
        rate: u32,
        read: impl Fn(&Path) -> Result<Vec<f32>, String>,
    ) -> Result<Option<Program>, String> {
        if !self.processes() {
            return Ok(None);
        }
        let audio = self.audio_file.as_deref().map(read).transpose()?;
        Ok(Some(Program::new(
            self.processor,
            rate,
            audio,
            self.audio_deviation_hz,
        )?))
    }

    pub fn sca(
        &self,
        read: impl Fn(&Path) -> Result<Vec<f32>, String>,
    ) -> Result<Option<Sca>, String> {
        let Some(sca) = &self.sca else {
            return Ok(None);
        };
        Ok(Some(Sca {
            frequency_hz: sca.frequency_hz,
            deviation_hz: sca.deviation_hz,
            fm_deviation_hz: sca.fm_deviation_hz,
            audio: match &sca.audio {
                ScaInput::Silence => ScaAudio::Silence,
                ScaInput::Tone => ScaAudio::Tone,
                ScaInput::File(path) => ScaAudio::Samples(read(path)?),
            },
        }))
    }
}

/// A number within its limits.
fn within(value: &str, low: f64, high: f64) -> Result<f64, ()> {
    value
        .parse::<f64>()
        .ok()
        .filter(|v| (low..=high).contains(v))
        .ok_or(())
}

fn switch(value: &str) -> Result<bool, ()> {
    match value {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(()),
    }
}

/// One value for every band, or one for each, separated by commas.
fn per_band(value: &str, low: f64, high: f64) -> Result<[f64; BANDS], ()> {
    let given = value
        .split(',')
        .map(|v| within(v.trim(), low, high))
        .collect::<Result<Vec<_>, _>>()?;
    match given[..] {
        [one] => Ok([one; BANDS]),
        _ => given.try_into().map_err(|_| ()),
    }
}

/// The keys of the file as they are read.
#[derive(Debug, Default)]
pub struct Keys {
    chain: Chain,
    agc_on: bool,
    agc: Agc,
    multiband_on: bool,
    multiband: Multiband,
    limiter_on: bool,
    limit: Limit,
    deviation: Option<f64>,
    sca_on: bool,
    sca: Option<ScaSettings>,
}

impl Keys {
    fn sca_mut(&mut self) -> &mut ScaSettings {
        self.sca.get_or_insert(ScaSettings {
            frequency_hz: 67_000.0,
            deviation_hz: 5_000.0,
            fm_deviation_hz: 4_000.0,
            audio: ScaInput::Tone,
        })
    }

    /// Takes one key; `None`: not one of these; `Some(Err)`: a value that cannot be.
    pub fn take(&mut self, key: &str, value: &str, directory: &Path) -> Option<Result<(), ()>> {
        let file = |value: &str| match value.split_once(':') {
            Some(("file", path)) if !path.is_empty() => Ok(directory.join(path)),
            _ => Err(()),
        };

        let result = (|| {
            match key {
                "audio_input" => {
                    self.chain.audio_file = match value {
                        "tones" => None,
                        _ => Some(file(value)?),
                    }
                }
                "audio_deviation_hz" => self.deviation = Some(within(value, 1_000.0, TOTAL_HZ)?),
                "low_cut_hz" => {
                    self.chain.processor.low_cut_hz = match value {
                        "off" => None,
                        _ => Some(within(value, 20.0, 100.0)?),
                    }
                }
                "preemphasis_us" => {
                    self.chain.processor.preemphasis_us = match value {
                        "off" => None,
                        "50" => Some(50.0),
                        "75" => Some(75.0),
                        _ => return Err(()),
                    }
                }
                "drive_db" => self.chain.processor.drive_db = within(value, -12.0, 18.0)?,
                "agc" => self.agc_on = switch(value)?,
                "agc_target_db" => self.agc.target_dbfs = within(value, -40.0, -6.0)?,
                "agc_range_db" => self.agc.range_db = within(value, 0.0, 24.0)?,
                "agc_up_db_s" => self.agc.up_db_s = within(value, 0.1, 20.0)?,
                "agc_down_db_s" => self.agc.down_db_s = within(value, 0.1, 20.0)?,
                "agc_gate_db" => self.agc.gate_dbfs = within(value, -70.0, -20.0)?,
                "multiband" => self.multiband_on = switch(value)?,
                "multiband_crossovers_hz" => {
                    let given = value
                        .split(',')
                        .map(|v| within(v.trim(), 40.0, 12_000.0))
                        .collect::<Result<Vec<_>, _>>()?;
                    if given.windows(2).any(|w| w[0] >= w[1]) {
                        return Err(());
                    }
                    self.multiband.crossovers_hz = given.try_into().map_err(|_| ())?;
                }
                "multiband_threshold_db" => {
                    self.multiband.threshold_db = per_band(value, -60.0, 0.0)?
                }
                "multiband_ratio" => self.multiband.ratio = per_band(value, 1.0, 10.0)?,
                "multiband_attack_ms" => self.multiband.attack_ms = per_band(value, 0.1, 200.0)?,
                "multiband_release_ms" => {
                    self.multiband.release_ms = per_band(value, 10.0, 5_000.0)?
                }
                "multiband_gain_db" => self.multiband.gain_db = per_band(value, -12.0, 12.0)?,
                "limiter" => self.limiter_on = switch(value)?,
                "limiter_lookahead_ms" => self.limit.lookahead_ms = within(value, 0.1, 5.0)?,
                "limiter_release_ms" => self.limit.release_ms = within(value, 1.0, 1_000.0)?,
                "stereo_mode" => {
                    self.chain.stereo = match value {
                        "dsb" => Stereo::Dsb,
                        "ssb" => Stereo::Ssb,
                        _ => return Err(()),
                    }
                }
                "sca" => self.sca_on = switch(value)?,
                "sca_frequency_hz" => {
                    self.sca_mut().frequency_hz = within(value, mpx::SCA_MIN_HZ, mpx::SCA_MAX_HZ)?
                }
                "sca_deviation_hz" => self.sca_mut().deviation_hz = within(value, 500.0, 7_500.0)?,
                "sca_fm_deviation_hz" => {
                    self.sca_mut().fm_deviation_hz = within(value, 500.0, 6_000.0)?
                }
                "sca_audio" => {
                    self.sca_mut().audio = match value {
                        "tone" => ScaInput::Tone,
                        "silence" => ScaInput::Silence,
                        _ => ScaInput::File(file(value)?),
                    }
                }
                _ => return Ok(false),
            }
            Ok(true)
        })();
        match result {
            Ok(true) => Some(Ok(())),
            Ok(false) => None,
            Err(()) => Some(Err(())),
        }
    }

    /// Puts together what is switched on and checks what depends on several keys.
    pub fn finish(mut self, signal: &Signal, rate: u32) -> Result<Chain, String> {
        let sca = self.sca_mut().clone();
        let mut chain = self.chain;
        chain.processor.agc = self.agc_on.then_some(self.agc);
        chain.processor.multiband = self.multiband_on.then_some(self.multiband);
        chain.processor.limiter = self.limiter_on.then_some(self.limit);
        chain.sca = self.sca_on.then_some(sca);
        let sca_hz = chain.sca.as_ref().map_or(0.0, |s| s.deviation_hz);
        let room = TOTAL_HZ - signal.pilot_hz - signal.rds_hz - sca_hz;
        chain.audio_deviation_hz = self.deviation.unwrap_or(room);
        if chain.audio_deviation_hz > room {
            return Err(format!(
                "audio_deviation_hz leaves no room for the pilot, the RDS and the SCA: at most {room}"
            ));
        }
        if chain.processes() && (rate < 3 * INPUT_RATE || !rate.is_multiple_of(INPUT_RATE)) {
            return Err("the audio processor needs a sample_rate that is a multiple of 48000, 144000 or more".to_string());
        }
        if chain
            .sca
            .as_ref()
            .is_some_and(|s| s.frequency_hz + mpx::SCA_ROOM_HZ > f64::from(rate) / 2.0)
        {
            return Err("sca_frequency_hz must be 10000 under half the sample_rate".to_string());
        }
        Ok(chain)
    }
}

#[cfg(test)]
mod tests {
    use crate::audio::Config;
    use crate::fm::Settings;
    use std::path::Path;

    const BASE: &str = "mpx_measure = on\nmpx_input = synthetic\n";

    fn parse(text: &str) -> Result<Settings, String> {
        Settings::parse(text, Path::new("b"))
    }

    #[test]
    fn parameters_alone_switch_nothing_on() {
        let text = "agc_target_db = -20\nmultiband_ratio = 4\nlimiter_release_ms = 50\nsca_frequency_hz = 67000\nstereo_mode = dsb\nlow_cut_hz = off\npreemphasis_us = off\nagc = off\nmultiband = off\nlimiter = off\nsca = off";
        let chain = parse(text).unwrap().chain;
        assert!(!chain.is_used());
        assert_eq!(chain.processor, Config::default());
    }

    #[test]
    fn the_keys_reach_the_chain() {
        let text = format!("{BASE}multiband = on\nmultiband_threshold_db = -30,-28,-26,-24,-22\nmultiband_ratio = 4\nmultiband_crossovers_hz = 100, 400, 1600, 5000\nsca = on\nsca_deviation_hz = 6000\nsca_audio = silence");
        let chain = parse(&text).unwrap().chain;
        let multiband = chain.processor.multiband.unwrap();
        assert_eq!(multiband.threshold_db, [-30.0, -28.0, -26.0, -24.0, -22.0]);
        assert_eq!(multiband.ratio, [4.0; 5]);
        assert_eq!(multiband.crossovers_hz, [100.0, 400.0, 1_600.0, 5_000.0]);
        assert_eq!(
            chain.audio_deviation_hz,
            75_000.0 - 6_750.0 - 2_000.0 - 6_000.0
        );
    }

    #[test]
    fn what_cannot_be_is_refused() {
        for text in [
            "agc = yes",
            "preemphasis_us = 60",
            "multiband_crossovers_hz = 500,120,2000,6000",
            "multiband_crossovers_hz = 120,500",
            "multiband_ratio = 2,3",
            "multiband_ratio = 0.5",
            "limiter_lookahead_ms = 50",
            "stereo_mode = mono",
            "sca_frequency_hz = 57000",
            "audio_input = file:",
            "drive_db = NaN",
        ] {
            assert!(parse(&format!("{BASE}{text}")).is_err(), "{text}");
        }
        for text in [
            "limiter = on",
            "stereo_mode = ssb",
            "sca = on",
            "audio_input = file:a.raw",
        ] {
            assert!(parse(text).is_err(), "{text}");
            assert!(parse(&format!("{BASE}{text}")).is_ok(), "{text}");
        }
        for text in [
            "sample_rate = 128000\nlimiter = on",
            "sca = on\nsca_frequency_hz = 92000",
            "sca = on\naudio_deviation_hz = 66000",
        ] {
            assert!(parse(&format!("{BASE}{text}")).is_err(), "{text}");
        }
        assert!(parse(&format!(
            "{BASE}sample_rate = 384000\nsca = on\nsca_frequency_hz = 92000"
        ))
        .is_ok());
    }
}
