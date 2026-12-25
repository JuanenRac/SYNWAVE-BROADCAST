// =============================================================================
// SYNWAVE - src/uecp.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! The input of UECP (SPB 490), the protocol studio automation uses to change the RDS data. A frame starts with 0xFE and
//! ends with 0xFF, with the bytes 0xFD to 0xFF inside sent as two. Only RDS fields are written: nothing here can touch a
//! frequency, a level or the transmitter. A frame carries a site address (10 bits) and an encoder address (6 bits); the
//! receiver can be told which ones are its own, and 0 in a frame means all of them. The protocol has no authentication: the service takes it only from named
//! addresses. Tried against frames written after the specification, not against an automation system.

use crate::af::crc16;
use crate::rds::Data;

const START: u8 = 0xFE;
const STOP: u8 = 0xFF;
const ESCAPE: u8 = 0xFD;
/// Address, sequence, length, 255 bytes of message and the check word.
const LONGEST: usize = 2 + 1 + 1 + 255 + 2;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counters {
    /// Frames taken.
    pub accepted: u64,
    /// Frames refused: bad framing, length, check word, value or an element not known.
    pub rejected: u64,
    /// Elements for another data set or programme service, or known and not applied (alternative frequencies).
    pub ignored: u64,
    /// Sound frames for another site or encoder; none of their elements is applied.
    pub other_address: u64,
}

/// Highest site address (10 bits) and encoder address (6 bits).
pub const SITE_MAX: u16 = 1023;
pub const ENCODER_MAX: u16 = 63;

/// The addresses a receiver answers to. An empty list takes every address, as when nothing is set.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Addresses {
    pub sites: Vec<u16>,
    pub encoders: Vec<u16>,
}

impl Addresses {
    /// Reads up to eight numbers from 1 to `most`, separated by commas or spaces.
    pub fn list(value: &str, most: u16) -> Option<Vec<u16>> {
        let mut out = Vec::new();
        for part in value
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|p| !p.is_empty())
        {
            let digits = part.bytes().all(|b| b.is_ascii_digit());
            let number = part.parse().ok().filter(|n| (1..=most).contains(n))?;
            if !digits || out.len() == 8 || out.contains(&number) {
                return None;
            }
            out.push(number);
        }
        (!out.is_empty()).then_some(out)
    }

    /// Whether a frame of this address is for the receiver; 0 means all sites or all encoders.
    pub fn admits(&self, address: u16) -> bool {
        let mine =
            |list: &[u16], value: u16| list.is_empty() || value == 0 || list.contains(&value);
        mine(&self.sites, address >> 6) && mine(&self.encoders, address & ENCODER_MAX)
    }
}

/// Cuts a stream into frames and applies them.
#[derive(Debug, Default, Clone)]
pub struct Receiver {
    frame: Vec<u8>,
    inside: bool,
    escaped: bool,
    pub accept: Addresses,
    pub counters: Counters,
}

impl Receiver {
    /// A receiver that answers to these addresses only.
    pub fn answering_to(accept: Addresses) -> Receiver {
        Receiver {
            accept,
            ..Receiver::default()
        }
    }

    /// Takes bytes as they arrive. A frame is applied whole or not at all.
    pub fn push(&mut self, bytes: &[u8], data: &mut Data) {
        for &byte in bytes {
            match byte {
                START => {
                    if self.inside {
                        self.counters.rejected += 1;
                    }
                    self.reset();
                    self.inside = true;
                }
                _ if !self.inside => {}
                STOP => {
                    if self.escaped || !self.finish(data) {
                        self.counters.rejected += 1;
                    }
                    self.reset();
                }
                ESCAPE if !self.escaped => self.escaped = true,
                _ => {
                    let value = if self.escaped {
                        (byte <= 2).then(|| ESCAPE + byte)
                    } else {
                        Some(byte)
                    };
                    self.escaped = false;
                    match value {
                        Some(value) if self.frame.len() < LONGEST => self.frame.push(value),
                        _ => {
                            self.counters.rejected += 1;
                            self.reset();
                        }
                    }
                }
            }
        }
    }

    /// Forgets a half frame, as when a connection is replaced.
    pub fn reset(&mut self) {
        self.frame.clear();
        self.inside = false;
        self.escaped = false;
    }

