// =============================================================================
// SYNWAVE - src/transport.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! Non-blocking inputs and outputs of the service: nothing here ever waits for the other side. Addresses are numbers only.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};

use crate::af::Splitter;

/// Where the packets of one input come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputSpec {
    /// EDI in UDP datagrams (AF packets, without PFT). An IPv4 multicast address is joined as a group.
    Udp(SocketAddr),
    /// EDI over TCP; the service listens and the source connects.
    Tcp(SocketAddr),
    /// A file of AF packets, played in a loop, one packet every 24 ms.
    File(PathBuf),
}

impl InputSpec {
    pub fn parse(value: &str, directory: &Path) -> Option<InputSpec> {
        let (kind, rest) = value.split_once(':')?;
        match kind {
            "udp" => rest.parse().ok().map(InputSpec::Udp),
            "tcp" => rest.parse().ok().map(InputSpec::Tcp),
            "file" if !rest.is_empty() => Some(InputSpec::File(directory.join(rest))),
            _ => None,
        }
    }
}

/// Addresses a network input takes packets from. Empty (the default) takes them from anywhere. It is a filter and not
/// an authentication: the sender address of a UDP datagram can be forged.
#[derive(Debug, Clone, Default)]
pub struct SourceFilter {
    allowed: Vec<IpAddr>,
    /// Datagrams and connections turned away.
    pub refused: u64,
}

/// The most addresses one input may name.
const MAX_SOURCES: usize = 8;

impl SourceFilter {
    /// One to eight numeric addresses separated by commas.
    pub fn parse(value: &str) -> Option<SourceFilter> {
        let allowed = value
            .split(',')
            .map(|one| one.trim().parse::<IpAddr>().ok().map(|a| a.to_canonical()))
            .collect::<Option<Vec<_>>>()?;
        (allowed.len() <= MAX_SOURCES).then_some(SourceFilter {
            allowed,
            refused: 0,
        })
    }

    pub fn is_set(&self) -> bool {
        !self.allowed.is_empty()
    }

    pub(crate) fn admits(&mut self, from: SocketAddr) -> bool {
        let yes = !self.is_set() || self.allowed.contains(&from.ip().to_canonical());
        if !yes {
            self.refused += 1;
        }
        yes
    }
}

pub enum Input {
    Udp(UdpSocket),
    Tcp {
        listener: TcpListener,
        client: Option<TcpStream>,
        splitter: Splitter,
    },
    File {
        packets: Vec<Vec<u8>>,
        next: usize,
        due_ms: Option<u64>,
    },
}

impl Input {
    /// Whether a `tcp` source is connected now; `None` for the inputs without a connection.
    pub fn connected(&self) -> Option<bool> {
        match self {
            Input::Tcp { client, .. } => Some(client.is_some()),
            _ => None,
        }
    }

    pub fn open(spec: &InputSpec) -> Result<Input, String> {
        Input::open_on(spec, Ipv4Addr::UNSPECIFIED)
    }

    /// `interface` is the address a multicast group is joined on (unspecified: chosen by the system).
    pub fn open_on(spec: &InputSpec, interface: Ipv4Addr) -> Result<Input, String> {
        match spec {
            InputSpec::Udp(address) => {
                let socket = udp_receiver(*address, interface)?;
                socket.set_nonblocking(true).map_err(|e| e.to_string())?;
                Ok(Input::Udp(socket))
            }
            InputSpec::Tcp(address) => {
                let listener = TcpListener::bind(address).map_err(|e| format!("{address}: {e}"))?;
                listener.set_nonblocking(true).map_err(|e| e.to_string())?;
                Ok(Input::Tcp {
                    listener,
                    client: None,
                    splitter: Splitter::default(),
                })
            }
            InputSpec::File(path) => Ok(Input::File {
                packets: read_packets(path)?,
                next: 0,
                due_ms: None,
            }),
        }
    }

    /// The packets that have arrived by `now_ms`, at most a few hundred in one call.
    pub fn poll(&mut self, now_ms: u64, out: &mut Vec<Vec<u8>>) {
        self.poll_from(now_ms, &mut SourceFilter::default(), out);
    }

