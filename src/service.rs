// =============================================================================
// SYNWAVE - src/service.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! The switch of a service as a program that runs all the time: it takes the EDI of a primary and a backup source,
//! supervises both, hands on the packets of the one on air, and reports its state. The caller owns the clock and calls
//! [`Service::tick`] often (every few milliseconds). Network inputs and outputs exist only when the settings name them.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};

use crate::af;
use crate::link::{self, Merge, Stats, Tracker};
use crate::supervision::{Rules, Supervisor};
use crate::transport::{read_packets, Fanout, Input, InputSpec, RollingFile, SourceFilter};
use crate::{Health, Source};

/// The settings of the service. See `docs/examples/broadcastd.conf`.
#[derive(Debug, Clone, Default)]
pub struct Settings {
    pub primary: Option<InputSpec>,
    pub backup: Option<InputSpec>,
    /// A second network path of the same source, joined with the first one packet by packet.
    pub primary_path2: Option<InputSpec>,
    pub backup_path2: Option<InputSpec>,
    /// Addresses the primary and the backup take packets from; empty takes them from anywhere.
    pub from: [SourceFilter; 2],
    /// The same for their second paths.
    pub path2_from: [SourceFilter; 2],
    /// Packets held for a missing one when a source has two paths.
    pub redundancy_window: usize,
    /// Where multicast groups of the udp sources are joined; unset: chosen by the system.
    pub multicast_interface: Option<Ipv4Addr>,
    /// AF packets looped on air while no source is healthy.
    pub emergency_file: Option<PathBuf>,
    pub rules_file: Option<PathBuf>,
    pub output_udp: Option<SocketAddr>,
    /// The same packets to a second address.
    pub output_udp2: Option<SocketAddr>,
    pub output_tcp_listen: Option<SocketAddr>,
    /// Addresses a program may read the TCP output from; empty: from anywhere.
    pub output_tcp_from: SourceFilter,
    /// A primary or backup that cannot be opened at start is tried again instead of stopping the service. Off unless set.
    pub input_retry: bool,
    pub output_file: Option<PathBuf>,
    pub file_max_mb: u64,
    pub status_file: Option<PathBuf>,
    pub status_interval_ms: u64,
    /// One word: `auto`, `primary`, `backup` or `silence`.
    pub control_file: Option<PathBuf>,
}

impl Settings {
    /// Reads "key = value" lines; relative paths start at `directory`. The error names the line and the problem.
    pub fn parse(text: &str, directory: &Path) -> Result<Settings, String> {
        let mut settings = Settings {
            file_max_mb: 100,
            status_interval_ms: 1000,
            redundancy_window: 8,
            ..Settings::default()
        };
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
            let file = || {
                (!value.is_empty())
                    .then(|| directory.join(value))
                    .ok_or_else(bad)
            };
            match key {
                "primary" => {
                    settings.primary = Some(InputSpec::parse(value, directory).ok_or_else(bad)?)
                }
                "backup" => {
                    settings.backup = Some(InputSpec::parse(value, directory).ok_or_else(bad)?)
                }
                "primary_path2" => {
                    settings.primary_path2 =
                        Some(InputSpec::parse(value, directory).ok_or_else(bad)?)
                }
                "backup_path2" => {
                    settings.backup_path2 =
                        Some(InputSpec::parse(value, directory).ok_or_else(bad)?)
                }
                "primary_from" => settings.from[0] = SourceFilter::parse(value).ok_or_else(bad)?,
                "backup_from" => settings.from[1] = SourceFilter::parse(value).ok_or_else(bad)?,
                "primary_path2_from" => {
                    settings.path2_from[0] = SourceFilter::parse(value).ok_or_else(bad)?
                }
                "backup_path2_from" => {
                    settings.path2_from[1] = SourceFilter::parse(value).ok_or_else(bad)?
                }
                "redundancy_window" => {
                    settings.redundancy_window =
                        value.parse().ok().filter(|n| *n <= 64).ok_or_else(bad)?
                }
                "multicast_interface" => {
                    settings.multicast_interface = Some(value.parse().map_err(|_| bad())?)
                }
                "output_udp2" => settings.output_udp2 = Some(value.parse().map_err(|_| bad())?),
                "emergency_file" => settings.emergency_file = Some(file()?),
                "rules_file" => settings.rules_file = Some(file()?),
                "output_udp" => settings.output_udp = Some(value.parse().map_err(|_| bad())?),
                "output_tcp_listen" => {
                    settings.output_tcp_listen = Some(value.parse().map_err(|_| bad())?)
                }
                "output_tcp_from" => {
                    settings.output_tcp_from = SourceFilter::parse(value).ok_or_else(bad)?
                }
                "input_retry" => {
                    settings.input_retry = match value {
                        "on" => true,
                        "off" => false,
                        _ => return Err(bad()),
                    }
                }
                "output_file" => settings.output_file = Some(file()?),
                "file_max_mb" => {
                    settings.file_max_mb = value
                        .parse()
                        .ok()
                        .filter(|n| (1..=100_000).contains(n))
                        .ok_or_else(bad)?
                }
                "status_file" => settings.status_file = Some(file()?),
                "status_interval_ms" => {
                    settings.status_interval_ms = value
                        .parse()
                        .ok()
                        .filter(|n| (100..=60_000).contains(n))
                        .ok_or_else(bad)?
                }
                "control_file" => settings.control_file = Some(file()?),
                _ => return Err(format!("line {number}: unknown key {key}")),
            }
        }
        if settings.primary.is_none() {
            return Err("primary is missing".to_string());
        }
        // A file repeats its numbers, so only network sources can have two paths.
        let network =
            |spec: &Option<InputSpec>| matches!(spec, Some(InputSpec::Udp(_) | InputSpec::Tcp(_)));
        for (name, first, second) in [
            ("primary", &settings.primary, &settings.primary_path2),
            ("backup", &settings.backup, &settings.backup_path2),
        ] {
            if second.is_some() && !(network(first) && network(second)) {
                return Err(format!(
                    "{name}_path2 needs a udp or tcp {name} and {name}_path2"
                ));
            }
        }
        // A filter that filters nothing would look like protection: it needs a network input.
        for (name, filter, spec) in [
            ("primary_from", &settings.from[0], &settings.primary),
            ("backup_from", &settings.from[1], &settings.backup),
            (
                "primary_path2_from",
                &settings.path2_from[0],
                &settings.primary_path2,
            ),
            (
                "backup_path2_from",
                &settings.path2_from[1],
                &settings.backup_path2,
            ),
        ] {
            if filter.is_set() && !network(spec) {
                return Err(format!("{name} needs a udp or tcp input"));
            }
        }
        if settings.output_udp2.is_some() && settings.output_udp.is_none() {
            return Err("output_udp2 needs output_udp".to_string());
        }
        if settings.output_tcp_from.is_set() && settings.output_tcp_listen.is_none() {
            return Err("output_tcp_from needs output_tcp_listen".to_string());
        }
        Ok(settings)
    }
}

