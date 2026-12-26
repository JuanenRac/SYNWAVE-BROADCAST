// =============================================================================
// SYNWAVE - src/rds.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! The RDS data stream (IEC 62106): blocks with their check words, groups 0A (name and alternative frequencies), 1A
//! (extended country code), 2A (radio text), 4A (clock time) and 10A (programme type name), and the reader that finds the
//! blocks again in a stream of bits. Only the fields listed in [`Data`] are written and read.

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
    /// Alternative frequencies, method A: codes 1 to 204 (87.6 to 107.9 MHz), at most [`AF_MAX`]. Empty: none.
    pub af: Vec<u8>,
    /// Extended country code, sent in group 1A.
    pub ecc: Option<u8>,
    /// The minute to say in a clock time group; a group goes out each time it changes.
    pub ct: Option<ClockTime>,
}

/// The most alternative frequencies of one list.
pub const AF_MAX: usize = 25;
/// The code of "no frequency": it fills a block that has nothing more to say.
const AF_FILLER: u8 = 205;
/// The code that opens a list of n frequencies is this plus n.
const AF_COUNT: u8 = 224;

/// The alternative frequency code of a frequency in tenths of MHz (876 to 1079).
pub fn af_code(tenths_mhz: u32) -> Option<u8> {
    (876..=1079)
        .contains(&tenths_mhz)
        .then(|| (tenths_mhz - 875) as u8)
}

/// The frequency of an alternative frequency code, in hertz.
pub fn af_hz(code: u8) -> u32 {
    87_500_000 + u32::from(code) * 100_000
}

/// Date and time of a clock time group: UTC, the day as a Modified Julian Date, and the local offset in half hours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClockTime {
    pub mjd: u32,
    pub hour: u8,
    pub minute: u8,
    pub offset_half_hours: i8,
}

/// The Modified Julian Date of 1 January 1970.
const MJD_OF_1970: u64 = 40_587;

impl ClockTime {
    /// The minute that holds `seconds` after the start of 1970 (UTC).
    pub fn from_unix(seconds: u64, offset_half_hours: i8) -> ClockTime {
        ClockTime {
            mjd: (seconds / 86_400 + MJD_OF_1970) as u32,
            hour: (seconds / 3600 % 24) as u8,
            minute: (seconds / 60 % 60) as u8,
            offset_half_hours,
        }
    }

    /// Local date, time and offset, as ISO 8601.
    pub fn local(&self) -> String {
        let minutes = (i64::from(self.mjd) - MJD_OF_1970 as i64) * 1440
            + i64::from(self.hour) * 60
            + i64::from(self.minute)
            + i64::from(self.offset_half_hours) * 30;
        // The civil date of a count of days (the usual era arithmetic of the proleptic Gregorian calendar).
        let days = minutes.div_euclid(1440) + 719_468;
        let era = days.div_euclid(146_097);
        let day_of_era = days - era * 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted + 2) / 5 + 1;
        let month = if shifted < 10 {
            shifted + 3
        } else {
            shifted - 9
        };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        let of_day = minutes.rem_euclid(1440);
        let offset = i32::from(self.offset_half_hours) * 30;
        format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:00{}{:02}:{:02}",
            of_day / 60,
            of_day % 60,
            if offset < 0 { '-' } else { '+' },
            offset.abs() / 60,
            offset.abs() % 60
        )
    }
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

/// Makes the groups in turn: four of the name, the radio text, then the programme type name and the extended country code
/// when there are any. A clock time group goes out at once when the minute to say changes.
#[derive(Debug, Default, Clone)]
pub struct Encoder {
    step: usize,
    /// The pair of alternative frequency codes that goes in the next group 0A.
    af_step: usize,
    said: Option<ClockTime>,
}

