# SYNWAVE-BROADCAST architecture

Scheduling and coordination of the services on air: profiles, continuity and failover.

It coordinates the server and the signal chain through contracts. It does not generate signal samples.

Flow: Operator (schedules) -> SYNWAVE-BROADCAST (continuity rules) -> Server and chain (by contract).

## Today

A Rust crate that picks the primary source, falls back to the backup and stays silent when neither is healthy, with tests.

![Architecture](../images/architecture.svg)
