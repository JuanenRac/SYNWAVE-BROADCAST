// =============================================================================
// SYNWAVE - src/fm.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! The FM side as a program: measurements of a multiplex signal, the audio processor, lone sideband stereo and SCA
//! of the simulated multiplex, the UECP input for the RDS data and the emergency warning. All are off unless the
//! settings switch them on. Nothing here reaches a transmitter or an encoder. See `docs/FM.md` and
//! `docs/PROCESSOR.md`.

use std::io::{ErrorKind, Read};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::audio::{self, Meters};
use crate::chain::{self, Chain};
use crate::mpx::{self, Analyzer, Report};
use crate::mpx_sim::{Emergency, Generator, Signal, Stereo};
use crate::rds;
use crate::transport::SourceFilter;
use crate::uecp::{Addresses, Receiver, ENCODER_MAX, SITE_MAX};

/// Longest file of samples read, in bytes.
const FILE_MAX: u64 = 256 << 20;
/// Most signal worked in one call, in milliseconds: a long pause is not caught up.
const CATCH_UP_MS: u64 = 250;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MpxInput {
    /// The simulator of `mpx_sim`, with the RDS data of the settings and of UECP.
    Synthetic,
    /// Samples as 32 bit floats, little endian, one channel, 1.0 being 75 kHz of deviation; looped.
    File(PathBuf),
}

/// The audio of an emergency warning, in the simulated signal only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EwsAudio {
    Off,
    Tone,
    /// Samples as 32 bit floats, little endian, one channel, at the sample rate, -1 to 1; looped.
    File(PathBuf),
}

/// Radio text sent when the warning file gives no message.
const EWS_TEXT: &[u8] = b"EMERGENCY ALERT";
/// The programme type that means an alarm (IEC 62106).
const PTY_ALARM: u8 = 31;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listen {
    Tcp(std::net::SocketAddr),
    Udp(std::net::SocketAddr),
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub mpx: Option<MpxInput>,
    pub sample_rate: u32,
    pub uecp: Option<Listen>,
    pub uecp_from: SourceFilter,
    /// The site and encoder addresses of UECP that are answered to; empty: every one.
    pub uecp_accept: Addresses,
    /// What the RDS holds at the start.
    pub rds: rds::Data,
    /// Send the clock time of this computer in group 4A.
    pub rds_ct: bool,
    pub ct_offset_half_hours: i8,
    pub status_file: Option<PathBuf>,
    pub status_interval_ms: u64,
    /// The emergency warning: the file that says whether one is on. `None`: switched off.
    pub ews_file: Option<PathBuf>,
    pub ews_audio: EwsAudio,
    /// Audio processor, stereo sidebands and SCA of the simulated signal.
    pub chain: Chain,
}

