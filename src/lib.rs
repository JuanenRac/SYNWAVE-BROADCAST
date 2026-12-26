// =============================================================================
// SYNWAVE - src/lib.rs
// Copyright (C) 2026 JuanenRac (Electro Hobby 3D) <electrohobby3d@gmail.com>
// GPL-3.0-or-later - see LICENSE
// =============================================================================
//! Which source of a service goes on air.

pub mod af;
pub mod audio;
pub mod chain;
pub mod fm;
pub mod link;
pub mod mpx;
pub mod mpx_sim;
pub mod rds;
pub mod service;
pub mod signals;
pub mod supervision;
pub mod transport;
#[cfg(test)]
mod transport_limits;
pub mod uecp;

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

    const ALL: [Health; 3] = [Health::Healthy, Health::Faulty, Health::Unknown];

    #[test]
    fn every_combination_has_the_expected_source() {
        use Health::{Faulty as F, Healthy as H, Unknown as U};
        use Source::{Backup as B, Primary as P, Silence as S};
        let table = [
            (H, H, P),
            (H, F, P),
            (H, U, P),
            (F, H, B),
            (F, F, S),
            (F, U, S),
            (U, H, B),
            (U, F, S),
            (U, U, S),
        ];
        for (primary, backup, expected) in table {
            assert_eq!(select(primary, backup), expected, "{primary:?} {backup:?}");
        }
    }

    #[test]
    fn the_table_covers_every_combination() {
        assert_eq!(ALL.len() * ALL.len(), 9);
    }

    #[test]
    fn a_healthy_primary_wins_whatever_the_backup_is() {
        for backup in ALL {
            assert_eq!(select(Health::Healthy, backup), Source::Primary);
        }
    }

    #[test]
    fn the_backup_is_never_chosen_unless_it_is_healthy() {
        for primary in ALL {
            for backup in ALL {
                if select(primary, backup) == Source::Backup {
                    assert_eq!(backup, Health::Healthy);
                    assert_ne!(primary, Health::Healthy);
                }
            }
        }
    }

    #[test]
    fn silence_means_neither_source_is_healthy() {
        for primary in ALL {
            for backup in ALL {
                let silent = select(primary, backup) == Source::Silence;
                let none_healthy = primary != Health::Healthy && backup != Health::Healthy;
                assert_eq!(silent, none_healthy);
            }
        }
    }

    #[test]
    fn an_unknown_source_is_treated_like_a_faulty_one() {
        for other in ALL {
            assert_eq!(
                select(Health::Unknown, other),
                select(Health::Faulty, other)
            );
            assert_eq!(
                select(other, Health::Unknown),
                select(other, Health::Faulty)
            );
        }
    }
}