    /// The same, taking from the network only what comes from an address `filter` admits.
    pub fn poll_from(&mut self, now_ms: u64, filter: &mut SourceFilter, out: &mut Vec<Vec<u8>>) {
        match self {
            Input::Udp(socket) => {
                let mut buffer = vec![0u8; 65_536];
                for _ in 0..256 {
                    match socket.recv_from(&mut buffer) {
                        Ok((size, from)) => {
                            if filter.admits(from) {
                                out.push(buffer[..size].to_vec());
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
            Input::Tcp {
                listener,
                client,
                splitter,
            } => {
                // a new connection replaces the old one, which may be half open; one the filter refuses is closed
                // and leaves the old one as it is
                for _ in 0..16 {
                    let Ok((stream, from)) = listener.accept() else {
                        break;
                    };
                    if filter.admits(from) && stream.set_nonblocking(true).is_ok() {
                        *client = Some(stream);
                        splitter.reset();
                        break;
                    }
                }
                let mut buffer = [0u8; 4096];
                for _ in 0..16 {
                    let Some(stream) = client else { break };
                    match stream.read(&mut buffer) {
                        Ok(0) => *client = None,
                        Ok(size) => splitter.push(&buffer[..size], out),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(_) => *client = None,
                    }
                }
            }
            Input::File {
                packets,
                next,
                due_ms,
            } => {
                let mut due = due_ms.unwrap_or(now_ms);
                if now_ms.saturating_sub(due) > 1000 {
                    due = now_ms; // after a long pause go on from now, without a burst
                }
                while due <= now_ms {
                    out.push(packets[*next].clone());
                    *next = (*next + 1) % packets.len();
                    due += 24;
                }
                *due_ms = Some(due);
            }
        }
    }
}

fn udp_receiver(address: SocketAddr, interface: Ipv4Addr) -> Result<UdpSocket, String> {
    let failed = |e: std::io::Error| format!("{address}: {e}");
    let group = match address.ip() {
        IpAddr::V4(ip) if ip.is_multicast() => ip,
        _ => return UdpSocket::bind(address).map_err(failed),
    };
    // Windows does not bind to a group address.
    let local = if cfg!(windows) {
        SocketAddr::from((Ipv4Addr::UNSPECIFIED, address.port()))
    } else {
        address
    };
    let socket = UdpSocket::bind(local).map_err(failed)?;
    socket
        .join_multicast_v4(&group, &interface)
        .map_err(failed)?;
    Ok(socket)
}

/// The AF packets of a file; an error when it holds none.
pub fn read_packets(path: &Path) -> Result<Vec<Vec<u8>>, String> {
    let data = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut packets = Vec::new();
    Splitter::default().push(&data, &mut packets);
    if packets.is_empty() {
        return Err(format!("{}: no EDI packet in it", path.display()));
    }
    Ok(packets)
}

/// An output file that never grows past its limit: it is then renamed to `*.1` and started again.
pub struct RollingFile {
    path: PathBuf,
    file: Option<File>,
    limit: u64,
    written: u64,
}

impl RollingFile {
    pub fn create(path: PathBuf, limit: u64) -> Result<Self, String> {
        let file = File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(RollingFile {
            path,
            file: Some(file),
            limit,
            written: 0,
        })
    }

    /// False when the bytes could not be written; the file is opened again for the next ones.
    pub fn write(&mut self, data: &[u8]) -> bool {
        if self.written != 0 && self.written + data.len() as u64 > self.limit {
            let mut old = self.path.clone().into_os_string();
            old.push(".1");
            self.file = None;
            let _ = std::fs::rename(&self.path, old);
            self.written = 0;
        }
        if self.file.is_none() {
            self.file = File::create(&self.path).ok();
        }
        let ok = self
            .file
            .as_mut()
            .is_some_and(|f| f.write_all(data).is_ok());
        if ok {
            self.written += data.len() as u64;
        } else {
            self.file = None;
        }
        ok
    }
}

const MAX_CLIENTS: usize = 8;
const MAX_PENDING: usize = 1 << 20;

/// Hands the same bytes to every program connected to it; one that does not read in time is disconnected.
pub struct Fanout {
    listener: TcpListener,
    clients: Vec<(TcpStream, VecDeque<u8>)>,
    pub dropped: u64,
    /// Addresses a program may connect from; unset: from anywhere.
    pub from: SourceFilter,
}

impl Fanout {
    pub fn open(address: SocketAddr) -> Result<Self, String> {
        let listener = TcpListener::bind(address).map_err(|e| format!("{address}: {e}"))?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        Ok(Fanout {
            listener,
            clients: Vec::new(),
            dropped: 0,
            from: SourceFilter::default(),
        })
    }

    pub fn clients(&self) -> usize {
        self.clients.len()
    }

    pub fn accept(&mut self) {
        while let Ok((stream, from)) = self.listener.accept() {
            if self.from.admits(from)
                && self.clients.len() < MAX_CLIENTS
                && stream.set_nonblocking(true).is_ok()
            {
                self.clients.push((stream, VecDeque::new()));
            }
        }
    }

    pub fn send(&mut self, data: &[u8]) {
        self.accept();
        let dropped = &mut self.dropped;
        self.clients.retain_mut(|(stream, pending)| {
            let mut alive = pending.len() + data.len() <= MAX_PENDING;
            if alive {
                pending.extend(data);
                while !pending.is_empty() {
                    match stream.write(pending.as_slices().0) {
                        Ok(0) => {
                            alive = false;
                            break;
                        }
                        Ok(sent) => {
                            pending.drain(..sent);
                        }
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(_) => {
                            alive = false;
                            break;
                        }
                    }
                }
            }
            if !alive {
                *dropped += 1;
            }
            alive
        });
    }
}
