# Athena – Custom Controller Firmware Spec

Nov 30, 2026 · @JP

## Purpose and scope

This spec defines the Rust firmware for the custom controllers in Athena, a 1980s Mercedes W123 300TD (OM617 turbodiesel, automatic) being restomodded with an airliner-style overhead panel, center console and 5 inch status display. Hand it to Claude Code as the brief for a new repository.

**How to use it with Claude Code**

1. Export this doc as Markdown and save it as `SPEC.md` in a new repo, `athena_controllers`.
2. Clone `github.com/small-pants/athena_hvac` alongside it. Ask Claude Code to read it first and copy its toolchain, HAL version, crate layout and error-handling style, so all Athena firmware looks the same.
3. The CAN message crate, `athena-can`, lives in its own repo, `github.com/small-pants/athena_can`, shared by this workspace and `athena_hvac`. Point Claude Code at it for the message API. Every crate here depends on it by release tag (`athena-can-v0.1.1` at the time of writing), never by branch; a wire-format change means a new minor release of athena-can and a deliberate tag bump here.
4. Build in the order given under Testing and bring-up. Start each task with "implement section X of SPEC.md", and ask for host-side unit tests with every logic module.
5. Treat Open questions as blockers for the parts they name only. Everything else can proceed with the defaults stated.

**In scope:** the overhead panel, console, status display, instrument cluster, engine-sensor and power-distribution controllers, the CAN protocol between them, and cruise control.

**Out of scope:** the HVAC module (already in `athena_hvac`; this spec only defines the CAN messages it must exchange), the LED drivers built into the headlamp strips, and the fire suppression system's own actuation, which stays independent of any microcontroller.

**Units:** imperial everywhere a person reads a number (°F, psi, mph, mi, mpg, gal). Internally, use SI integer fixed-point (see the CAN section) and convert only at the display.

## System architecture

Six controller nodes plus the existing HVAC module share one CAN bus. Each node reads the switches and sensors physically near it and drives the loads near it; everything else travels as CAN messages.

&#91;embedded content: controller layout · 6 nodes on one CAN bus\]

| Node | MCU | Location | Reads | Drives |
| --- | --- | --- | --- | --- |
| OVHD – overhead panel | ESP32-C6 | Inside the overhead panel | All overhead switches, selectors, dimmer pots, TEMP encoder | Korry and annunciator lamps, panel backlight PWM, two IPS readouts (CABIN/SET, DC VOLTS) |
| CNSL – console | ESP32-C6 | Behind center stack | Cruise controls, SPEED encoder, door lock buttons, seat heat selectors, REAR LOCK and BATTERY key state | SET/RES/CNCL lamps, SPD readout |
| DISP – status display | ESP32-S3 with 5 in 800×480 panel | Center stack, plate 2 | ENG/ELEC/TRIP page buttons | The display; trip computer and its flash storage |
| ENG – engine and sensors | ESP32-C6 | Cabin side of firewall | Boost, intake temp, EGT, coolant, IC water temp, outside temp, fuel level, speed pulses, battery shunt, system volts, aux fuel low-pressure switch | Cruise actuator |
| PWR – power distribution | ESP32-C6 | Next to the relay and fuse panel | Relay feedback (current or output-voltage sense per channel), door switches, wiper park switches, left and right flasher outputs, driver's door lock-position switch, AC shore-power sense, glow indicator (C130 pin 3) | Relay coils and PWM MOSFET channels for all custom loads |
| HVAC | per `athena_hvac` | Existing | Its own sensors | Its own actuators; takes commands from OVHD over CAN |
| CLUS – instrument cluster | Raspberry Pi CM5 running Linux | Inside the factory cluster case | IMU with magnetometer (I²C); everything else from CAN | 12.3 in 1920×720 cluster screen over HDMI, its backlight level |

**Bus:** classic CAN 2.0B at 500 kbit/s, 11-bit IDs, using the ESP32's TWAI peripheral and a 3.3 V transceiver (SN65HVD230 or TJA1051T/3). Terminate with 120 Ω at the two physical ends only.

**Power:** each node runs from switched or constant 12 V through its own automotive buck converter with reverse-polarity and load-dump protection. OVHD, CNSL and PWR need constant power so they can sense shore power and the BATTERY key with ignition off; they must sleep below 1 mA when the car is parked (see Power states).

**Hardwired-first rule:** anything needed to drive legally or stop the engine works with every node dead. Headlights, tail lights, brake lights, turn signals, hazards, horn, the engine stop, the battery cutoff, the shore-power auto-eject on cranking and fire suppression are wired so the switch drives the relay directly. The turn-signal and high-beam telltales are LEDs in the cluster bezel wired straight to their circuits, so they work while the cluster computer boots or if it fails. The node only senses their state and adds conveniences (DRL logic, lamp test, display).

## Toolchain and conventions

Use bare-metal `no_std` Rust on `esp-hal` with the Embassy async executor for the new nodes. `athena_hvac` instead runs a plain blocking 100 ms control loop (esp-hal 1.0, ESP32-C6, defmt, probe-rs); it keeps that loop, and only its crate layout and error-handling style are copied.

- **Targets:** ESP32-C6 nodes build for `riscv32imac-unknown-none-elf` on stable Rust. The ESP32-S3 display node is Xtensa and needs the `espup` toolchain.
- **Flashing and logs:** `espflash` with `defmt` or `esp-println` logging over USB.
- **Display UI:** Slint is the first choice for the ESP32-S3 RGB panel. Do a one-day spike first to prove the chosen board's panel driver works from Rust; fall back to `embedded-graphics` with a hand-written framebuffer if it does not. The small ST7789 readouts on OVHD and CNSL use the mipidsi crate with embedded-graphics over SPI. CLUS is the exception: it runs Linux, so its app (apps/clus in the repo) is std Rust using Slint's LinuxKMS backend with no desktop, SocketCAN for the bus, and runs as a systemd service on a read-only root filesystem.
- **Settings storage:** a small wear-levelled key-value store in flash (e.g. `sequential-storage`) for trip data, calibration and dimmer levels.

**Repository layout**

```
athena_controllers/
  SPEC.md
  crates/
    athena-logic/    pure state machines (wipers, DRL, timers, cruise, trip), no_std, host-tested
    athena-io/       shared drivers: debounced inputs, I2C expanders, PWM lamps, NTC tables
  firmware/
    ovhd/  cnsl/  disp/  eng/  pwr/   one binary per node, each with its own .cargo/config.toml
  tools/
    can-sim/         host program that replays and injects CAN traffic for bench testing
```

`athena-can` (message definitions, encode/decode, no_std, host-tested) is not in this workspace: it lives in its own repo, `github.com/small-pants/athena_can`, and every crate here depends on it as a git dependency pinned to a release tag (`athena-can = { git = "https://github.com/small-pants/athena_can", tag = "athena-can-v0.1.1" }`).

**Coding rules**

- All decision logic lives in `athena-logic` as plain functions or state machines with no hardware types, so it runs under `cargo test` on a laptop. Firmware crates only wire inputs to logic and logic to outputs.
- No `unwrap()` or `panic!` in firmware paths. A panic handler logs, then resets; the reset reason is reported in the next heartbeat.
- Every node runs a hardware watchdog (about 1 s) fed only from the main loop.
- Every input is debounced (20 ms for switches) and every analog reading filtered and range-checked; an out-of-range sensor reports a fault value, never a plausible number.
- Physical values cross the bus as SI integer fixed-point; only DISP and the small panel displays convert to imperial.

## CAN message set

The IDs, owners and rates below are fixed; exact bit layouts are designed in `athena-can`, which is the single source of truth and generates a Markdown table of every field. Lower IDs win arbitration, so time-critical data sits lowest.