/// How long until an input that did not open is tried again.
const RETRY_MS: u64 = 5000;

#[derive(Debug, Default, Clone, Copy)]
struct Counters {
    good: u64,
    damaged: u64,
    blank: u64,
}

/// The second path of a source and what joins it with the first.
struct Dual {
    /// `None` while it could not be opened; tried again as the first paths are.
    second: Option<Input>,
    merge: Merge,
    alone: [Tracker; 2],
    damaged: [u64; 2],
}

impl Dual {
    /// Takes the packets of both paths in turns and gives the sound ones, once and in order.
    fn join(&mut self, first: Vec<Vec<u8>>, second: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let mut paths = [first.into_iter(), second.into_iter()];
        loop {
            let mut any = false;
            for (index, packets) in paths.iter_mut().enumerate() {
                let Some(packet) = packets.next() else {
                    continue;
                };
                any = true;
                if af::is_sound(&packet) {
                    let (sequence, mark) = link::numbers(&packet);
                    self.alone[index].observe(sequence, mark);
                    self.merge.push(packet, &mut out);
                } else {
                    self.damaged[index] += 1;
                }
            }
            if !any {
                return out;
            }
        }
    }
}

pub struct Service {
    settings: Settings,
    supervisor: Supervisor,
    inputs: [Option<Input>; 2],
    dual: [Option<Dual>; 2],
    /// Numbers of the sources with one path.
    single: [Tracker; 2],
    counters: [Counters; 2],
    health: [Health; 2],
    emergency: Vec<Vec<u8>>,
    emergency_next: usize,
    emergency_due: Option<u64>,
    udp: Vec<UdpSocket>,
    fanout: Option<Fanout>,
    file: Option<RollingFile>,
    on_air: Source,
    sequence: u16,
    sent: u64,
    errors: u64,
    control_read_ms: Option<u64>,
    /// The time of the last call, of the last sound packet of each source and of the last retry of an input.
    now_ms: u64,
    heard_ms: [Option<u64>; 2],
    retried_ms: Option<u64>,
}

