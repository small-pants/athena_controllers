# can-sim

A laptop program that joins the Athena CAN bus through a USB-CAN adapter. It
can play any node, watch the bus, and run scripted tests that pass or fail.
Every frame is encoded and decoded with
[athena-can](https://github.com/small-pants/athena_can), so can-sim and the
nodes agree on every bit.

```sh
cargo run -p can-sim -- --bus <bus> <command>
```

`--bus` (or the `CAN_SIM_BUS` environment variable) picks the adapter:

| Bus | Where | Example |
|---|---|---|
| `socketcan:<iface>` | Linux: candleLight adapters (appear as `can0`), virtual `vcan0` | `--bus socketcan:can0` |
| `slcan:<serial port>` | macOS, Windows, Linux: CANable with slcan firmware | `--bus slcan:/dev/cu.usbmodem1101`, `--bus slcan:COM3` |
| `mem` | In-process loopback, for trying things out and for can-sim's tests | `--bus mem` |

The bus runs at 500 kbit/s. If the adapter is missing, can-sim says so and
exits with code 2.

## Adapter setup

**Linux with candleLight firmware (recommended on Linux).** The kernel's
gs_usb driver makes the adapter a SocketCAN interface. Bring it up at the
Athena bitrate each time it's plugged in:

```sh
sudo ip link set can0 up type can bitrate 500000
cargo run -p can-sim -- --bus socketcan:can0 monitor
```

For a virtual bus with no hardware (two can-sim instances, or can-sim plus
`candump`):

```sh
sudo modprobe vcan
sudo ip link add dev vcan0 type vcan
sudo ip link set vcan0 up
```

**macOS and Windows with slcan firmware.** Flash the CANable with its slcan
firmware. It appears as a serial port (`/dev/cu.usbmodem…` on macOS, `COMn`
on Windows; Device Manager shows which). can-sim sets 500 kbit/s and opens
the channel itself:

```sh
cargo run -p can-sim -- --bus slcan:/dev/cu.usbmodem1101 monitor
cargo run -p can-sim -- --bus slcan:COM3 monitor
```

slcan also works on Linux (`--bus slcan:/dev/ttyACM0`; your user needs to be
in the `dialout` group).

## Wiring the adapter to the bus

Connect three wires: **CAN_H**, **CAN_L** and **GND** (the adapter's ground
to the bus's CAN ground). Twist CAN_H and CAN_L together.

The bus needs exactly two 120 Ω terminators, one at each physical end, and
nowhere else. With power off, CAN_H to CAN_L should measure about 60 Ω.

- **Adapter in the middle of the bus** (the car, or a bench harness that
  already has both terminators): no terminator in can-sim's cable, and the
  adapter's own terminator (jumper or switch on the CANable) off.
- **Adapter at one end of the bus**: turn the adapter's terminator on (or
  fit 120 Ω across CAN_H and CAN_L in its cable), and the far end needs its
  own.
- **Bench with just the adapter and the HVAC controller**: HVAC has no
  terminator (it's a mid-bus drop), so the adapter's terminator goes on and
  a 120 Ω resistor goes across CAN_H and CAN_L at the HVAC end. HVAC's
  connector (DTM04-4P): pin 1 CAN_H, pin 2 CAN_L, pin 3 CAN_GND.

## Commands

### monitor

```sh
can-sim --bus socketcan:can0 monitor [--log bus.log]
```

A live table, redrawn four times a second: one row per message ID with its
latest fields, measured period, frame count, and **STALE** when the message
is overdue by the spec's rule (5 periods, at least 500 ms; HVAC_CMD 1 s),
taken from athena-can. Heartbeats get their own table: node, power state,
reset reason, uptime, firmware version and active fault count; a
heartbeat from a node id athena-can doesn't name (0x708-0x7FF, such as the
demo node's 0x70F) is decoded too and shows as `node <id>`. Unknown IDs
and frames that fail to decode are listed with counts; nothing is dropped
silently. With output piped to a file, it prints one decoded line per frame
instead.

`--log` also writes every frame in candump `-L` format, which `replay`,
`canplayer` and SavvyCAN read.

### send

```sh
can-sim --bus mem send HVAC_CMD set_temperature=21.0C auto=true fan=AUTO upper=true lower=true
```

One frame from named fields; unset fields are 0. Values are physical, in
the field's unit, with an optional unit suffix (`21.0C`, `12.6V`,
`12600mV`, `1.5kPa`), an enum label (`AUTO`, `INT 1`, `watchdog`), `true` /
`false`, or `invalid` for the invalid marker. For a multiplexed message the
fields given pick the group.

### play

```sh
can-sim --bus socketcan:can0 play tools/can-sim/scenarios/hvac/
can-sim --bus socketcan:can0 play tools/can-sim/scenarios/hvac/stale_hold.toml
can-sim --bus socketcan:can0 play --include-slow tools/can-sim/scenarios/hvac/
```

Runs scenario files (a directory means every `.toml` in it, in name order).
Every file is loaded and checked before anything is sent. Results print as
each check settles, then a table per scenario and a summary.

Exit code: **0** every check passed, **1** a check failed, **2** a scenario
file or the bus couldn't be opened.

### replay

```sh
can-sim --bus socketcan:can0 replay bus.log
```

Sends a candump `-L` log with its original timing.

## Names

Messages use athena-can's names (`HVAC_CMD`, `HEARTBEAT_PWR`); see
athena-can's `docs/messages.md`. Fields use athena-can's signal names in
snake_case (`OffApplied` → `off_applied`, `PreheatPressCounter` →
`preheat_press_counter`); the CamelCase form works too. A name that doesn't
exist is an error that lists the valid ones.

## Scenarios

```toml
description = "What this checks, and which SPEC.md rule"
setup = "Printed before the run; can-sim waits for Enter unless --yes"
slow = false            # true: skipped unless --include-slow
nodes = ["OVHD"]        # can-sim sends every message these nodes own, at their spec rates,
                        # including their HEARTBEAT

[state.HVAC_CMD]        # the starting field values (anything not set is 0)
set_temperature = "21.0C"
upper = true

[[step]]
at = "2s"               # from the start of the scenario; steps in time order
set = { HVAC_CMD = { off = true } }
```

Each `[[step]]` has `at` and exactly one action:

| Action | Does |
|---|---|
| `set = { MSG = { field = value, ... } }` | Change fields. Messages sent "on change" go out at once as well as on their period. |
| `press = "MSG.field"` | Add one to an event counter (wraps 15 → 0). |
| `silence = "MSG"` / `resume = "MSG"` | Stop / restart sending a message (stale testing). Resume sends at once. |
| `note = "text"` | Print the text for whoever is at the bench (things can-sim can't see, such as lamps). |
| `expect = { message = "MSG", within = "500ms", fields = { ... } }` | Pass when a frame of MSG with all those field values arrives within the time. A field can also be a range: `cabin_temperature = { min = "20C", max = "22C" }`. |
| `expect_absent = { message = "MSG", for = "2s" }` | Pass if no frame of MSG arrives for that long. |
| `expect_heartbeat = { node = "HVAC", within = "3s", reset_reason = "watchdog" }` | `expect` on that node's HEARTBEAT; any other keys are heartbeat fields. |
| `expect_period = { message = "MSG", period = "100ms", over = "3s", tolerance = "10%" }` | Pass if the mean interval is within tolerance and no gap reaches two periods. |

A played node can answer another with `[[echo]]`: every frame of `from`
that arrives copies the listed fields into `to`, which can-sim sends at its
own rate. Both fields must be the same kind (same width and values).

```toml
[[echo]]
from = "HVAC_CMD"
to = "HVAC_STATUS"
fields = { off = "off_applied", auto = "auto_applied" }
```

Durations: `500ms`, `1.5s`, `10min`, `10min 5s`. can-sim fills in sequence
counters, and a heartbeat's node id and uptime, itself; a scenario can't set
them. Everything is checked when the file loads: a misspelt message, field,
node or value is an error naming the step, never a silent no-op.

## HVAC scenarios

`scenarios/hvac/` checks the HVAC controller against SPEC.md's HVAC brief
and the HVAC_STATUS layout. can-sim plays OVHD (sending HVAC_CMD) and
watches HVAC_STATUS and HVAC's heartbeat.

| File | Checks |
|---|---|
| `boot.toml` | With no command since boot: the safe-default flags, HEARTBEAT every 100 ms, HVAC_STATUS every 200 ms. Power-cycle HVAC just before; can-sim sends nothing. |
| `off_precedence.toml` | OFF wins over AUTO, A/C, DEFROST and FAN HIGH; clearing OFF brings the selections back. |
| `defrost.toml` | DEFROST forces fresh air (RECIRC applied false) and A/C on, blower full. |
| `stale_hold.toml` | HVAC_CMD silenced: "command stale, holding" within 1.2 s, settings unchanged; resuming clears it. |
| `stale_default.toml` (slow, ~10 min) | After 10 min 5 s of silence: "safe default active", OFF unchanged. |
| `setpoint_clamp.toml` | 15.00 °C and 31.00 °C commands run as the range ends (MaxCool, MaxHeat). HVAC_STATUS has no set-point field, so the exact clamped value is checked by athena_hvac's host tests, not here. |

To run them against the real controller on the bench:

1. Wire the adapter to HVAC as above (adapter terminator on, 120 Ω at the
   HVAC end) and power HVAC.
2. `can-sim --bus <bus> monitor` should show HEARTBEAT_HVAC and HVAC_STATUS
   arriving and not STALE. Stop it with Ctrl-C.
3. Power-cycle HVAC, then at once:
   `can-sim --bus <bus> play tools/can-sim/scenarios/hvac/`
   (boot.toml runs first and needs a freshly booted HVAC that hasn't seen a
   command).
4. Add `--include-slow` for the 10-minute safe-default test.

## OVHD scenarios

`scenarios/ovhd/` is the overhead panel's bench test (nodes/ovhd/README.md).
can-sim plays PWR at IGNITION in each: with no PWR heartbeat OVHD counts as
PARKED and keeps every lamp dark, as SPEC.md requires.

| File | Checks |
|---|---|
| `hvac_loop.toml` | can-sim also plays HVAC, echoing every HVAC_CMD into HVAC_STATUS, so the korry legends follow the presses; checks HVAC_CMD every 100 ms and the OFF/AUTO presses, then stops HVAC_STATUS for 10 s (legends dark, CABIN dashes). NOTE lines say what to look at. |
| `with_hvac.toml` | With the real HVAC controller: pressing HVAC OFF turns the system off (HVAC_STATUS OFF applied, blower 0) and back on. |
| `switches.toml` | A checklist of 70 checks: every position of every switch and selector, "invalid" between positions, the three press counters, LIGHTS and the pot ends. All start together after 3 s and pass as you go, in any order (10 minutes). |

## Tests

```sh
cargo test -p can-sim
```

Unit tests cover the scenario parser (good and bad files), the scheduler on
a fake clock (periods, on-change sends, silence and resume), expectation
matching, value parsing, the slcan and candump formats, and the monitor
table. `tests/e2e.rs` plays every shipped scenario over the `mem` bus on a fake
clock: the HVAC ones against a small fake HVAC that follows the brief
(including the 10-minute one), the OVHD ones against a fake OVHD that works
the controls on cue. It also checks that a deliberately broken fake fails,
and the binary's exit codes.