    fn finish(&mut self, data: &mut Data) -> bool {
        let frame = &self.frame;
        if frame.len() < 6 || frame.len() != 6 + usize::from(frame[3]) {
            return false;
        }
        let end = frame.len() - 2;
        if crc16(&frame[..end]).to_be_bytes() != frame[end..] {
            return false;
        }
        if !self.accept.admits(u16::from_be_bytes([frame[0], frame[1]])) {
            self.counters.other_address += 1;
            return true;
        }
        let mut next = data.clone();
        let mut ignored = 0;
        if apply(&frame[4..end], &mut next, &mut ignored).is_none() {
            return false;
        }
        *data = next;
        self.counters.ignored += ignored;
        self.counters.accepted += 1;
        true
    }
}

// The message elements one after another; None when one is not known or is cut.
fn apply(mut message: &[u8], data: &mut Data, ignored: &mut u64) -> Option<()> {
    while let Some((&code, rest)) = message.split_first() {
        // Element code, data set number, programme service number.
        let (&[set, service], mut rest) = rest.split_first_chunk::<2>()?;
        let length = match code {
            0x01 => 2,
            0x02 | 0x3E => 8,
            0x03 | 0x04 | 0x05 | 0x07 => 1,
            // Radio text and alternative frequencies say their own length.
            0x0A | 0x13 => {
                let (&length, after) = rest.split_first()?;
                rest = after;
                usize::from(length)
            }
            _ => return None,
        };
        let value = rest.get(..length)?;
        message = &rest[length..];
        // Only the current data set and the main programme service.
        if set != 0 || service != 0 || code == 0x13 {
            *ignored += 1;
            continue;
        }
        match code {
            0x01 => data.pi = Some(u16::from_be_bytes([value[0], value[1]])),
            0x02 => data.ps.copy_from_slice(value),
            0x3E => data.ptyn.copy_from_slice(value),
            0x03 => {
                data.tp = value[0] & 2 != 0;
                data.ta = value[0] & 1 != 0;
            }
            0x04 => data.di = value[0] & 15,
            0x05 => data.music = value[0] & 1 != 0,
            0x07 => data.pty = (value[0] <= 31).then_some(value[0])?,
            _ => {
                // Radio text: a control byte and up to 64 characters; no bytes at all clear it.
                let (control, text) = match value.split_first() {
                    Some((&control, text)) => (control, text),
                    None => (0, &[][..]),
                };
                if text.len() > 64 {
                    return None;
                }
                data.rt_flag ^= control & 1 != 0 || text.is_empty();
                let end = text.iter().position(|&c| c == 0x0D).unwrap_or(text.len());
                data.rt = text[..end].to_vec();
            }
        }
    }
    Some(())
}

