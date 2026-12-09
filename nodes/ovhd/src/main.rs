//! Overhead panel node (OVHD): SPEC.md, "Overhead panel node (OVHD)".
//!
//! Reads every overhead control and sends OVHD_SWITCHES, OVHD_ANALOG and
//! HVAC_CMD; lights the korries, annunciators and backlights; draws the
//! CABIN/SET and DC VOLTS readouts. The rules live in
//! `athena_logic::ovhd`; this crate only connects them to the hardware
//! (wiring: board.rs and PINS.md, provisional).
//!
//! Tasks, each watched by the athena-node supervisor:
//! - inputs: expanders, encoder, pots → logic
//! - tx: logic → CAN (and the climate selection → flash)
//! - can rx: CAN → logic
//! - lamps: logic → PCA9685
//! - display: logic → the two readouts

#![no_std]
#![no_main]

mod board;
mod display;
mod faults;
mod inputs;
mod lamps;
mod panel;

use athena_can::Node;
use athena_logic::ovhd::hvac::{
    FLAGS_MAX, SET_DEFAULT_FAHRENHEIT, SET_MAX_FAHRENHEIT, SET_MIN_FAHRENHEIT,
};
use athena_logic::ovhd::lamps::FULL;
use athena_logic::ovhd::{HvacSelection, LampTuning, Ovhd};
use athena_node::hw::{self, NodeConfig, settings::SettingsStore, supervisor};
use athena_node::settings::SettingDef;
use embassy_embedded_hal::shared_bus::asynch::i2c::I2cDevice;
use embassy_executor::Spawner;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use esp_hal::Async;
use esp_hal::analog::adc::{Adc, AdcConfig, Attenuation};
use esp_hal::clock::CpuClock;
use esp_hal::gpio::{Input, InputConfig, Level, Output, OutputConfig, Pull};
use esp_hal::i2c::master::{Config as I2cConfig, I2c};
use esp_hal::interrupt::software::SoftwareInterruptControl;
use esp_hal::pcnt::{Pcnt, channel};
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use static_cell::StaticCell;

// athena-node provides the panic handler.
use athena_node as _;
use defmt_rtt as _;

esp_bootloader_esp_idf::esp_app_desc!();

/// Settings keys and their ranges.
pub mod setting {
    pub const COUNT: usize = 4;
    pub const SET_TEMPERATURE: u8 = 1;
    pub const HVAC_FLAGS: u8 = 2;
    /// LIGHTS BRT level, permille.
    pub const LIGHTS_BRIGHT: u8 = 3;
    /// LIGHTS DIM level, permille.
    pub const LIGHTS_DIM: u8 = 4;
}

static SETTINGS: [SettingDef; setting::COUNT] = [
    SettingDef {
        key: setting::SET_TEMPERATURE,
        name: "set temperature (F)",
        default: SET_DEFAULT_FAHRENHEIT,
        min: SET_MIN_FAHRENHEIT,
        max: SET_MAX_FAHRENHEIT,
    },
    SettingDef {
        key: setting::HVAC_FLAGS,
        name: "climate selections",
        // AUTO.
        default: 0b10,
        min: 0,
        max: FLAGS_MAX as i32,
    },
    SettingDef {
        key: setting::LIGHTS_BRIGHT,
        name: "LIGHTS BRT level (permille)",
        default: FULL as i32,
        min: 100,
        max: FULL as i32,
    },
    SettingDef {
        key: setting::LIGHTS_DIM,
        name: "LIGHTS DIM level (permille)",
        default: 250,
        min: 10,
        max: FULL as i32,
    },
];

static I2C_BUS: StaticCell<Mutex<CriticalSectionRawMutex, I2c<'static, Async>>> = StaticCell::new();