impl Settings {
    /// Reads "key = value" lines; relative paths start at `directory`. The error names the line and the problem.
    pub fn parse(text: &str, directory: &Path) -> Result<Settings, String> {
        let mut settings = Settings {
            mpx: None,
            sample_rate: 192_000,
            uecp: None,
            uecp_from: SourceFilter::default(),
            uecp_accept: Addresses::default(),
            rds: rds::Data {
                ps: *b"SYNWAVE ",
                music: true,
                ..rds::Data::default()
            },
            status_file: None,
            status_interval_ms: 1000,
            ews_file: None,
            ews_audio: EwsAudio::Off,
            rds_ct: false,
            ct_offset_half_hours: 0,
            chain: Chain::default(),
        };
        let mut chain = chain::Keys::default();
        let (mut ews, mut ews_file) = (false, None);
        let mut ct = false;
        let (mut measure, mut uecp) = (false, false);
        let (mut input, mut listen) = (None, None);
        let mut seen: Vec<&str> = Vec::new();
        for (index, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let number = index + 1;
            let (key, value) = line
                .split_once('=')
                .map(|(key, value)| (key.trim(), value.trim()))
                .ok_or_else(|| format!("line {number}: expected key = value"))?;
            if seen.contains(&key) {
                return Err(format!("line {number}: repeated key"));
            }
            seen.push(key);
            let bad = || format!("line {number}: bad value for {key}");
            let switch = || match value {
                "on" => Ok(true),
                "off" => Ok(false),
                _ => Err(bad()),
            };
            // Printable ASCII only: other characters have other numbers in the RDS set.
            let ascii = |most: usize| {
                (value.len() <= most && value.bytes().all(|b| (0x20..0x7F).contains(&b)))
                    .then(|| value.as_bytes().to_vec())
                    .ok_or_else(bad)
            };
            match key {
                "mpx_measure" => measure = switch()?,
                "mpx_input" => {
                    input = Some(match value.split_once(':') {
                        None if value == "synthetic" => MpxInput::Synthetic,
                        Some(("file", path)) if !path.is_empty() => {
                            MpxInput::File(directory.join(path))
                        }
                        _ => return Err(bad()),
                    })
                }
                "sample_rate" => {
                    settings.sample_rate = value
                        .parse()
                        .ok()
                        .filter(|r| (mpx::RATE_MIN..=mpx::RATE_MAX).contains(r))
                        .ok_or_else(bad)?
                }
                "uecp" => uecp = switch()?,
                "uecp_listen" => {
                    let (kind, address) = value.split_once(':').ok_or_else(bad)?;
                    let address = address.parse().map_err(|_| bad())?;
                    listen = Some(match kind {
                        "tcp" => Listen::Tcp(address),
                        "udp" => Listen::Udp(address),
                        _ => return Err(bad()),
                    })
                }
                "uecp_from" => settings.uecp_from = SourceFilter::parse(value).ok_or_else(bad)?,
                "uecp_site" => {
                    settings.uecp_accept.sites = Addresses::list(value, SITE_MAX).ok_or_else(bad)?
                }
                "uecp_encoder" => {
                    settings.uecp_accept.encoders =
                        Addresses::list(value, ENCODER_MAX).ok_or_else(bad)?
                }
                "rds_pi" => {
                    settings.rds.pi = Some(
                        (value.len() == 4 && value.bytes().all(|b| b.is_ascii_hexdigit()))
                            .then(|| u16::from_str_radix(value, 16).ok())
                            .flatten()
                            .ok_or_else(bad)?,
                    )
                }
                "rds_ps" => {
                    let mut name = [b' '; 8];
                    let given = ascii(8)?;
                    name[..given.len()].copy_from_slice(&given);
                    settings.rds.ps = name;
                }
                "rds_rt" => settings.rds.rt = ascii(64)?,
                "rds_af" => {
                    let mut list = Vec::new();
                    for item in value.split(',').map(str::trim).filter(|v| !v.is_empty()) {
                        // MHz with at most one decimal.
                        let (whole, tenth) = item.split_once('.').unwrap_or((item, "0"));
                        let digits = |v: &str| v.bytes().all(|b| b.is_ascii_digit());
                        let code = (tenth.len() == 1 && digits(whole) && digits(tenth))
                            .then(|| whole.parse::<u32>().ok().zip(tenth.parse::<u32>().ok()))
                            .flatten()
                            .and_then(|(w, t)| w.checked_mul(10)?.checked_add(t))
                            .and_then(rds::af_code)
                            .ok_or_else(bad)?;
                        if list.len() == rds::AF_MAX || list.contains(&code) {
                            return Err(bad());
                        }
                        list.push(code);
                    }
                    settings.rds.af = list;
                }
                "rds_ecc" => {
                    settings.rds.ecc = Some(
                        (value.len() == 2 && value.bytes().all(|b| b.is_ascii_hexdigit()))
                            .then(|| u8::from_str_radix(value, 16).ok())
                            .flatten()
                            .filter(|&ecc| ecc != 0)
                            .ok_or_else(bad)?,
                    )
                }
                "rds_ptyn" => {
                    let mut name = [b' '; 8];
                    let given = ascii(8)?;
                    name[..given.len()].copy_from_slice(&given);
                    settings.rds.ptyn = name;
                }
                "rds_ct" => ct = switch()?,
                "rds_ct_offset_half_hours" => {
                    settings.ct_offset_half_hours = value
                        .parse()
                        .ok()
                        .filter(|n| (-24..=28).contains(n))
                        .ok_or_else(bad)?
                }
                "status_file" if !value.is_empty() => {
                    settings.status_file = Some(directory.join(value))
                }
                "status_interval_ms" => {
                    settings.status_interval_ms = value
                        .parse()
                        .ok()
                        .filter(|n| (100..=60_000).contains(n))
                        .ok_or_else(bad)?
                }
                "ews" => ews = switch()?,
                "ews_file" if !value.is_empty() => ews_file = Some(directory.join(value)),
                "ews_audio" => {
                    settings.ews_audio = match value.split_once(':') {
                        None if value == "off" => EwsAudio::Off,
                        None if value == "tone" => EwsAudio::Tone,
                        Some(("file", path)) if !path.is_empty() => {
                            EwsAudio::File(directory.join(path))
                        }
                        _ => return Err(bad()),
                    }
                }
                _ => match chain.take(key, value, directory) {
                    Some(Ok(())) => {}
                    Some(Err(())) => return Err(bad()),
                    None => return Err(format!("line {number}: unknown key or empty value {key}")),
                },
            }
        }
        if measure {
            settings.mpx = Some(input.ok_or("mpx_measure needs mpx_input")?);
        }
        if uecp {
            settings.uecp = Some(listen.ok_or("uecp needs uecp_listen")?);
            if !settings.uecp_from.is_set() {
                return Err("uecp needs uecp_from: the protocol has no authentication".to_string());
            }
        }
        settings.rds_ct = ct;
        if ews {
            settings.ews_file = Some(ews_file.ok_or("ews needs ews_file")?);
            // Audio that no signal would carry would look like a warning that is heard.
            if settings.ews_audio != EwsAudio::Off && settings.mpx != Some(MpxInput::Synthetic) {
                return Err(
                    "ews_audio needs mpx_measure = on and mpx_input = synthetic".to_string()
                );
            }
        }
        settings.chain = chain.finish(&Signal::default(), settings.sample_rate)?;
        // A processing that no signal would carry would look like one that is at work.
        if settings.chain.is_used() && settings.mpx != Some(MpxInput::Synthetic) {
            return Err(
                "the audio processor, ssb and sca need mpx_measure = on and mpx_input = synthetic"
                    .to_string(),
            );
        }
        Ok(settings)
    }
}

