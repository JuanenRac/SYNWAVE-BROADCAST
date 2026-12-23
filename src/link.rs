// =============================================================================
// SYNWAVE - src/link.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! Sequence and loss statistics of an EDI source, and the joining of two network paths that carry it.
//!
//! The numbers are the 16-bit SEQ field of the AF layer (ETSI TS 102 821). The mark of a packet (its AF CRC) tells a
//! repeated packet from a different one with the same number, which is what a source that has restarted sends. The way
//! two paths are joined is a method of this project; the specification does not define it.

use std::collections::HashMap;

/// A power of two, so that the ring follows the wrap at 65536.
const HISTORY: u16 = 1024;
const RESTART_AFTER_MISMATCH: u32 = 4;

/// What the numbers of one stream have shown.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    /// Different packets seen.
    pub received: u64,
    /// Numbers skipped that have not arrived afterwards.
    pub lost: u64,
    pub duplicated: u64,
    /// Arrived after a later number.
    pub reordered: u64,
    /// The same number with other content, not taken.
    pub mismatched: u64,
    /// The numbering started again.
    pub restarts: u64,
}

/// What one packet was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arrival {
    First,
    Next,
    Gap,
    Late,
    Duplicate,
    Mismatch,
    Restart,
}

/// Follows the sequence numbers of one stream.
pub struct Tracker {
    ring: Vec<Option<(u16, u16)>>,
    stats: Stats,
    highest: u16,
    /// How far back from `highest` the numbering has been followed; an older number was never counted as lost.
    followed: u16,
    mismatches: u32,
    started: bool,
}

impl Default for Tracker {
    fn default() -> Self {
        Tracker {
            ring: vec![None; usize::from(HISTORY)],
            stats: Stats::default(),
            highest: 0,
            followed: 0,
            mismatches: 0,
            started: false,
        }
    }
}

impl Tracker {
    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn observe(&mut self, sequence: u16, mark: u16) -> Arrival {
        if !self.started {
            self.started = true;
            self.start(sequence, mark);
            return Arrival::First;
        }
        let ahead = sequence.wrapping_sub(self.highest);
        if ahead != 0 && ahead <= HISTORY {
            for i in 1..ahead {
                let skipped = self.highest.wrapping_add(i);
                self.ring[usize::from(skipped % HISTORY)] = None;
            }
            self.stats.lost += u64::from(ahead - 1);
            self.highest = sequence;
            self.followed = self.followed.saturating_add(ahead).min(HISTORY);
            self.keep(sequence, mark);
            self.stats.received += 1;
            self.mismatches = 0;
            return if ahead == 1 {
                Arrival::Next
            } else {
                Arrival::Gap
            };
        }
        if self.highest.wrapping_sub(sequence) < HISTORY {
            match self.ring[usize::from(sequence % HISTORY)] {
                Some((known, known_mark)) if known == sequence => {
                    if known_mark == mark {
                        self.stats.duplicated += 1;
                        self.mismatches = 0;
                        return Arrival::Duplicate;
                    }
                    self.mismatches += 1;
                    if self.mismatches < RESTART_AFTER_MISMATCH {
                        self.stats.mismatched += 1;
                        return Arrival::Mismatch;
                    }
                }
                _ => {
                    if self.highest.wrapping_sub(sequence) <= self.followed {
                        self.stats.lost = self.stats.lost.saturating_sub(1);
                    }
                    self.stats.reordered += 1;
                    self.stats.received += 1;
                    self.keep(sequence, mark);
                    self.mismatches = 0;
                    return Arrival::Late;
                }
            }
        }
        self.stats.restarts += 1;
        self.start(sequence, mark);
        Arrival::Restart
    }

    fn keep(&mut self, sequence: u16, mark: u16) {
        self.ring[usize::from(sequence % HISTORY)] = Some((sequence, mark));
    }

    fn start(&mut self, sequence: u16, mark: u16) {
        self.ring.fill(None);
        self.highest = sequence;
        self.followed = 0;
        self.keep(sequence, mark);
        self.stats.received += 1;
        self.mismatches = 0;
    }
}

/// The sequence number and the mark of a sound AF packet (see `af::is_sound`).
pub fn numbers(packet: &[u8]) -> (u16, u16) {
    let end = packet.len();
    (
        u16::from_be_bytes([packet[6], packet[7]]),
        u16::from_be_bytes([packet[end - 2], packet[end - 1]]),
    )
}

