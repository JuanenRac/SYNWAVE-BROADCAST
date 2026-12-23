# Running the supervision and switching service

`synwave-broadcastd` takes the EDI of a primary and a backup source, supervises both and hands on the packets of the one on air. It is a tool for a laboratory: nothing is transmitted, and it has not been used with equipment of others.

```sh
cargo build --release
target/release/synwave-broadcastd --config docs/examples/broadcastd.conf --check
target/release/synwave-broadcastd --config docs/examples/broadcastd.conf
```

The settings are explained in `docs/examples/broadcastd.conf`; the rules of the supervision in `docs/examples/supervision.conf`.

- Sources: `udp:` (one AF packet in each datagram, PFT is not reassembled here), `tcp:` (the service listens) or `file:` (looped, one packet every 24 ms).
- A packet with a wrong CRC is damaged and is not handed on. A packet whose sub-channel bytes are all zero counts as silence. This looks at the coded bytes only: a source that codes silent audio is not detected.
- While neither source is healthy nothing is sent, or `emergency_file` is looped.
- The sequence numbers of the output are given by this service, so a switch leaves no gap in them. Time stamps and frame counts inside the packets are passed on unchanged: the two sources must come from the same multiplex clock for a receiver not to notice the switch.
- `control_file` holds one word: `auto`, `primary`, `backup` or `silence`.

To check the output, set `output_file` and read it with `dablin -f edi on_air.edi` (dablin is not part of SYNWAVE; this check has not been done yet).

## Stop, supervision and state

SIGINT or SIGTERM stops the service after the frame in hand; output files stay complete. The status file is one line of JSON, replaced in one step, so another program can read it at any moment. Example systemd units are next to the example settings in `docs/examples`.
