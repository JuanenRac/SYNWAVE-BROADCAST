# SYNWAVE-BROADCAST architecture

Scheduling and coordination of the services on air: profiles, continuity and failover.

It coordinates the server and the signal chain through contracts. It does not generate signal samples.

Flow: Operator (schedules) -> SYNWAVE-BROADCAST (continuity rules) -> Server and chain (by contract).

## Input supervision

`src/supervision.rs` decides the health of an input from what the caller reports about each frame (time of arrival, level, damaged or not). An input with no frame for `stale_after_ms` is faulty at once; silent or damaged frames make it faulty after `fail_after_ms`; it is healthy again only after `recover_after_ms` of good frames. Until then it is unknown and does not go on air. The supervisor returns to the primary when it recovers, unless `return_to_primary` is off. An operator may force a source, which is used only while it is healthy, or force silence. The rules are read from a text file, see `docs/examples/supervision.conf`. Time is given by the caller: the module is exercised on a simulated clock and is not connected to the server or to the signal chain.

## Two paths and statistics

`src/link.rs` follows the AF sequence numbers of a source and joins two network paths that carry it. Its tests send packets over simulated paths that lose, repeat, delay and damage them from a fixed seed. See `docs/RUNNING.md`.

## Service

`synwave-broadcastd` connects the supervision to EDI inputs and outputs (`src/service.rs`, `src/transport.rs`, `src/af.rs`). See `docs/RUNNING.md`. The rules in `supervision.rs` themselves read no network.

## Today

A Rust crate that supervises the primary and backup inputs of a service (stale, silent or damaged frames, recovery time), picks the primary, falls back to the backup and stays silent when neither is healthy, and a service that connects it to EDI inputs and outputs, with host tests. It is not connected to the server or tried on equipment. A source can also arrive over two network paths, joined packet by packet, with loss statistics; tried on the host and over the loopback address only. A `udp` source at an IPv4 multicast address is received by joining the group; tried with a simulated source over the loopback address only. A `udp` or `tcp` input can be limited to named sender addresses (off unless set; a filter, not an authentication). The FM program (`synwave-fm`) measures a multiplex signal, takes RDS changes by UECP and can put an emergency warning over the RDS data, with optional audio in the simulated signal; all off unless switched on, nothing transmitted. The simulated multiplex can also take audio through a processor (level control, five band compressor, pre-emphasis, look-ahead limiter), send the stereo difference on one sideband and add an SCA; each part is off unless set, the sound has not been judged by listening.

![Architecture](../images/architecture.svg)