/// The warning file: `on` or `off` on the first line, then the message. `None`: the words are not understood.
fn warning(text: &str) -> Option<Option<Vec<u8>>> {
    let mut lines = text.lines();
    match lines.next().unwrap_or("").trim() {
        "off" | "" => Some(None),
        "on" => {
            // Characters the radio text cannot carry become '?': a warning is never dropped for one of them.
            let message: Vec<u8> = lines
                .next()
                .unwrap_or("")
                .trim()
                .chars()
                .take(64)
                .map(|c| {
                    if (' '..='~').contains(&c) {
                        c as u8
                    } else {
                        b'?'
                    }
                })
                .collect();
            Some(Some(if message.is_empty() {
                EWS_TEXT.to_vec()
            } else {
                message
            }))
        }
        _ => None,
    }
}

enum Source {
    Synthetic(Box<Generator>),
    File(Vec<f32>, usize),
}

enum Link {
    Tcp(TcpListener, Option<TcpStream>),
    Udp(UdpSocket),
}

pub struct Service {
    settings: Settings,
    measure: Option<(Source, Analyzer)>,
    link: Option<Link>,
    receiver: Receiver,
    pub rds: rds::Data,
    last_ms: Option<u64>,
    /// The message of the emergency warning that is on.
    alarm: Option<Vec<u8>>,
    ews_tone: Option<Emergency>,
    ews_read_ms: Option<u64>,
    alarms: u64,
    ews_errors: u64,
    cost: Cost,
    /// The cost at the last status.
    reported: Cost,
    meters: Option<Meters>,
}

/// Processor time spent on the signal.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Cost {
    /// Length of the signal made or read.
    pub signal: Duration,
    /// Time to make it: processor and multiplex.
    pub generate: Duration,
    /// Time to measure it.
    pub measure: Duration,
}

/// A file of 32 bit samples, little endian, as they are.
fn raw_samples(path: &Path) -> Result<Vec<f32>, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let size = std::fs::metadata(path).map_err(failed)?.len();
    if size == 0 || size % 4 != 0 || size > FILE_MAX {
        return Err(format!(
            "{}: not a file of 32 bit samples of at most 256 MB",
            path.display()
        ));
    }
    let bytes = std::fs::read(path).map_err(failed)?;
    Ok(bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&b| f32::from_le_bytes(b))
        .collect())
}

/// The same as a signal in hertz of deviation, 1.0 being 75 kHz.
fn samples_of(path: &Path) -> Result<Vec<f32>, String> {
    Ok(raw_samples(path)?
        .into_iter()
        .map(|v| v * mpx::DEVIATION_LIMIT_HZ as f32)
        .collect())
}

impl Service {
    pub fn open(settings: Settings) -> Result<Service, String> {
        let measure = match &settings.mpx {
            None => None,
            Some(input) => {
                let mut analyzer = Analyzer::new(settings.sample_rate)?;
                let source = match input {
                    MpxInput::Synthetic => {
                        let mut generator = Generator::new(settings.sample_rate, Signal::default());
                        let chain = &settings.chain;
                        if let Some(program) = chain.program(settings.sample_rate, raw_samples)? {
                            generator.set_program(program);
                        }
                        generator.set_stereo(chain.stereo);
                        if let Some(sca) = chain.sca(raw_samples)? {
                            analyzer.follow_sca(sca.frequency_hz)?;
                            generator.set_sca(Some(sca));
                        }
                        Source::Synthetic(Box::new(generator))
                    }
                    MpxInput::File(path) => Source::File(samples_of(path)?, 0),
                };
                Some((source, analyzer))
            }
        };
        let link = match settings.uecp {
            None => None,
            Some(Listen::Tcp(address)) => {
                let listener = TcpListener::bind(address).map_err(|e| format!("{address}: {e}"))?;
                listener.set_nonblocking(true).map_err(|e| e.to_string())?;
                Some(Link::Tcp(listener, None))
            }
            Some(Listen::Udp(address)) => {
                let socket = UdpSocket::bind(address).map_err(|e| format!("{address}: {e}"))?;
                socket.set_nonblocking(true).map_err(|e| e.to_string())?;
                Some(Link::Udp(socket))
            }
        };
        let ews_tone = match &settings.ews_audio {
            _ if settings.ews_file.is_none() => None,
            EwsAudio::Off => None,
            EwsAudio::Tone => Some(Emergency::Tone),
            // Read at the start, not on the day of the warning.
            EwsAudio::File(path) => Some(Emergency::Samples(raw_samples(path)?)),
        };
        Ok(Service {
            ews_tone,
            alarm: None,
            ews_read_ms: None,
            alarms: 0,
            ews_errors: 0,
            cost: Cost::default(),
            reported: Cost::default(),
            meters: None,
            rds: settings.rds.clone(),
            receiver: Receiver::answering_to(settings.uecp_accept.clone()),
            settings,
            measure,
            link,
            last_ms: None,
        })
    }

