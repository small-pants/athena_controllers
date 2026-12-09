//! OVHD wiring: every pin, I²C address, expander input and lamp channel.
//!
//! PROVISIONAL, mirroring nodes/ovhd/PINS.md. Change the wiring here (and in
//! PINS.md) and nowhere else.

use athena_io::mcp23017::{Ports, closed};
use athena_io::pca9685::{CHANNELS, duty_from_permille};
use athena_logic::ovhd::{Contacts, Korries, LampOutput, Levels};
use esp_hal::peripherals::{
    ADC1, FLASH, GPIO0, GPIO1, GPIO2, GPIO3, GPIO4, GPIO5, GPIO6, GPIO7, GPIO9, GPIO10, GPIO11,
    GPIO15, GPIO18, GPIO19, GPIO20, GPIO21, GPIO22, GPIO23, I2C0, PCNT, Peripherals, SPI2,
    SW_INTERRUPT, TIMG0, TIMG1, TWAI0,
};

/// I²C at 400 kHz: four MCP23017 input expanders and one PCA9685.
pub const I2C_FREQUENCY_KHZ: u32 = 400;
/// U1-U4, indexed by `Input::expander`.
pub const EXPANDER_ADDRESSES: [u8; EXPANDER_COUNT] = [0x20, 0x21, 0x22, 0x23];
pub const EXPANDER_COUNT: usize = 4;
pub const LAMP_DRIVER_ADDRESS: u8 = 0x40;
pub const LAMP_PWM_FREQUENCY_HZ: u32 = 1_000;
pub const DISPLAY_SPI_FREQUENCY_MHZ: u32 = 40;
/// TEMP encoder: quadrature counts per detent (4 for a full cycle per
/// detent, the usual; 2 for half-cycle encoders).
pub const ENCODER_COUNTS_PER_DETENT: i32 = 4;
/// Clockwise raises the set point; flip if the encoder's A and B are
/// swapped.
pub const ENCODER_CLOCKWISE_POSITIVE: bool = true;

/// ST7789 panels, landscape: (width, height, x offset, y offset) in the
/// controller's portrait frame, as mipidsi wants them.
pub const CABIN_SET_PANEL: (u16, u16, u16, u16) = (170, 320, 35, 0);
pub const DC_VOLTS_PANEL: (u16, u16, u16, u16) = (135, 240, 52, 40);

/// One expander input. Every input is active low: closed contact or live
/// 12 V line reads 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Input {
    /// Index into `EXPANDER_ADDRESSES`.
    pub expander: u8,
    /// 0-7 = GPA0-GPA7, 8-15 = GPB0-GPB7. GPA7/GPB7 are never used
    /// (output-only on current MCP23017s).
    pub pin: u8,
}

const fn port_a(expander: u8, pin: u8) -> Input {
    Input { expander, pin }
}

const fn port_b(expander: u8, pin: u8) -> Input {
    Input {
        expander,
        pin: 8 + pin,
    }
}

/// Expander inputs, named after the panel legends. Multi-contact controls
/// list their contacts in the order of the athena-can enum's values.
pub mod inputs {
    use super::{Input, port_a, port_b};

    // U1 0x20: air conditioning and engine start.
    pub const AUTO: Input = port_a(0, 0);
    pub const AIR_CONDITIONING: Input = port_a(0, 1);
    pub const RECIRCULATE: Input = port_a(0, 2);
    pub const DEFROST: Input = port_a(0, 3);
    pub const UPPER: Input = port_a(0, 4);
    pub const LOWER: Input = port_a(0, 5);
    pub const HVAC_OFF: Input = port_a(0, 6);
    /// AUTO, LOW, MED, HIGH.
    pub const FAN: [Input; 4] = [port_b(0, 0), port_b(0, 1), port_b(0, 2), port_b(0, 3)];
    pub const PREHEAT: Input = port_b(0, 4);
    pub const SHORE_POWER_EJECT: Input = port_b(0, 5);
    pub const REAR_DEFROSTER: Input = port_b(0, 6);

    // U2 0x21: wipers and HEAD.
    /// PARK, INT, LOW, HIGH, MIST.
    pub const FRONT_WIPER: [Input; 5] = [
        port_a(1, 0),
        port_a(1, 1),
        port_a(1, 2),
        port_a(1, 3),
        port_a(1, 4),
    ];
    pub const WASH_FRONT: Input = port_a(1, 5);
    /// HEAD's second pole (dry). Neither closed = OFF, both = Invalid.
    pub const HEAD_HIGH: Input = port_a(1, 6);
    /// PARK, INT 1, INT 2, ON, MIST.
    pub const REAR_WIPER: [Input; 5] = [
        port_b(1, 0),
        port_b(1, 1),
        port_b(1, 2),
        port_b(1, 3),
        port_b(1, 4),
    ];
    pub const WASH_REAR: Input = port_b(1, 5);
    pub const HEAD_LOW: Input = port_b(1, 6);

