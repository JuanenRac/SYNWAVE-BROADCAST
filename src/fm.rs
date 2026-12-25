// =============================================================================
// SYNWAVE - src/fm.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! The FM side as a program: measurements of a multiplex signal and the UECP input for the RDS data. Both are off
//! unless the settings switch them on. It reads and reports; nothing here reaches a transmitter or an encoder. See
//! `docs/FM.md`.

use std::io::{ErrorKind, Read};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};

use crate::mpx::{self, Analyzer, Report};
use crate::mpx_sim::{Generator, Signal};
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
    pub status_file: Option<PathBuf>,
    pub status_interval_ms: u64,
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
        };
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
                _ => return Err(format!("line {number}: unknown key or empty value {key}")),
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
        Ok(settings)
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
}

fn samples_of(path: &Path) -> Result<Vec<f32>, String> {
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
        .map(|&b| f32::from_le_bytes(b) * mpx::DEVIATION_LIMIT_HZ as f32)
        .collect())
}

impl Service {
    pub fn open(settings: Settings) -> Result<Service, String> {
        let measure = match &settings.mpx {
            None => None,
            Some(input) => {
                let source = match input {
                    MpxInput::Synthetic => Source::Synthetic(Box::new(Generator::new(
                        settings.sample_rate,
                        Signal::default(),
                    ))),
                    MpxInput::File(path) => Source::File(samples_of(path)?, 0),
                };
                Some((source, Analyzer::new(settings.sample_rate)?))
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
        Ok(Service {
            rds: settings.rds.clone(),
            receiver: Receiver {
                accept: settings.uecp_accept.clone(),
                ..Receiver::default()
            },
            settings,
            measure,
            link,
            last_ms: None,
        })
    }

    /// Takes the UECP that has arrived and works the signal of the time since the last call.
    pub fn tick(&mut self, now_ms: u64) {
        self.read_uecp();
        let elapsed = now_ms.saturating_sub(self.last_ms.replace(now_ms).unwrap_or(now_ms));
        let Some((source, analyzer)) = &mut self.measure else {
            return;
        };
        let count =
            (elapsed.min(CATCH_UP_MS) * u64::from(self.settings.sample_rate) / 1000) as usize;
        let mut samples = Vec::with_capacity(count);
        match source {
            Source::Synthetic(generator) => generator.produce(&self.rds, count, &mut samples),
            Source::File(all, next) => {
                for _ in 0..count {
                    samples.push(all[*next]);
                    *next = (*next + 1) % all.len();
                }
            }
        }
        analyzer.push(&samples);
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
        format!(
            "{{\"service\":\"synwave-fm\",\"origin\":{origin},\"mpx\":{measured},\"uecp\":{uecp},\"rds_set\":{}}}\n",
            rds_json(&self.rds)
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
        "{{\"pi\":{pi},\"ps\":{},\"rt\":{},\"pty\":{},\"ptyn\":{},\"tp\":{},\"ta\":{},\"ms\":{},\"di\":{}}}",
        quoted(&rds::text(&data.ps)),
        quoted(&rds::text(&data.rt)),
        data.pty,
        quoted(&rds::text(&data.ptyn)),
        data.tp,
        data.ta,
        data.music,
        data.di
    )
}

fn report_json(r: &Report) -> String {
    format!(
        "{{\"deviation_peak_hz\":{},\"limit_hz\":{},\"over_limit_ms\":{},\"power_dbr\":{},\"window_s\":{},\"stereo\":{},\"pilot_deviation_hz\":{},\"pilot_frequency_hz\":{},\"left_db\":{},\"right_db\":{},\"rds_deviation_hz\":{},\"rds_synchronised\":{},\"rds_blocks_good\":{},\"rds_blocks_bad\":{},\"rds\":{}}}",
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
