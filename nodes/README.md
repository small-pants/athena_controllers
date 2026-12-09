# nodes

One firmware crate per ESP32-C6 node (OVHD, CNSL, ENG, PWR), built for
`riscv32imac-unknown-none-elf`. Add each to the workspace `members`, never to
`default-members`, so `cargo test` at the root stays a host-only build.

Each node has its own `.cargo/config.toml` (target and probe-rs runner with
its `partitions.csv`), `build.rs` (linker scripts) and calls
`athena_node::hw::start`. nodes/demo is the template; nodes/ovhd is the
first real node.
