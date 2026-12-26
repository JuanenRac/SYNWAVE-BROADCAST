# FM audio processor, lone sideband stereo and SCA

These parts work inside the simulated multiplex of `synwave-fm` (see [FM.md](FM.md)). **Each one is off unless its switch in the settings turns it
on.** They run on numbers only: nothing is transmitted, the sound has not been judged by listening, nothing has been compared with an instrument and
nothing has run on SYNWAVE hardware or on the compute module.

They need `mpx_measure = on`, `mpx_input = synthetic` and, for the processor, a `sample_rate` that is a multiple of 48000 (192000 as it comes).

## Audio

`audio_input = tones` (1 kHz on the left, 400 Hz on the right) or `file:PATH`: 32 bit floats, little endian, two channels interleaved at 48000
samples a second, -1 to 1 being full scale, looped, at most 256 MB. It is not a live input: no sound card and no network audio is read.

## Chain

| Step | Key that turns it on | What it does |
|---|---|---|
| Low cut | `low_cut_hz` (20 to 100) | second order high pass |
| Level control | `agc = on` | slow gain towards `agc_target_db`, at most `agc_range_db`, kept as it is below `agc_gate_db` |
| Multiband compressor | `multiband = on` | five bands with fourth order Linkwitz-Riley crossovers and a flat sum, both channels linked |
| Drive | `drive_db` | gain into the limiter |
| Change of rate | always, when the audio goes through | to `sample_rate`; passes 15 kHz and stops 19 kHz |
| Pre-emphasis | `preemphasis_us` (50 or 75) | first order boost, within 0.35 dB of the analogue curve up to 15 kHz |
| Limiter | `limiter = on` | looks `limiter_lookahead_ms` ahead; no sample passes full scale |

The values of each block are in [`examples/fm.conf`](examples/fm.conf). Those of the bands take one number for all five or five numbers separated by
commas, from the lowest band. They are starting points, not tuned values. There is no clipper, no phase rotator, no presets and no change on air.

Full scale is `audio_deviation_hz` of the main carrier: as it comes, 75 kHz less the pilot, the RDS and the SCA. With the limiter off nothing keeps
the audio inside it; the status says how long the multiplex was above 75 kHz (`over_limit_ms`). The limit is on the samples: peaks between two
samples are not limited, and there is no power control of ITU-R BS.412.

## Lone sideband stereo

`stereo_mode = ssb` sends only the lower sideband of the difference of the channels, at twice its level, so a receiver that demodulates both
sidebands gets the same channels. `dsb` (as it comes) sends both. The single sideband is made with two chains of all pass filters: at 192 kHz the
upper sideband stays more than 40 dB below the lower one in the host tests (1 and 10 kHz); below about 200 Hz it is suppressed less, which changes the
spectrum but not the channels received. The phase of the audio is turned by the same filters, and peaks can grow: with `limiter = on` the audio part
of the multiplex is limited a second time. It has not been tried with a receiver.

## SCA

`sca = on` adds a subcarrier frequency modulated by `sca_audio` (`tone`, `silence` or `file:PATH`: 32 bit floats, one channel, 48000 samples a
second). `sca_frequency_hz` is 60000 to 99000 (67000 as it comes) and must be 10000 under half the sample rate (92000 needs 384000),
`sca_deviation_hz` what it gives to the main carrier (5000) and `sca_fm_deviation_hz` its own deviation (4000). The sound goes through a simple low
pass; no pre-emphasis and no noise reduction are applied to it.

## Figures

The status carries `stereo_mode`, `processing` (`input_peak_dbfs`, `output_peak_dbfs`, `agc_gain_db`, `band_reduction_db`,
`limiter_reduction_db`, `non_finite`; `null` while the audio does not go through the processor) and, in `mpx`:

| Field | What it is |
|---|---|
| `quadrature_db` | what is in quadrature on the 38 kHz subcarrier against what is in phase: very low with both sidebands, about 0 with one |
| `sca_deviation_hz` | level of the subcarrier at `sca_frequency_hz` (`null` while `sca` is off); a filter of 7.5 kHz takes it, so a wide modulation reads a little low |

## Processor time

```sh
target/release/synwave-fm --config my.conf --cost 60
```

works 60 seconds of signal as fast as it can and prints the time to make it and to measure it as a share of the time of the signal, on one core. The
status carries the same as `cpu` while the program runs. Nothing has been measured on the compute module.