impl Service {
    pub fn open(settings: Settings) -> Result<Service, String> {
        let rules = match &settings.rules_file {
            Some(path) => {
                let text = std::fs::read_to_string(path)
                    .map_err(|e| format!("{}: {e}", path.display()))?;
                Rules::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?
            }
            None => Rules::default(),
        };
        let interface = settings
            .multicast_interface
            .unwrap_or(Ipv4Addr::UNSPECIFIED);
        let mut inputs = [None, None];
        for (slot, spec) in inputs.iter_mut().zip([&settings.primary, &settings.backup]) {
            if let Some(spec) = spec {
                *slot = match Input::open_on(spec, interface) {
                    Ok(input) => Some(input),
                    Err(_) if settings.input_retry => None,
                    Err(e) => return Err(e),
                };
            }
        }
        let emergency = match &settings.emergency_file {
            Some(path) => {
                let sound: Vec<_> = read_packets(path)?
                    .into_iter()
                    .filter(|p| af::is_sound(p))
                    .collect();
                // Found at the start, not on the day both sources fail.
                if sound.is_empty() {
                    return Err(format!("{}: no sound EDI packet in it", path.display()));
                }
                sound
            }
            None => Vec::new(),
        };
        let mut dual = [None, None];
        for (slot, spec) in dual
            .iter_mut()
            .zip([&settings.primary_path2, &settings.backup_path2])
        {
            if let Some(spec) = spec {
                let second = match Input::open_on(spec, interface) {
                    Ok(input) => Some(input),
                    Err(_) if settings.input_retry => None,
                    Err(e) => return Err(e),
                };
                *slot = Some(Dual {
                    second,
                    merge: Merge::new(settings.redundancy_window),
                    alone: Default::default(),
                    damaged: [0; 2],
                });
            }
        }
        let udp = [settings.output_udp, settings.output_udp2]
            .into_iter()
            .flatten()
            .map(sender)
            .collect::<Result<Vec<_>, _>>()?;
        let mut fanout = settings.output_tcp_listen.map(Fanout::open).transpose()?;
        if let Some(fanout) = &mut fanout {
            fanout.from = settings.output_tcp_from.clone();
        }
        let file = settings
            .output_file
            .clone()
            .map(|path| RollingFile::create(path, settings.file_max_mb << 20))
            .transpose()?;
        Ok(Service {
            supervisor: Supervisor::new(rules).map_err(str::to_string)?,
            settings,
            inputs,
            dual,
            single: Default::default(),
            counters: [Counters::default(); 2],
            health: [Health::Unknown; 2],
            emergency,
            emergency_next: 0,
            emergency_due: None,
            udp,
            fanout,
            file,
            on_air: Source::Silence,
            sequence: 0,
            sent: 0,
            errors: 0,
            control_read_ms: None,
            now_ms: 0,
            heard_ms: [None; 2],
            retried_ms: None,
        })
    }

    /// Takes what has arrived, decides which source is on air and hands on its packets.
    pub fn tick(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
        self.read_control(now_ms);
        self.retry_inputs(now_ms);
        let mut arrived: [Vec<Vec<u8>>; 2] = [Vec::new(), Vec::new()];
        for (index, input) in self.inputs.iter_mut().enumerate() {
            // With two paths, one that is open carries the source while the other is not.
            let second_open = self.dual[index]
                .as_ref()
                .is_some_and(|d| d.second.is_some());
            if input.is_none() && !second_open {
                continue;
            }
            if let Some(input) = input {
                input.poll_from(now_ms, &mut self.settings.from[index], &mut arrived[index]);
            }
            if let Some(dual) = &mut self.dual[index] {
                let mut other = Vec::new();
                let filter = &mut self.settings.path2_from[index];
                if let Some(second) = &mut dual.second {
                    second.poll_from(now_ms, filter, &mut other);
                }
                arrived[index] = dual.join(std::mem::take(&mut arrived[index]), other);
            } else {
                for packet in arrived[index].iter().filter(|p| af::is_sound(p)) {
                    let (sequence, mark) = link::numbers(packet);
                    self.single[index].observe(sequence, mark);
                }
            }
            let monitor = if index == 0 {
                &mut self.supervisor.primary
            } else {
                &mut self.supervisor.backup
            };
            let counters = &mut self.counters[index];
            if arrived[index].iter().any(|packet| af::is_sound(packet)) {
                self.heard_ms[index] = Some(now_ms);
            }
            arrived[index].retain(|packet| {
                let sound = af::is_sound(packet);
                let blank = sound && af::is_blank(packet);
                if !sound {
                    counters.damaged += 1;
                } else if blank {
                    counters.blank += 1;
                } else {
                    counters.good += 1;
                }
                monitor.frame(now_ms, if blank { -120.0 } else { 0.0 }, !sound);
                sound
            });
        }
        self.on_air = self.supervisor.poll(now_ms);
        self.health = [
            self.supervisor.primary.poll(now_ms),
            self.supervisor.backup.poll(now_ms),
        ];
        if let Some(fanout) = &mut self.fanout {
            fanout.accept();
        }
        match self.on_air {
            Source::Primary => self.forward(std::mem::take(&mut arrived[0])),
            Source::Backup => self.forward(std::mem::take(&mut arrived[1])),
            Source::Silence => self.emergency(now_ms),
        }
        if self.on_air != Source::Silence {
            self.emergency_due = None;
        }
    }

    fn specs(&self) -> [&Option<InputSpec>; 2] {
        [&self.settings.primary, &self.settings.backup]
    }