/// A frame around a message, for tests and examples.
pub fn frame(address: u16, sequence: u8, message: &[u8]) -> Vec<u8> {
    let mut body = address.to_be_bytes().to_vec();
    body.push(sequence);
    body.push(message.len().min(255) as u8);
    body.extend_from_slice(&message[..message.len().min(255)]);
    let crc = crc16(&body).to_be_bytes();
    body.extend_from_slice(&crc);
    let mut out = vec![START];
    for byte in body {
        if byte >= ESCAPE {
            out.extend_from_slice(&[ESCAPE, byte - ESCAPE]);
        } else {
            out.push(byte);
        }
    }
    out.push(STOP);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(bytes: &[u8]) -> (Data, Counters) {
        let (mut receiver, mut data) = (Receiver::default(), Data::default());
        receiver.push(bytes, &mut data);
        (data, receiver.counters)
    }

    #[test]
    fn a_frame_written_byte_by_byte_is_taken() {
        // Address 0, sequence 1, five bytes: PI 0xC201 of data set 0, service 0.
        let body = [0x00, 0x00, 0x01, 0x05, 0x01, 0x00, 0x00, 0xC2, 0x01];
        let crc = crc16(&body).to_be_bytes();
        let mut bytes = vec![0xFE];
        bytes.extend_from_slice(&body);
        bytes.extend_from_slice(&crc);
        bytes.push(0xFF);
        assert_eq!(bytes, frame(0, 1, &body[4..]));
        let (data, counters) = run(&bytes);
        assert_eq!((data.pi, counters.accepted), (Some(0xC201), 1));
    }

    #[test]
    fn several_elements_change_the_fields_and_reserved_bytes_are_sent_as_two() {
        let mut message = vec![0x01, 0, 0, 0xFF, 0xFD, 0x02, 0, 0];
        message.extend_from_slice(b"RADIO 1 ");
        message.extend_from_slice(&[0x03, 0, 0, 3, 0x05, 0, 0, 1, 0x07, 0, 0, 9]);
        message.extend_from_slice(&[0x0A, 0, 0, 6, 1]);
        message.extend_from_slice(b"Hello");
        let bytes = frame(0, 0, &message);
        assert!(bytes[1..bytes.len() - 1]
            .iter()
            .all(|&b| b != 0xFE && b != 0xFF));
        let (data, counters) = run(&bytes);
        assert_eq!(counters.accepted, 1);
        assert_eq!(data.pi, Some(0xFFFD));
        assert_eq!(&data.ps, b"RADIO 1 ");
        assert!(data.tp && data.ta && data.music && data.rt_flag);
        assert_eq!((data.pty, data.rt.as_slice()), (9, &b"Hello"[..]));
    }

    #[test]
    fn a_wrong_frame_changes_nothing_and_is_counted() {
        let good = frame(0, 0, &[0x01, 0, 0, 0x12, 0x34]);
        let mut bad_crc = good.clone();
        bad_crc[5] ^= 1;
        for bytes in [
            bad_crc,
            // an element not known, one cut short, a type out of range, a bad escape
            frame(0, 0, &[0x01, 0, 0, 0x12, 0x34, 0x55, 0, 0, 1]),
            frame(0, 0, &[0x02, 0, 0, b'A']),
            frame(0, 0, &[0x07, 0, 0, 32]),
            vec![0xFE, 0xFD, 0x07, 0xFF],
            vec![0xFE, 0x00, 0xFF],
        ] {
            let (data, counters) = run(&bytes);
            assert_eq!(data, Data::default(), "{bytes:x?}");
            assert_eq!(
                (counters.accepted, counters.rejected > 0),
                (0, true),
                "{bytes:x?}"
            );
        }
    }

    #[test]
    fn other_services_are_ignored_and_a_stream_cut_anywhere_is_joined() {
        let mut stream = b"noise".to_vec();
        stream.extend(frame(0, 0, &[0x01, 0, 7, 0x11, 0x11]));
        stream.extend(frame(0, 1, &[0x13, 0, 0, 2, 1, 2]));
        stream.extend([0xFE, 1, 2]); // cut by the next one
        stream.extend(frame(0, 2, &[0x01, 0, 0, 0x22, 0x22]));
        let (mut receiver, mut data) = (Receiver::default(), Data::default());
        for byte in stream {
            receiver.push(&[byte], &mut data);
        }
        assert_eq!(data.pi, Some(0x2222));
        let c = receiver.counters;
        assert_eq!((c.accepted, c.ignored, c.rejected), (3, 2, 1));
    }

    #[test]
    fn a_frame_for_another_site_or_encoder_is_counted_and_not_applied() {
        let addressed =
            |site: u16, encoder: u16| frame(site << 6 | encoder, 0, &[1, 0, 0, 0x12, 0x34]);
        let taken = |accept: &Addresses, bytes: &[u8]| {
            let mut receiver = Receiver {
                accept: accept.clone(),
                ..Receiver::default()
            };
            let mut data = Data::default();
            receiver.push(bytes, &mut data);
            let c = receiver.counters;
            assert_eq!((c.accepted + c.other_address, c.rejected), (1, 0));
            data.pi.is_some()
        };
        // Nothing set: every address.
        assert!(taken(&Addresses::default(), &addressed(1023, 63)));
        let mine = Addresses {
            sites: vec![10, 1023],
            encoders: vec![3],
        };
        for (site, encoder, expected) in [
            (10, 3, true),
            (1023, 3, true),
            (0, 0, true),
            (0, 3, true),
            (10, 0, true),
            (11, 3, false),
            (10, 4, false),
        ] {
            assert_eq!(
                taken(&mine, &addressed(site, encoder)),
                expected,
                "{site} {encoder}"
            );
        }
        let site_only = Addresses {
            sites: vec![10],
            encoders: Vec::new(),
        };
        assert!(taken(&site_only, &addressed(10, 63)) && !taken(&site_only, &addressed(9, 63)));
    }

    #[test]
    fn address_lists_are_checked() {
        assert_eq!(
            Addresses::list("1, 2 1023", SITE_MAX),
            Some(vec![1, 2, 1023])
        );
        for bad in ["", "0", "1024", "+1", "a", "1,1", "1 2 3 4 5 6 7 8 9"] {
            assert_eq!(Addresses::list(bad, SITE_MAX), None, "{bad}");
        }
        assert_eq!(Addresses::list("64", ENCODER_MAX), None);
    }

    #[test]
    fn an_endless_frame_is_dropped() {
        let mut bytes = vec![0xFE];
        bytes.extend(std::iter::repeat_n(1u8, 10_000));
        let (mut receiver, mut data) = (Receiver::default(), Data::default());
        receiver.push(&bytes, &mut data);
        assert_eq!(receiver.counters.rejected, 1);
        assert!(receiver.frame.len() <= LONGEST);
    }
}