/// Puts the sound packets of two paths in order, each once. A missing number is waited for until more than `window`
/// packets are held behind it; with 0 nothing is held and a packet that arrives after a later one is dropped.
pub struct Merge {
    window: usize,
    held: HashMap<u16, Vec<u8>>,
    tracker: Tracker,
    next: u16,
    /// Arrived after its place was given up.
    pub too_late: u64,
}

impl Merge {
    pub fn new(window: usize) -> Self {
        Merge {
            window,
            held: HashMap::new(),
            tracker: Tracker::default(),
            next: 0,
            too_late: 0,
        }
    }

    pub fn stats(&self) -> Stats {
        self.tracker.stats()
    }

    pub fn push(&mut self, packet: Vec<u8>, out: &mut Vec<Vec<u8>>) {
        let (sequence, mark) = numbers(&packet);
        match self.tracker.observe(sequence, mark) {
            Arrival::Duplicate | Arrival::Mismatch => return,
            Arrival::First | Arrival::Restart => {
                self.flush(out);
                self.next = sequence;
            }
            _ => {}
        }
        if sequence.wrapping_sub(self.next) >= 0x8000 {
            self.too_late += 1;
            return;
        }
        self.held.insert(sequence, packet);
        self.release(out);
        while self.held.len() > self.window {
            self.skip_to_oldest();
            self.release(out);
        }
    }

    /// Delivers what is held, without waiting for the missing numbers.
    pub fn flush(&mut self, out: &mut Vec<Vec<u8>>) {
        while !self.held.is_empty() {
            self.skip_to_oldest();
            self.release(out);
        }
    }

    fn release(&mut self, out: &mut Vec<Vec<u8>>) {
        while let Some(packet) = self.held.remove(&self.next) {
            out.push(packet);
            self.next = self.next.wrapping_add(1);
        }
    }

    fn skip_to_oldest(&mut self) {
        let nearest = self.held.keys().map(|s| s.wrapping_sub(self.next)).min();
        self.next = self.next.wrapping_add(nearest.unwrap_or(0));
    }
}

#[cfg(test)]
pub(crate) mod faults {
    //! A simulated path that loses, repeats, delays and damages datagrams from a seed, for the tests.

    /// Probabilities in thousandths.
    #[derive(Debug, Default, Clone, Copy)]
    pub struct Plan {
        pub drop: u32,
        pub duplicate: u32,
        /// Held back by 1 to 3 later datagrams.
        pub delay: u32,
        pub corrupt: u32,
        pub truncate: u32,
    }

    pub struct FaultyPath {
        plan: Plan,
        state: u32,
        held: Vec<(u32, Vec<u8>)>,
    }

    impl FaultyPath {
        pub fn new(plan: Plan, seed: u32) -> Self {
            FaultyPath {
                plan,
                state: seed.max(1),
                held: Vec::new(),
            }
        }

        fn next(&mut self) -> u32 {
            self.state ^= self.state << 13;
            self.state ^= self.state >> 17;
            self.state ^= self.state << 5;
            self.state
        }

        fn hit(&mut self, permille: u32) -> bool {
            self.next() % 1000 < permille
        }

        pub fn push(&mut self, datagram: &[u8], out: &mut Vec<Vec<u8>>) {
            // The same number of draws for every datagram, whatever happens to it.
            let drop = self.hit(self.plan.drop);
            let duplicate = self.hit(self.plan.duplicate);
            let delay = self.hit(self.plan.delay);
            let corrupt = self.hit(self.plan.corrupt);
            let truncate = self.hit(self.plan.truncate);
            let amount = self.next();
            let place = self.next() as usize;

            let mut due = Vec::new();
            self.held.retain_mut(|(wait, data)| {
                *wait -= 1;
                if *wait == 0 {
                    due.push(std::mem::take(data));
                }
                *wait != 0
            });
            if !drop {
                let mut data = datagram.to_vec();
                if corrupt {
                    let at = place % data.len();
                    data[at] ^= 1 + (amount % 255) as u8;
                }
                if truncate && data.len() > 1 {
                    data.truncate(1 + place % (data.len() - 1));
                }
                if delay {
                    self.held.push((1 + amount % 3, data));
                } else {
                    out.push(data.clone());
                    if duplicate {
                        out.push(data);
                    }
                }
            }
            out.append(&mut due);
        }