    fn second_specs(&self) -> [&Option<InputSpec>; 2] {
        [&self.settings.primary_path2, &self.settings.backup_path2]
    }

    /// Whether the second path of a source is not open.
    fn second_waits(&self, index: usize) -> bool {
        self.dual[index]
            .as_ref()
            .is_some_and(|d| d.second.is_none())
    }

    fn retry_inputs(&mut self, now_ms: u64) {
        let waiting = (0..2).any(|i| {
            (self.inputs[i].is_none() && self.specs()[i].is_some()) || self.second_waits(i)
        });
        if !waiting {
            return;
        }
        // The first retry comes one period after the first call, which follows the failed opening.
        let last = *self.retried_ms.get_or_insert(now_ms);
        if now_ms.saturating_sub(last) < RETRY_MS {
            return;
        }
        self.retried_ms = Some(now_ms);
        let interface = self
            .settings
            .multicast_interface
            .unwrap_or(Ipv4Addr::UNSPECIFIED);
        for index in 0..2 {
            if self.inputs[index].is_none() {
                if let Some(spec) = self.specs()[index] {
                    self.inputs[index] = Input::open_on(spec, interface).ok();
                }
            }
            if self.second_waits(index) {
                let second = self.second_specs()[index]
                    .as_ref()
                    .and_then(|spec| Input::open_on(spec, interface).ok());
                if let Some(dual) = &mut self.dual[index] {
                    dual.second = second;
                }
            }
        }
    }

    fn emergency(&mut self, now_ms: u64) {
        if self.emergency.is_empty() {
            return;
        }
        let mut due = self.emergency_due.unwrap_or(now_ms);
        if now_ms.saturating_sub(due) > 1000 {
            due = now_ms;
        }
        let mut packets = Vec::new();
        while due <= now_ms {
            packets.push(self.emergency[self.emergency_next].clone());
            self.emergency_next = (self.emergency_next + 1) % self.emergency.len();
            due += 24;
        }
        self.emergency_due = Some(due);
        self.forward(packets);
    }

    fn forward(&mut self, packets: Vec<Vec<u8>>) {
        for mut packet in packets {
            af::renumber(&mut packet, self.sequence);
            self.sequence = self.sequence.wrapping_add(1);
            self.sent += 1;
            for socket in &self.udp {
                if socket.send(&packet).is_err() {
                    self.errors += 1;
                }
            }
            if let Some(fanout) = &mut self.fanout {
                fanout.send(&packet);
            }
            if let Some(file) = &mut self.file {
                if !file.write(&packet) {
                    self.errors += 1;
                }
            }
        }
    }

    // Once a second. No file means automatic; an unknown word, or a file that cannot be read, keeps what was chosen before.
    fn read_control(&mut self, now_ms: u64) {
        let Some(path) = &self.settings.control_file else {
            return;
        };
        if self
            .control_read_ms
            .is_some_and(|last| now_ms.saturating_sub(last) < 1000)
        {
            return;
        }
        self.control_read_ms = Some(now_ms);
        let word = match std::fs::read_to_string(path) {
            Ok(word) => word,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => "auto".to_string(),
            // A forced silence must not end because the file was busy.
            Err(_) => {
                self.errors += 1;
                return;
            }
        };
        match word.trim() {
            "auto" => self.supervisor.force(None),
            "primary" => self.supervisor.force(Some(Source::Primary)),
            "backup" => self.supervisor.force(Some(Source::Backup)),
            "silence" => self.supervisor.force(Some(Source::Silence)),
            _ => self.errors += 1,
        }
    }

    pub fn on_air(&self) -> Source {
        self.on_air
    }

