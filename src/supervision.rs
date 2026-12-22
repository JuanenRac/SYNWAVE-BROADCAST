// =============================================================================
// SYNWAVE - src/supervision.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! Supervision of the two inputs of a service (an audio feed or a DAB sub-channel) and the switch between them.
//!
//! The caller reports each frame that arrives, with its level and whether it was damaged, and asks which source goes on
//! air. Time is a number of milliseconds from any fixed origin, given by the caller, so the rules run the same on a
//! simulated clock. Nothing here reads a network or switches equipment.

use crate::{select, Health, Source};

/// The rules of the supervision. See `docs/examples/supervision.conf`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rules {
    /// No frame for this long makes an input faulty at once.
    pub stale_after_ms: u64,
    /// Frames that are silent or damaged for this long, without a good one, make an input faulty.
    pub fail_after_ms: u64,
    /// Good frames for this long, without a bad one or a gap, make an input healthy.
    pub recover_after_ms: u64,
    /// A level at or below this, in dB below full scale, is silence.
    pub silence_dbfs: f32,
    /// Go back to the primary input when it recovers; otherwise stay on the backup while it is healthy.
    pub return_to_primary: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            stale_after_ms: 500,
            fail_after_ms: 10_000,
            recover_after_ms: 5_000,
            silence_dbfs: -60.0,
            return_to_primary: true,
        }
    }
}

impl Rules {
    /// The first problem of the rules, if there is one.
    pub fn validate(&self) -> Result<(), &'static str> {
        if !(1..=60_000).contains(&self.stale_after_ms) {
            return Err("stale_after_ms must be 1 to 60000");
        }
        if self.fail_after_ms > 600_000 || self.recover_after_ms > 600_000 {
            return Err("fail_after_ms and recover_after_ms must be at most 600000");
        }
        if !(-120.0..=0.0).contains(&self.silence_dbfs) {
            return Err("silence_dbfs must be -120 to 0");
        }
        Ok(())
    }

    /// Reads "key = value" lines ('#' starts a comment line) over the defaults. The error names the line and the problem.
    pub fn parse(text: &str) -> Result<Rules, String> {
        let mut rules = Rules::default();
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
            match key {
                "stale_after_ms" => rules.stale_after_ms = value.parse().map_err(|_| bad())?,
                "fail_after_ms" => rules.fail_after_ms = value.parse().map_err(|_| bad())?,
                "recover_after_ms" => rules.recover_after_ms = value.parse().map_err(|_| bad())?,
                "silence_dbfs" => rules.silence_dbfs = value.parse().map_err(|_| bad())?,
                "return_to_primary" => {
                    rules.return_to_primary = value.parse().map_err(|_| bad())?
                }
                _ => return Err(format!("line {number}: unknown key {key}")),
            }
        }
        rules.validate()?;
        Ok(rules)
    }
}

/// What is known about one input.
#[derive(Debug, Clone, Copy)]
pub struct InputMonitor {
    rules: Rules,
    last_frame_ms: Option<u64>,
    good_since_ms: Option<u64>,
    bad_since_ms: Option<u64>,
    health: Health,
}

impl InputMonitor {
    pub fn new(rules: Rules) -> Self {
        InputMonitor {
            rules,
            last_frame_ms: None,
            good_since_ms: None,
            bad_since_ms: None,
            health: Health::Unknown,
        }
    }

    /// A frame arrived. A level that is not a number counts as silence.
    pub fn frame(&mut self, now_ms: u64, level_dbfs: f32, damaged: bool) {
        self.check_gap(now_ms);
        self.last_frame_ms = Some(now_ms);
        let good = !damaged && level_dbfs > self.rules.silence_dbfs;
        if good {
            self.bad_since_ms = None;
            self.good_since_ms.get_or_insert(now_ms);
        } else {
            self.good_since_ms = None;
            self.bad_since_ms.get_or_insert(now_ms);
        }
    }

    /// The health at this moment. An input stays as it was until one of the rules changes it.
    pub fn poll(&mut self, now_ms: u64) -> Health {
        self.check_gap(now_ms);
        if self
            .bad_since_ms
            .is_some_and(|since| now_ms.saturating_sub(since) >= self.rules.fail_after_ms)
        {
            self.health = Health::Faulty;
        } else if self
            .good_since_ms
            .is_some_and(|since| now_ms.saturating_sub(since) >= self.rules.recover_after_ms)
        {
            self.health = Health::Healthy;
        }
        self.health
    }

