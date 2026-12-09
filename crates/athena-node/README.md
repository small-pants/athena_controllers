# athena-node

The plumbing every Athena ESP32-C6 node needs, built once. A node's
`main` calls `athena_node::hw::start` with its node id and CAN pins, then
spawns its own tasks. See nodes/demo for a complete example.

| Module | Pure (host-tested) | On the ESP32-C6 (`hw::…`) |
|---|---|---|
| CAN | `txqueue` (drop policy), `freshness` | `can`: TWAI at 500 kbit/s, decoded frames on a pub-sub channel, per-ID freshness, bounded TX queue, bus-off recovery |
| Heartbeat | `power` (PWR authoritative, others echo, PARKED when stale) | `heartbeat`: HEARTBEAT every 100 ms; `power`: power-state watch and the `enter_parked()` hook |
| Faults | `faults` (fixed-size registry) | `faults`: shared registry, every change logged |
| Watchdog | `supervisor` (per-task deadlines) | `supervisor`: TIMG1 MWDT at 1 s, fed only while every task checks in |
| Reset reason | `reset` (cause + panic flag → appendix enum) | `reset`: RTC-memory panic flag, panic handler that logs and resets |
| Settings | `settings` (range check, rate limit) | `settings`: sequential-storage on the `settings` partition |

No `unwrap`, `expect` or `panic!` (clippy denies them).

Sleep isn't implemented: `hw::power::enter_parked()` is the hook, waiting on
SPEC.md's open question about waking on CAN traffic.

```sh
cargo test -p athena-node                                    # pure parts, on the host
cargo clippy -p athena-node --target riscv32imac-unknown-none-elf -- -D warnings
```