impl Encoder {
    /// The two codes of block C of the next group 0A: the count with the first frequency, then the others in pairs.
    fn frequencies(&mut self, af: &[u8]) -> u16 {
        let count = af.len().min(AF_MAX);
        let mut codes = vec![AF_COUNT + count as u8];
        codes.extend_from_slice(&af[..count]);
        if count == 0 || codes.len() % 2 != 0 {
            codes.push(AF_FILLER);
        }
        let at = 2 * (self.af_step % (codes.len() / 2));
        self.af_step = self.af_step.wrapping_add(1);
        u16::from_be_bytes([codes[at], codes[at + 1]])
    }

    /// The four blocks of the next group.
    pub fn group(&mut self, data: &Data) -> [u32; 4] {
        // The radio text ends with a carriage return when it is shorter than 64 characters.
        let mut radio: Vec<u8> = data.rt.iter().copied().take(64).collect();
        if !radio.is_empty() && radio.len() < 64 {
            radio.push(0x0D);
        }
        let segments = radio.len().div_ceil(4);
        let name = if data.ptyn.iter().any(|&c| c != 0) {
            2
        } else {
            0
        };
        let country = usize::from(data.ecc.is_some());
        let common = (u16::from(data.tp) << 10) | (u16::from(data.pty & 31) << 5);
        let pi = data.pi.unwrap_or(0);
        let space = |c: u8| if c == 0 { b' ' } else { c };
        let new_minute = data.ct.filter(|&ct| self.said != Some(ct));
        let (b, c, d) = if let Some(ct) = new_minute {
            self.said = Some(ct);
            let offset = u16::from(ct.offset_half_hours.unsigned_abs() & 31)
                | (u16::from(ct.offset_half_hours < 0) << 5);
            (
                0x4000 | common | (ct.mjd >> 15 & 3) as u16,
                ((ct.mjd << 1) as u16) | u16::from(ct.hour >> 4),
                (u16::from(ct.hour & 15) << 12) | (u16::from(ct.minute) << 6) | offset,
            )
        } else {
            let step = self.step % (4 + segments + name + country);
            self.step = step + 1;
            if step < 4 {
                let di = u16::from((data.di >> (3 - step)) & 1);
                let b = common
                    | (u16::from(data.ta) << 4)
                    | (u16::from(data.music) << 3)
                    | (di << 2)
                    | step as u16;
                let pair = |i: usize| space(data.ps[i]);
                (
                    b,
                    self.frequencies(&data.af),
                    u16::from_be_bytes([pair(2 * step), pair(2 * step + 1)]),
                )
            } else if step < 4 + segments {
                let segment = step - 4;
                let b = 0x2000 | common | (u16::from(data.rt_flag) << 4) | segment as u16;
                let at = |i: usize| radio.get(4 * segment + i).copied().unwrap_or(b' ');
                (
                    b,
                    u16::from_be_bytes([at(0), at(1)]),
                    u16::from_be_bytes([at(2), at(3)]),
                )
            } else if step < 4 + segments + name {
                let segment = step - 4 - segments;
                let at = |i: usize| space(data.ptyn[4 * segment + i]);
                (
                    0xA000 | common | segment as u16,
                    u16::from_be_bytes([at(0), at(1)]),
                    u16::from_be_bytes([at(2), at(3)]),
                )
            } else {
                // Variant 0 of block C: the extended country code. No programme item number.
                (0x1000 | common, u16::from(data.ecc.unwrap_or(0)), 0)
            }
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
    /// The list of alternative frequencies being received, and how many it announced.
    af: Vec<u8>,
    af_count: usize,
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

    fn frequencies(&mut self, codes: [u8; 2]) {
        let mut codes = &codes[..];
        if (AF_COUNT..=AF_COUNT + AF_MAX as u8).contains(&codes[0]) {
            self.af.clear();
            self.af_count = usize::from(codes[0] - AF_COUNT);
            if self.af_count == 0 {
                self.data.af.clear();
            }
            codes = &codes[1..];
        }
        for &code in codes {
            if (1..=204).contains(&code) && self.af.len() < self.af_count {
                self.af.push(code);
                if self.af.len() == self.af_count {
                    self.data.af.clone_from(&self.af);
                }
            }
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
                // Version B repeats the PI in block C.
                if let (0, Some(c)) = (b >> 11, c) {
                    self.frequencies(c.to_be_bytes());
                }
            }
            // Group 1A, variant 0.
            2 => {
                if let Some(c) = c.filter(|c| c & 0x7000 == 0) {
                    self.data.ecc = (c & 0xFF != 0).then_some((c & 0xFF) as u8);
                }
            }
            // Group 4A.
            8 => {
                if let (Some(c), Some(d)) = (c, d) {
                    let hour = (((c & 1) << 4) | (d >> 12)) as u8;
                    let minute = ((d >> 6) & 63) as u8;
                    let half_hours = (d & 31) as i8;
                    if hour < 24 && minute < 60 {
                        self.data.ct = Some(ClockTime {
                            mjd: (u32::from(b & 3) << 15) | u32::from(c >> 1),
                            hour,
                            minute,
                            offset_half_hours: if d & 32 != 0 { -half_hours } else { half_hours },
                        });
                    }
                }
            }
            // Group 10A.
            20 => {
                let segment = usize::from(b & 1);
                for (half, word) in [c, d].into_iter().enumerate() {
                    if let Some(word) = word {
                        let at = 4 * segment + 2 * half;
                        self.data.ptyn[at..at + 2].copy_from_slice(&word.to_be_bytes());
                    }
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
    fn alternative_frequencies_are_read_as_listed() {
        for count in [1, 2, 7, 25] {
            let data = Data {
                af: (1..=count).map(|n| n * 8).collect(),
                ..sample()
            };
            let (mut encoder, mut reader) = (Encoder::default(), Reader::default());
            for _ in 0..120 {
                feed(&mut reader, &encoder.group(&data));
            }
            assert_eq!(reader.data, data, "{count} frequencies");
        }
        assert_eq!(
            (af_code(876), af_code(1079), af_code(875), af_code(1080)),
            (Some(1), Some(204), None, None)
        );
        assert_eq!(af_hz(1), 87_600_000);
        // Without a list the block says so.
        assert_eq!(Encoder::default().group(&sample())[2] >> 10, 0xE0CD);
    }

    #[test]
    fn the_programme_type_name_and_the_country_code_are_sent_and_read() {
        let data = Data {
            ptyn: *b"ROCK  FM",
            ecc: Some(0xE2),
            ..sample()
        };
        let (mut encoder, mut reader) = (Encoder::default(), Reader::default());
        for _ in 0..40 {
            feed(&mut reader, &encoder.group(&data));
        }
        assert_eq!(reader.data, data);
    }

    #[test]
    fn a_clock_group_goes_out_once_for_each_minute() {
        // 2024-03-01 23:59 UTC, one hour ahead: already the next day there.
        let first = ClockTime::from_unix(1_709_337_540, 2);
        assert_eq!((first.mjd, first.hour, first.minute), (60_370, 23, 59));
        assert_eq!(first.local(), "2024-03-02T00:59:00+01:00");
        assert_eq!(
            ClockTime::from_unix(0, -11).local(),
            "1969-12-31T18:30:00-05:30"
        );
        let mut data = Data {
            ct: Some(first),
            ..sample()
        };
        let (mut encoder, mut reader) = (Encoder::default(), Reader::default());
        let mut clocks = 0;
        for n in 0..40 {
            if n == 20 {
                data.ct = Some(ClockTime::from_unix(1_709_337_600, -3));
            }
            let group = encoder.group(&data);
            clocks += u32::from(group[1] >> 22 == 4);
            feed(&mut reader, &group);
            if n == 10 {
                assert_eq!(reader.data.ct, Some(first));
            }
        }
        assert_eq!(clocks, 2);
        assert_eq!(reader.data, data);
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
