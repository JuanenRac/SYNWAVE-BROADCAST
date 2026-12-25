// =============================================================================
// SYNWAVE - src/rds.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! The RDS data stream (IEC 62106): blocks with their check words, groups 0A (name) and 2A (radio text), and the reader
//! that finds the blocks again in a stream of bits. Only the fields listed in [`Data`] are written and read.

const POLYNOMIAL: u32 = 0x5B9;
/// Offset words of blocks A, B, C, D and C'.
const OFFSETS: [u16; 5] = [0x0FC, 0x198, 0x168, 0x1B4, 0x350];
/// Blocks in a row without a right check word before the reader looks for the groups again.
const LOSE_AFTER: u32 = 12;

/// The characters 0x80 to 0x9F of the basic RDS character set; the others above 0x7E read as '?'.
const HIGH: [char; 32] = [
    'á', 'à', 'é', 'è', 'í', 'ì', 'ó', 'ò', 'ú', 'ù', 'Ñ', 'Ç', 'Ş', 'ß', '¡', 'Ĳ', 'â', 'ä', 'ê',
    'ë', 'î', 'ï', 'ô', 'ö', 'û', 'ü', 'ñ', 'ç', 'ş', 'ǧ', 'ı', 'ĳ',
];

/// Text of bytes of the RDS character set. A position never received (0) reads as a space.
pub fn text(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|&b| match b {
            0 => ' ',
            0x20..=0x7E => b as char,
            0x80..=0x9F => HIGH[usize::from(b - 0x80)],
            _ => '?',
        })
        .collect()
}

/// What an encoder sends and a receiver reads. `None` or empty: not set or not received.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Data {
    pub pi: Option<u16>,
    pub ps: [u8; 8],
    pub rt: Vec<u8>,
    /// The A/B flag of the radio text: a change tells the receiver to clear it.
    pub rt_flag: bool,
    pub pty: u8,
    pub ptyn: [u8; 8],
    pub tp: bool,
    pub ta: bool,
    /// Music (true) or speech.
    pub music: bool,
    /// Decoder identification, four bits.
    pub di: u8,
}

/// The ten check bits of an information word, before the offset word.
fn check(info: u16) -> u16 {
    let mut register = u32::from(info) << 10;
    for bit in (10..26).rev() {
        if register & (1 << bit) != 0 {
            register ^= POLYNOMIAL << (bit - 10);
        }
    }
    register as u16
}

/// The 26 bits of block `position` (0 to 3) as they are sent, first bit highest.
pub fn block(info: u16, offset: u16) -> u32 {
    (u32::from(info) << 10) | u32::from(check(info) ^ offset)
}

/// Makes the groups in turn: four of the name, then the radio text.
#[derive(Debug, Default, Clone)]
pub struct Encoder {
    step: usize,
}

impl Encoder {
    /// The four blocks of the next group.
    pub fn group(&mut self, data: &Data) -> [u32; 4] {
        // The radio text ends with a carriage return when it is shorter than 64 characters.
        let mut radio: Vec<u8> = data.rt.iter().copied().take(64).collect();
        if !radio.is_empty() && radio.len() < 64 {
            radio.push(0x0D);
        }
        let segments = radio.len().div_ceil(4);
        let step = self.step % (4 + segments);
        self.step = step + 1;
        let common = (u16::from(data.tp) << 10) | (u16::from(data.pty & 31) << 5);
        let pi = data.pi.unwrap_or(0);
        let (b, c, d) = if step < 4 {
            let di = u16::from((data.di >> (3 - step)) & 1);
            let b = common
                | (u16::from(data.ta) << 4)
                | (u16::from(data.music) << 3)
                | (di << 2)
                | step as u16;
            let pair = |i: usize| match data.ps[i] {
                0 => b' ',
                c => c,
            };
            // 0xE0CD: no alternative frequencies.
            (
                b,
                0xE0CD,
                u16::from_be_bytes([pair(2 * step), pair(2 * step + 1)]),
            )
        } else {
            let segment = step - 4;
            let b = 0x2000 | common | (u16::from(data.rt_flag) << 4) | segment as u16;
            let at = |i: usize| radio.get(4 * segment + i).copied().unwrap_or(b' ');
            (
                b,
                u16::from_be_bytes([at(0), at(1)]),
                u16::from_be_bytes([at(2), at(3)]),
            )
        };
        [pi, b, c, d]
            .iter()
            .enumerate()
            .map(|(i, &word)| block(word, OFFSETS[i]))
            .collect::<Vec<_>>()
            .try_into()
            .unwrap_or_default()
    }
}

/// Finds blocks and groups in received bits and collects what they say.
#[derive(Debug, Clone, Default)]
pub struct Reader {
    register: u32,
    /// Bits since the last block, and the block expected next, once the groups were found.
    bits: u32,
    next: Option<usize>,
    /// A first block seen while looking: its position and the bits since.
    seen: Option<(usize, u32)>,
    bad_run: u32,
    group: [Option<u16>; 4],
    /// The 64 characters of the radio text as they arrive.
    radio: Vec<u8>,
    pub data: Data,
    pub good: u64,
    pub bad: u64,
}

impl Reader {
    /// True while the groups are found.
    pub fn synchronised(&self) -> bool {
        self.next.is_some()
    }

    fn position(register: u32, expected: Option<usize>) -> Option<usize> {
        let info = (register >> 10) as u16;
        let sent = (register & 0x3FF) as u16 ^ check(info);
        let found = OFFSETS.iter().position(|&o| o == sent)?;
        // C' stands in the place of C.
        let position = if found == 4 { 2 } else { found };
        expected.is_none_or(|e| e == position).then_some(position)
    }