    // U3 0x22: lights. The 3-position toggles are ON-ON-ON, one contact
    // per position.
    /// BRT, DIM, TEST.
    pub const LIGHTS: [Input; 3] = [port_a(2, 0), port_a(2, 1), port_a(2, 2)];
    pub const FOG_FRONT: Input = port_a(2, 3);
    pub const FOG_REAR: Input = port_a(2, 4);
    pub const DRL_AUTO: Input = port_a(2, 5);
    pub const DOOR_LIGHTS_ARM: Input = port_a(2, 6);
    /// OFF, DOOR, ON.
    pub const FORWARD_DOME: [Input; 3] = [port_b(2, 0), port_b(2, 1), port_b(2, 2)];
    /// OFF, DOOR, ON.
    pub const AFT_DOME: [Input; 3] = [port_b(2, 3), port_b(2, 4), port_b(2, 5)];

    // U4 0x23: pumps, heat and sensed 12 V lines (optocouplers).
    /// Open = AUTO.
    pub const ENGINE_FAN_ON: Input = port_a(3, 0);
    pub const WHEEL_HEAT: Input = port_a(3, 1);
    pub const MIRROR_HEAT: Input = port_a(3, 2);
    pub const AUX_FUEL: Input = port_a(3, 3);
    /// OFF, LOW, HIGH.
    pub const INTERCOOLER: [Input; 3] = [port_a(3, 4), port_a(3, 5), port_a(3, 6)];
    pub const ENGINE_CUTOFF: Input = port_b(3, 0);
    pub const ENGINE_FIRE_LAMP: Input = port_b(3, 1);
    pub const AGENT_SQUIB_LAMP: Input = port_b(3, 2);
    pub const AGENT_DISCHARGE_LAMP: Input = port_b(3, 3);
    pub const TAIL: Input = port_b(3, 4);
}

/// PCA9685 channels.
pub mod lamps {
    pub const AUTO: u8 = 0;
    pub const AIR_CONDITIONING: u8 = 1;
    pub const RECIRCULATE: u8 = 2;
    pub const DEFROST: u8 = 3;
    pub const UPPER: u8 = 4;
    pub const LOWER: u8 = 5;
    pub const HVAC_OFF: u8 = 6;
    pub const COMPRESSOR: u8 = 7;
    pub const PREHEAT: u8 = 8;
    pub const SHORE_POWER_CONNECTED: u8 = 9;
    pub const REAR_DEFROSTER: u8 = 10;
    pub const LOW_PRESSURE: u8 = 11;
    /// Also the backlit korry legends (SHORE PWR EJECT, REAR WINDOW,
    /// PREHEAT label).
    pub const PANEL_BACKLIGHT: u8 = 12;
    pub const CABIN_SET_BACKLIGHT: u8 = 13;
    pub const DC_VOLTS_BACKLIGHT: u8 = 14;
}

/// Every contact from the four expanders' ports (index = expander) and the
/// encoder's push (true = pressed).
pub fn contacts(ports: &[Ports; EXPANDER_COUNT], temperature_push: bool) -> Contacts {
    use inputs::*;
    let c = |input: Input| {
        ports
            .get(input.expander as usize)
            .is_some_and(|p| closed(*p, input.pin))
    };
    let all = |inputs: &[Input], out: &mut [bool]| {
        for (o, i) in out.iter_mut().zip(inputs) {
            *o = c(*i);
        }
    };
    let mut out = Contacts {
        korries: Korries {
            auto: c(AUTO),
            air_conditioning: c(AIR_CONDITIONING),
            recirculate: c(RECIRCULATE),
            defrost: c(DEFROST),
            upper: c(UPPER),
            lower: c(LOWER),
            hvac_off: c(HVAC_OFF),
            preheat: c(PREHEAT),
            shore_power_eject: c(SHORE_POWER_EJECT),
            rear_defroster: c(REAR_DEFROSTER),
            temperature_push,
        },
        levels: Levels {
            tail: c(TAIL),
            fog_front: c(FOG_FRONT),
            fog_rear: c(FOG_REAR),
            drl_auto: c(DRL_AUTO),
            door_lights_arm: c(DOOR_LIGHTS_ARM),
            aux_fuel: c(AUX_FUEL),
            engine_fan_on: c(ENGINE_FAN_ON),
            wheel_heat: c(WHEEL_HEAT),
            mirror_heat: c(MIRROR_HEAT),
            wash_front: c(WASH_FRONT),
            wash_rear: c(WASH_REAR),
            engine_cutoff: c(ENGINE_CUTOFF),
            engine_fire_lamp: c(ENGINE_FIRE_LAMP),
            agent_squib_lamp: c(AGENT_SQUIB_LAMP),
            agent_discharge_lamp: c(AGENT_DISCHARGE_LAMP),
        },
        head_low: c(HEAD_LOW),
        head_high: c(HEAD_HIGH),
        ..Contacts::default()
    };
    all(&FAN, &mut out.fan);
    all(&FRONT_WIPER, &mut out.front_wiper);
    all(&REAR_WIPER, &mut out.rear_wiper);
    all(&INTERCOOLER, &mut out.intercooler);
    all(&LIGHTS, &mut out.lights);
    all(&FORWARD_DOME, &mut out.forward_dome);
    all(&AFT_DOME, &mut out.aft_dome);
    out
}