    /// Takes the UECP that has arrived and works the signal of the time since the last call.
    pub fn tick(&mut self, now_ms: u64) {
        self.read_uecp();
        self.read_warning(now_ms);
        let sent = self.on_air_rds();
        let elapsed = now_ms.saturating_sub(self.last_ms.replace(now_ms).unwrap_or(now_ms));
        let Some((source, analyzer)) = &mut self.measure else {
            return;
        };
        let count =
            (elapsed.min(CATCH_UP_MS) * u64::from(self.settings.sample_rate) / 1000) as usize;
        let mut samples = Vec::with_capacity(count);
        let start = Instant::now();
        match source {
            Source::Synthetic(generator) => {
                // Only on a change: the samples of a file are not copied at every call.
                if generator.warns() != (self.alarm.is_some() && self.ews_tone.is_some()) {
                    generator.set_emergency(self.alarm.as_ref().and(self.ews_tone.clone()));
                }
                generator.produce(&sent, count, &mut samples);
            }
            Source::File(all, next) => {
                for _ in 0..count {
                    samples.push(all[*next]);
                    *next = (*next + 1) % all.len();
                }
            }
        }
        let made = Instant::now();
        analyzer.push(&samples);
        self.cost.signal +=
            Duration::from_secs_f64(count as f64 / f64::from(self.settings.sample_rate));
        self.cost.generate += made - start;
        self.cost.measure += made.elapsed();
    }

    /// Processor time of the signal since the start.
    pub fn cost(&self) -> Cost {
        self.cost
    }

    // Once a second. No file means no warning; a file that cannot be read, or words not understood, keep what there was:
    // a warning must not end because the file was busy or half written.
    fn read_warning(&mut self, now_ms: u64) {
        let Some(path) = &self.settings.ews_file else {
            return;
        };
        if self
            .ews_read_ms
            .is_some_and(|last| now_ms.saturating_sub(last) < 1000)
        {
            return;
        }
        self.ews_read_ms = Some(now_ms);
        let read = match std::fs::read_to_string(path) {
            Ok(text) => warning(&text),
            Err(e) if e.kind() == ErrorKind::NotFound => Some(None),
            Err(_) => None,
        };
        match read {
            Some(alarm) => {
                if alarm.is_some() && self.alarm.is_none() {
                    self.alarms += 1;
                }
                self.alarm = alarm;
            }
            None => self.ews_errors += 1,
        }
    }

    /// The RDS data that is sent: that of the settings and UECP, with the warning over it while one is on. The warning
    /// never changes the data underneath, which is back when it ends.
    pub fn on_air_rds(&self) -> rds::Data {
        let mut data = self.rds.clone();
        if let Some(message) = &self.alarm {
            data.pty = PTY_ALARM;
            data.tp = true;
            data.ta = true;
            // The other flag, so that receivers clear the text they hold.
            data.rt_flag = !data.rt_flag;
            data.rt = message.clone();
            data.ptyn = [0; 8];
        }
        if self.settings.rds_ct {
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            data.ct = now.ok().map(|since| {
                rds::ClockTime::from_unix(since.as_secs(), self.settings.ct_offset_half_hours)
            });
        }
        data
    }

    fn read_uecp(&mut self) {
        let filter = &mut self.settings.uecp_from;
        match &mut self.link {
            None => {}
            Some(Link::Udp(socket)) => {
                let mut buffer = [0u8; 2048];
                for _ in 0..64 {
                    let Ok((size, from)) = socket.recv_from(&mut buffer) else {
                        break;
                    };
                    if filter.admits(from) {
                        // A datagram holds whole frames.
                        self.receiver.reset();
                        self.receiver.push(&buffer[..size], &mut self.rds);
                    }
                }
            }
            Some(Link::Tcp(listener, client)) => {
                for _ in 0..16 {
                    let Ok((stream, from)) = listener.accept() else {
                        break;
                    };
                    if filter.admits(from) && stream.set_nonblocking(true).is_ok() {
                        *client = Some(stream);
                        self.receiver.reset();
                        break;
                    }
                }
                let mut buffer = [0u8; 1024];
                for _ in 0..16 {
                    let Some(stream) = client else { break };
                    match stream.read(&mut buffer) {
                        Ok(0) => *client = None,
                        Ok(size) => self.receiver.push(&buffer[..size], &mut self.rds),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(_) => *client = None,
                    }
                }
            }
        }
    }