    pub fn bit(&mut self, value: bool) {
        self.register = ((self.register << 1) | u32::from(value)) & 0x03FF_FFFF;
        self.bits += 1;
        match self.next {
            None => {
                // Two blocks 26 bits apart and in order.
                let Some(position) = Self::position(self.register, None) else {
                    return;
                };
                let follows = self.seen.is_some_and(|(first, at)| {
                    let gap = self.bits - at;
                    gap.is_multiple_of(26)
                        && gap <= 104
                        && (first + gap as usize / 26) % 4 == position
                });
                if follows {
                    self.next = Some(position);
                    self.bits = 26;
                    self.bad_run = 0;
                    self.group = [None; 4];
                    self.take();
                } else {
                    self.seen = Some((position, self.bits));
                }
            }
            Some(_) if self.bits == 26 => self.take(),
            Some(_) => {}
        }
    }

    // A whole block is in the register.
    fn take(&mut self) {
        let Some(position) = self.next else { return };
        self.bits = 0;
        if Self::position(self.register, Some(position)).is_some() {
            self.group[position] = Some((self.register >> 10) as u16);
            self.good += 1;
            self.bad_run = 0;
        } else {
            self.group[position] = None;
            self.bad += 1;
            self.bad_run += 1;
        }
        if position == 3 {
            self.apply();
            self.group = [None; 4];
        }
        self.next = (self.bad_run < LOSE_AFTER).then_some((position + 1) % 4);
        if self.next.is_none() {
            self.seen = None;
        }
    }

    fn apply(&mut self) {
        let [a, b, c, d] = self.group;
        if let Some(pi) = a {
            self.data.pi = Some(pi);
        }
        let Some(b) = b else { return };
        self.data.tp = b & 0x0400 != 0;
        self.data.pty = ((b >> 5) & 31) as u8;
        match b >> 11 {
            // Group 0A or 0B.
            0 | 1 => {
                self.data.ta = b & 0x10 != 0;
                self.data.music = b & 0x08 != 0;
                let segment = usize::from(b & 3);
                let bit = 1 << (3 - segment);
                self.data.di = (self.data.di & !bit) | if b & 4 != 0 { bit } else { 0 };
                if let Some(d) = d {
                    self.data.ps[2 * segment..2 * segment + 2].copy_from_slice(&d.to_be_bytes());
                }
            }
            // Group 2A.
            4 => {
                let flag = b & 0x10 != 0;
                if flag != self.data.rt_flag {
                    self.radio.clear();
                    self.data.rt_flag = flag;
                }
                let segment = usize::from(b & 15);
                self.radio.resize(64, 0);
                for (half, word) in [c, d].into_iter().enumerate() {
                    if let Some(word) = word {
                        let at = 4 * segment + 2 * half;
                        self.radio[at..at + 2].copy_from_slice(&word.to_be_bytes());
                    }
                }
                let end = self.radio.iter().position(|&c| c == 0x0D).unwrap_or(64);
                self.data.rt = self.radio[..end].to_vec();
                while self.data.rt.last() == Some(&0) {
                    self.data.rt.pop();
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(reader: &mut Reader, blocks: &[u32]) {
        for block in blocks {
            for i in (0..26).rev() {
                reader.bit(block & (1 << i) != 0);
            }
        }
    }

    fn sample() -> Data {
        Data {
            pi: Some(0xE2F4),
            ps: *b"SYNWAVE ",
            rt: b"Hello from the test".to_vec(),
            pty: 10,
            tp: true,
            ta: true,
            music: true,
            di: 0b0001,
            ..Data::default()
        }
    }

    #[test]
    fn the_check_word_is_that_of_the_generator_polynomial() {
        // x^10 modulo g(x) is g(x) without its highest term.
        assert_eq!(check(1), 0x1B9);
        assert_eq!(check(0), 0);
        assert_eq!(block(0, OFFSETS[0]), 0x0FC);
    }

    #[test]
    fn what_is_encoded_is_read_again_also_from_the_middle_of_a_block() {
        let (data, mut encoder, mut reader) = (sample(), Encoder::default(), Reader::default());
        for _ in 0..11 {
            reader.bit(true);
        }
        for _ in 0..30 {
            feed(&mut reader, &encoder.group(&data));
        }
        assert!(reader.synchronised());
        assert_eq!(reader.data, data);
        assert_eq!(text(&reader.data.ps), "SYNWAVE ");
        assert_eq!(reader.bad, 0);
    }

    #[test]
    fn a_damaged_block_is_counted_and_gives_nothing() {
        let (data, mut encoder, mut reader) = (sample(), Encoder::default(), Reader::default());
        feed(&mut reader, &encoder.group(&data));
        let mut group = encoder.group(&data);
        group[3] ^= 1 << 20;
        let before = reader.data.ps;
        feed(&mut reader, &group);
        assert_eq!((reader.bad, reader.data.ps), (1, before));
    }

    #[test]
    fn noise_loses_the_groups() {
        let (data, mut encoder, mut reader) = (sample(), Encoder::default(), Reader::default());
        for _ in 0..3 {
            feed(&mut reader, &encoder.group(&data));
        }
        for _ in 0..26 * 13 {
            reader.bit(false);
        }
        assert!(!reader.synchronised());
    }

    #[test]
    fn the_special_characters_of_the_set_are_read() {
        assert_eq!(text(&[0x82, 0x9A, 0x8A, 0, 0x41, 0xF0]), "éñÑ A?");
    }
}