/// PCA9685 duty for every channel.
pub fn lamp_duties(out: &LampOutput) -> [u16; CHANNELS] {
    use lamps::*;
    let l = &out.lamps;
    let mut d = [0u16; CHANNELS];
    for (channel, permille) in [
        (AUTO, l.auto),
        (AIR_CONDITIONING, l.air_conditioning),
        (RECIRCULATE, l.recirculate),
        (DEFROST, l.defrost),
        (UPPER, l.upper),
        (LOWER, l.lower),
        (HVAC_OFF, l.hvac_off),
        (COMPRESSOR, l.compressor),
        (PREHEAT, l.preheat),
        (SHORE_POWER_CONNECTED, l.shore_power_connected),
        (REAR_DEFROSTER, l.rear_defroster),
        (LOW_PRESSURE, l.low_pressure),
        (PANEL_BACKLIGHT, out.backlight),
        (CABIN_SET_BACKLIGHT, out.backlight),
        (DC_VOLTS_BACKLIGHT, out.backlight),
    ] {
        if let Some(slot) = d.get_mut(channel as usize) {
            *slot = duty_from_permille(permille);
        }
    }
    d
}

/// Every peripheral and pin OVHD uses, taken from `Peripherals` in one place.
pub struct Board {
    // CAN (athena-node).
    pub twai: TWAI0<'static>,
    pub can_tx: GPIO6<'static>,
    pub can_rx: GPIO7<'static>,
    // I²C: expanders and lamp driver.
    pub i2c: I2C0<'static>,
    pub i2c_sda: GPIO9<'static>,
    pub i2c_scl: GPIO5<'static>,
    /// Wired-OR interrupt of all four expanders, active low.
    pub expander_interrupt: GPIO3<'static>,
    /// PCA9685 OE, active low, pulled up so a reset blanks every lamp.
    pub lamp_output_enable: GPIO11<'static>,
    // Displays.
    pub spi: SPI2<'static>,
    pub spi_clock: GPIO18<'static>,
    pub spi_data: GPIO19<'static>,
    pub display_data_command: GPIO20<'static>,
    pub display_reset: GPIO10<'static>,
    pub cabin_set_chip_select: GPIO15<'static>,
    pub dc_volts_chip_select: GPIO4<'static>,
    // TEMP encoder.
    pub pcnt: PCNT<'static>,
    pub encoder_a: GPIO21<'static>,
    pub encoder_b: GPIO22<'static>,
    pub encoder_push: GPIO23<'static>,
    // Potentiometers on ADC1.
    pub adc: ADC1<'static>,
    pub panel_pot: GPIO0<'static>,
    pub flood_pot: GPIO1<'static>,
    pub map_pot: GPIO2<'static>,
    // System.
    pub timg0: TIMG0<'static>,
    pub timg1: TIMG1<'static>,
    pub software_interrupt: SW_INTERRUPT<'static>,
    pub flash: FLASH<'static>,
}

impl Board {
    pub fn new(p: Peripherals) -> Self {
        Self {
            twai: p.TWAI0,
            can_tx: p.GPIO6,
            can_rx: p.GPIO7,
            i2c: p.I2C0,
            i2c_sda: p.GPIO9,
            i2c_scl: p.GPIO5,
            expander_interrupt: p.GPIO3,
            lamp_output_enable: p.GPIO11,
            spi: p.SPI2,
            spi_clock: p.GPIO18,
            spi_data: p.GPIO19,
            display_data_command: p.GPIO20,
            display_reset: p.GPIO10,
            cabin_set_chip_select: p.GPIO15,
            dc_volts_chip_select: p.GPIO4,
            pcnt: p.PCNT,
            encoder_a: p.GPIO21,
            encoder_b: p.GPIO22,
            encoder_push: p.GPIO23,
            adc: p.ADC1,
            panel_pot: p.GPIO0,
            flood_pot: p.GPIO1,
            map_pot: p.GPIO2,
            timg0: p.TIMG0,
            timg1: p.TIMG1,
            software_interrupt: p.SW_INTERRUPT,
            flash: p.FLASH,
        }
    }
}
