# OVHD: overhead panel node

SPEC.md, "Overhead panel node (OVHD)". Node id 3, HEARTBEAT 0x703.

OVHD does the following:
- Reads every overhead control and sends OVHD_SWITCHES (every 50 ms and
  on change), OVHD_ANALOG (every 100 ms) and HVAC_CMD (every 100 ms and on
  change).
- Lights the korries, annunciators and backlights.
- Draws the CABIN/SET and DC VOLTS readouts.

It decides nothing about loads: PWR does ("Who decides what").

| Where | What |
|---|---|
| `athena_logic::ovhd` | All the rules, host-tested; the tests are named after SPEC.md lines |
| `src/board.rs`, `PINS.md` | The wiring (**provisional**): every pin, expander input and lamp channel, in one file |
| `src/inputs.rs` | Expanders (interrupt plus 20 ms poll), TEMP encoder (PCNT), pots (ADC) → logic |
| `src/panel.rs` | CAN → logic; logic → CAN every 10 ms; climate selection → flash |
| `src/lamps.rs` | Logic → PCA9685 every 20 ms |
| `src/display.rs` | Logic → the two ST7789 readouts every 100 ms (only changed digits are redrawn) |

All five tasks check in with the athena-node supervisor; a stuck task stops
the watchdog being fed, and the chip resets.

## Behaviour worth knowing

- **Outputs off at boot:** the PCA9685's OE line is pulled high, so a
  reset blanks every lamp. It goes low only once the inputs have debounced
  and a lamp state has been written. Nothing is sent on CAN before then.
- **PARKED:** every lamp and display backlight is off. With no PWR
  heartbeat, athena-node reports PARKED, so on the bench can-sim has to
  play PWR (the scenarios below do).
- **Legends:** the HVAC legends and A/C COMP follow HVAC_STATUS, not the
  presses, and go dark when it's stale (1 s); CABIN then shows dashes.
  PREHEAT, SHORE CONNECTED and REAR DEF follow PWR_STATUS and go dark when
  it's stale (0.5 s). LOW PRESS lights after the aux fuel channel (5) has
  been ON or AUTO-ON with ENG_SLOW's low-pressure flag set for more than
  2 s.
- **HVAC OFF:** a press toggles the whole system. While off, AUTO, DEFROST,
  the TEMP push (which acts as AUTO) or a FAN change turns it back on with
  that selection on. The other korries and TEMP change their stored
  selection and leave the system off.
- **Between positions:** a selector sends its Invalid value. FAN has no
  Invalid in HVAC_CMD, so it keeps its last position. LIGHTS between
  positions counts as BRT.
- **Missing expander:** its controls read as open (Invalid, or OFF for
  single-contact toggles) and its fault is raised until it answers again.
- **Pots:** their levels follow the knobs with ignition on and are held
  when PARKED.
- **Flash writes:** they block the CPU for tens of ms, and display redraws
  for a few. The climate selection is written at most once per 10 s, and
  only when it changed.

## Settings (flash partition `settings`)

| Key | Setting | Range | Default |
|---|---|---|---|
| 1 | Set temperature, °F | 60–85 | 70 |
| 2 | Climate selections (HVAC_CMD byte 2 bits) | 0–127 | AUTO |
| 3 | LIGHTS BRT level, permille | 100–1000 | 1000 |
| 4 | LIGHTS DIM level, permille | 10–1000 | 250 |

A stored value out of range falls back to its default and raises
`SETTINGS_INVALID`.

## Faults (in the heartbeat's fault count, named in the log)

| Code | Fault |
|---|---|
| 0x100–0x103 | Expander U1–U4 not answering |
| 0x110 | Lamp driver (PCA9685) not answering: all lamps off |
| 0x120 / 0x121 | CABIN/SET / DC VOLTS display failed |

## Build and flash

```sh
cd nodes/ovhd
cargo run --release
```

## Bench test

Wire OVHD's transceiver and can-sim's adapter as in nodes/demo/README.md.
The real PWR must be off the bus; can-sim plays it at IGNITION. With a
single MCP23017 on the breadboard, set its address jumpers to the expander
under test (PINS.md, "Bench").

1. **Every switch:** reset OVHD, then
   `can-sim --bus <bus> play tools/can-sim/scenarios/ovhd/switches.toml`.
   This is a 70-item checklist: every position of every switch and
   selector, "invalid" between positions, the press counters, LIGHTS and
   the pot ends. Work through the panel in any order and each PASS line
   appears as you go. Hold LIGHTS at TEST: everything lights at full.
   `can-sim monitor` in another terminal shows the same frames live (with
   SocketCAN; a serial adapter can only be opened once).
2. **Legends follow HVAC:**
   `can-sim --bus <bus> play tools/can-sim/scenarios/ovhd/hvac_loop.toml`.
   can-sim plays HVAC and copies every HVAC_CMD into HVAC_STATUS. The NOTE
   lines tell you what to press and what to look for, including the
   legends going dark when HVAC_STATUS stops.
3. **With the real HVAC controller** on the bus:
   `can-sim --bus <bus> play tools/can-sim/scenarios/ovhd/with_hvac.toml`.
   Pressing HVAC OFF must turn the system off (OFF applied, blower 0) and
   light the OFF legend; pressing it again turns it back on.