#[esp_rtos::main]
async fn main(spawner: Spawner) {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    let board = board::Board::new(peripherals);
    // Lamps stay off (OE high) until the lamps task has a valid state.
    let lamp_output_enable = Output::new(
        board.lamp_output_enable,
        Level::High,
        OutputConfig::default(),
    );

    let timg0 = TimerGroup::new(board.timg0);
    let software_interrupts = SoftwareInterruptControl::new(board.software_interrupt);
    esp_rtos::start(timg0.timer0, software_interrupts.software_interrupt0);

    hw::start(
        &spawner,
        NodeConfig {
            node_id: Node::Ovhd.id(),
            fw_major: athena_node::version_part(env!("CARGO_PKG_VERSION_MAJOR")),
            fw_minor: athena_node::version_part(env!("CARGO_PKG_VERSION_MINOR")),
        },
        hw::Board {
            twai: board.twai,
            can_rx: board.can_rx,
            can_tx: board.can_tx,
            timg1: board.timg1,
        },
    );

    let settings = SettingsStore::<{ setting::COUNT }>::open(board.flash, &SETTINGS).await;
    let get = |key, default: i32| settings.get(key).unwrap_or(default);
    let hvac = HvacSelection::from_stored(
        get(setting::SET_TEMPERATURE, SET_DEFAULT_FAHRENHEIT),
        get(setting::HVAC_FLAGS, 0b10).clamp(0, FLAGS_MAX as i32) as u8,
    );
    let tuning = LampTuning {
        bright: get(setting::LIGHTS_BRIGHT, FULL as i32).clamp(0, FULL as i32) as u16,
        dim: get(setting::LIGHTS_DIM, 250).clamp(0, FULL as i32) as u16,
    };
    panel::init(Ovhd::new(hvac, tuning));

    // I²C: expanders (inputs task) and lamp driver (lamps task).
    let i2c_config = I2cConfig::default().with_frequency(Rate::from_khz(board::I2C_FREQUENCY_KHZ));
    match I2c::new(board.i2c, i2c_config) {
        Ok(i2c) => {
            let i2c = i2c
                .with_sda(board.i2c_sda)
                .with_scl(board.i2c_scl)
                .into_async();
            let bus = I2C_BUS.init(Mutex::new(i2c));

            // TEMP encoder: PCNT unit 0, both channels, x4 quadrature.
            let pull_up = InputConfig::default().with_pull(Pull::Up);
            let encoder_a = Input::new(board.encoder_a, pull_up);
            let encoder_b = Input::new(board.encoder_b, pull_up);
            let pcnt = Pcnt::new(board.pcnt);
            let unit = pcnt.unit0;
            if unit.set_filter(Some(1023)).is_err() {
                defmt::warn!("encoder glitch filter not set");
            }
            unit.clear();
            let ch0 = &unit.channel0;
            ch0.set_ctrl_signal(encoder_a.peripheral_input());
            ch0.set_edge_signal(encoder_b.peripheral_input());
            ch0.set_ctrl_mode(channel::CtrlMode::Reverse, channel::CtrlMode::Keep);
            ch0.set_input_mode(channel::EdgeMode::Increment, channel::EdgeMode::Decrement);
            let ch1 = &unit.channel1;
            ch1.set_ctrl_signal(encoder_b.peripheral_input());
            ch1.set_edge_signal(encoder_a.peripheral_input());
            ch1.set_ctrl_mode(channel::CtrlMode::Reverse, channel::CtrlMode::Keep);
            ch1.set_input_mode(channel::EdgeMode::Decrement, channel::EdgeMode::Increment);
            unit.resume();

            let mut adc_config = AdcConfig::new();
            let panel_pot = adc_config.enable_pin(board.panel_pot, Attenuation::_11dB);
            let flood_pot = adc_config.enable_pin(board.flood_pot, Attenuation::_11dB);
            let map_pot = adc_config.enable_pin(board.map_pot, Attenuation::_11dB);
            let adc = Adc::new(board.adc, adc_config).into_async();

            let hardware = inputs::Hardware {
                expander_interrupt: Input::new(board.expander_interrupt, pull_up),
                encoder_unit: unit,
                _encoder_a: encoder_a,
                _encoder_b: encoder_b,
                encoder_push: Input::new(board.encoder_push, pull_up),
                adc,
                panel_pot,
                flood_pot,
                map_pot,
            };
            hw::spawn(
                &spawner,
                "inputs",
                inputs::inputs_task(
                    I2cDevice::new(bus),
                    hardware,
                    supervisor::register("inputs", 500),
                ),
            );
            hw::spawn(
                &spawner,
                "lamps",
                lamps::lamps_task(
                    I2cDevice::new(bus),
                    lamp_output_enable,
                    supervisor::register("lamps", 500),
                ),
            );
        }
        Err(e) => defmt::error!("I2C: {}; no inputs or lamps", e),
    }

    hw::spawn(
        &spawner,
        "display",
        display::display_task(
            display::Hardware {
                spi: board.spi,
                clock: board.spi_clock,
                data: board.spi_data,
                data_command: board.display_data_command,
                reset: board.display_reset,
                cabin_set_chip_select: board.cabin_set_chip_select,
                dc_volts_chip_select: board.dc_volts_chip_select,
            },
            supervisor::register("display", 1_000),
        ),
    );
    hw::spawn(
        &spawner,
        "can rx",
        panel::can_rx_task(supervisor::register("can rx", 1_000)),
    );
    hw::spawn(
        &spawner,
        "tx",
        panel::tx_task(settings, supervisor::register("tx", 500)),
    );
}
