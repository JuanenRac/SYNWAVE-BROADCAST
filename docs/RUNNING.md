# Running the supervision and switching service

FM measurements and the UECP input are another program, `synwave-fm`: see [FM.md](FM.md).

`synwave-broadcastd` takes the EDI of a primary and a backup source, supervises both and hands on the packets of the one on air. It is a tool for a laboratory: nothing is transmitted, and it has not been used with equipment of others.

```sh
cargo build --release
target/release/synwave-broadcastd --config docs/examples/broadcastd.conf --check
target/release/synwave-broadcastd --config docs/examples/broadcastd.conf
```

The settings are explained in `docs/examples/broadcastd.conf`; the rules of the supervision in `docs/examples/supervision.conf`.

- Sources: `udp:` (one AF packet in each datagram, PFT is not reassembled here; an IPv4 multicast address is joined as a group, on `multicast_interface` if set), `tcp:` (the service listens) or `file:` (looped, one packet every 24 ms).
- A packet with a wrong CRC is damaged and is not handed on. A packet whose sub-channel bytes are all zero counts as silence. This looks at the coded bytes only: a source that codes silent audio is not detected.
- While neither source is healthy nothing is sent, or `emergency_file` is looped.
- The sequence numbers of the output are given by this service, so a switch leaves no gap in them. Time stamps and frame counts inside the packets are passed on unchanged: the two sources must come from the same multiplex clock for a receiver not to notice the switch.
- `control_file` holds one word: `auto`, `primary`, `backup` or `silence`.

To check the output, set `output_file` and read it with `dablin -f edi on_air.edi` (dablin is not part of SYNWAVE; this check has not been done yet).

## Filter by sender address

Off unless set. `primary_from`, `backup_from`, `primary_path2_from` and `backup_path2_from` name the addresses (up to eight, numbers, no ranges) that the `udp` or `tcp` input of that name takes packets from. A datagram from another address is dropped; a `tcp` connection from another address is closed and the one in use is kept. The status then carries `refused` for that source. A filter on a source without a network input is refused at start.

It is not an authentication: the sender address of a UDP datagram can be forged. Keep the inputs on a network of their own. Tried over the loopback address only.

## Readers of the TCP output

Off unless set. `output_tcp_from` names the addresses (up to eight) a program may connect to `output_tcp_listen` from; another one is closed at once and counted in `tcp_refused`. Without it every program that reaches the port can read the output. It is not an authentication.

## A source that is not there yet

`input_retry = on` (off as it comes) keeps the service running when the primary or the backup cannot be opened at start, for example before the network has its address: it is tried again every 5 seconds, shows `"open":false` in the status and counts as an alarm until then. The same goes for `primary_path2` and `backup_path2`: while one of the two
paths of a source cannot be opened, the other one carries it, the path that waits shows `"open":false` in `paths` and counts as an alarm.

Every source in the status has `silent_ms`, the time since its last packet with a right CRC (`null` before the first), and a `tcp` source `connected`, whether its other end is there.

## Two network paths

A `udp` or `tcp` source can arrive twice: `primary_path2` and `backup_path2` add the second path. Both must carry the same packets of one source. A packet that either path brings is handed on once and in order; a missing one is waited for until `redundancy_window` later ones are held. With two paths only packets with a right CRC are taken, and a damaged one is counted against its path, not against the source. `output_udp2` sends the output to a second address as well.

For every source the status shows `lost`, `duplicated`, `reordered` and `restarts` from the AF sequence numbers, and with two paths the packets, damaged packets and losses of each. A packet lost at the very end of a stream cannot be counted.

## What is and is not implemented of EDI

| Item | State |
|---|---|
| AF layer of ETSI TS 102 821: cutting a stream, sequence number, CRC | implemented |
| PFT layer (fragments and Reed-Solomon protection) | not implemented here; SYNWAVE-MUX has it |
| TAG items | only `est<n>` data is looked at, to tell blank data |
| Two-path joining | a method of this project, not part of the specification |

Nothing has been exchanged with equipment or software of others.

## Stop, supervision and state

SIGINT or SIGTERM stops the service after the frame in hand; output files stay complete. The status file is one line of JSON, replaced in one step, so another program can read it at any moment. Example systemd units are next to the example settings in `docs/examples`.