    fn check_gap(&mut self, now_ms: u64) {
        if self
            .last_frame_ms
            .is_some_and(|last| now_ms.saturating_sub(last) >= self.rules.stale_after_ms)
        {
            self.good_since_ms = None;
            self.health = Health::Faulty;
        }
    }
}

/// The two inputs of a service and what is on air.
#[derive(Debug, Clone, Copy)]
pub struct Supervisor {
    pub primary: InputMonitor,
    pub backup: InputMonitor,
    rules: Rules,
    forced: Option<Source>,
    on_air: Source,
    changes: u64,
}

impl Supervisor {
    /// Silent until an input has proved healthy.
    pub fn new(rules: Rules) -> Result<Self, &'static str> {
        rules.validate()?;
        Ok(Supervisor {
            primary: InputMonitor::new(rules),
            backup: InputMonitor::new(rules),
            rules,
            forced: None,
            on_air: Source::Silence,
            changes: 0,
        })
    }

    /// An operator's choice, or `None` for automatic. A forced input is used only while it is healthy (otherwise the
    /// automatic rules apply); forced silence is always kept.
    pub fn force(&mut self, source: Option<Source>) {
        self.forced = source;
    }

    pub fn poll(&mut self, now_ms: u64) -> Source {
        let primary = self.primary.poll(now_ms);
        let backup = self.backup.poll(now_ms);
        let next = match self.forced {
            Some(Source::Silence) => Source::Silence,
            Some(Source::Primary) if primary == Health::Healthy => Source::Primary,
            Some(Source::Backup) if backup == Health::Healthy => Source::Backup,
            _ if !self.rules.return_to_primary
                && self.on_air == Source::Backup
                && backup == Health::Healthy =>
            {
                Source::Backup
            }
            _ => select(primary, backup),
        };
        if next != self.on_air {
            self.on_air = next;
            self.changes += 1;
        }
        next
    }

    /// How many times the source on air has changed.
    pub fn changes(&self) -> u64 {
        self.changes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: f32 = -12.0;
    const SILENT: f32 = -90.0;

    /// Frames every 24 ms from `from` to `to`, to both inputs at the given levels (`None`: nothing arrives).
    fn run(
        s: &mut Supervisor,
        from: u64,
        to: u64,
        primary: Option<f32>,
        backup: Option<f32>,
    ) -> Source {
        let mut on_air = s.poll(from);
        let mut now = from;
        while now < to {
            if let Some(level) = primary {
                s.primary.frame(now, level, false);
            }
            if let Some(level) = backup {
                s.backup.frame(now, level, false);
            }
            on_air = s.poll(now);
            now += 24;
        }
        on_air
    }

    #[test]
    fn nothing_goes_on_air_until_an_input_has_proved_healthy() {
        let mut s = Supervisor::new(Rules::default()).unwrap();
        assert_eq!(s.poll(0), Source::Silence);
        assert_eq!(
            run(&mut s, 0, 4_900, Some(GOOD), Some(GOOD)),
            Source::Silence
        );
        assert_eq!(
            run(&mut s, 4_900, 5_100, Some(GOOD), Some(GOOD)),
            Source::Primary
        );
        assert_eq!(s.changes(), 1);
    }

    #[test]
    fn a_lost_primary_gives_way_at_once_and_comes_back_after_recovering() {
        let mut s = Supervisor::new(Rules::default()).unwrap();
        run(&mut s, 0, 6_000, Some(GOOD), Some(GOOD));
        assert_eq!(run(&mut s, 6_000, 6_400, None, Some(GOOD)), Source::Primary);
        assert_eq!(run(&mut s, 6_400, 6_700, None, Some(GOOD)), Source::Backup);
        assert_eq!(
            run(&mut s, 6_700, 11_000, Some(GOOD), Some(GOOD)),
            Source::Backup
        );
        assert_eq!(
            run(&mut s, 11_000, 12_000, Some(GOOD), Some(GOOD)),
            Source::Primary
        );
    }

    #[test]
    fn short_silence_is_tolerated_and_long_silence_is_not() {
        let mut s = Supervisor::new(Rules::default()).unwrap();
        run(&mut s, 0, 6_000, Some(GOOD), Some(GOOD));
        assert_eq!(
            run(&mut s, 6_000, 14_000, Some(SILENT), Some(GOOD)),
            Source::Primary
        );
        assert_eq!(
            run(&mut s, 14_000, 17_000, Some(SILENT), Some(GOOD)),
            Source::Backup
        );
        assert_eq!(
            run(&mut s, 17_000, 40_000, Some(SILENT), Some(SILENT)),
            Source::Silence
        );
    }

    #[test]
    fn damaged_frames_and_levels_that_are_not_numbers_are_bad() {
        let rules = Rules {
            fail_after_ms: 0,
            recover_after_ms: 0,
            ..Rules::default()
        };
        let mut input = InputMonitor::new(rules);
        assert_eq!(input.poll(0), Health::Unknown);
        input.frame(10, GOOD, false);
        assert_eq!(input.poll(10), Health::Healthy);
        input.frame(20, GOOD, true);
        assert_eq!(input.poll(20), Health::Faulty);
        input.frame(30, f32::NAN, false);
        assert_eq!(input.poll(30), Health::Faulty);
        input.frame(40, rules.silence_dbfs, false);
        assert_eq!(input.poll(40), Health::Faulty);
    }

    #[test]
    fn a_gap_is_noticed_even_without_a_poll() {
        let mut input = InputMonitor::new(Rules {
            recover_after_ms: 100,
            ..Rules::default()
        });
        input.frame(0, GOOD, false);
        input.frame(100, GOOD, false);
        assert_eq!(input.poll(100), Health::Healthy);
        input.frame(5_000, GOOD, false);
        assert_eq!(input.poll(5_000), Health::Faulty);
    }

    #[test]
    fn the_supervisor_can_stay_on_the_backup() {
        let rules = Rules {
            return_to_primary: false,
            ..Rules::default()
        };
        let mut s = Supervisor::new(rules).unwrap();
        run(&mut s, 0, 6_000, Some(GOOD), Some(GOOD));
        run(&mut s, 6_000, 8_000, None, Some(GOOD));
        assert_eq!(
            run(&mut s, 8_000, 20_000, Some(GOOD), Some(GOOD)),
            Source::Backup
        );
        assert_eq!(
            run(&mut s, 20_000, 22_000, Some(GOOD), None),
            Source::Primary
        );
    }

    #[test]
    fn a_forced_input_is_used_only_while_healthy() {
        let mut s = Supervisor::new(Rules::default()).unwrap();
        run(&mut s, 0, 6_000, Some(GOOD), Some(GOOD));
        s.force(Some(Source::Backup));
        assert_eq!(s.poll(6_000), Source::Backup);
        assert_eq!(run(&mut s, 6_000, 8_000, Some(GOOD), None), Source::Primary);
        s.force(Some(Source::Silence));
        assert_eq!(s.poll(8_000), Source::Silence);
        s.force(None);
        assert_eq!(s.poll(8_000), Source::Primary);
    }

    #[test]
    fn the_rules_are_read_from_text_and_checked() {
        let example = include_str!("../docs/examples/supervision.conf");
        assert_eq!(Rules::parse(example), Ok(Rules::default()));
        assert_eq!(
            Rules::parse("silence_dbfs = -50").unwrap().silence_dbfs,
            -50.0
        );
        for (text, message) in [
            ("x", "line 1: expected key = value"),
            ("colour = red", "line 1: unknown key colour"),
            ("fail_after_ms = -1", "line 1: bad value for fail_after_ms"),
            (
                "fail_after_ms = 1\nfail_after_ms = 2",
                "line 2: repeated key",
            ),
            ("stale_after_ms = 0", "stale_after_ms must be 1 to 60000"),
            ("silence_dbfs = nan", "silence_dbfs must be -120 to 0"),
        ] {
            assert_eq!(Rules::parse(text), Err(message.to_string()), "{text}");
        }
        assert!(Supervisor::new(Rules {
            stale_after_ms: 0,
            ..Rules::default()
        })
        .is_err());
    }
}
