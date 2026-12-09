# Demo node

Proves athena-node on an ESP32-C6 devkit before any real node is built.

It joins the Athena bus as **node id 15**. Ids 1-7 belong to ENG, PWR,
OVHD, CNSL, DISP, HVAC and CLUS (CAN appendix, Node ids) and 15 is unused,
so the demo can sit on the real bus. Its HEARTBEAT goes out on **0x70F**.

What it does:

- Sends HEARTBEAT every 100 ms: power state, last reset reason, uptime,
  firmware version (from `Cargo.toml`), active fault count.
- Logs every decoded frame over defmt.
- Raises fault `PWR_HEARTBEAT_STALE` while PWR's heartbeat is missing or
  stale, and reports power state PARKED (with no PWR on the bench that's
  the normal state, so expect a fault count of 1).
- Counts its boots in the `settings` flash partition and logs the count.
- Runs the supervisor and hardware watchdog (1 s).

## Hardware

- ESP32-C6 devkit, USB to the computer (probe-rs flashes and reads logs
  over the built-in USB-JTAG).
- SN65HVD230 3.3 V CAN transceiver board:
  - 3V3 and GND from the devkit
  - D (TXD) ← **GPIO6**
  - R (RXD) → **GPIO7**
  - CANH / CANL to the bus, plus GND to the bus ground
- Bus termination as in tools/can-sim/README.md. With just the demo and a
  can-sim adapter on the bench, the two are the two ends: 120 Ω at each
  (many SN65HVD230 boards have one fitted; check with a meter: about 60 Ω
  between CANH and CANL with power off).

A CAN controller needs at least one other node to acknowledge its frames,
so run can-sim on the bus as well (its adapter acknowledges).

## Build and flash

From this directory (the runner uses `partitions.csv` here):

```sh
cargo run --release                    # normal
cargo run --release --features hang    # a task hangs after 10 s
cargo run --release --features panic   # panics after 10 s
```

Needs `probe-rs` (a version with `--idf-partition-table`). To build only:
`cargo build --release`.

## Verify with can-sim

In another terminal (see tools/can-sim/README.md for `--bus`):

```sh
cargo run -p can-sim -- --bus socketcan:can0 monitor
```

1. **Heartbeat at 100 ms.** The heartbeat table shows a `node 15` row with
   PERIOD about 100 ms, not STALE, reset reason `power-on` after plugging in
   (or `unknown`/`software` after a debugger reset), FW 0.1.
2. **Watchdog.** Flash with `--features hang`. After 10 s the log says the
   task is hanging, then "task misbehave missed its deadline: not feeding
   the watchdog"; about 1 s later the chip resets. The `node 15` row's
   reset reason changes to **watchdog**, and the cycle repeats every ~11 s.
3. **Panic.** Flash with `--features panic`. After 10 s the log shows the
   panic message and the chip resets; the reset reason is **panic**.

Each of these keeps the reset reason until the next reset, so it's visible
in every heartbeat in between.