    /// The state as JSON.
    pub fn status(&self) -> String {
        let inputs: Vec<String> = ["primary", "backup"]
            .iter()
            .enumerate()
            .filter(|(index, _)| self.specs()[*index].is_some())
            .map(|(index, name)| {
                let c = self.counters[index];
                let (s, mut paths) = self.numbering(index);
                // Only with a filter, so the status without one stays as it was.
                let filters = [&self.settings.from[index], &self.settings.path2_from[index]];
                if filters.iter().any(|f| f.is_set()) {
                    let refused: u64 = filters.iter().map(|f| f.refused).sum();
                    paths.push_str(&format!(",\"refused\":{refused}"));
                }
                let silent = self.heard_ms[index].map_or("null".to_string(), |at| {
                    self.now_ms.saturating_sub(at).to_string()
                });
                paths.push_str(&format!(",\"silent_ms\":{silent}"));
                match &self.inputs[index] {
                    Some(input) => {
                        if let Some(connected) = input.connected() {
                            paths.push_str(&format!(",\"connected\":{connected}"));
                        }
                    }
                    // A second path that is open carries the source.
                    None if self.dual[index].as_ref().is_some_and(|d| d.second.is_some()) => {}
                    None => paths.push_str(",\"open\":false"),
                }
                format!(
                    "{{\"input\":\"{name}\",\"health\":\"{:?}\",\"good\":{},\"damaged\":{},\"blank\":{},\"lost\":{},\"duplicated\":{},\"reordered\":{},\"restarts\":{}{paths}}}",
                    self.health[index], c.good, c.damaged, c.blank, s.lost, s.duplicated, s.reordered, s.restarts
                )
            })
            .collect();
        let alarms = (0..2)
            .filter(|&i| {
                self.specs()[i].is_some()
                    && (self.health[i] == Health::Faulty || self.inputs[i].is_none())
            })
            .count()
            + (0..2).filter(|&i| self.second_waits(i)).count()
            + usize::from(self.on_air == Source::Silence);
        // Only with a filter, so the status without one stays as it was.
        let output_refused = self
            .fanout
            .as_ref()
            .filter(|f| f.from.is_set())
            .map_or(String::new(), |f| {
                format!(",\"tcp_refused\":{}", f.from.refused)
            });
        format!(
            "{{\"service\":\"synwave-broadcastd\",\"on_air\":\"{:?}\",\"alarms\":{alarms},\"changes\":{},\"packets_sent\":{},\"output_errors\":{},\"tcp_clients\":{}{output_refused},\"inputs\":[{}]}}\n",
            self.on_air,
            self.supervisor.changes(),
            self.sent,
            self.errors,
            self.fanout.as_ref().map_or(0, Fanout::clients),
            inputs.join(",")
        )
    }

    // The numbers of one source, and the JSON of its paths when it has two.
    fn numbering(&self, index: usize) -> (Stats, String) {
        let Some(dual) = &self.dual[index] else {
            return (self.single[index].stats(), String::new());
        };
        let paths: Vec<String> = (0..2)
            .map(|path| {
                let s = dual.alone[path].stats();
                // Only while it is not open, so the status of open paths stays as it was.
                let open = [self.inputs[index].is_some(), dual.second.is_some()][path];
                let closed = if open { "" } else { ",\"open\":false" };
                format!(
                    "{{\"packets\":{},\"damaged\":{},\"lost\":{}{closed}}}",
                    s.received, dual.damaged[path], s.lost
                )
            })
            .collect();
        (
            dual.merge.stats(),
            format!(",\"paths\":[{}]", paths.join(",")),
        )
    }

    /// Writes the status file in one step, so a reader never sees half of it.
    pub fn write_status(&self) -> std::io::Result<()> {
        let Some(path) = &self.settings.status_file else {
            return Ok(());
        };
        let mut temporary = path.clone().into_os_string();
        temporary.push(".tmp");
        std::fs::write(&temporary, self.status())?;
        std::fs::rename(&temporary, path)
    }
}

