// =============================================================================
// SYNWAVE - src/af.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! The AF layer of EDI (ETSI TS 102 821) as far as a switch needs it: cutting a stream into packets, checking their CRC,
//! telling whether their sub-channel data is all zeros, and numbering them again on the way out.

const HEADER: usize = 10;
const CRC: usize = 2;
/// The largest payload taken; a longer one is treated as damage.
pub const MAX_PAYLOAD: usize = 65_535;

/// CRC-16 of the AF layer: polynomial 0x1021, initial value 0xFFFF, result inverted.
pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    !crc
}

/// The length the header of a packet declares, when `head` starts one.
fn packet_length(head: &[u8]) -> Option<usize> {
    if head.len() < HEADER || &head[..2] != b"AF" {
        return None;
    }
    let payload = u32::from_be_bytes([head[2], head[3], head[4], head[5]]) as usize;
    (payload <= MAX_PAYLOAD).then_some(HEADER + payload + CRC)
}

/// True when `packet` is exactly one AF packet whose CRC is right. A packet without a CRC is not accepted.
pub fn is_sound(packet: &[u8]) -> bool {
    packet_length(packet) == Some(packet.len())
        && packet[8] & 0x80 != 0
        && crc16(&packet[..packet.len() - CRC]).to_be_bytes() == packet[packet.len() - CRC..]
}

/// True when the packet carries at least one sub-channel item and all of their data bytes are zero. This looks at the
/// coded bytes, not at the sound: a source that codes silence is not seen here.
pub fn is_blank(packet: &[u8]) -> bool {
    let Some(end) = packet.len().checked_sub(CRC) else {
        return false;
    };
    let mut at = HEADER;
    let mut streams = 0;
    while at + 8 <= end {
        let name = &packet[at..at + 4];
        let bits = u32::from_be_bytes([
            packet[at + 4],
            packet[at + 5],
            packet[at + 6],
            packet[at + 7],
        ]);
        let length = bits as usize / 8;
        let Some(value) = packet.get(at + 8..(at + 8 + length).min(end)) else {
            return false;
        };
        if &name[..3] == b"est" && value.len() > 3 {
            if value[3..].iter().any(|&b| b != 0) {
                return false;
            }
            streams += 1;
        }
        at += 8 + length;
    }
    streams > 0
}

/// Gives a sound packet the sequence number `sequence` and a CRC to match.
pub fn renumber(packet: &mut [u8], sequence: u16) {
    let end = packet.len() - CRC;
    packet[6..8].copy_from_slice(&sequence.to_be_bytes());
    let crc = crc16(&packet[..end]).to_be_bytes();
    packet[end..].copy_from_slice(&crc);
}

/// Cuts a stream of bytes into packets by their header; after damage it looks for the next one.
#[derive(Default)]
pub struct Splitter {
    buffer: Vec<u8>,
}

impl Splitter {
    pub fn push(&mut self, data: &[u8], packets: &mut Vec<Vec<u8>>) {
        self.buffer.extend_from_slice(data);
        let mut at = 0;
        while self.buffer.len() - at >= HEADER {
            match packet_length(&self.buffer[at..]) {
                None => at += 1,
                Some(size) if self.buffer.len() - at < size => break,
                Some(size) => {
                    packets.push(self.buffer[at..at + size].to_vec());
                    at += size;
                }
            }
        }
        self.buffer.drain(..at);
    }

    pub fn reset(&mut self) {
        self.buffer.clear();
    }
}

/// A packet with one sub-channel item holding `data`, for tests and examples.
#[cfg(test)]
pub fn test_packet(sequence: u16, data: &[u8]) -> Vec<u8> {
    let mut payload = b"*ptr\x00\x00\x00\x40DETI\x00\x00\x00\x00est\x01".to_vec();
    payload.extend_from_slice(&(((data.len() + 3) * 8) as u32).to_be_bytes());
    payload.extend_from_slice(&[4, 0, 0]);
    payload.extend_from_slice(data);
    let mut packet = b"AF".to_vec();
    packet.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    packet.extend_from_slice(&[0, 0, 0x90, b'T']);
    packet.extend_from_slice(&payload);
    packet.extend_from_slice(&[0, 0]);
    renumber(&mut packet, sequence);
    packet
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crc_has_its_check_value() {
        assert_eq!(crc16(b"123456789"), 0xD64E);
    }

    #[test]
    fn packets_are_found_in_a_damaged_stream_byte_by_byte() {
        let packet = test_packet(7, &[1, 2, 3]);
        let mut stream = b"xxAF\xff\xff".to_vec();
        stream.extend_from_slice(&packet);
        stream.extend_from_slice(&packet);
        let mut splitter = Splitter::default();
        let mut found = Vec::new();
        for byte in stream {
            splitter.push(&[byte], &mut found);
        }
        assert_eq!(found, vec![packet.clone(), packet]);
    }

    #[test]
    fn damage_blankness_and_numbering_are_seen() {
        let mut packet = test_packet(1, &[0, 0, 9]);
        assert!(is_sound(&packet));
        assert!(!is_blank(&packet));
        assert!(is_blank(&test_packet(1, &[0; 24])));
        renumber(&mut packet, 0x1234);
        assert!(is_sound(&packet));
        assert_eq!(&packet[6..8], &[0x12, 0x34]);
        packet[20] ^= 1;
        assert!(!is_sound(&packet));
        assert!(!is_sound(b"AF"));
        assert!(!is_blank(b""));
    }
}