        pub fn flush(&mut self, out: &mut Vec<Vec<u8>>) {
            out.extend(self.held.drain(..).map(|(_, data)| data));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::faults::{FaultyPath, Plan};
    use super::*;
    use crate::af::{is_sound, test_packet};

    #[test]
    fn losses_repeats_and_late_packets_are_counted_across_the_wrap() {
        let mut t = Tracker::default();
        assert_eq!(t.observe(65534, 1), Arrival::First);
        assert_eq!(t.observe(65535, 2), Arrival::Next);
        assert_eq!(t.observe(2, 3), Arrival::Gap);
        assert_eq!(t.stats().lost, 2);
        assert_eq!(t.observe(0, 4), Arrival::Late);
        assert_eq!(t.observe(0, 4), Arrival::Duplicate);
        assert_eq!(t.observe(2, 9), Arrival::Mismatch);
        let s = t.stats();
        assert_eq!((s.received, s.lost, s.reordered), (4, 1, 1));
        assert_eq!((s.duplicated, s.mismatched), (1, 1));
        assert_eq!(t.observe(30_000, 5), Arrival::Restart);
        assert_eq!((t.stats().restarts, t.stats().lost), (1, 1));
    }

    #[test]
    fn a_restarted_source_is_known_by_its_content_and_a_lagging_path_is_not_taken_for_one() {
        let mut t = Tracker::default();
        for n in 0..100 {
            t.observe(n, n);
        }
        for n in 0..3 {
            assert_eq!(t.observe(n, 500), Arrival::Mismatch);
        }
        assert_eq!(t.observe(3, 500), Arrival::Restart);
        for n in 4..54 {
            t.observe(n, 7);
        }
        for n in 4..54 {
            assert_eq!(t.observe(n, 7), Arrival::Duplicate);
        }
        assert_eq!(t.stats().restarts, 1);
    }

    /// Exactly what at least one of the two paths brought intact comes out, once and in order.
    #[test]
    fn two_faulty_paths_deliver_what_either_brought_with_fixed_seeds() {
        let packets: Vec<Vec<u8>> = (0..3000u32)
            .map(|n| test_packet((64_000 + n) as u16, &n.to_be_bytes()))
            .collect();
        let a = Plan {
            drop: 80,
            duplicate: 30,
            delay: 40,
            corrupt: 20,
            truncate: 10,
        };
        let b = Plan { drop: 150, ..a };
        for seed in [11, 12_345, 0x00C0_FFEE] {
            let mut path_a = FaultyPath::new(a, seed);
            let mut path_b = FaultyPath::new(b, seed + 1);
            let mut merge = Merge::new(8);
            let mut alone = [Tracker::default(), Tracker::default()];
            let mut intact = std::collections::HashSet::new();
            let mut out = Vec::new();
            for (n, packet) in packets.iter().enumerate() {
                let mut at = [Vec::new(), Vec::new()];
                if n == 0 || n + 1 == packets.len() {
                    // the first and last packets arrive, so that both ends are known
                    at = [vec![packet.clone()], vec![packet.clone()]];
                } else {
                    path_a.push(packet, &mut at[0]);
                    path_b.push(packet, &mut at[1]);
                }
                if n + 1 == packets.len() {
                    path_a.flush(&mut at[0]);
                    path_b.flush(&mut at[1]);
                }
                for (path, arrived) in at.into_iter().enumerate() {
                    for datagram in arrived {
                        if is_sound(&datagram) {
                            let (sequence, mark) = numbers(&datagram);
                            alone[path].observe(sequence, mark);
                            intact.insert(datagram.clone());
                            merge.push(datagram, &mut out);
                        }
                    }
                }
            }
            merge.flush(&mut out);
            let expected: Vec<&Vec<u8>> = packets.iter().filter(|p| intact.contains(*p)).collect();
            assert_eq!(out.iter().collect::<Vec<_>>(), expected, "seed {seed}");
            let lost = merge.stats().lost;
            assert_eq!(lost, (packets.len() - expected.len()) as u64);
            assert!(lost < alone[0].stats().lost && lost < alone[1].stats().lost);
        }
    }

    #[test]
    fn a_number_missing_on_both_paths_is_waited_for_and_then_given_up() {
        let packet = |n: u16| test_packet(n, &[1]);
        let mut merge = Merge::new(2);
        let mut out = Vec::new();
        for n in [0, 2, 1, 1, 4, 5] {
            merge.push(packet(n), &mut out);
        }
        assert_eq!(out.len(), 3);
        merge.push(packet(6), &mut out);
        assert_eq!(out.len(), 6);
        merge.push(packet(3), &mut out);
        assert_eq!((out.len(), merge.too_late), (6, 1));
    }
}