| ID | Message | Sender | Rate | Content |
| --- | --- | --- | --- | --- |
| 0x100 | ENG\_FAST | ENG | 50 ms | Boost (0.1 kPa), intake air temp (0.1 °C), EGT (1 °C), coolant temp (0.1 °C), engine RPM |
| 0x101 | ENG\_SLOW | ENG | 200 ms | Intercooler water temp, outside temp, fuel level (0.1 % and raw sender reading), aux fuel low-pressure flag, per-sensor fault bits |
| 0x102 | SPEED | ENG | 20 ms | Vehicle speed (0.01 km/h), running total of speed pulses (u32) for trip and odometer |
| 0x110 | BATTERY | ENG | 100 ms | Volts (mV), current (0.1 A, + = charging), state of charge (0.1 %), shunt link status |
| 0x120 | CRUISE\_STATUS | ENG | 100 ms + on change | State (OFF / ARMED / ACTIVE / OVERRIDE / FAULT), set speed, fault code |
| 0x200 | OVHD\_SWITCHES | OVHD | 50 ms + on change | Position of every overhead toggle and selector as a bitfield; korry press events with a rolling counter |
| 0x201 | OVHD\_ANALOG | OVHD | 100 ms | PANEL, FLOOD and MAP dimmer levels (0–255), LIGHTS TEST/BRT/DIM |
| 0x210 | CNSL\_INPUTS | CNSL | 50 ms + on change | A/T ARM, SET/RES/CNCL events, SPEED encoder detents, seat heat L/R, LOCK/UNLOCK events, REAR LOCK and BATTERY key states |
| 0x220 | DISP\_EVENTS | DISP | on change | Trip reset, odometer offset set, fuel sender calibration step |
| 0x300 | PWR\_STATUS | PWR | 100 ms | Each load channel's state (OFF / ON / AUTO-ON / FAULT, 2–3 bits each), shore power connected, block heater on, glow active, wiper parked |
| 0x301 | PWR\_CURRENTS | PWR | 500 ms | Per-channel current, multiplexed 3 channels per frame |
| 0x400 | HVAC\_CMD | OVHD | 100 ms + on change | Set temp, OFF, AUTO, A/C, RECIRC, DEFROST, UPPER, LOWER, FAN (AUTO/LOW/MED/HIGH) |
| 0x401 | HVAC\_STATUS | HVAC | 200 ms | Cabin temp, compressor running, mode states, faults |
| 0x700 + node | HEARTBEAT | every node | 100 ms | Node id, uptime, power state, last reset reason, firmware version, active fault count |
| 0x221 | DISP\_TRIP | DISP | 1 s | Trip A distance and elapsed time, tank average, range, odometer, so CLUS shows the same figures as DISP |

**Who decides what:** PWR owns all load logic (DRL, wipers, timers, fan auto, seat heat, pumps). OVHD and CNSL only report what the driver asked for, and ENG only reports measurements, so one node holds every rule that switches a load. Cruise is the exception and runs entirely on ENG.

**Timeouts:** a message not seen for 5 of its periods (minimum 500 ms) is stale. Consumers then use the safe state in the Safety section and raise a fault that DISP shows.

**Reserved:** IDs 0x500–0x5FF belong to the instrument cluster (CLUS), which reads everything it shows from the messages above. It sends CLUS\_STATUS (0x500, 200 ms: shutdown requested or done, active day/night palette, renderer health) and CLUS\_ATTITUDE (0x501, 50 ms: road grade, roll and heading from its IMU).

## Overhead panel node (OVHD)

OVHD reads every overhead control, sends it on CAN, and lights the panel. It reads switches through I²C GPIO expanders (MCP23017, interrupt line to the ESP32) and drives lamps through PCA9685 PWM drivers, so all lamp brightness is software-controlled.

| Section | Control | Type and positions | Behaviour (logic runs on PWR unless stated) |
| --- | --- | --- | --- |
| Air conditioning | TEMP | Rotary encoder with push | Set temp 60–85 °F in 1 °F steps; push toggles AUTO. Sent in HVAC\_CMD. |
| Air conditioning | AUTO, A/C, RECIRC, DEFROST, UPPER, LOWER | Korry pushbuttons | Each press toggles; the lit legend follows HVAC\_STATUS, not the press, so the lamp shows what HVAC actually did. |
| Air conditioning | HVAC OFF | Korry pushbutton (amber OFF legend), above FAN | Each press toggles the whole climate system off or on; OFF overrides every other climate control, DEFROST included. The amber legend follows HVAC\_STATUS. While off, pressing AUTO or DEFROST, or turning FAN, turns the system back on (OVHD clears OFF). Sent in HVAC\_CMD. |
| Air conditioning | FAN | 4-position rotary: AUTO, LOW, MED, HIGH | Sent in HVAC\_CMD. |
| Air conditioning | A/C COMP | Annunciator | Lit while HVAC\_STATUS reports the compressor running. |
| Air conditioning | CABIN / SET display | 1.9 in IPS readout | Cabin temp and set temp in °F; driven by OVHD. |
| Engine start | PREHEAT (GLOW / ACTIVE) | Korry | Lamp mirrors the factory glow controller's indicator output (C130 pin 3). Press restarts a preheat cycle: PWR opens a normally-closed relay contact in the controller's run/start feed (C130 pin 1) for 1 s, so the factory controller still sets the glow time. Refused with the engine running. |
| Engine start | SHORE PWR (EJECT / CONNECTED) | Korry, blue | CONNECTED lit while AC is sensed at the inlet. Press sends EJECT; PWR pulses the eject solenoid for at most 1 s, then locks out for 5 s. The auto-eject on cranking is hardwired and does not depend on this. |
| Engine start | ENGINE RUN / CUTOFF | Guarded toggle | Hardwired to the fuel shutoff. OVHD only senses it for display. |
| Fire | ENG FIRE (PUSH / FIRE) | Guarded korry, red | FIRE lamp is driven by the fire detection circuit directly. OVHD mirrors its state on CAN and flashes nothing itself. |
| Fire | AGENT (SQUIB / DISCH) | Korry, amber | Lamps driven by the suppression system's own circuit (squib continuity, discharged). OVHD only senses and reports. |
| Electrical | DC VOLTS display | 1.14 in IPS readout | Battery volts from BATTERY, one decimal; amber below 12.2 V or above 14.8 V with engine running. |
| Electrical | LIGHTS | 3-position: TEST (momentary) / BRT / DIM | TEST lights every lamp on both panels at full brightness while held. BRT/DIM sets annunciator and korry brightness (e.g. 100 % / 25 %). |
| Pumps / cooling | AUX FUEL | Toggle ON / OFF | PWR runs the aux fuel pump when ON and the engine is running (or for a 3 s prime at ignition on). |
| Pumps / cooling | LOW PRESS | Annunciator, amber | Lit when the pump is commanded on and the pressure switch reads low for more than 2 s. |
| Pumps / cooling | INTERCOOLER | 3-position rotary: OFF, LOW, HIGH | PWR runs the intercooler pump by PWM at about 50 % / 100 % (tunable) while the engine runs. |
| Pumps / cooling | ENG FAN | Toggle ON / AUTO | ON forces the auxiliary electric fan on. AUTO runs it above about 212 °F coolant (off below 203 °F) or when HVAC requests it for the A/C condenser. Thresholds tunable. |
| Heat | REAR DEF (REAR WINDOW / ON) | Korry | Press starts a 15-minute timer; press again cancels. Lamp lit while on. Needs engine running. |
| Heat | WHEEL HEAT | Toggle ON / OFF | PWR switches the steering wheel heater; auto-off after 30 minutes. |
| Heat | MIRROR HEAT | Toggle ON / OFF | PWR switches the mirror heaters; auto-off after 15 minutes. |
| Exterior lights | HEAD | 3-position: HIGH / LOW / OFF | Hardwired to the headlamp relays. OVHD senses position for DRL logic and display. |
| Exterior lights | TAIL | Toggle ON / OFF | Hardwired; sensed only. |
| Exterior lights | FOG F | Toggle ON / OFF | PWR switches front fogs, only with TAIL or HEAD on. |
| Exterior lights | FOG R | Toggle ON / OFF | PWR switches the rear fog only with HEAD LOW/HIGH or FOG F on; it drops out when those go off and must be re-selected. |
| Exterior lights | DRL | Toggle AUTO / OFF | In AUTO, DRL is on with the engine running and HEAD off. With HEAD on it turns off. The white is dropped on the side that is blinking (see DRL and turn signals under PWR). |
| Wipers | FRONT | 5-position rotary: PARK, INT, LOW, HIGH, MIST | INT wipes once every 6 s by default; the interval is adjustable by turning INT→PARK→INT within 2 s (the time between sets the interval, like many factory systems). MIST is spring-return: one wipe per selection. Leaving any mode completes the stroke to park using the park switch. |
| Wipers | REAR | 5-position rotary: PARK, INT 1, INT 2, ON, MIST | INT 1 every 10 s, INT 2 every 4 s, ON continuous, MIST one wipe. Parks on the park switch. |
| Wipers | WASH (front, rear) | Momentary buttons | Pump runs while held (max 10 s); wiper runs while held and for 3 wipes after release. |
| Interior lights | FWD DOME, AFT DOME | 3-position: ON / DOOR / OFF | DOOR: on when any door is open, fade out over 2 s after all close, 10-minute timeout. ON: on (30-minute timeout with ignition off). |
| Interior lights | DOOR LTS | Toggle ARM / OFF | ARM: door/puddle lights on with their door open. |
| Interior lights | PANEL, FLOOD, MAP | Potentiometers | PANEL sets the overhead and console backlight PWM (OVHD and CNSL apply it locally). FLOOD and MAP set PWR's interior lamp dimming channels. Hold the last level when ignition is off. |

