# FM measurements and UECP input

`synwave-fm` measures an FM multiplex signal, takes RDS changes by UECP and puts an emergency warning over the RDS data. Its simulated multiplex can
take audio through an audio processor, send the stereo difference on one sideband and add an SCA: see [PROCESSOR.md](PROCESSOR.md). **All are off
unless the settings switch them on.** Nothing here reaches a transmitter or an encoder, and nothing has been tried on real hardware.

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
| `quadrature_db`, `sca_deviation_hz` | see [PROCESSOR.md](PROCESSOR.md) |
| `rds` | what was read: `pi`, `ps`, `rt`, `pty`, `tp`, `ta`, `ms`, `di` |

`rds_set` is what the settings and UECP asked for. `uecp` counts frames `accepted`, `rejected`, frames for an `other_address`, elements `ignored`
and senders `refused`.
## RDS groups

Groups 0A and 2A carry the name, the flags and the radio text. Each of these goes out only when set:

| Setting | Group | Content |
|---|---|---|
| `rds_af` | 0A | alternative frequencies, method A, up to 25 from 87.6 to 107.9 MHz |
| `rds_ecc` | 1A | extended country code |
| `rds_ptyn`, or UECP element 0x3E | 10A | programme type name |
| `rds_ct = on`, `rds_ct_offset_half_hours` | 4A | date and time of this computer, once when the minute changes |

`rds_set` and `mpx.rds` give them as `af_hz` (hertz), `ecc`, `ptyn` and `ct` (local time with its offset). The instant of a clock group is not aligned with the start of the minute as IEC 62106 asks of an encoder on air: this is a simulated signal. No receiver has read these groups.

The bit clock is taken from the pilot, so a
signal without pilot gives no RDS.

## Emergency warning

Off unless `ews = on`, with `ews_file`, read once a second. Its first line is `on` or `off`; the second is the message (printable ASCII, up to 64
characters; any other character is sent as `?`, and without a message the text is `EMERGENCY ALERT`). No file means no warning. A file that cannot be
read, or a first line that is neither word, keeps what there was, so that a warning does not end by accident; it is counted in `errors`.

While a warning is on, the RDS data carries programme type 31 (alarm, IEC 62106), TP and TA set, the message as radio text with its A/B flag changed,
and no programme type name. The data of the settings and of UECP is kept underneath and comes back when the warning ends.

`ews_audio` adds audio to the warning: `off` (as it comes, RDS only), `tone` (853 and 960 Hz in turn, half a second each, 30 kHz of deviation) or
`file:PATH` (32 bit floats, one channel, at `sample_rate`, -1 to 1 being 45 kHz of deviation, looped, at most 256 MB). The audio takes the place of
both channels in the signal of the built-in simulator only, so it needs `mpx_measure = on` with `mpx_input = synthetic`; a file of samples is measured as it is.

The status carries `ews` (`null` while switched off): `active`, `audio`, `activations` and `errors`. `rds_set` is what is being sent. This is a
method of this project: it is not an emergency alert system, it was not tried with a receiver, and nothing is transmitted.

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
