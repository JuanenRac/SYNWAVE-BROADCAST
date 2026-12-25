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
| `peak_hz`, `limit_hz`, `over_limit_ms` | highest deviation since the last status, the limit of 75 kHz and the time above it since the start |
| `power_dbr`, `window_s` | modulation power over the last 60 seconds or what there is of them; 0 dBr is a sine of 19 kHz of deviation (ITU-R BS.412) |
| `stereo`, `pilot_hz`, `pilot_frequency_hz` | a pilot of 3 kHz or more says stereo |
| `left_db`, `right_db` | level of each channel as it is in the signal (with its pre-emphasis), 0 dB being 75 kHz; only with a pilot |
| `rds_hz`, `rds_synchronised`, `rds_blocks_good`, `rds_blocks_bad` | the carrier at 57 kHz and its blocks |
| `rds` | what was read: `pi`, `ps`, `rt`, `pty`, `tp`, `ta`, `music`, `di` |

`rds_set` is what the settings and UECP asked for. `uecp` counts frames `accepted`, `rejected`, elements `ignored` and senders `refused`.
RDS groups 0A and 2A are read; `ptyn` is taken by UECP and is not sent or read on the signal. The bit clock is taken from the pilot, so a
signal without pilot gives no RDS.

The figures are a method of this project checked against its own simulator. They have not been compared with a measuring instrument.

## UECP

Off unless `uecp = on`, with `uecp_listen` (`tcp:ADDRESS:PORT` or `udp:ADDRESS:PORT`) and `uecp_from`, up to eight sender addresses. The protocol
has no authentication and an address can be forged over UDP: keep it on a network of its own or a VPN. A frame is applied whole or not at all;
one with a bad length or check word, or with an element not known, is refused and counted. It only writes RDS data.

| Element | Code |
|---|---|
| PI, PS, TA and TP, DI, music and speech, PTY, radio text, PTYN | 0x01, 0x02, 0x03, 0x04, 0x05, 0x07, 0x0A, 0x3E |

Only data set 0 and programme service 0 are applied; other ones and the alternative frequencies (0x13) are counted as ignored. Every frame is
taken whatever its encoder address, and no answer is sent back. It has not been tried with an automation system.