// A socket that sends to one address.
fn sender(target: SocketAddr) -> Result<UdpSocket, String> {
    let any = if target.is_ipv4() {
        "0.0.0.0:0"
    } else {
        "[::]:0"
    };
    let socket = UdpSocket::bind(any).map_err(|e| e.to_string())?;
    socket.connect(target).map_err(|e| e.to_string())?;
    socket.set_nonblocking(true).map_err(|e| e.to_string())?;
    Ok(socket)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::af::test_packet;

    fn directory(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("synwave_broadcast_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn save(path: &Path, value: u8) {
        let mut data = Vec::new();
        for i in 0..5 {
            data.extend(test_packet(i, &[value; 24]));
        }
        std::fs::write(path, data).unwrap();
    }

    #[test]
    fn settings_are_read_and_checked() {
        let base = Path::new("base");
        let example = include_str!("../docs/examples/broadcastd.conf");
        let settings = Settings::parse(example, base).unwrap();
        assert!(settings.output_udp.is_none() && settings.output_tcp_listen.is_none());
        for bad in [
            "",
            "primary = tcp:host:1",
            "primary = file:",
            "primary = udp:127.0.0.1:1\nprimary = udp:127.0.0.1:2",
            "primary = udp:127.0.0.1:1\nfile_max_mb = 0",
            "primary = udp:127.0.0.1:1\nwhat = 1",
            "no equals sign",
        ] {
            assert!(Settings::parse(bad, base).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_blank_primary_gives_way_to_the_backup_and_the_output_is_numbered_in_order() {
        let dir = directory("files");
        save(&dir.join("good.edi"), 7);
        save(&dir.join("blank.edi"), 0);
        save(&dir.join("emergency.edi"), 3);
        std::fs::write(
            dir.join("rules"),
            "fail_after_ms = 100\nrecover_after_ms = 100\n",
        )
        .unwrap();
        let text = "primary = file:good.edi\nbackup = file:good.edi\nemergency_file = emergency.edi\nrules_file = rules\n\
                    output_file = out.edi\nstatus_file = status.json\ncontrol_file = control\n";
        let mut service = Service::open(Settings::parse(text, &dir).unwrap()).unwrap();
        for step in 0..50u64 {
            service.tick(step * 24);
        }
        assert_eq!(service.on_air(), Source::Primary);
        // the primary goes blank
        service.inputs[0] = Some(Input::open(&InputSpec::File(dir.join("blank.edi"))).unwrap());
        for step in 50..100u64 {
            service.tick(step * 24);
        }
        assert_eq!(service.on_air(), Source::Backup);
        std::fs::write(dir.join("control"), "silence\n").unwrap();
        for step in 100..150u64 {
            service.tick(step * 24);
        }
        assert_eq!(service.on_air(), Source::Silence);
        service.write_status().unwrap();
        let status = std::fs::read_to_string(dir.join("status.json")).unwrap();
        assert!(
            status.contains("\"on_air\":\"Silence\"") && status.contains("\"alarms\":2"),
            "{status}"
        );
        let out = read_packets(&dir.join("out.edi")).unwrap();
        assert!(out.len() > 100);
        for (i, packet) in out.iter().enumerate() {
            assert!(af::is_sound(packet));
            assert_eq!(u16::from_be_bytes([packet[6], packet[7]]), i as u16);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn sources_over_the_loopback_address_reach_a_tcp_client() {
        use std::io::{Read, Write};
        let dir = directory("net");
        std::fs::write(dir.join("rules"), "recover_after_ms = 0\n").unwrap();
        let text = "primary = tcp:127.0.0.1:39471\nbackup = udp:127.0.0.1:39472\nrules_file = rules\noutput_tcp_listen = 127.0.0.1:39473\n";
        let mut service = Service::open(Settings::parse(text, &dir).unwrap()).unwrap();
        let mut source = std::net::TcpStream::connect("127.0.0.1:39471").unwrap();
        let mut listener = std::net::TcpStream::connect("127.0.0.1:39473").unwrap();
        listener
            .set_read_timeout(Some(std::time::Duration::from_millis(200)))
            .unwrap();
        for i in 0..10u16 {
            source.write_all(&test_packet(i, &[1; 24])).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(5));
            service.tick(u64::from(i) * 24);
        }
        assert_eq!(service.on_air(), Source::Primary);
        let mut received = vec![0u8; 4096];
        let size = listener.read(&mut received).unwrap();
        assert!(size > 40 && received.starts_with(b"AF"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_source_on_two_paths_is_joined_and_sent_to_two_addresses() {
        let dir = directory("paths");
        std::fs::write(dir.join("rules"), "recover_after_ms = 0\n").unwrap();
        let receivers = [(); 2].map(|_| {
            let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_millis(500)))
                .unwrap();
            socket
        });
        let text = format!(
            "primary = udp:127.0.0.1:39474\nprimary_path2 = udp:127.0.0.1:39475\nrules_file = rules\noutput_udp = {}\noutput_udp2 = {}\n",
            receivers[0].local_addr().unwrap(),
            receivers[1].local_addr().unwrap()
        );
        let mut service = Service::open(Settings::parse(&text, &dir).unwrap()).unwrap();
        let source = UdpSocket::bind("127.0.0.1:0").unwrap();
        for i in 0..12u16 {
            let packet = test_packet(i, &[1; 24]);
            // each path loses other packets
            if i == 0 || i % 3 != 0 {
                source.send_to(&packet, "127.0.0.1:39474").unwrap();
            }
            if i == 0 || i % 3 != 1 {
                source.send_to(&packet, "127.0.0.1:39475").unwrap();
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        service.tick(0);
        assert_eq!(service.on_air(), Source::Primary);
        let status = service.status();
        assert!(
            status.contains("\"good\":12") && status.contains("\"lost\":0"),
            "{status}"
        );
        assert!(status.contains("\"paths\":[{"), "{status}");
        for receiver in &receivers {
            let mut buffer = [0u8; 2048];
            for i in 0..12u16 {
                let size = receiver.recv(&mut buffer).unwrap();
                assert!(af::is_sound(&buffer[..size]));
                assert_eq!(u16::from_be_bytes([buffer[6], buffer[7]]), i);
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    // A simulated EDI source that sends to a group over the loopback interface.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_source_sent_to_a_multicast_group_is_received() {
        let dir = directory("group");
        std::fs::write(dir.join("rules"), "recover_after_ms = 0\n").unwrap();
        let text = "primary = udp:239.192.71.9:39476\nmulticast_interface = 127.0.0.1\nrules_file = rules\n";
        let mut service = Service::open(Settings::parse(text, &dir).unwrap()).unwrap();
        let source = UdpSocket::bind("127.0.0.1:0").unwrap();
        for i in 0..5u16 {
            source
                .send_to(&test_packet(i, &[1; 24]), "239.192.71.9:39476")
                .unwrap();
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        service.tick(0);
        let status = service.status();
        assert!(status.contains("\"good\":5"), "{status}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_source_filter_is_off_unless_set_and_is_checked() {
        let base = Path::new("base");
        let off = Settings::parse("primary = udp:127.0.0.1:1", base).unwrap();
        assert!(off.from.iter().chain(&off.path2_from).all(|f| !f.is_set()));
        let on = "primary = udp:127.0.0.1:1\nbackup = tcp:127.0.0.1:2\nprimary_from = 192.0.2.1, ::1\nbackup_from = 192.0.2.2";
        assert!(Settings::parse(on, base).unwrap().from[0].is_set());
        for bad in [
            "primary = udp:127.0.0.1:1\nprimary_from =",
            "primary = udp:127.0.0.1:1\nprimary_from = host",
            "primary = udp:127.0.0.1:1\nprimary_from = 192.0.2.1,",
            "primary = udp:127.0.0.1:1\nprimary_from = 192.0.2.0/24",
            "primary = udp:127.0.0.1:1\nprimary_from = ::1,::1,::1,::1,::1,::1,::1,::1,::1",
            "primary = file:a\nprimary_from = 192.0.2.1",
            "primary = udp:127.0.0.1:1\nbackup_from = 192.0.2.1",
            "primary = udp:127.0.0.1:1\nprimary_path2_from = 192.0.2.1",
        ] {
            assert!(Settings::parse(bad, base).is_err(), "{bad}");
        }
    }

    // Simulated sources over the loopback address: the primary admits it, the backup only another address.
    #[test]
    fn only_the_named_addresses_reach_a_udp_and_a_tcp_input() {
        use std::io::Write;
        let dir = directory("filter");
        std::fs::write(dir.join("rules"), "recover_after_ms = 0\n").unwrap();
        for (kind, primary, backup) in [("udp", 39477, 39478), ("tcp", 39479, 39480)] {
            let text = format!(
                "primary = {kind}:127.0.0.1:{primary}\nbackup = {kind}:127.0.0.1:{backup}\n\
                 primary_from = 127.0.0.1\nbackup_from = 192.0.2.1\nrules_file = rules\n"
            );
            let mut service = Service::open(Settings::parse(&text, &dir).unwrap()).unwrap();
            let source = UdpSocket::bind("127.0.0.1:0").unwrap();
            let mut connections = Vec::new();
            for port in [primary, backup] {
                let to = format!("127.0.0.1:{port}");
                if kind == "udp" {
                    for i in 0..5u16 {
                        source.send_to(&test_packet(i, &[1; 24]), &to).unwrap();
                    }
                } else {
                    let mut stream = std::net::TcpStream::connect(&to).unwrap();
                    for i in 0..5u16 {
                        stream.write_all(&test_packet(i, &[1; 24])).unwrap();
                    }
                    connections.push(stream);
                }
            }
            for step in 0..20u64 {
                std::thread::sleep(std::time::Duration::from_millis(5));
                service.tick(step * 24);
            }
            let status = service.status();
            let refused = if kind == "udp" { 5 } else { 1 };
            assert!(
                status.contains("\"good\":5") && status.contains("\"refused\":0"),
                "{kind} {status}"
            );
            assert!(
                status.contains("\"good\":0") && status.contains(&format!("\"refused\":{refused}")),
                "{kind} {status}"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_forced_choice_stays_while_the_control_file_cannot_be_read() {
        let dir = directory("control");
        save(&dir.join("good.edi"), 7);
        std::fs::write(dir.join("rules"), "recover_after_ms = 0\n").unwrap();
        std::fs::write(dir.join("control"), "silence\n").unwrap();
        let text = "primary = file:good.edi\nrules_file = rules\ncontrol_file = control\n";
        let mut service = Service::open(Settings::parse(text, &dir).unwrap()).unwrap();
        service.tick(0);
        // Bytes that are not text cannot be read as a word.
        std::fs::write(dir.join("control"), [0xFFu8, 0xFE]).unwrap();
        service.tick(2000);
        assert_eq!(service.on_air(), Source::Silence);
        std::fs::remove_file(dir.join("control")).unwrap();
        service.tick(4000);
        assert_eq!(service.on_air(), Source::Primary);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_status_says_how_long_a_source_has_been_silent_and_whether_it_is_connected() {
        let dir = directory("silent");
        save(&dir.join("good.edi"), 3);
        let text = "primary = file:good.edi\nbackup = tcp:127.0.0.1:0";
        let mut service = Service::open(Settings::parse(text, &dir).unwrap()).unwrap();
        assert!(service.status().contains("\"silent_ms\":null"));
        service.tick(1000);
        service.tick(1000);
        let status = service.status();
        assert!(status.contains("\"silent_ms\":0"), "{status}");
        assert!(status.contains("\"connected\":false"), "{status}");
        assert_eq!(status.matches("\"connected\"").count(), 1, "{status}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_source_that_cannot_be_opened_is_tried_again_only_when_asked_to() {
        let dir = directory("retry");
        let holder = UdpSocket::bind("127.0.0.1:0").unwrap();
        let address = holder.local_addr().unwrap();
        let plain = format!("primary = udp:{address}");
        assert!(Service::open(Settings::parse(&plain, &dir).unwrap()).is_err());
        let text = format!("{plain}\ninput_retry = on");
        let mut service = Service::open(Settings::parse(&text, &dir).unwrap()).unwrap();
        service.tick(0);
        assert!(service.status().contains("\"open\":false"));
        drop(holder);
        service.tick(4999);
        assert!(service.status().contains("\"open\":false"));
        service.tick(5000);
        let status = service.status();
        assert!(!status.contains("\"open\""), "{status}");
        assert!(Settings::parse("primary = udp:127.0.0.1:1\ninput_retry = yes", &dir).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_second_path_that_cannot_be_opened_is_tried_again_only_when_asked_to() {
        let dir = directory("retry2");
        std::fs::write(dir.join("rules"), "recover_after_ms = 0\n").unwrap();
        let port = |socket: &UdpSocket| socket.local_addr().unwrap().port();
        // The first path is taken in one round and the second one in the other.
        for held_first in [false, true] {
            let holder = UdpSocket::bind("127.0.0.1:0").unwrap();
            let spare = UdpSocket::bind("127.0.0.1:0").unwrap();
            let (taken, free) = (port(&holder), port(&spare));
            drop(spare);
            let (first, second) = if held_first {
                (taken, free)
            } else {
                (free, taken)
            };
            let plain = format!(
                "primary = udp:127.0.0.1:{first}\nprimary_path2 = udp:127.0.0.1:{second}\nrules_file = rules"
            );
            assert!(Service::open(Settings::parse(&plain, &dir).unwrap()).is_err());
            let text = format!("{plain}\ninput_retry = on");
            let mut service = Service::open(Settings::parse(&text, &dir).unwrap()).unwrap();
            // The path that is open carries the source meanwhile.
            let source = UdpSocket::bind("127.0.0.1:0").unwrap();
            source
                .send_to(&test_packet(0, &[1; 24]), ("127.0.0.1", free))
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(50));
            service.tick(0);
            let status = service.status();
            assert_eq!(service.on_air(), Source::Primary, "{status}");
            assert!(
                status.contains("\"alarms\":1") && status.matches("\"open\":false").count() == 1,
                "{status}"
            );
            drop(holder);
            service.tick(4999);
            assert!(service.status().contains("\"open\":false"));
            service.tick(5000);
            let status = service.status();
            assert!(!status.contains("\"open\""), "{status}");
            source
                .send_to(&test_packet(1, &[1; 24]), ("127.0.0.1", taken))
                .unwrap();
            std::thread::sleep(std::time::Duration::from_millis(50));
            service.tick(5001);
            assert!(
                service.status().contains("\"good\":2"),
                "{}",
                service.status()
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_tcp_output_can_be_limited_to_named_readers() {
        let dir = directory("readers");
        save(&dir.join("good.edi"), 3);
        assert!(
            Settings::parse("primary = file:good.edi\noutput_tcp_from = 127.0.0.1", &dir).is_err()
        );
        for (from, clients) in [("192.0.2.1", 0), ("127.0.0.1", 1)] {
            let port = std::net::TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port();
            let text = format!(
                "primary = file:good.edi\noutput_tcp_listen = 127.0.0.1:{port}\noutput_tcp_from = {from}"
            );
            let mut service = Service::open(Settings::parse(&text, &dir).unwrap()).unwrap();
            let _reader = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(50));
            service.tick(0);
            let status = service.status();
            assert!(
                status.contains(&format!(
                    "\"tcp_clients\":{clients},\"tcp_refused\":{}",
                    1 - clients
                )),
                "{status}"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_emergency_file_without_a_sound_packet_is_refused_at_the_start() {
        let dir = directory("emergency");
        save(&dir.join("good.edi"), 7);
        let mut damaged = test_packet(0, &[1; 24]);
        damaged[20] ^= 1;
        std::fs::write(dir.join("damaged.edi"), damaged).unwrap();
        let text = "primary = file:good.edi\nemergency_file = damaged.edi\n";
        assert!(Service::open(Settings::parse(text, &dir).unwrap()).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_second_path_needs_two_network_sources() {
        let base = Path::new("base");
        for bad in [
            "primary = file:a\nprimary_path2 = udp:127.0.0.1:1",
            "primary = udp:127.0.0.1:1\nprimary_path2 = file:a",
            "primary = udp:127.0.0.1:1\nbackup_path2 = udp:127.0.0.1:2",
            "primary = udp:127.0.0.1:1\nredundancy_window = 65",
            "primary = udp:127.0.0.1:1\noutput_udp2 = 127.0.0.1:2",
        ] {
            assert!(Settings::parse(bad, base).is_err(), "{bad}");
        }
    }
}