    /// The state as JSON. The figures are those since the last call.
    pub fn status(&mut self) -> String {
        let origin = match self.settings.mpx {
            Some(MpxInput::Synthetic) => "\"SIMULATED\"",
            Some(MpxInput::File(_)) => "\"FILE\"",
            None => "null",
        };
        let measured = self
            .measure
            .as_mut()
            .map_or("null".to_string(), |(_, a)| report_json(&a.report()));
        let uecp = if self.link.is_some() {
            let c = self.receiver.counters;
            format!(
                "{{\"accepted\":{},\"rejected\":{},\"ignored\":{},\"other_address\":{},\"refused\":{}}}",
                c.accepted,
                c.rejected,
                c.ignored,
                c.other_address,
                self.settings.uecp_from.refused
            )
        } else {
            "null".to_string()
        };
        let ews = if self.settings.ews_file.is_some() {
            let audio = match self.settings.ews_audio {
                EwsAudio::Off => "off",
                EwsAudio::Tone => "tone",
                EwsAudio::File(_) => "file",
            };
            format!(
                "{{\"active\":{},\"audio\":\"{audio}\",\"activations\":{},\"errors\":{}}}",
                self.alarm.is_some(),
                self.alarms,
                self.ews_errors
            )
        } else {
            "null".to_string()
        };
        if let Some((Source::Synthetic(generator), _)) = &mut self.measure {
            self.meters = generator.take_meters();
        }
        let processing = self.meters.as_ref().map_or("null".to_string(), meters_json);
        let stereo = match (&self.measure, self.settings.chain.stereo) {
            (Some((Source::Synthetic(_), _)), Stereo::Dsb) => "\"dsb\"",
            (Some((Source::Synthetic(_), _)), Stereo::Ssb) => "\"ssb\"",
            _ => "null",
        };
        // Share of the time of the signal spent on it, since the last status.
        let signal = (self.cost.signal - self.reported.signal).as_secs_f64();
        let share =
            |time: Duration| number((signal > 0.0).then(|| 100.0 * time.as_secs_f64() / signal));
        let cpu = format!(
            "{{\"generate_percent\":{},\"measure_percent\":{}}}",
            share(self.cost.generate - self.reported.generate),
            share(self.cost.measure - self.reported.measure)
        );
        self.reported = self.cost;
        format!(
            "{{\"service\":\"synwave-fm\",\"origin\":{origin},\"mpx\":{measured},\"uecp\":{uecp},\"ews\":{ews},\"stereo_mode\":{stereo},\"processing\":{processing},\"cpu\":{cpu},\"rds_set\":{}}}\n",
            rds_json(&self.on_air_rds())
        )
    }

    /// Writes the status file in one step, so a reader never sees half of it.
    pub fn write_status(&mut self) -> std::io::Result<()> {
        let Some(path) = self.settings.status_file.clone() else {
            return Ok(());
        };
        let mut temporary = path.clone().into_os_string();
        temporary.push(".tmp");
        std::fs::write(&temporary, self.status())?;
        std::fs::rename(&temporary, path)
    }
}

