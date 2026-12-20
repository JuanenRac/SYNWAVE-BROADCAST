// =============================================================================
// SYNWAVE - src/lib.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! Which source of a service goes on air.

/// What is known about a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Healthy,
    Faulty,
    Unknown,
}

/// The choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Primary,
    Backup,
    Silence,
}

/// Only a source known to be healthy goes on air; with none, nothing does.
pub fn select(primary: Health, backup: Health) -> Source {
    match (primary, backup) {
        (Health::Healthy, _) => Source::Primary,
        (_, Health::Healthy) => Source::Backup,
        _ => Source::Silence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_primary_wins_while_healthy() {
        assert_eq!(select(Health::Healthy, Health::Healthy), Source::Primary);
    }

    #[test]
    fn the_backup_takes_over() {
        assert_eq!(select(Health::Faulty, Health::Healthy), Source::Backup);
        assert_eq!(select(Health::Unknown, Health::Healthy), Source::Backup);
    }

    #[test]
    fn nothing_unknown_goes_on_air() {
        assert_eq!(select(Health::Unknown, Health::Faulty), Source::Silence);
    }
}
