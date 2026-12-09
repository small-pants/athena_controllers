//! The CABIN/SET (1.9 in, 320×170) and DC VOLTS (1.14 in, 240×135)
//! readouts: ST7789 over one SPI bus with a chip-select each, pure black
//! background, seven-segment digits (athena-io). Only digits whose value
//! changed are redrawn, so the blocking SPI writes stay short (a few ms).
//! Backlights are PCA9685 channels, set by the lamps task.

use core::cell::RefCell;
use core::convert::Infallible;

use athena_io::seven_segment::{Glyph, SevenSegment, dashes, number};
use athena_logic::ovhd::{CabinSet, DcVolts, Readouts};
use athena_node::hw::supervisor::Checkin;
use athena_node::hw::{faults, now_ms};
use embassy_time::{Duration, Ticker, Timer};
use embedded_graphics::mono_font::MonoTextStyle;
use embedded_graphics::mono_font::ascii::FONT_10X20;
use embedded_graphics::pixelcolor::Rgb565;
use embedded_graphics::prelude::*;
use embedded_graphics::text::{Baseline, Text};
use embedded_hal::digital::{ErrorType, OutputPin};
use embedded_hal_bus::spi::RefCellDevice;
use esp_hal::Blocking;
use esp_hal::delay::Delay;
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::peripherals::{GPIO4, GPIO10, GPIO15, GPIO18, GPIO19, GPIO20, SPI2};
use esp_hal::spi::Mode;
use esp_hal::spi::master::{Config, Spi};
use esp_hal::time::Rate;
use mipidsi::interface::SpiInterface;
use mipidsi::models::ST7789;
use mipidsi::options::{ColorInversion, Orientation, Rotation};
use mipidsi::{Builder, NoResetPin};
use static_cell::{ConstStaticCell, StaticCell};

use crate::board::{CABIN_SET_PANEL, DC_VOLTS_PANEL, DISPLAY_SPI_FREQUENCY_MHZ};
use crate::{faults as codes, panel};

const BLACK: Rgb565 = Rgb565::BLACK;
const WHITE: Rgb565 = Rgb565::WHITE;
/// About #FFA500.
const AMBER: Rgb565 = Rgb565::new(31, 41, 0);
const LABEL: Rgb565 = Rgb565::new(14, 28, 14);

/// CABIN/SET digits: two groups of three across 320 px.
const CABIN_SET_DIGITS: SevenSegment = SevenSegment {
    width: 40,
    height: 84,
    thickness: 8,
    spacing: 12,
};
const CABIN_AT: Point = Point::new(4, 56);
const SET_AT: Point = Point::new(164, 56);

/// DC VOLTS digits: "12.6" across 240 px.
const DC_VOLTS_DIGITS: SevenSegment = SevenSegment {
    width: 52,
    height: 92,
    thickness: 10,
    spacing: 18,
};
const VOLTS_AT: Point = Point::new(15, 36);

pub struct Hardware {
    pub spi: SPI2<'static>,
    pub clock: GPIO18<'static>,
    pub data: GPIO19<'static>,
    pub data_command: GPIO20<'static>,
    pub reset: GPIO10<'static>,
    pub cabin_set_chip_select: GPIO15<'static>,
    pub dc_volts_chip_select: GPIO4<'static>,
}

/// The DC line, shared by both displays (used from this task only, one
/// display at a time).
struct SharedPin(&'static RefCell<Output<'static>>);

impl ErrorType for SharedPin {
    type Error = Infallible;
}

impl OutputPin for SharedPin {
    fn set_low(&mut self) -> Result<(), Infallible> {
        self.0.borrow_mut().set_low();
        Ok(())
    }

    fn set_high(&mut self) -> Result<(), Infallible> {
        self.0.borrow_mut().set_high();
        Ok(())
    }
}

type Bus = RefCell<Spi<'static, Blocking>>;
type Device = RefCellDevice<'static, Spi<'static, Blocking>, Output<'static>, Delay>;
type Panel = mipidsi::Display<SpiInterface<'static, Device, SharedPin>, ST7789, NoResetPin>;

static SPI_BUS: StaticCell<Bus> = StaticCell::new();
static DATA_COMMAND: StaticCell<RefCell<Output<'static>>> = StaticCell::new();
static CABIN_SET_BUFFER: ConstStaticCell<[u8; 512]> = ConstStaticCell::new([0; 512]);
static DC_VOLTS_BUFFER: ConstStaticCell<[u8; 512]> = ConstStaticCell::new([0; 512]);

fn open(
    bus: &'static Bus,
    chip_select: Output<'static>,
    data_command: &'static RefCell<Output<'static>>,
    buffer: &'static mut [u8],
    (width, height, x, y): (u16, u16, u16, u16),
) -> Option<Panel> {
    let device = RefCellDevice::new(bus, chip_select, Delay::new()).ok()?;
    let interface = SpiInterface::new(device, SharedPin(data_command), buffer);
    let mut panel = Builder::new(ST7789, interface)
        .display_size(width, height)
        .display_offset(x, y)
        .invert_colors(ColorInversion::Inverted)
        .orientation(Orientation::new().rotate(Rotation::Deg90))
        .init(&mut Delay::new())
        .ok()?;
    panel.clear(BLACK).ok()?;
    Some(panel)
}

