# OVHD pin and expander map — PROVISIONAL

**Provisional:** nothing is built yet. Every number here also lives in
`src/board.rs`, the only file the firmware reads them from, so a change
touches PINS.md and board.rs and nothing else.

## What has to connect

Counted from SPEC.md's "Overhead panel node (OVHD)" table.

| Kind | Count | Where |
|---|---|---|
| Switch contacts, dry (to ground) | 48 | 4× MCP23017 |
| Sensed 12 V lines (optocouplers) | 5 | MCP23017 U4 |
| TEMP encoder A, B, push | 3 | ESP32-C6 GPIO (PCNT) |
| Potentiometers PANEL, FLOOD, MAP | 3 | ESP32-C6 ADC1 |
| Lamps, panel backlight, display backlights | 15 | 1× PCA9685 |
| Displays (ST7789, one SPI bus) | 2 | ESP32-C6 SPI2 |
| CAN | 1 | ESP32-C6 TWAI |

How contacts are counted:

- **Rotary selectors:** one contact per position (FAN 4, INTERCOOLER 3,
  FRONT 5, REAR 5). Exactly one closed is a position; none or two closed
  is "between positions", sent as the field's Invalid value.
- **3-position toggles** (LIGHTS, FWD DOME, AFT DOME): ON-ON-ON switches
  with one contact per position, read like the rotaries. A broken wire then
  reads Invalid instead of looking like the center position.
- **ON/OFF toggles and korries:** one contact each.

## ESP32-C6 GPIO

The same conventions as athena_hvac:
- TWAI on GPIO6/7, I²C SDA on GPIO9 and SCL on GPIO5.
- Never use GPIO12/13 (USB, probe-rs) or GPIO16/17 (UART0).
- Strapping pins (4, 5, 8, 9, 15) carry only signals that idle high
  through a pull-up.

| GPIO | Use | Notes |
|---|---|---|
| 0 | PANEL pot | ADC1_CH0 |
| 1 | FLOOD pot | ADC1_CH1 |
| 2 | MAP pot | ADC1_CH2 |
| 3 | Expander interrupt | Wired-OR of all four MCP23017 (INT mirrored, open-drain), 10 kΩ pull-up |
| 4 | CS, DC VOLTS display | Strap: idles high, 10 kΩ pull-up |
| 5 | I²C SCL | Strap: held high by the I²C pull-up |
| 6 | TWAI TX → transceiver D | |
| 7 | TWAI RX ← transceiver R | |
| 8 | spare | Strap; the devkit's RGB LED |
| 9 | I²C SDA | Strap: held high by the I²C pull-up |
| 10 | Display reset (both) | |
| 11 | PCA9685 OE (active low) | 10 kΩ pull-up to 3V3, so every reset blanks all lamps until the firmware is ready |
| 15 | CS, CABIN/SET display | Strap: idles high, 10 kΩ pull-up |
| 18 | SPI SCK | |
| 19 | SPI MOSI | |
| 20 | Display DC (both) | |
| 21 | TEMP encoder A | PCNT, quadrature |
| 22 | TEMP encoder B | PCNT, quadrature |
| 23 | TEMP encoder push | Pull-up, 20 ms debounce |

That uses every free pin except GPIO8. If a pin is needed later, the
displays' reset line can go to an RC network instead (ST7789 also has a
software reset), which frees GPIO10.

## I²C bus (400 kHz)

| Address | Part |
|---|---|
| 0x20 | U1 MCP23017: air conditioning and engine start |
| 0x21 | U2 MCP23017: wipers and HEAD |
| 0x22 | U3 MCP23017: lights |
| 0x23 | U4 MCP23017: pumps, heat and sensed 12 V lines |
| 0x40 | U5 PCA9685: lamps |

**GPA7 and GPB7 are not used as inputs.** Current MCP23017 datasheets make
them output-only, so each expander has 14 inputs: 56 in all, 53 used, 3
spare.

