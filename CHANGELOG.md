# Changelog

All notable changes to this project are documented here.

## [Unreleased]

- Project manifest: maturity `functional` and evidence `simulator`, shown by the README files and the banner. Tried with automated tests and simulation, not on real hardware.

## [0.0.5] - RDS with alternative frequencies, country code, clock time and program type name

- RDS: alternative frequencies (method A, up to 25) sent in group 0A and read back (`rds_af`; none unless set; `af_hz` in the status).
- RDS: clock time and date of the computer in group 4A, once a minute, with a local offset (`rds_ct`, off by default; `ct` in the status).
- RDS: the programme type name, from the settings (`rds_ptyn`) or UECP, is now sent in group 10A and read back; before it was only kept.
- RDS: extended country code in group 1A, sent and read (`rds_ecc`; not sent unless set; `ecc` in the status).
- FM audio processor in the simulated multiplex of `synwave-fm` (`src/audio.rs`, guide in `docs/PROCESSOR.md`): audio from a file or two tones through a low cut, a slow level control, a five band compressor, pre-emphasis of 50 or 75 microseconds and a look-ahead peak limiter. Each part is off unless set. Tried with numbers on the host; not judged by listening.
- Lone sideband stereo (`stereo_mode = ssb`) in the simulated multiplex, off unless set; with the limiter on, the audio part of the multiplex is limited too. Not tried with a receiver.
- SCA subcarrier in the simulated multiplex, off unless set, with a tone, silence or a file of samples.
- New figures in the FM status: `quadrature_db`, `sca_deviation_hz`, `stereo_mode`, `processing` (levels, gain of the level control and reductions) and `cpu`. `synwave-fm --cost SECONDS` says how much processor time the signal takes.
- `input_retry` also covers `primary_path2` and `backup_path2`: the path that is open carries the source while the other one is tried again every 5 seconds.
- Fixed: a source with two paths was not read from its second path while the first one could not be opened.

## [0.0.4] - Installable package for the compute module

- Package build (started by hand) with `synwave-fm` and `synwave-broadcastd` for ARM64, to be signed and installed by the install command of SYNWAVE-OS.

## [0.0.3] - Emergency warning on FM and sturdier audio sources

- Emergency warning in `synwave-fm`, off unless switched on: while its file says `on`, the RDS data carries programme type 31, TP, TA and the message as radio text; the data underneath comes back afterwards. Tried on the simulated signal only.
- Emergency audio for the warning (`ews_audio`): a two-tone signal or a file of samples in the place of both channels of the simulated signal. Off unless set (RDS only).
- The service status says for every source how long ago its last sound packet came (`silent_ms`) and, for `tcp`, whether it is connected.
- The TCP output can be limited to named reader addresses (`output_tcp_from`), off unless set; refused connections are counted.
- `input_retry` keeps the service running when a source cannot be opened at start and tries it again every 5 seconds. Off unless set.
- UECP frames can be filtered by site and encoder address (`uecp_site`, `uecp_encoder`), off unless set: every address is taken. The status counts the frames of another address. Tried with frames written after the specification.
- The FM status gives the measured figures under the names of the FM telemetry, as SYNWAVE-RF-ANALYZER does, so that both can be compared: `deviation_peak_hz`, `power_dbr`, `pilot_deviation_hz`, `pilot_frequency_hz`, `rds_deviation_hz` (they replace `peak_hz`, `pilot_hz` and `rds_hz`) and `ms` in the RDS data (it replaces `music`). `rds_deviation_hz` is `null` without RDS blocks.
- FM measurements of a multiplex signal (`synwave-fm`, `src/mpx.rs`): peak deviation and time above 75 kHz, modulation power over 60 seconds, pilot level and frequency, level of each stereo channel, and the RDS carrier, block counts and data (PI, name, radio text, type, flags). Off unless switched on; on a built-in simulator or on a file of samples, not compared with an instrument. See `docs/FM.md`.
- UECP input (`src/uecp.rs`) that changes the RDS data by TCP or UDP, from named addresses only. Off unless switched on; tried with frames written after the specification, not with an automation system.
- Fixed: a forced choice of source is kept while the control file cannot be read, and an emergency file without a sound EDI packet is refused at start instead of sending nothing when both sources fail.
- CI: the CodeQL actions are updated to their current revision.

## [0.0.2] - Multicast sources and a filter by sender address

- CI: a push starts the workflow only on `main`, so a pull request is checked once.
- Filter of the `udp` and `tcp` inputs by sender address (`primary_from`, `backup_from`, `primary_path2_from`, `backup_path2_from`), off unless set; the status counts what was refused. Tried over the loopback address only; nothing tried on real hardware.
- The example settings had line breaks written as `\n` inside their comments.
- README (eight languages) and architecture page: multicast `udp` sources, and the number of automated tests of the CI.
- A `udp` source at an IPv4 multicast address is received by joining the group, on the interface named by `multicast_interface`. Tried with a simulated source over the loopback address only.
- The project manifest and the texts of the README files (eight languages) describe what the repository does today in place of calling it a skeleton.
- README (eight languages): the quick facts give the number of automated tests. The list of repositories includes SYNWAVE-IOS.

## [0.0.1] - Supervision service, input switching and redundant paths

- Repository skeleton: Selection of primary, backup or silence from the health of the sources; tests.

### Fixed

- A packet numbered before the first one seen (a slower second path at the start) no longer lowers the count of lost packets.
- Tests of the inputs and outputs at their limits and across cuts: address parsing, the largest AF payload, cut files, file pacing after a pause, a TCP source that reconnects, the rolling output file and the limit and slow readers of the TCP output. Temporary files and the loopback address only.

### Added

- A second network path for the primary and the backup source (`primary_path2`, `backup_path2`, `redundancy_window`), joined packet by packet, once and in order, and a second output address (`output_udp2`). Tried on the host and over the loopback address only.
- Sequence and loss statistics of the sources (`src/link.rs`): lost, repeated, late and restarted numbering in the state, and figures for each path.
- Tests with simulated paths that lose, repeat, delay, damage and truncate packets from a fixed seed, checking that what either path brought intact comes out once and in order.
- Table in `docs/RUNNING.md` of what is and is not implemented of EDI (PFT and its protection are not reassembled here).
- Supervision and switching service `synwave-broadcastd` (`src/bin/synwave-broadcastd.rs`, `src/service.rs`, guide in `docs/RUNNING.md`): settings file, EDI from a primary and a backup source (UDP, TCP or looped file), the existing supervision rules, emergency file, output to a file, TCP or UDP (off by default) with continuous sequence numbers, control file, state file and clean stop. Laboratory use only; not tried with equipment of others.
- Host tests of the service with temporary files and the loopback address.
- Supervision of the two inputs of a service (`src/supervision.rs`): health of each input from the frames that arrive (stale input, silence, damaged frames, recovery time), the switch between primary, backup and silence, optional stay on the backup and a forced source; rules in a text file (`docs/examples/supervision.conf`). Simulated time and reports only; nothing reads a network or switches equipment.
- Exhaustive tests of the source selection: the whole table of nine health combinations, a healthy primary always winning, the backup chosen only when healthy, silence only when no source is healthy, and an unknown source behaving like a faulty one.

### Changed

- README (eight languages) brought up to date from the shared sources: what is here today and the features row of the status table now say what is in the repository.
- The name and e-mail of the author are now in the file headers and in an author section of the README in the eight languages.
- README (eight languages): SYNWAVE-UPDATER added to the related repositories.
- The workflows use the newer pinned versions of the actions they call.