fn label(panel: &mut Panel, text: &str, at: Point) -> Option<()> {
    Text::with_baseline(
        text,
        at,
        MonoTextStyle::new(&FONT_10X20, LABEL),
        Baseline::Top,
    )
    .draw(panel)
    .ok()
    .map(|_| ())
}

fn draw_cabin_set(panel: &mut Panel, now: &CabinSet, before: Option<&CabinSet>) -> Option<()> {
    let d = &CABIN_SET_DIGITS;
    if before.map(|b| b.cabin_fahrenheit) != Some(now.cabin_fahrenheit) {
        let glyphs: [Glyph; 3] = match now.cabin_fahrenheit {
            Some(f) => number(f),
            None => [Glyph::Blank, Glyph::Dash, Glyph::Dash],
        };
        d.draw(panel, CABIN_AT, &glyphs, None, WHITE, BLACK).ok()?;
    }
    if before.map(|b| b.set_fahrenheit) != Some(now.set_fahrenheit) {
        let glyphs: [Glyph; 3] = number(now.set_fahrenheit);
        d.draw(panel, SET_AT, &glyphs, None, WHITE, BLACK).ok()?;
    }
    Some(())
}

fn draw_dc_volts(panel: &mut Panel, now: &DcVolts) -> Option<()> {
    let d = &DC_VOLTS_DIGITS;
    match *now {
        DcVolts::Dashes => d.draw(panel, VOLTS_AT, &dashes::<3>(), None, WHITE, BLACK),
        DcVolts::Volts { tenths, warning } => {
            let color = if warning { AMBER } else { WHITE };
            let glyphs: [Glyph; 3] = number(tenths as i32);
            d.draw(panel, VOLTS_AT, &glyphs, Some(1), color, BLACK)
        }
    }
    .ok()
}

#[embassy_executor::task]
pub async fn display_task(hw: Hardware, checkin: Checkin) {
    let config = Config::default()
        .with_frequency(Rate::from_mhz(DISPLAY_SPI_FREQUENCY_MHZ))
        .with_mode(Mode::_0);
    let spi = match Spi::new(hw.spi, config) {
        Ok(spi) => spi.with_sck(hw.clock).with_mosi(hw.data),
        Err(e) => {
            defmt::error!("display SPI: {}", e);
            faults::raise(codes::CABIN_SET_DISPLAY);
            faults::raise(codes::DC_VOLTS_DISPLAY);
            return;
        }
    };
    let bus: &'static Bus = SPI_BUS.init(RefCell::new(spi));
    let data_command = DATA_COMMAND.init(RefCell::new(Output::new(
        hw.data_command,
        Level::Low,
        OutputConfig::default(),
    )));
    // One reset line for both panels.
    let mut reset = Output::new(hw.reset, Level::Low, OutputConfig::default());
    Timer::after_micros(20).await;
    reset.set_high();
    Timer::after_millis(120).await;
    let mut cabin_set = open(
        bus,
        Output::new(
            hw.cabin_set_chip_select,
            Level::High,
            OutputConfig::default(),
        ),
        data_command,
        CABIN_SET_BUFFER.take(),
        CABIN_SET_PANEL,
    );
    let mut dc_volts = open(
        bus,
        Output::new(
            hw.dc_volts_chip_select,
            Level::High,
            OutputConfig::default(),
        ),
        data_command,
        DC_VOLTS_BUFFER.take(),
        DC_VOLTS_PANEL,
    );
    if let Some(p) = cabin_set.as_mut() {
        label(p, "CABIN", Point::new(CABIN_AT.x, 16));
        label(p, "SET", Point::new(SET_AT.x, 16));
    }
    if let Some(p) = dc_volts.as_mut() {
        label(p, "DC VOLTS", Point::new(VOLTS_AT.x, 6));
    }
    faults::set(codes::CABIN_SET_DISPLAY, cabin_set.is_none());
    faults::set(codes::DC_VOLTS_DISPLAY, dc_volts.is_none());

    let mut shown: Option<Readouts> = None;
    let mut ticker = Ticker::every(Duration::from_millis(100));
    loop {
        checkin.check_in();
        let now = now_ms();
        if let Some(r) = panel::with(|p| p.readouts(now)) {
            if let Some(p) = cabin_set.as_mut()
                && draw_cabin_set(p, &r.cabin_set, shown.as_ref().map(|s| &s.cabin_set)).is_none()
            {
                faults::raise(codes::CABIN_SET_DISPLAY);
            }
            if let Some(p) = dc_volts.as_mut()
                && shown.map(|s| s.dc_volts) != Some(r.dc_volts)
                && draw_dc_volts(p, &r.dc_volts).is_none()
            {
                faults::raise(codes::DC_VOLTS_DISPLAY);
            }
            shown = Some(r);
        }
        ticker.next().await;
    }
}