All expander inputs are **active low**:
- A dry contact closes to ground, using the MCP23017's internal pull-up.
- An optocoupler's transistor pulls the input low while its 12 V line is
  live.

The firmware reads both ports of an expander in one transaction, so a
selector never comes from two different moments. It reads on every
interrupt and also every 20 ms.

### U1 0x20: air conditioning and engine start (14/14)

| Pin | Input | Field |
|---|---|---|
| GPA0 | AUTO korry | HVAC_CMD AUTO toggle |
| GPA1 | A/C korry | HVAC_CMD A/C toggle |
| GPA2 | RECIRC korry | HVAC_CMD RECIRC toggle |
| GPA3 | DEFROST korry | HVAC_CMD DEFROST toggle |
| GPA4 | UPPER korry | HVAC_CMD UPPER toggle |
| GPA5 | LOWER korry | HVAC_CMD LOWER toggle |
| GPA6 | HVAC OFF korry | HVAC_CMD OFF toggle |
| GPB0 | FAN AUTO | HVAC_CMD FAN |
| GPB1 | FAN LOW | 〃 |
| GPB2 | FAN MED | 〃 |
| GPB3 | FAN HIGH | 〃 |
| GPB4 | PREHEAT korry | OVHD_SWITCHES PREHEAT press counter |
| GPB5 | SHORE PWR korry | SHORE PWR EJECT press counter |
| GPB6 | REAR DEF korry | REAR DEF press counter |

### U2 0x21: wipers and HEAD (14/14)

| Pin | Input | Field |
|---|---|---|
| GPA0 | FRONT PARK | FRONT wiper |
| GPA1 | FRONT INT | 〃 |
| GPA2 | FRONT LOW | 〃 |
| GPA3 | FRONT HIGH | 〃 |
| GPA4 | FRONT MIST | 〃 |
| GPA5 | WASH front | WASH front |
| GPA6 | HEAD HIGH | HEAD (neither = OFF, both = Invalid) |
| GPB0 | REAR PARK | REAR wiper |
| GPB1 | REAR INT 1 | 〃 |
| GPB2 | REAR INT 2 | 〃 |
| GPB3 | REAR ON | 〃 |
| GPB4 | REAR MIST | 〃 |
| GPB5 | WASH rear | WASH rear |
| GPB6 | HEAD LOW | HEAD |

### U3 0x22: lights (13/14)

| Pin | Input | Field |
|---|---|---|
| GPA0 | LIGHTS BRT | OVHD_ANALOG LIGHTS |
| GPA1 | LIGHTS DIM | 〃 |
| GPA2 | LIGHTS TEST | 〃 |
| GPA3 | FOG F | FOG F |
| GPA4 | FOG R | FOG R |
| GPA5 | DRL AUTO | DRL |
| GPA6 | DOOR LTS ARM | DOOR LTS |
| GPB0 | FWD DOME OFF | FWD DOME |
| GPB1 | FWD DOME DOOR | 〃 |
| GPB2 | FWD DOME ON | 〃 |
| GPB3 | AFT DOME OFF | AFT DOME |
| GPB4 | AFT DOME DOOR | 〃 |
| GPB5 | AFT DOME ON | 〃 |
| GPB6 | — spare | |

**HEAD** is a 6-pin (2-pole) ON-OFF-ON switch, in the order HIGH, OFF,
LOW:
- One pole stays hardwired to the headlamp relays.
- OVHD reads the other pole dry: common to ground, the HIGH throw to GPA6
  and the LOW throw to GPB6.
- The center position closes neither contact (OFF); both closed is
  Invalid.
- The poles are insulated from each other, so the relay side never reaches
  the ESP32.

### U4 0x23: pumps, heat and sensed 12 V lines (12/14)