**Lamp brightness:** each lamp's final PWM = its own state × LIGHTS BRT/DIM level, and backlight = PANEL level. LIGHTS TEST overrides everything to 100 %.

**Displays:** every screen is an IPS LCD with its front glass optically bonded (fully laminated), which removes the reflective air gap that makes black look grey. CABIN/SET is a 1.9 in 170×320 module; DC VOLTS and the console's SPD are 1.14 in 240×135 modules. All three use the ST7789 driver over SPI, sharing one bus with a chip-select each. Draw on pure black, set backlights from the PANEL level, and switch backlights fully off in PARKED state.

## Console node (CNSL)

CNSL reads the center stack and console controls and runs the cruise and lock lamps; it switches no loads itself.

| Location | Control | Type and positions | Behaviour |
| --- | --- | --- | --- |
| Stack 1 | A/T ARM | Toggle ARM / OFF | Arms cruise. One pole signals CNSL; the other feeds the cruise power relay's coil, which switches the actuator's power (see Safety). |
| Stack 1 | SPEED | Rotary encoder | While ARMED or ACTIVE, each detent changes the set speed by 1 mph (fast spin: 5 mph). While ARMED but not active it preselects the speed shown on SPD. |
| Stack 1 | SPD readout | 1.14 in IPS readout | Set speed in mph; dim when ARMED, bright when ACTIVE, dashes when OFF. |
| Stack 1 | SET, RES, CNCL | Small korries | Events sent to ENG. SET lamp lit while ACTIVE; RES lamp lit while a resumable speed is stored; CNCL lamp flashes once on any cancel, including a brake cancel. |
| Stack 1 | HAZARD | Large lit button | Hardwired to the factory hazard circuit; not handled by firmware. |
| Stack 2 | ENG, ELEC, TRIP | Small korries beside the screen | Wired to DISP, not CNSL. |
| Stack 4 | DOORS LOCK / UNLOCK | Small korries | Send lock or unlock request; PWR pulses the electric lock actuators. The LOCK or UNLOCK lamp shows the state read from the driver's door actuator switch. |
| Stack 4 | Mirror switch | Factory part | Hardwired; not handled. |
| Stack 4 | BATTERY key | Key switch | Hardwired to the remote battery switch coil. CNSL only senses it for ELEC. |
| Stack 4 | Dual USB-C | Socket | Powered directly from a fused feed; not handled. |
| Console top | Window switches (4) | Momentary UP / DOWN toggles | Hardwired through window relays; not handled. |
| Console top | REAR LOCK | Guarded toggle LOCK / OFF | Hardwired to cut the rear door window switches; sensed for display. |
| Console top | SEAT HEAT LEFT, RIGHT | 4-position rotary: OFF, LO, MED, HI | PWR drives each seat heater by PWM at about 30 / 60 / 100 %. HI drops to MED after 10 minutes, MED to LO after 20. All off at ignition off. |

**Backlight:** CNSL applies the PANEL level from OVHD\_ANALOG to its own backlight and lamps, with the same LIGHTS TEST and BRT/DIM rules as OVHD.

## Status display node (DISP)

