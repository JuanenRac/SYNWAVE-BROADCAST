# FM measurements and UECP input

`synwave-fm` measures an FM multiplex signal and takes RDS changes by UECP. **Both are off unless the settings switch them on.** It reads and reports:
nothing here reaches a transmitter or an encoder, and nothing has been tried on real hardware.

```sh
cargo build --release
target/release/synwave-fm --config docs/examples/fm.conf --check
target/release/synwave-fm --config docs/examples/fm.conf
```

## Signal

`mpx_input = synthetic` is a built-in simulator: tones of 1 kHz on the left (30 kHz of deviation) and 400 Hz on the right (15 kHz), a pilot of
6.75 kHz and an RDS of 2 kHz carrying the data of the settings and of UECP. `file:PATH` reads 32 bit floats, little endian, one channel, at
`sample_rate`, with 1.0 for 75 kHz of deviation, at most 256 MB, looped.

## Status

The status file is JSON, replaced in one step. `origin` is `SIMULATED` or `FILE`: neither is a reading of hardware.

| Field of `mpx` | What it is |
|---|---|
| `deviation_peak_hz`, `limit_hz`, `over_limit_ms` | highest deviation since the last status, the limit of 75 kHz and the time above it since the start |
| `power_dbr`, `window_s` | modulation power over the last 60 seconds or what there is of them; 0 dBr is a sine of 19 kHz of deviation (ITU-R BS.412) |
| `stereo`, `pilot_deviation_hz`, `pilot_frequency_hz` | peak deviation and frequency of the pilot; 3 kHz or more says stereo |
| `left_db`, `right_db` | level of each channel as it is in the signal (with its pre-emphasis), 0 dB being 75 kHz; only with a pilot |
| `rds_deviation_hz`, `rds_synchronised`, `rds_blocks_good`, `rds_blocks_bad` | peak deviation of the carrier at 57 kHz (`null` without blocks) and its blocks |
| `rds` | what was read: `pi`, `ps`, `rt`, `pty`, `tp`, `ta`, `ms`, `di` |

`rds_set` is what the settings and UECP asked for. `uecp` counts frames `accepted`, `rejected`, frames for an `other_address`, elements `ignored`
and senders `refused`.
RDS groups 0A and 2A are read; `ptyn` is taken by UECP and is not sent or read on the signal. The bit clock is taken from the pilot, so a
signal without pilot gives no RDS.

## Comparing with what is received

`synwave-fm` says what is generated; SYNWAVE-RF-ANALYZER says what it receives. Both give these figures under the same names and in the same units, the
ones of the `mpx` object of the FM telemetry (`fm-telemetry.schema.json` of SYNWAVE-CORE):

| Name | Unit | Here | In the analyzer |
|---|---|---|---|
| `deviation_peak_hz` | Hz, peak | since the last status | in the latest block |
| `power_dbr` | dBr, ITU-R BS.412 | over up to 60 s (`window_s`) | over the measured blocks of up to 60 s (`bs412.covered_s`) |
| `pilot_deviation_hz` | Hz, peak | pilot loop | correlation at 19 kHz |
| `pilot_frequency_hz` | Hz | on the sample rate of the signal | on the clock of the receiver |
| `rds_deviation_hz` | Hz, peak | mean of the demodulated envelope | 99.9 % of the envelope, noise of its band included |

The `rds` object uses the names of the telemetry too (`pi`, `ps`, `rt`, `pty`, `tp`, `ta`, `ms`). A received figure also carries what the transmitter and
the receiver add; no tolerance between the two is declared.

The figures are a method of this project checked against its own simulator. They have not been compared with a measuring instrument.

## UECP

Off unless `uecp = on`, with `uecp_listen` (`tcp:ADDRESS:PORT` or `udp:ADDRESS:PORT`) and `uecp_from`, up to eight sender addresses. The protocol
has no authentication and an address can be forged over UDP: keep it on a network of its own or a VPN. A frame is applied whole or not at all;
one with a bad length or check word, or with an element not known, is refused and counted. It only writes RDS data.

| Element | Code |
|---|---|
| PI, PS, TA and TP, DI, music and speech, PTY, radio text, PTYN | 0x01, 0x02, 0x03, 0x04, 0x05, 0x07, 0x0A, 0x3E |

Only data set 0 and programme service 0 are applied; other ones and the alternative frequencies (0x13) are counted as ignored. No answer is sent
back. It has not been tried with an automation system.

Every frame has a site address (1 to 1023) and an encoder address (1 to 63). As it comes, frames of every address are taken. `uecp_site` and
`uecp_encoder` (up to eight numbers each, set one, both or none) name the own ones: a sound frame for another site or encoder changes nothing and is
counted as `other_address`. The address 0 of a frame means all sites or all encoders and is always taken.
