// =============================================================================
// SYNWAVE - tests/transport_limits.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! Inputs and outputs of the service at their limits and across cuts: temporary files and the loopback address only.

use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;

use synwave_broadcast::af::{self, Splitter, MAX_PAYLOAD};
use synwave_broadcast::link::{Arrival, Tracker};
use synwave_broadcast::transport::{read_packets, Fanout, Input, InputSpec, RollingFile};

/// A packet with a payload of zeros, a sequence number and a right CRC.
fn packet(sequence: u16, payload: usize) -> Vec<u8> {
    let mut data = b"AF".to_vec();
    data.extend_from_slice(&(payload as u32).to_be_bytes());
    data.extend_from_slice(&[0, 0, 0x90, b'T']);
    data.resize(data.len() + payload + 2, 0);
    af::renumber(&mut data, sequence);
    data
}

fn folder(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("synwave-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn loopback() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, 0))
}

/// Polls an input until it has given `count` packets, for two seconds at most.
fn gather(input: &mut Input, count: usize) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for _ in 0..400 {
        input.poll(0, &mut out);
        if out.len() >= count {
            break;
        }
        sleep(Duration::from_millis(5));
    }
    out
}

#[test]
fn only_numeric_addresses_and_named_files_are_inputs() {
    let base = Path::new("base");
    assert_eq!(
        InputSpec::parse("file:a.edi", base),
        Some(InputSpec::File(base.join("a.edi")))
    );
    assert_eq!(
        InputSpec::parse("udp:127.0.0.1:9000", base),
        Some(InputSpec::Udp("127.0.0.1:9000".parse().unwrap()))
    );
    for bad in [
        "",
        "file:",
        "udp:",
        "udp:localhost:9000",
        "udp:127.0.0.1:65536",
        "tcp:127.0.0.1",
        "http:127.0.0.1:80",
        "a.edi",
    ] {
        assert_eq!(InputSpec::parse(bad, base), None, "{bad}");
    }
}

#[test]
fn a_packet_at_the_largest_payload_is_taken_and_one_byte_more_is_damage() {
    assert!(af::is_sound(&packet(1, MAX_PAYLOAD)));
    assert!(!af::is_sound(&packet(1, MAX_PAYLOAD + 1)));
    let mut stream = packet(1, MAX_PAYLOAD + 1);
    stream.extend(packet(2, 4));
    let mut found = Vec::new();
    Splitter::default().push(&stream, &mut found);
    assert_eq!(found, vec![packet(2, 4)]);
}