DISP shows three pages on an 800×480 screen and runs the trip computer; the agreed look is in `athena_status_display_pages.png` (put it in the repo's `docs/` folder). The panel is IPS with its cover glass optically bonded; backlight level follows PANEL. Style: black background, cyan labels, white values, green for normal states, amber for caution, red for warning, grey for off.

**Pages** (selected by the ENG, ELEC and TRIP buttons; the lit button marks the current page; ENG at power-up)

| Page | Item | Source | Shown as | Caution / warning |
| --- | --- | --- | --- | --- |
| ENG | BOOST | ENG\_FAST | Arc gauge 0–25 psi plus digital value | Amber from 20 psi, red from 23 psi |
| ENG | EGT | ENG\_FAST | Arc gauge 0–1600 °F plus digital value | Amber from 1250 °F, red from 1400 °F |
| ENG | INTAKE | ENG\_FAST | Bar and °F value | Amber above 160 °F |
| ENG | COOLANT | ENG\_FAST | Bar and °F value | Amber above 220 °F, red above 235 °F |
| ENG | IC WATER | ENG\_SLOW | Bar and °F value | Amber above 130 °F |
| ENG | Status boxes: GLOW, SHORE PWR, AUX FUEL, IC PUMP (OFF/LOW/HIGH), ENG FAN (AUTO/ON/RUNNING) | PWR\_STATUS | Outlined boxes, green when active, grey when off | Amber box on a channel fault |
| ELEC | DC VOLTS | BATTERY | Large value, 1 decimal | Amber below 12.2 V or above 14.8 V |
| ELEC | AMPS | BATTERY | Signed value, + = charging | Amber below −30 A with engine running |
| ELEC | CHARGING | BATTERY + engine running | NORMAL / LOW / NOT CHARGING | Amber unless NORMAL |
| ELEC | BATT CHARGE | BATTERY | Percent | Amber below 50 % |
| ELEC | BATT CUTOFF, SHORE PWR, BLOCK HEATER | CNSL\_INPUTS, PWR\_STATUS | Text state | – |
| ELEC | LOADS list | PWR\_STATUS | One row per channel: ON, OFF, AUTO, LO/MED/HI, FAULT | FAULT in amber |
| TRIP | TRIP A, ELAPSED, AVG SPEED | SPEED pulses, clock | mi (0.1), h:mm, mph | – |
| TRIP | FUEL, RANGE, TANK AVG | ENG\_SLOW, SPEED | %, mi, mpg | Amber FUEL below 15 % |
| TRIP | OUTSIDE | ENG\_SLOW | °F | Amber at or below 37 °F (ice risk) |
| TRIP | ODOMETER, CLOCK | Stored offset + pulses, RTC | mi, 24 h clock | – |

Thresholds above are starting values to tune on the car; keep them in one `thresholds.rs` table.

**Alerts:** when any value enters red, DISP jumps to the page that shows it and flashes the value at 2 Hz until acknowledged by any page button. Amber never changes page. A stale CAN source shows its value as dashes in amber.

**Trip computer**

- Distance = speed pulses ÷ pulses-per-mile (calibration value, stored in flash). TRIP A resets when TRIP is held for 2 s.
- Odometer = stored offset + all pulses since the offset was set. The offset is set once to match the factory odometer.
- Fuel gallons come from the fuel level sender through a calibration table (sender reading → gallons, about 10 points, built by filling from empty in measured steps). Average the level over 60 s of driving before using it.
- TANK AVG = miles since last fill-up ÷ (gallons at fill-up − gallons now). Show dashes until at least 2 gal have been used.
- A fill-up is detected when the level rises by more than 2 gal while the car is stationary; DISP then stores the new starting gallons and odometer.
- RANGE = gallons now × TANK AVG (or the previous tank's average while the current one shows dashes).
- Save trip state to flash on every fill-up, every 10 minutes and on ignition off (from the power-state message).

## Instrument cluster node (CLUS)

CLUS drives the 12.3 in cluster screen in the factory cluster case, with the clear lens removed. It is the only Linux node: the screen needs about 166 MB/s of pixel data, which no ESP32 in this design can supply. The agreed look is the PFD mockup on the [cluster design canvas](https://claude.ai/artifact/JRtcJHWXuFyi4cxLzLdmaG); export its two artboards to the repo's `docs/` folder.

**Hardware**

- Raspberry Pi Compute Module 5 (4 GB RAM, 32 GB eMMC) on a small carrier with HDMI, SPI and I²C.
- Waveshare 12.3 in HDMI LCD: 1920×720 IPS, optically bonded, 600 cd/m², rated −20 to 70 °C.
- CAN through an MCP2518FD SPI controller and a 3.3 V transceiver, using the kernel's mcp251xfd driver (SocketCAN `can0`).
- IMU with magnetometer on I²C (BNO085 class, which outputs fused orientation) for the attitude indicator and heading.
- Power: 5 V 5 A automotive buck for the CM5, 12 V for the screen, both from PWR channel 27.
- A black mask plate in the old lens opening, cut to the screen's visible area (293×110 mm, to confirm against the panel).

**Screen layout (1920×720)**

| Area | Shows | Source |
| --- | --- | --- |
| Top strip | Cruise mode and set speed, gear, headlight state, caution count, clock and outside temp | CRUISE\_STATUS, PWR\_STATUS, OVHD\_SWITCHES, ENG\_SLOW |
| Centre, speed tape | Speed in mph, magenta cruise-target marker | SPEED, CRUISE\_STATUS |
| Centre, attitude | Road grade (%) and body roll (°) | Own IMU |
| Centre, RPM tape | Engine RPM with red band (limit to be set) | ENG\_FAST |
| Centre, heading strip | Compass heading | Own IMU |
| Centre, top corners | Turn-signal arrows | PWR flasher sense, in PWR\_STATUS |
| Left panel | Fuel and coolant dials, battery volts and amps, message list | ENG\_SLOW, ENG\_FAST, BATTERY, PWR\_STATUS |
| Right panel | Compass arc, trip A, tank average, range, odometer, elapsed time | Own IMU, DISP\_TRIP |

**Messages:** amber cautions (any channel FAULT, any value in its caution range) list first, then green memos (systems switched on). A red warning also flashes its value, as on DISP.

**Night mode:** switch to the night palette whenever HEAD is LOW or HIGH; backlight follows the PANEL level from OVHD\_ANALOG. Palettes are fixed tables in the app, matching the mockup.

**Boot and shutdown**

1. Ignition on: PWR switches channel 27 on; the CM5 boots straight into the app, showing a splash within 2 s and the full UI within 5 s (targets).
2. Until its first valid frame, CLUS shows dashes, never zeros.
3. Ignition off: CLUS shows a short goodbye, stops writing to flash, sends CLUS\_STATUS shutdown done and halts. PWR then cuts channel 27, or after 60 s regardless.
4. The root filesystem is read-only; logs and settings go to a separate small partition written only on shutdown.

**Fallbacks:** the turn and high-beam telltales are hardwired LEDs in the bezel. If CLUS goes silent, DISP shows speed in large digits (see Safety).

## Sensor node (ENG) and power node (PWR)

ENG turns raw sensor signals into checked physical values; PWR switches every custom load and reports whether each one actually worked.

**ENG sensor inputs**

| Signal | Sensor | Interface | Conversion | Fault when |
| --- | --- | --- | --- | --- |
| Boost | 3-bar MAP sensor, 0.5–4.5 V, 5 V supply | ADC through a divider; also measure the 5 V supply (ratiometric) | Boost = MAP − barometric pressure. Baro is sampled at ignition on before cranking. | Below 0.2 V or above 4.8 V |
| Intake air temp | NTC thermistor in the intake after the intercooler | ADC with 2.49 kΩ pull-up to the ADC reference | Lookup table from the sensor's datasheet curve, interpolated | Open or short |
| EGT | K-type thermocouple, pre-turbo | MAX31856 over SPI | Chip output; use its cold-junction compensation | Chip reports open circuit or a fault |
| Coolant temp | Separate NTC sender (the factory gauge keeps its own) | ADC as above | Lookup table | Open or short |
| Intercooler water temp | NTC in the intercooler loop | ADC as above | Lookup table | Open or short |
| Outside temp | DS18B20, waterproof, behind front bumper | 1-Wire | Direct. To avoid engine heat-soak, accept rising readings only above 20 mph; falling readings always. | CRC errors for 5 s |
| Fuel level | Custom tank sender (resistive or 0–5 V, to be chosen) | ADC (pull-up for a resistive sender, divider for 0–5 V). Nothing else shares it: the future custom cluster reads fuel level from CAN | Raw reading sent; DISP applies the calibration table | Out of the sender's range |
| Speed | 3-wire Hall wheel-speed sensor reading targets on a rear hub or the driveshaft (e.g. RaceSpec DIY kit). Replaces C215, which fed the old cruise amplifier | Pulse counter (PCNT) through a pull-up, RC filter and clamp; the Hall output is already a square wave | Speed from the pulse period; pulses also counted for distance | Pulses absent while engine running and wheel speed expected (not checkable alone; flag only on implausible jumps) |
| Battery | Victron SmartShunt 500 A | VE.Direct UART at 19 200 baud through an ADUM1201 isolator | Parse the text protocol fields V, I, SOC and check each block's checksum | No valid block for 3 s |
| System volts (backup) | Divider on switched 12 V | ADC | Used only if the shunt is offline | – |
| Aux fuel low pressure | Pressure switch | Digital input | Debounced 2 s | – |
| Engine RPM | Factory engine speed sensor (it also feeds the EGR module), shared through a high-impedance input | Second pulse counter input, conditioned for a variable-reluctance signal | RPM from the pulse period and pulses per revolution | No pulses while D+ shows the engine running |

**PWR load channels**

Loads up to about 10 A use smart high-side switches with current sense (Infineon PROFET+2 family), which also do the PWM channels. Heavier loads use relays with an output-voltage sense line. Current-sense and sense lines are read through an external I²C ADC.

| Channel | Load | Drive | Feedback |
| --- | --- | --- | --- |
| 1–2 | Front fog L, R | Smart switch | Current |
| 3 | Rear fog | Smart switch | Current |
| 4 | DRL white feed to the headlamp strips | Smart switch | Current |
| 5 | Aux fuel pump | Smart switch | Current + low-pressure switch |
| 6 | Intercooler pump | Smart switch for power, plus a separate PWM signal line to the pump (Pierburg CWA50 type: 50–1000 Hz, its own speed controller) | Current |
| 7 | Auxiliary electric fan | Relay, 40 A | Output sense |
| 8 | Rear defroster | Relay, 30 A | Output sense |
| 9 | Steering wheel heat | Smart switch | Current |
| 10 | Mirror heat (both) | Smart switch | Current |
| 11–12 | Seat heat L, R | Smart switch, PWM about 100 Hz | Current |
| 13–14 | Front wiper LOW, HIGH | Relays, interlocked so both can't be on | Output sense + park switch |
| 15 | Rear wiper | Relay | Output sense + park switch |
| 16–17 | Front washer, rear washer pumps | Smart switch | Current |
| 18 | Preheat restart: NC contact in the glow controller's run/start feed | Relay, normally-closed contact | Glow indicator (C130 pin 3) |
| 19 | Shore power eject solenoid | Smart switch, 1 s maximum pulse | Current + AC sense |
| 20–21 | Fwd dome, aft dome | Smart switch, PWM | Current |
| 22 | Door / puddle lights | Smart switch | Current |
| 23–24 | Map lights, flood lights | Smart switch, PWM | Current |
| 25–26 | Electric lock actuators, lock and unlock (doors, tailgate, fuel flap in parallel) | Two relays as a reversing pair, 0.5 s pulse, never both on | Output sense |
| 27 | Cluster computer and screen, held on after ignition off until CLUS reports shutdown done (60 s maximum) | Smart switch | Current |

**DRL and turn signals:** DRL is off whenever HEAD is LOW or HIGH. Turn signals stay hardwired: the factory flasher feeds each strip's amber LEDs directly. Channel 4 is split into left and right white feeds, and PWR senses the left and right flasher outputs, turning the white off on the side that is blinking and back on 1 s after it stops (switchback). If off-the-shelf switchback modules are fitted instead, PWR keeps one DRL channel and the modules do the swap.

**Fault logic per channel:** after an output switches on, wait 100 ms, then compare feedback with what is expected. Over-current, open load (on but no current) and stuck-on (off but output voltage present) each set a FAULT state for that channel. On over-current the channel turns off and retries once after 1 s; a second fault latches until the driver turns the switch off and on again.

**PWR other inputs:** terminal 15 (ignition), terminal 50 (cranking), alternator D+ (engine running), five door switches (four doors and tailgate), front and rear wiper park switches, glow indicator (C130 pin 3), driver's door lock-position switch (so the door key still locks and unlocks everything), left and right flasher outputs (for DRL switchback), AC sense optocoupler at the shore-power inlet.

**Power states (decided by PWR, sent in its heartbeat)**

1. PARKED: ignition off. All nodes sleep except a wake source; wake on ignition, a door opening, shore power or CAN traffic. Target below 1 mA per node.
2. IGNITION: terminal 15 on. Nodes awake; engine-running-only loads stay off.
3. RUNNING: D+ high for 2 s. All loads available.
4. CRANKING: terminal 50 on. Shed non-essential loads (seat heat, wheel and mirror heat, rear defroster, fogs, intercooler pump) until cranking ends.

## Cruise control

ENG replaces the factory cruise amplifier: it holds a set speed by moving the existing cruise actuator on the throttle linkage, and it cancels on any doubt. The actuator is the factory electric motor unit on the throttle linkage (connector C200, 8 pins). In the Athena schematic, pin 1 is ground and pin 6 is a clutch solenoid fed from the brake-light circuit; pins 2, 3, 4, 5 and 7 ran to the old amplifier and are assumed to be the motor and a position potentiometer. Measure them on the bench before writing the drive code.

**States**

| State | Entered when | Actuator | SPD readout | Lamps |
| --- | --- | --- | --- | --- |
| OFF | A/T ARM off, or any fault | Unpowered (hardware) | Dashes | All off |
| ARMED | A/T ARM on | Released to idle stop | Preselected speed, dim | RES lit if a speed is stored |
| ACTIVE | SET pressed at 25 mph or more, or RES pressed with a stored speed | Closed-loop control | Set speed, bright | SET lit |
| OVERRIDE | Driver accelerates above set speed + 3 mph while ACTIVE | Held at its released position | Set speed, flashing | SET lit |
| FAULT | Any fault check below fails | Unpowered | FLT | CNCL lit steady |

**Control:** PI controller on speed error giving an actuator position target, then a position loop on the actuator. Limit acceleration to about 2 mph/s when resuming or when the set speed is raised with the SPEED encoder. Start gains low and tune on the road; keep them in a tunables table.

**Cancel to ARMED (speed kept for RES):** brake pedal, CNCL, speed below 20 mph, or speed more than 10 mph below set for more than 5 s.

**Cancel to FAULT (no resume until ARM is cycled):** speed signal lost or jumping more than 10 mph in 100 ms; actuator position not following its target within 500 ms; CNSL heartbeat stale; ENG watchdog reset while ACTIVE.

**Inputs:** A/T ARM, SET, RES, CNCL and SPEED detents from CNSL\_INPUTS; speed from ENG's own pulse counter; brake from a dedicated brake-switch input on ENG; a sense line on the relay's output tells ENG whether the actuator is powered (the hardware cut is in Safety).

## Safety requirements

Firmware adds convenience but is never the only thing standing between the driver and a hazard. These are requirements on the firmware and on the wiring it assumes.

**Hardware interlocks (wiring must provide; firmware must not try to replace)**

- Cruise actuator power runs through a 12 V cruise power relay. The relay's coil is fed through the A/T ARM toggle and a normally-closed brake switch in series, so the toggle carries only coil current. Pressing the brake or switching A/T ARM off drops the relay and cuts actuator power even if ENG is frozen. A flyback diode goes across the coil.
- Engine stop, battery cutoff, fire detection and suppression, hazards and all road-legal exterior lighting work with every node unpowered (see Hardwired-first rule).
- The shore-power auto-eject fires from terminal 50 directly. The firmware EJECT path is in parallel and pulse-limited.
- Front wiper LOW and HIGH relays are wired so both can't be energised at once, regardless of firmware.

**Safe states when a node or message is lost**

| Lost | Consumer | Safe state |
| --- | --- | --- |
| OVHD\_SWITCHES | PWR | Keep wipers in their last mode (don't stop wiping in rain); keep fogs and DRL as they were; switch off heat loads and timers; DISP shows OVHD FAULT |
| CNSL\_INPUTS | ENG | Cruise to FAULT |
| CNSL\_INPUTS | PWR | Seat heat off |
| ENG\_FAST / ENG\_SLOW | DISP | Values as amber dashes |
| ENG\_FAST / ENG\_SLOW | PWR | Engine fan ON (fail hot-safe); intercooler pump to HIGH |
| PWR\_STATUS | OVHD, CNSL, DISP | Lamps that mirror PWR states go dark; DISP shows PWR FAULT |
| HVAC\_STATUS | OVHD | HVAC korries go dark; CABIN shows dashes |
| CLUS heartbeat | DISP | Show vehicle speed in large digits on whichever page is up, as a backup speedometer |

**Firmware rules**

- Every output that can heat something (seat, wheel, mirror, rear defroster, glow request) has a maximum on-time enforced in `athena-logic`, independent of switch position.
- Outputs default to off at boot until the node has received valid inputs, except the wiper and engine-fan rules above.
- Settings and calibrations are range-checked when loaded from flash; a bad value falls back to its default and raises a fault.
- No over-the-air updates while the engine is running. Firmware update (wired or OTA) only in PARKED or IGNITION state.

## Testing and bring-up

Build and prove each layer on the bench before it goes in the car; cruise goes last and is road-tested only after everything else is stable.

1. **`athena-can`:** encode/decode round-trip tests for every message, plus a test that fails if two messages share an ID.
2. **`athena-logic`:** host unit tests for every rule in this spec (DRL, rear-fog latch, wiper interval learning, wash-wipe, timers, seat-heat step-down, fan hysteresis, trip and tank-average maths, fill-up detection, cruise state machine). Tests are named after the spec line they check.
3. **`tools/can-sim`:** a laptop program with a USB-CAN adapter that plays any node, so each real node can be tested alone.
4. **PWR on the bench** with lamps as dummy loads: every channel, every fault type (pull a bulb for open load, short through a fuse for over-current).
5. **OVHD and CNSL** against can-sim: every switch position shows in the CAN log; LIGHTS TEST lights every lamp.
6. **ENG** with sensors on the bench: a heat gun on the NTCs and thermocouple, a hand pump on the MAP sensor, a signal generator on the speed input, and the SmartShunt on a bench supply.
7. **DISP** against recorded and simulated traffic, including stale sources and red alerts. CLUS the same way: its app also runs on a laptop against a virtual CAN bus (vcan) fed by can-sim.
8. **In the car**, one node at a time, with the factory systems still able to take over.
9. **Cruise last:** first with the actuator disconnected, logging what it would command, then on a quiet road at low set speeds.

## HVAC CAN integration brief

Give this section to the Claude Code session working on `athena_hvac`, so its firmware joins the bus without changing how it controls the cabin.

1. Add a TWAI (CAN) driver at 500 kbit/s using the same transceiver and the `athena-can` crate from `athena_controllers` (as a git dependency), so both repos share one message definition.
2. Receive HVAC\_CMD (0x400): set temp (hundredths of °C), OFF, AUTO, A/C, RECIRC, DEFROST, UPPER, LOWER, FAN (AUTO/LOW/MED/HIGH). These replace every control the module read directly; remove the ADS1115 dial reader. Precedence: OFF over everything; DEFROST next (full heat, compressor, fresh air); AUTO picks the outlets and ignores UPPER/LOWER; A/C off keeps the compressor off except in DEFROST; the lowest and highest set points act as MaxCool and MaxHeat. Existing compressor and cold-engine interlocks still override, and the applied states show it.
3. Send HVAC\_STATUS (0x401) every 200 ms: cabin temp, compressor running, the mode states actually applied, faults. Send a HEARTBEAT (0x700 + its node id) every 100 ms.
4. If HVAC\_CMD is stale for 1 s, hold the last settings for 10 minutes, then go to a safe default (fan LOW, A/C off, recirc off, AUTO off, UPPER and LOWER on, last set point). Boot into that same safe default at 21 °C and follow HVAC\_CMD once it arrives. A stale bus never turns the system OFF.
5. Raise an auxiliary-fan request bit in HVAC\_STATUS whenever the A/C condenser needs airflow; PWR runs the fan from it.
6. Hardware: TWAI TX on GPIO6, RX on GPIO7 (keep off the GPIO8, 9 and 15 straps). Harness connector HVAC-N is a Deutsch DTM06-4S; the module takes a DTM04-4P with pin 1 CAN\_H, pin 2 CAN\_L, pin 3 CAN\_GND, pin 4 unused. No 120 Ω terminator on this module: it is a mid-bus drop.
7. Watchdog: keep the existing MWDT, fed only from the main loop, shortened from 2 s to 1 s. Remove every unwrap, including start-up. Record a panic in RTC memory before the reset so the heartbeat can tell a panic from a plain watchdog timeout.
8. Use the athena-can crate if athena\_controllers is reachable; otherwise a local can\_msgs stand-in with the same IDs, to swap out later.
9. Move the hardware-free logic (state, filters, command mapping, timeouts, message encoding) into its own crate so it tests on a laptop.
10. Keep all existing control logic and tests; add host tests for the new message handling.

## Open questions

Each item blocks only the part named; code everything else with the defaults above.

- [ ] **Cruise actuator pinout:** measure C200 pins 2, 3, 4, 5 and 7 (motor and position pot assumed), and check how the pin 6 clutch solenoid engages and releases.
- [ ] **Speed sensor:** where it mounts (rear hub or driveshaft), how many targets per revolution, and the sensor's supply voltage.
- [ ] **Lock actuators:** pick the kit. The driver's door needs a 5-wire actuator with a position switch.
- [ ] **Glow restart:** confirm on the bench that opening C130 pin 1 for 1 s restarts the factory preheat cycle.
- [ ] **DRL hardware:** firmware switchback (current spec) or off-the-shelf switchback modules.
- [ ] **Intercooler pump:** Pierburg CWA50 assumed; confirm its flow suits the intercooler loop.
- [ ] **Steering wheel heat:** custom wheel; element resistance, and whether it has a temperature sensor for closed-loop control.
- [ ] **Heated mirrors:** donor parts (2020 Audi A3 under consideration); heater resistance and mounting.
- [ ] **Fuel sender:** custom tank; sender type and range.
- [ ] **Display board:** the Slint spike on the 5 in board.
- [ ] **Thresholds:** boost, EGT and temperature limits for this engine, to be set during tuning; the spec's starting values stand until then.

* [ ] **Cluster backlight control:** whether the 12.3 in screen accepts brightness commands over HDMI (DDC/CI) or needs a PWM line to its backlight driver.
* [ ] **Cluster boot time:** measure it on the bench; the target is the splash within 2 s and the full UI within 5 s.
* [ ] **IMU placement:** mount it level and away from steel and motors, then calibrate the magnetometer in the car.

- [ ] **Engine speed signal:** confirm the factory sensor's type and pulses per revolution, and that sharing it doesn't upset the EGR module; the TDC sensor is the fallback.

- [ ] **Wake on CAN traffic:** the ESP32-C6 cannot wake from deep sleep on TWAI; decide between a transceiver with a wake pin (e.g. TJA1145 / TCAN1043), light sleep, or waking only on ignition, door and shore-power lines.

## Appendix: CAN message byte layouts

These layouts are the single definition of every frame on the bus. The athena-can crate implements them, and any stand-in (such as a local `can_msgs` module in athena\_hvac before it can reach athena\_controllers) must encode and decode exactly the same bits. Generate a .dbc file from the crate so SavvyCAN and can-sim decode the same way.

**Conventions**

- Classic CAN, 11-bit IDs, 500 kbit/s. Send the DLC shown; receivers accept a longer frame and ignore the extra bytes, and reject a shorter one.
- Little-endian (Intel). Bit numbering: bit 0 is the least significant bit of byte 0, bit 8 the least significant bit of byte 1. A field is given as start bit and length; multi-byte fields start at a byte's bit 0 unless stated.
- Physical value = raw × scale + offset. All units SI except cruise set speed (whole mph, because the encoder steps 1 mph).
- "Invalid" is the all-ones raw value of the field (0x7FFF for a signed 16-bit field). It means sensor fault or not available; consumers show dashes, as for a stale message.
- Reserved bits are sent as 0 and ignored on receipt.
- Event counters are 4-bit and wrap 15 → 0. The sender adds 1 for each event; the receiver acts once per step of difference from the last value it saw. After boot or after the message went stale, the first value received is only recorded, never acted on, so a reconnect never replays an old press.
- Staleness follows the Timeouts rule in the CAN section (HVAC\_CMD: 1 s, per the HVAC brief).

**Node ids** (HEARTBEAT ID = 0x700 + id)

| Id | Node | HEARTBEAT ID |
| --- | --- | --- |
| 1 | ENG | 0x701 |
| 2 | PWR | 0x702 |
| 3 | OVHD | 0x703 |
| 4 | CNSL | 0x704 |
| 5 | DISP | 0x705 |
| 6 | HVAC | 0x706 |
| 7 | CLUS | 0x707 |

**Shared enums**

| Enum | Values |
| --- | --- |
| Power state (2 bits) | 0 PARKED, 1 IGNITION, 2 RUNNING, 3 CRANKING |
| Reset reason (4 bits) | 0 power-on, 1 brown-out, 2 watchdog, 3 panic (flag found in RTC memory), 4 software request, 5 external reset pin, 6 deep-sleep wake, 15 unknown |
| PWR channel state (2 bits) | 0 OFF, 1 ON (driver asked), 2 AUTO-ON (PWR logic), 3 FAULT |
| Cruise state (u8) | 0 OFF, 1 ARMED, 2 ACTIVE, 3 OVERRIDE, 4 FAULT |
| FAN (2 bits) | 0 AUTO, 1 LOW, 2 MED, 3 HIGH |
| 3-position selector (2 bits) | as listed per field; 3 = between positions or invalid |
| 5-position rotary (3 bits) | as listed per field; 7 = between positions or invalid |

### 0x100 ENG\_FAST (ENG, 50 ms, DLC 8)

| Start bit | Length | Field | Type | Scale, offset | Range | Notes |
| --- | --- | --- | --- | --- | --- | --- |
| 0 | 16 | Boost | signed | 0.1 kPa | −3276.7 to 3276.6 kPa | Gauge pressure; negative = vacuum |
| 16 | 12 | Intake air temp | unsigned | 0.1 °C, −50 °C | −50.0 to 359.4 °C | Invalid 0xFFF |
| 28 | 12 | Coolant temp | unsigned | 0.1 °C, −50 °C | −50.0 to 359.4 °C | Invalid 0xFFF |
| 40 | 11 | EGT | unsigned | 1 °C | 0 to 2046 °C | Invalid 0x7FF |
| 51 | 13 | Engine speed | unsigned | 1 rpm | 0 to 8190 rpm | Invalid 0x1FFF |

### 0x101 ENG\_SLOW (ENG, 200 ms, DLC 8)

| Start bit | Length | Field | Type | Scale, offset | Notes |
| --- | --- | --- | --- | --- | --- |
| 0 | 12 | Intercooler water temp | unsigned | 0.1 °C, −50 °C | Invalid 0xFFF |
| 12 | 12 | Outside air temp | unsigned | 0.1 °C, −50 °C | Invalid 0xFFF |
| 24 | 10 | Fuel level | unsigned | 0.1 % | 0–1000; invalid 0x3FF. Calibrated percentage, 60 s average applies on DISP |
| 34 | 12 | Fuel sender raw | unsigned | ADC counts | 0–4094; invalid 0xFFF. DISP applies the calibration table to this |
| 46 | 1 | Aux fuel low pressure | flag |  | 1 = pressure switch reads low |
| 47 | 1 | Fault: boost sensor | flag |  |  |
| 48 | 1 | Fault: intake air temp | flag |  |  |
| 49 | 1 | Fault: EGT thermocouple | flag |  | Open or shorted |
| 50 | 1 | Fault: coolant temp | flag |  |  |
| 51 | 1 | Fault: intercooler water temp | flag |  |  |
| 52 | 1 | Fault: outside air temp | flag |  |  |
| 53 | 1 | Fault: fuel sender | flag |  | Out of range |
| 54 | 1 | Fault: vehicle speed signal | flag |  |  |
| 55 | 1 | Fault: engine speed signal | flag |  |  |
| 56 | 8 | Reserved |  |  |  |

### 0x102 SPEED (ENG, 20 ms, DLC 6)

| Bytes | Field | Type | Scale | Notes |
| --- | --- | --- | --- | --- |
| 0–1 | Vehicle speed | u16 | 0.01 km/h | 0–655.34 km/h; invalid 0xFFFF |
| 2–5 | Speed pulse total | u32 | 1 pulse | Counts since ENG boot, wraps at 2³²; consumers use the difference between frames (wrapping subtraction) |

### 0x110 BATTERY (ENG, 100 ms, DLC 7)

| Bytes | Field | Type | Scale | Notes |
| --- | --- | --- | --- | --- |
| 0–1 | Battery voltage | u16 | 1 mV | Invalid 0xFFFF |
| 2–3 | Battery current | i16 | 0.1 A | Positive = charging; invalid 0x7FFF |
| 4–5 | State of charge | u16 | 0.1 % | 0–1000; invalid 0xFFFF |
| 6 | Shunt link status | u8 enum |  | 0 OK, 1 no data from shunt, 2 shunt reports a fault |

### 0x120 CRUISE\_STATUS (ENG, 100 ms and on change, DLC 4)

| Byte / bits | Field | Type | Notes |
| --- | --- | --- | --- |
| 0 | State | u8 enum | Cruise state enum |
| 1 | Set speed | u8, 1 mph | 0 = none stored; shown on SPD |
| 2 bit 0 | Resumable speed stored | flag | Drives the RES lamp |
| 2 bits 4–7 | Cancel counter | 4-bit event counter | +1 on every cancel, including brake; CNSL flashes CNCL once per step |
| 3 | Fault code | u8 enum | 0 none, 1 speed signal lost, 2 speed jumped more than 10 mph in 100 ms, 3 actuator not following target within 500 ms, 4 CNSL heartbeat stale, 5 ENG watchdog reset while ACTIVE. Holds the last fault until ARM is cycled |

### 0x200 OVHD\_SWITCHES (OVHD, 50 ms and on change, DLC 6)

| Start bit | Length | Field | Values |
| --- | --- | --- | --- |
| 0 | 2 | HEAD | 0 OFF, 1 LOW, 2 HIGH |
| 2 | 1 | TAIL | 1 ON |
| 3 | 1 | FOG F | 1 ON |
| 4 | 1 | FOG R | 1 ON |
| 5 | 1 | DRL | 1 AUTO, 0 OFF |
| 6 | 1 | DOOR LTS | 1 ARM |
| 7 | 1 | ENGINE RUN/CUTOFF (sensed) | 1 CUTOFF |
| 8 | 3 | FRONT wiper | 0 PARK, 1 INT, 2 LOW, 3 HIGH, 4 MIST |
| 11 | 3 | REAR wiper | 0 PARK, 1 INT 1, 2 INT 2, 3 ON, 4 MIST |
| 14 | 1 | WASH front | 1 held |
| 15 | 1 | WASH rear | 1 held |
| 16 | 2 | FWD DOME | 0 OFF, 1 DOOR, 2 ON |
| 18 | 2 | AFT DOME | 0 OFF, 1 DOOR, 2 ON |
| 20 | 2 | INTERCOOLER | 0 OFF, 1 LOW, 2 HIGH |
| 22 | 1 | AUX FUEL | 1 ON |
| 23 | 1 | ENG FAN | 1 ON (forced), 0 AUTO |
| 24 | 1 | WHEEL HEAT | 1 ON |
| 25 | 1 | MIRROR HEAT | 1 ON |
| 26 | 1 | ENG FIRE lamp (sensed) | 1 FIRE lit |
| 27 | 1 | AGENT SQUIB lamp (sensed) | 1 lit |
| 28 | 1 | AGENT DISCH lamp (sensed) | 1 lit |
| 29 | 3 | Reserved |  |
| 32 | 4 | PREHEAT press counter | event counter |
| 36 | 4 | SHORE PWR EJECT press counter | event counter |
| 40 | 4 | REAR DEF press counter | event counter |
| 44 | 4 | Reserved |  |

The air-conditioning korries, FAN, TEMP and HVAC OFF are not in this frame: OVHD keeps their toggle states and sends them as levels in HVAC\_CMD.

### 0x201 OVHD\_ANALOG (OVHD, 100 ms, DLC 4)

| Byte | Field | Type | Notes |
| --- | --- | --- | --- |
| 0 | PANEL level | u8 | 0–255 |
| 1 | FLOOD level | u8 | 0–255 |
| 2 | MAP level | u8 | 0–255 |
| 3 bits 0–1 | LIGHTS | 2-bit enum | 0 BRT, 1 DIM, 2 TEST (held) |

The TEMP set point travels only in HVAC\_CMD.

### 0x210 CNSL\_INPUTS (CNSL, 50 ms and on change, DLC 5)

| Byte / bits | Field | Values |
| --- | --- | --- |
| 0 bit 0 | A/T ARM | 1 ARM |
| 0 bit 1 | REAR LOCK (sensed) | 1 LOCK |
| 0 bit 2 | BATTERY key (sensed) | 1 ON |
| 0 bit 3 | Reserved |  |
| 0 bits 4–5 | SEAT HEAT LEFT | 0 OFF, 1 LO, 2 MED, 3 HI |
| 0 bits 6–7 | SEAT HEAT RIGHT | 0 OFF, 1 LO, 2 MED, 3 HI |
| 1 bits 0–3 | SET press counter | event counter |
| 1 bits 4–7 | RES press counter | event counter |
| 2 bits 0–3 | CNCL press counter | event counter |
| 2 bits 4–7 | DOORS LOCK press counter | event counter |
| 3 bits 0–3 | DOORS UNLOCK press counter | event counter |
| 3 bits 4–7 | Reserved |  |
| 4 | SPEED adjustment total | u8, wraps 255 → 0. CNSL adds +1 / −1 per slow detent and +5 / −5 per fast detent (clockwise positive). ENG takes the signed 8-bit wrapping difference from the last frame as the mph change; the first frame after boot or stale is only recorded |

### 0x220 DISP\_EVENTS (DISP, on change, DLC 7)

| Byte / bits | Field | Notes |
| --- | --- | --- |
| 0 bits 0–3 | TRIP A reset counter | event counter |
| 0 bits 4–7 | Odometer offset set counter | event counter |
| 1 bits 0–3 | Fuel calibration step counter | event counter; one step per recorded calibration point |
| 1 bits 4–7 | Reserved |  |
| 2–5 | Odometer offset | u32, 1 m; the offset now stored |
| 6 | Calibration point index | u8; 0 = empty tank, 1–15 = steps recorded so far |

Send the frame three times 20 ms apart on each change so a single lost frame doesn't drop an event (the counters make repeats harmless).

### 0x221 DISP\_TRIP (DISP, 1 s, DLC 8, multiplexed)

Byte 0 is the multiplexer. Each second DISP sends mux 0, 1 and 2 back to back.

| Mux | Bytes 1–4 | Bytes 5–7 |
| --- | --- | --- |
| 0 | Trip A distance: u32, 1 m | Trip A elapsed time: u24, 1 s |
| 1 | Odometer: u32, 1 m | Bytes 5–6: tank average u16, 0.01 L/100 km (invalid 0xFFFF); byte 7 reserved |
| 2 | Bytes 1–2: range u16, 0.1 km (invalid 0xFFFF); bytes 3–4 reserved | Reserved |

Displays convert to miles, mpg and gallons for showing.

### 0x300 PWR\_STATUS (PWR, 100 ms, DLC 8)

| Start bit | Length | Field | Notes |
| --- | --- | --- | --- |
| 2 × (n − 1) | 2 | Channel n state, n = 1–27 | PWR channel state enum. Channel 1 at bits 0–1, channel 27 at bits 52–53; numbering as the PWR channel list |
| 54 | 1 | Shore power connected | AC sensed at the inlet |
| 55 | 1 | Block heater on |  |
| 56 | 1 | Glow active | Factory glow indicator (C130 pin 3) |
| 57 | 1 | Front wiper parked | Park switch |
| 58 | 1 | Rear wiper parked | Park switch |
| 59 | 1 | Driver's door locked | From the actuator's position switch; drives the LOCK / UNLOCK lamps |
| 60 | 1 | Any door open | Four doors and tailgate |
| 61 | 1 | Left flasher on | Sensed output; CLUS and DISP use it for turn arrows |
| 62 | 1 | Right flasher on |  |
| 63 | 1 | Reserved |  |

### 0x301 PWR\_CURRENTS (PWR, 500 ms, DLC 7, multiplexed)

Byte 0 is the multiplexer m = 0–8. Each period PWR sends all nine frames back to back.

| Bytes | Field | Notes |
| --- | --- | --- |
| 0 | Mux m | Frame carries channels 3m + 1, 3m + 2, 3m + 3 |
| 1–2 | Current of channel 3m + 1 | u16, 10 mA; invalid 0xFFFF (no current sense on that channel) |
| 3–4 | Current of channel 3m + 2 | as above |
| 5–6 | Current of channel 3m + 3 | as above |

### 0x400 HVAC\_CMD (OVHD, 100 ms and on change, DLC 4)

| Byte / bits | Field | Notes |
| --- | --- | --- |
| 0–1 | Set temperature | i16, 0.01 °C. OVHD sends 1556–2944 (60–85 °F); HVAC clamps to 1550–2950 |
| 2 bit 0 | OFF | 1 = whole system off |
| 2 bit 1 | AUTO |  |
| 2 bit 2 | A/C |  |
| 2 bit 3 | RECIRC |  |
| 2 bit 4 | DEFROST |  |
| 2 bit 5 | UPPER |  |
| 2 bit 6 | LOWER |  |
| 2 bit 7 | Reserved |  |
| 3 bits 0–1 | FAN | FAN enum |
| 3 bits 4–7 | Sequence | +1 every frame sent; receivers may use it to spot repeats, but staleness is judged on frame arrival |

All flags are the driver's selected states, not presses: OVHD toggles them and sends the result, and HVAC applies them with the precedence in the HVAC brief.

### 0x401 HVAC\_STATUS (HVAC, 200 ms, DLC 8)

| Byte / bits | Field | Notes |
| --- | --- | --- |
| 0–1 | Cabin temperature | i16, 0.01 °C; invalid 0x7FFF |
| 2 bit 0 | OFF applied |  |
| 2 bit 1 | AUTO applied |  |
| 2 bit 2 | A/C applied |  |
| 2 bit 3 | RECIRC applied |  |
| 2 bit 4 | DEFROST applied |  |
| 2 bit 5 | UPPER applied |  |
| 2 bit 6 | LOWER applied |  |
| 2 bit 7 | Compressor running | Drives the A/C COMP annunciator |
| 3 | Blower duty | u8, 0–255 as actually applied |
| 4 bit 0 | Aux fan request | 1 while the compressor is on; PWR runs the fan in AUTO |
| 4 bit 1 | Command stale, holding | HVAC\_CMD stale, last settings held |
| 4 bit 2 | Safe default active | Hold time expired, or booted without a command |
| 4 bit 3 | Reserved |  |
| 4 bits 4–6 | Internal mode | 0 Off, 1 FanOnly, 2 Auto, 3 MaxCool, 4 MaxHeat, 5 Defrost |
| 4 bit 7 | Reserved |  |
| 5 bit 0 | Fault: pressure switch open | Compressor locked out |
| 5 bit 1 | Fault: evaporator freeze |  |
| 5 bit 2 | Cold-engine lockout active | Not a fault; reported so DISP can say why there is no heat |
| 5 bit 3 | Fault: cabin temp sensor |  |
| 5 bit 4 | Fault: evaporator temp sensor |  |
| 5 bit 5 | Fault: servo driver (PCA9685) |  |
| 5 bit 6 | Fault: ADC (ADS1115) |  |
| 5 bit 7 | Reserved |  |
| 6–7 | Evaporator temperature | i16, 0.01 °C; invalid 0x7FFF |

### 0x500 CLUS\_STATUS (CLUS, 200 ms, DLC 3)

| Byte / bits | Field | Notes |
| --- | --- | --- |
| 0 bit 0 | Shutdown requested | CLUS has started its shutdown |
| 0 bit 1 | Shutdown done | Safe for PWR to cut channel 27 |
| 0 bit 2 | Night palette active |  |
| 1 | Renderer health | u8 enum: 0 starting, 1 OK, 2 degraded (dropping frames), 3 stalled |
| 2 | Frame rate | u8, frames per second over the last second |

### 0x501 CLUS\_ATTITUDE (CLUS, 50 ms, DLC 6)

| Bytes | Field | Type | Scale | Notes |
| --- | --- | --- | --- | --- |
| 0–1 | Road grade | i16 | 0.01 % | Positive = uphill; invalid 0x7FFF |
| 2–3 | Body roll | i16 | 0.01 ° | Positive = right side down; invalid 0x7FFF |
| 4–5 | Heading | u16 | 0.01 ° | 0–35999, magnetic, 0 = north; invalid 0xFFFF |

### 0x700 + id HEARTBEAT (every node, 100 ms, DLC 8)

| Byte / bits | Field | Notes |
| --- | --- | --- |
| 0 | Node id | Matches the ID's low byte |
| 1 bits 0–1 | Power state | Power state enum. PWR's value is authoritative; other nodes send the state they are acting on |
| 1 bits 2–5 | Last reset reason | Reset reason enum |
| 1 bits 6–7 | Reserved |  |
| 2–4 | Uptime | u24, 1 s since boot; saturates at 0xFFFFFF |
| 5 | Firmware major | u8 |
| 6 | Firmware minor | u8 |
| 7 | Active fault count | u8, saturates at 255 |