| Pin | Input | Field |
|---|---|---|
| GPA0 | ENG FAN ON | ENG FAN (open = AUTO) |
| GPA1 | WHEEL HEAT ON | WHEEL HEAT |
| GPA2 | MIRROR HEAT ON | MIRROR HEAT |
| GPA3 | AUX FUEL ON | AUX FUEL |
| GPA4 | INTERCOOLER OFF | INTERCOOLER |
| GPA5 | INTERCOOLER LOW | 〃 |
| GPA6 | INTERCOOLER HIGH | 〃 |
| GPB0 | ENGINE CUTOFF (opto) | ENGINE RUN/CUTOFF |
| GPB1 | ENG FIRE lamp (opto) | ENG FIRE lamp |
| GPB2 | AGENT SQUIB lamp (opto) | AGENT SQUIB lamp |
| GPB3 | AGENT DISCH lamp (opto) | AGENT DISCH lamp |
| GPB4 | TAIL (opto) | TAIL |
| GPB5–6 | — spare | |

The five 12 V lines arrive together on GPB, so one optocoupler board (for
example 2× PC847 with series resistors for 9–16 V) connects to one header.

## PCA9685 0x40: lamps (15/16)

PWM at 1 kHz. Every lamp is a 12 V LED, so 1 kHz dimming is flicker-free
and the 12-bit duty gives smooth steps even at DIM's 25 %.

The PCA9685 can't switch 12 V or more than 25 mA per pin. Each lamp
channel therefore drives a logic-level N-MOSFET on the LED's low side,
such as an AO3400A, which is fully on at 2.5 V gate drive. A ULN2803 for
each 8 lamps is a more compact alternative, at about 1 V more drop. The
display backlight channels go straight to each module's BL pin.

| Channel | Lamp | Lit when |
|---|---|---|
| 0 | AUTO legend | HVAC_STATUS AUTO applied |
| 1 | A/C legend | A/C applied |
| 2 | RECIRC legend | RECIRC applied |
| 3 | DEFROST legend | DEFROST applied |
| 4 | UPPER legend | UPPER applied |
| 5 | LOWER legend | LOWER applied |
| 6 | HVAC OFF legend (amber) | OFF applied |
| 7 | A/C COMP annunciator | Compressor running |
| 8 | PREHEAT GLOW/ACTIVE | PWR_STATUS glow active |
| 9 | SHORE PWR CONNECTED | PWR_STATUS shore power connected |
| 10 | REAR DEF ON | PWR_STATUS channel 8 ON or AUTO-ON |
| 11 | LOW PRESS annunciator (amber) | Aux fuel on and low pressure > 2 s |
| 12 | Panel backlight and korry backlit legends | PANEL level |
| 13 | CABIN/SET display backlight | PANEL level |
| 14 | DC VOLTS display backlight | PANEL level |
| 15 | — spare | |

The korry legends with no lamp rule of their own are backlit: the SHORE
PWR EJECT half, REAR DEF's REAR WINDOW half and the PREHEAT label. They
share channel 12 with the panel backlight, so they follow PANEL, go to
100 % for LIGHTS TEST and go dark when PARKED. If the current on one
MOSFET gets too high, the spare channel 15 can take half of them.

ENG FIRE and AGENT are powered by their own circuits. OVHD senses them
but can't dim them or light them for LIGHTS TEST; that's accepted.

## Displays

ST7789 on SPI2 at 40 MHz with no MISO. Both displays share SCK, MOSI, DC and
reset, and each has its own CS.

- CABIN/SET: 1.9 in, 170×320, CS on GPIO15.
- DC VOLTS: 1.14 in, 240×135, CS on GPIO4.

## Bench (one MCP23017, one PCA9685)

Set the single MCP23017's address jumpers to the expander under test
(0x20–0x23). An expander that doesn't answer raises a fault, and its
controls are sent as Invalid, or OFF for one-contact toggles. The others
can then be tested one at a time by changing the jumpers.

## Open

- **TAIL** is on an optocoupler for now. If its switch also has a spare
  pole, read it dry instead (U4 GPB4 can stay its input).
- **ON-ON-ON switches** for LIGHTS and the domes still need sourcing. If
  only ON-OFF-ON can be found, drop the center contact (BRT, DOOR) and
  read neither end closed as the center position.
