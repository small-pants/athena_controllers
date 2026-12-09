# athena_controllers

Firmware and tools for the custom controllers in Athena, a 1985 Mercedes
W123 300TD restomod. [SPEC.md](SPEC.md) is the brief.

```
SPEC.md
crates/athena-io/      shared panel drivers: MCP23017, PCA9685, seven-segment readouts
crates/athena-logic/   pure decision logic, no_std, host-tested (OVHD in athena_logic::ovhd)
crates/athena-node/    shared node plumbing: CAN, heartbeat, faults, watchdog, settings
nodes/demo/            demo node (id 15) proving athena-node on a devkit
nodes/ovhd/            overhead panel node (pin map provisional: nodes/ovhd/PINS.md)
tools/can-sim/         laptop program: play nodes, watch the bus, scripted tests
```

The CAN messages come from
[athena-can](https://github.com/small-pants/athena_can), in its own repo
and shared with [athena_hvac](https://github.com/small-pants/athena_hvac).
Every crate here takes it from the workspace dependency in `Cargo.toml`,
pinned by release tag (currently `athena-can-v0.1.1`). To upgrade, read its
CHANGELOG, change the tag there, and run `cargo update -p athena-can`.

## Build and test

Needs the Rust toolchain from `rust-toolchain.toml` (stable, plus the
riscv32imac target; rustup installs it on first use).

```sh
cargo test                     # host: athena-io, athena-logic, athena-node's pure parts, can-sim
cargo clippy --all-targets -- -D warnings
cargo clippy -p athena-node -p athena-demo -p athena-ovhd --target riscv32imac-unknown-none-elf -- -D warnings
```

`cargo` at the root acts on `default-members`, which lists host crates only;
node firmware is built for its target separately. To flash a node, run
`cargo run --release` inside its directory (its `.cargo/config.toml` picks
the target and partition table); see nodes/demo/README.md.

can-sim: see [tools/can-sim/README.md](tools/can-sim/README.md).