fn quoted(text: &str) -> String {
    let mut out = String::from('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn number(value: Option<f64>) -> String {
    value
        .filter(|v| v.is_finite())
        .map_or("null".to_string(), |v| format!("{v:.2}"))
}

fn rds_json(data: &rds::Data) -> String {
    let pi = data
        .pi
        .map_or("null".to_string(), |pi| format!("\"{pi:04X}\""));
    format!(
        "{{\"pi\":{pi},\"ps\":{},\"rt\":{},\"pty\":{},\"ptyn\":{},\"tp\":{},\"ta\":{},\"ms\":{},\"di\":{},\"ct\":{},\"af_hz\":[{}],\"ecc\":{}}}",
        quoted(&rds::text(&data.ps)),
        quoted(&rds::text(&data.rt)),
        data.pty,
        quoted(&rds::text(&data.ptyn)),
        data.tp,
        data.ta,
        data.music,
        data.di,
        data.ct
            .map_or("null".to_string(), |ct| quoted(&ct.local())),
        data.af
            .iter()
            .map(|&code| rds::af_hz(code).to_string())
            .collect::<Vec<_>>()
            .join(","),
        data.ecc
            .map_or("null".to_string(), |ecc| format!("\"{ecc:02X}\""))
    )
}

fn meters_json(m: &Meters) -> String {
    let dbfs = |v: f64| number((v > 0.0).then(|| 20.0 * v.log10()));
    let bands: Vec<String> = m
        .band_reduction_db
        .iter()
        .take(audio::BANDS)
        .map(|&v| number(Some(v)))
        .collect();
    format!(
        "{{\"input_peak_dbfs\":{},\"output_peak_dbfs\":{},\"agc_gain_db\":{},\"band_reduction_db\":[{}],\"limiter_reduction_db\":{},\"non_finite\":{}}}",
        dbfs(m.input_peak),
        dbfs(m.output_peak),
        number(Some(m.agc_gain_db)),
        bands.join(","),
        number(Some(m.limiter_reduction_db)),
        m.non_finite
    )
}

fn report_json(r: &Report) -> String {
    format!(
        "{{\"deviation_peak_hz\":{},\"limit_hz\":{},\"over_limit_ms\":{},\"power_dbr\":{},\"window_s\":{},\"stereo\":{},\"pilot_deviation_hz\":{},\"pilot_frequency_hz\":{},\"left_db\":{},\"right_db\":{},\"quadrature_db\":{},\"sca_deviation_hz\":{},\"rds_deviation_hz\":{},\"rds_synchronised\":{},\"rds_blocks_good\":{},\"rds_blocks_bad\":{},\"rds\":{}}}",
        number(Some(r.deviation_peak_hz)),
        mpx::DEVIATION_LIMIT_HZ,
        number(Some(r.over_limit_ms)),
        number(r.power_dbr),
        number(Some(r.window_s)),
        r.stereo,
        number(Some(r.pilot_deviation_hz)),
        number(r.pilot_frequency_hz),
        number(r.left_db),
        number(r.right_db),
        number(r.quadrature_db),
        number(r.sca_deviation_hz),
        number(r.rds_deviation_hz),
        r.rds_synchronised,
        r.rds_blocks_good,
        r.rds_blocks_bad,
        rds_json(&r.rds)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uecp;
    use std::io::Write;

    #[test]
    fn everything_is_off_unless_switched_on() {
        let base = Path::new("base");
        for text in [
            "",
            include_str!("../docs/examples/fm.conf"),
            "mpx_input = synthetic\nuecp_listen = udp:127.0.0.1:1",
        ] {
            let settings = Settings::parse(text, base).unwrap();
            assert!(settings.mpx.is_none() && settings.uecp.is_none());
            assert!(!settings.chain.is_used());
        }
        let mut service = Service::open(Settings::parse("", base).unwrap()).unwrap();
        service.tick(0);
        service.tick(100);
        let status = service.status();
        assert!(
            status.contains("\"origin\":null,\"mpx\":null,\"uecp\":null"),
            "{status}"
        );
    }

    #[test]
    fn the_whole_chain_works_in_the_simulated_signal_and_is_reported() {
        let dir =
            std::env::temp_dir().join(format!("synwave_broadcast_chain_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // One second of a loud tone on the left and a quiet one on the right.
        let audio: Vec<u8> = (0..48_000u32)
            .flat_map(|i| {
                let t = i as f32 / 48_000.0 * std::f32::consts::TAU;
                [(1_000.0 * t).sin() * 0.9, (3_000.0 * t).sin() * 0.3]
            })
            .flat_map(f32::to_le_bytes)
            .collect();
        std::fs::write(dir.join("audio.raw"), audio).unwrap();
        let text = "mpx_measure = on\nmpx_input = synthetic\naudio_input = file:audio.raw\nlow_cut_hz = 30\nagc = on\nmultiband = on\npreemphasis_us = 50\nlimiter = on\ndrive_db = 6\nstereo_mode = ssb\nsca = on\nrds_pi = E2F4";
        let mut service = Service::open(Settings::parse(text, &dir).unwrap()).unwrap();
        for step in 0..=20u64 {
            service.tick(step * 100);
        }
        service.status();
        for step in 21..=30u64 {
            service.tick(step * 100);
        }
        let status = service.status();
        for part in [
            "\"stereo_mode\":\"ssb\"",
            "\"processing\":{\"input_peak_dbfs\":-0.",
            "\"rds_synchronised\":true",
            "\"over_limit_ms\":0.00",
            "\"generate_percent\":",
        ] {
            assert!(status.contains(part), "{part} {status}");
        }
        assert!(!status.contains("\"sca_deviation_hz\":null"), "{status}");
        assert!(service.cost().signal >= Duration::from_secs(2));
        std::fs::write(dir.join("odd.raw"), [0u8; 4]).unwrap();
        let odd = "mpx_measure = on\nmpx_input = synthetic\naudio_input = file:odd.raw";
        assert!(Service::open(Settings::parse(odd, &dir).unwrap()).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn wrong_settings_are_refused() {
        for text in [
            "mpx_measure = on",
            "mpx_measure = yes",
            "mpx_input = tone",
            "sample_rate = 48000",
            "uecp = on",
            "uecp = on\nuecp_listen = udp:127.0.0.1:1",
            "uecp_site = 0",
            "uecp_site = 1024",
            "uecp_encoder = 64",
            "uecp_encoder =",
            "uecp_listen = serial:/dev/ttyS0",
            "rds_pi = 12",
            "rds_pi = +12a",
            "rds_ps = NINE CHARS",
            "rds_rt = é",
            "status_file =",
            "other = 1",
            "uecp = off\nuecp = off",
        ] {
            assert!(Settings::parse(text, Path::new("b")).is_err(), "{text}");
        }
    }

    #[test]
    fn a_change_by_uecp_is_measured_in_the_simulated_signal() {
        let text = "mpx_measure = on\nmpx_input = synthetic\nuecp = on\nuecp_listen = tcp:127.0.0.1:39491\nuecp_from = 127.0.0.1\nrds_pi = E2F4";
        let mut service = Service::open(Settings::parse(text, Path::new("b")).unwrap()).unwrap();
        let mut automation = TcpStream::connect("127.0.0.1:39491").unwrap();
        let mut message = vec![0x02, 0, 0];
        message.extend_from_slice(b"ON \"AIR\"");
        automation.write_all(&uecp::frame(0, 0, &message)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        for step in 0..=30u64 {
            service.tick(step * 100);
        }
        let status = service.status();
        assert!(status.contains("\"origin\":\"SIMULATED\""), "{status}");
        assert!(status.contains("\"accepted\":1"), "{status}");
        assert!(status.contains("\"rds_synchronised\":true"), "{status}");
        // The names and units of the `mpx` and `rds` objects of the FM telemetry, as SYNWAVE-RF-ANALYZER gives them.
        for name in [
            "deviation_peak_hz",
            "power_dbr",
            "pilot_deviation_hz",
            "pilot_frequency_hz",
            "rds_deviation_hz",
        ] {
            assert!(status.contains(&format!("\"{name}\":")), "{name} {status}");
        }
        assert!(!status.contains("\"rds_deviation_hz\":null"), "{status}");
        assert!(status.contains("\"ms\":true"), "{status}");
        assert_eq!(
            status.matches("\"ps\":\"ON \\\"AIR\\\"\"").count(),
            2,
            "{status}"
        );
    }

    #[test]
    fn only_the_named_site_and_encoder_change_the_data() {
        let text = "uecp = on\nuecp_listen = udp:127.0.0.1:39493\nuecp_from = 127.0.0.1\nuecp_site = 5\nuecp_encoder = 2";
        let mut service = Service::open(Settings::parse(text, Path::new("b")).unwrap()).unwrap();
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        for (address, pi) in [(5 << 6 | 2, 0x11), (6 << 6 | 2, 0x22)] {
            sender
                .send_to(
                    &uecp::frame(address, 0, &[1, 0, 0, 0, pi]),
                    "127.0.0.1:39493",
                )
                .unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        service.tick(0);
        assert_eq!(service.rds.pi, Some(0x11));
        let status = service.status();
        assert!(
            status.contains("\"accepted\":1") && status.contains("\"other_address\":1"),
            "{status}"
        );
    }

    #[test]
    fn the_settings_of_the_further_rds_groups() {
        let text = "rds_af = 89.1, 100.4,107.9\nrds_ecc = E2\nrds_ptyn = ROCK\nrds_ct = on\nrds_ct_offset_half_hours = -3";
        let settings = Settings::parse(text, Path::new(".")).unwrap();
        assert_eq!(settings.rds.af, [16, 129, 204]);
        assert_eq!(
            (settings.rds.ecc, settings.rds.ptyn),
            (Some(0xE2), *b"ROCK    ")
        );
        assert!(settings.rds_ct && settings.ct_offset_half_hours == -3);
        let service = Service::open(settings).unwrap();
        let sent = service.on_air_rds();
        assert!(sent.ct.is_some_and(|ct| ct.local().ends_with("-01:30")));
        let status = rds_json(&sent);
        assert!(
            status.contains("\"af_hz\":[89100000,100400000,107900000]"),
            "{status}"
        );
        assert!(status.contains("\"ecc\":\"E2\""), "{status}");
        let plain = Settings::parse("", Path::new(".")).unwrap();
        assert!(!plain.rds_ct && plain.rds.af.is_empty() && plain.rds.ecc.is_none());
        for wrong in [
            "rds_af = 87.5",
            "rds_af = 108",
            "rds_af = 89.15",
            "rds_af = 89.1, 89.1",
            "rds_af = x",
            "rds_ecc = 00",
            "rds_ecc = E",
            "rds_ptyn = NINE CHARS",
            "rds_ct = yes",
            "rds_ct_offset_half_hours = 29",
        ] {
            assert!(Settings::parse(wrong, Path::new(".")).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_warning_takes_the_rds_and_gives_it_back() {
        let dir =
            std::env::temp_dir().join(format!("synwave_broadcast_ews_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = "mpx_measure = on\nmpx_input = synthetic\news = on\news_file = warning\nrds_pi = E2F4\nrds_rt = Normal text";
        let mut service = Service::open(Settings::parse(text, &dir).unwrap()).unwrap();
        service.tick(0);
        assert!(service.status().contains("\"ews\":{\"active\":false"));
        std::fs::write(dir.join("warning"), "on\nFlood: go to high ground \u{e9}\n").unwrap();
        for step in 10..=40u64 {
            service.tick(step * 100);
        }
        let status = service.status();
        assert!(
            status.contains("\"active\":true,\"audio\":\"off\",\"activations\":1"),
            "{status}"
        );
        assert!(status.contains("\"rds_synchronised\":true"), "{status}");
        // What is measured in the signal and what is sent agree.
        assert_eq!(
            status
                .matches("\"rt\":\"Flood: go to high ground ?\"")
                .count(),
            2,
            "{status}"
        );
        assert_eq!(status.matches("\"pty\":31").count(), 2, "{status}");
        assert_eq!(service.rds.rt, b"Normal text");
        // Words not understood keep the warning on; `off` ends it.
        std::fs::write(dir.join("warning"), "o").unwrap();
        service.tick(5000);
        assert!(service.status().contains("\"active\":true"));
        std::fs::write(dir.join("warning"), "off\n").unwrap();
        service.tick(6000);
        let status = service.status();
        assert!(
            status.contains("\"active\":false,\"audio\":\"off\",\"activations\":1,\"errors\":1"),
            "{status}"
        );
        assert!(status.contains("\"rt\":\"Normal text\""), "{status}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_warning_without_a_message_has_a_fixed_one_and_wrong_settings_are_refused() {
        assert_eq!(warning("on"), Some(Some(b"EMERGENCY ALERT".to_vec())));
        assert_eq!(warning(""), Some(None));
        assert_eq!(warning("maybe"), None);
        assert_eq!(
            warning(&format!("on\n{}", "x".repeat(100)))
                .unwrap()
                .unwrap()
                .len(),
            64
        );
        for text in [
            "ews = on",
            "ews = yes",
            "ews_audio = loud",
            "ews = on\news_file = w\news_audio = tone",
            "ews = on\news_file = w\news_audio = tone\nmpx_measure = on\nmpx_input = file:a.raw",
        ] {
            assert!(Settings::parse(text, Path::new("b")).is_err(), "{text}");
        }
        let off = Settings::parse("ews_file = w\news_audio = tone", Path::new("b")).unwrap();
        assert!(off.ews_file.is_none());
    }

    #[test]
    fn the_emergency_audio_is_heard_in_the_simulated_signal_only_while_the_warning_is_on() {
        let dir =
            std::env::temp_dir().join(format!("synwave_broadcast_ewsa_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Full scale all the time: 45 kHz on both channels, with the pilot and the RDS on top.
        let samples: Vec<u8> = std::iter::repeat_n(1.0f32.to_le_bytes(), 100)
            .flatten()
            .collect();
        std::fs::write(dir.join("alarm.raw"), samples).unwrap();
        let text = "mpx_measure = on\nmpx_input = synthetic\news = on\news_file = warning\news_audio = file:alarm.raw";
        let mut service = Service::open(Settings::parse(text, &dir).unwrap()).unwrap();
        let peak = |service: &mut Service, from: u64| {
            for step in from..from + 5 {
                service.tick(step * 100);
            }
            service.status();
            for step in from + 5..from + 10 {
                service.tick(step * 100);
            }
            let status = service.status();
            let after = status.split("\"deviation_peak_hz\":").nth(1).unwrap();
            after.split(',').next().unwrap().parse::<f64>().unwrap()
        };
        let quiet = peak(&mut service, 0);
        std::fs::write(dir.join("warning"), "on").unwrap();
        let loud = peak(&mut service, 20);
        std::fs::write(dir.join("warning"), "off").unwrap();
        let after = peak(&mut service, 40);
        assert!(quiet < 40_000.0 && after < 40_000.0, "{quiet} {after}");
        assert!(loud > 45_000.0, "{loud}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_sender_not_named_changes_nothing_and_a_file_of_samples_is_measured() {
        let dir = std::env::temp_dir().join(format!("synwave_broadcast_fm_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let samples: Vec<u8> = (0..19_200u32)
            .flat_map(|i| ((i as f32 / 192.0 * std::f32::consts::TAU).sin() * 0.5).to_le_bytes())
            .collect();
        std::fs::write(dir.join("mpx.raw"), samples).unwrap();
        let text = "mpx_measure = on\nmpx_input = file:mpx.raw\nuecp = on\nuecp_listen = udp:127.0.0.1:39492\nuecp_from = 192.0.2.1\nstatus_file = status.json";
        let mut service = Service::open(Settings::parse(text, &dir).unwrap()).unwrap();
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        sender
            .send_to(&uecp::frame(0, 0, &[1, 0, 0, 1, 2]), "127.0.0.1:39492")
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(50));
        for step in 0..=5u64 {
            service.tick(step * 100);
        }
        service.write_status().unwrap();
        let status = std::fs::read_to_string(dir.join("status.json")).unwrap();
        assert!(
            service.rds.pi.is_none() && status.contains("\"refused\":1"),
            "{status}"
        );
        assert!(
            status.contains("\"origin\":\"FILE\"")
                && status.contains("\"deviation_peak_hz\":37500"),
            "{status}"
        );
        std::fs::write(dir.join("short.raw"), [0u8; 3]).unwrap();
        let short = Settings::parse("mpx_measure = on\nmpx_input = file:short.raw", &dir).unwrap();
        assert!(Service::open(short).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
