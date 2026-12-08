# nodes

One firmware crate per ESP32-C6 node (OVHD, CNSL, ENG, PWR), built for
`riscv32imac-unknown-none-elf`. Add each to the workspace `members`, never to
`default-members`, so `cargo test` at the root stays a host-only build.