#[test]
fn a_file_without_a_whole_packet_is_refused_and_a_cut_tail_is_left_out() {
    let dir = folder("files");
    let path = dir.join("input.edi");
    assert!(read_packets(&path).is_err());
    let whole = packet(1, 16);
    for cut in [0, 1, 9, whole.len() - 1] {
        std::fs::write(&path, &whole[..cut]).unwrap();
        assert!(read_packets(&path).is_err(), "{cut}");
    }
    let mut data = whole.clone();
    data.extend_from_slice(&packet(2, 16)[..12]);
    std::fs::write(&path, data).unwrap();
    assert_eq!(read_packets(&path).unwrap(), vec![whole]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_input_gives_one_packet_every_24_ms_and_no_burst_after_a_long_pause() {
    let dir = folder("pacing");
    let path = dir.join("input.edi");
    let (first, second) = (packet(1, 4), packet(2, 4));
    std::fs::write(&path, [first.clone(), second.clone()].concat()).unwrap();
    let mut input = Input::open(&InputSpec::File(path)).unwrap();
    let mut count = |now| {
        let mut out = Vec::new();
        input.poll(now, &mut out);
        out
    };
    assert_eq!(count(0), vec![first.clone()]);
    assert!(count(23).is_empty());
    assert_eq!(count(24), vec![second.clone()]);
    assert_eq!(
        count(120),
        vec![first.clone(), second.clone(), first.clone(), second]
    );
    // the next one is due at 144: 1000 ms late is still caught up, more is not
    assert_eq!(count(1144).len(), 42);
    assert_eq!(count(10_000), vec![first]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn each_datagram_is_one_packet() {
    let mut input = Input::open(&InputSpec::Udp(loopback())).unwrap();
    let Input::Udp(socket) = &input else {
        unreachable!()
    };
    let address = socket.local_addr().unwrap();
    let sender = UdpSocket::bind(loopback()).unwrap();
    sender.send_to(b"one", address).unwrap();
    sender.send_to(b"two", address).unwrap();
    assert_eq!(
        gather(&mut input, 2),
        vec![b"one".to_vec(), b"two".to_vec()]
    );
}

#[test]
fn a_new_connection_does_not_inherit_the_half_packet_of_a_cut_one() {
    let mut input = Input::open(&InputSpec::Tcp(loopback())).unwrap();
    let Input::Tcp { listener, .. } = &input else {
        unreachable!()
    };
    let address = listener.local_addr().unwrap();
    let whole = packet(7, 32);
    let mut cut = TcpStream::connect(address).unwrap();
    cut.write_all(&whole[..20]).unwrap();
    drop(cut);
    for _ in 0..20 {
        assert!(gather(&mut input, 0).is_empty());
        sleep(Duration::from_millis(5));
    }
    let mut again = TcpStream::connect(address).unwrap();
    again.write_all(&whole).unwrap();
    assert_eq!(gather(&mut input, 1), vec![whole]);
}

#[test]
fn an_output_file_rolls_over_only_past_its_limit() {
    let dir = folder("rolling");
    let path = dir.join("out.edi");
    let old = dir.join("out.edi.1");
    let mut file = RollingFile::create(path.clone(), 8).unwrap();
    assert!(file.write(b"1234"));
    assert!(file.write(b"5678"));
    assert!(!old.exists());
    assert!(file.write(b"9"));
    assert_eq!(std::fs::read(&old).unwrap(), b"12345678");
    assert_eq!(std::fs::read(&path).unwrap(), b"9");
    // one write longer than the limit is kept whole in a file of its own
    assert!(file.write(b"0123456789"));
    assert_eq!(std::fs::read(&old).unwrap(), b"9");
    assert_eq!(std::fs::read(&path).unwrap(), b"0123456789");
    assert!(RollingFile::create(dir.join("none").join("out.edi"), 8).is_err());
    drop(file);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_ninth_client_is_turned_away_and_one_that_does_not_read_is_dropped() {
    let address = TcpListener::bind(loopback()).unwrap().local_addr().unwrap();
    let mut fanout = Fanout::open(address).unwrap();
    let _clients: Vec<TcpStream> = (0..9)
        .map(|_| TcpStream::connect(address).unwrap())
        .collect();
    for _ in 0..400 {
        fanout.accept();
        if fanout.clients() == 8 {
            break;
        }
        sleep(Duration::from_millis(5));
    }
    sleep(Duration::from_millis(50));
    fanout.accept();
    assert_eq!((fanout.clients(), fanout.dropped), (8, 0));
    let block = vec![0u8; 1 << 16];
    for _ in 0..4096 {
        fanout.send(&block);
        if fanout.clients() == 0 {
            break;
        }
    }
    assert_eq!((fanout.clients(), fanout.dropped), (0, 8));
}

#[test]
fn a_number_from_before_the_first_packet_does_not_hide_a_loss() {
    let mut tracker = Tracker::default();
    tracker.observe(10, 1);
    tracker.observe(12, 2);
    assert_eq!(tracker.stats().lost, 1);
    // the slower path brings an older packet, one that was never counted as lost
    assert_eq!(tracker.observe(9, 3), Arrival::Late);
    assert_eq!(tracker.stats().lost, 1);
    assert_eq!(tracker.observe(11, 4), Arrival::Late);
    assert_eq!(tracker.stats().lost, 0);
}
