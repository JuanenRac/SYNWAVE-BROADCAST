# Changelog

All notable changes to this project are documented here.

## [Unreleased]

### Added

- Supervision of the two inputs of a service (`src/supervision.rs`): health of each input from the frames that arrive (stale input, silence, damaged frames, recovery time), the switch between primary, backup and silence, optional stay on the backup and a forced source; rules in a text file (`docs/examples/supervision.conf`). Simulated time and reports only; nothing reads a network or switches equipment.
- Exhaustive tests of the source selection: the whole table of nine health combinations, a healthy primary always winning, the backup chosen only when healthy, silence only when no source is healthy, and an unknown source behaving like a faulty one.

### Changed

- The name and e-mail of the author are now in the file headers and in an author section of the README in the eight languages.
- README (eight languages): SYNWAVE-UPDATER added to the related repositories.
- The workflows use the newer pinned versions of the actions they call.

## [0.0.1]

- Repository skeleton: Selection of primary, backup or silence from the health of the sources; tests.
