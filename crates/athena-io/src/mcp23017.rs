//! MCP23017 16-bit I²C GPIO expander, used for switch inputs.
//!
//! Set up for panel switches: every input with its pull-up on, read active
//! low (a contact closes to ground); GPA7 and GPB7 as outputs driven low
//! (current datasheets make them output-only); INTA and INTB mirrored and
//! open-drain, so the INT lines of several expanders can share one GPIO;
//! an interrupt on any change. Reading the ports clears the interrupt.

use embedded_hal_async::i2c::I2c;

// Register addresses with IOCON.BANK = 0 (A and B interleaved).
const IODIRA: u8 = 0x00;
const GPINTENA: u8 = 0x04;
const DEFVALA: u8 = 0x06;
const IOCON: u8 = 0x0A;
const GPPUA: u8 = 0x0C;
const GPIOA: u8 = 0x12;
const OLATA: u8 = 0x14;

/// IOCON: INTA/INTB mirrored.
const IOCON_MIRROR: u8 = 0x40;
/// IOCON: INT pins open-drain.
const IOCON_ODR: u8 = 0x04;

/// Pins 0-6 of each port are inputs; pin 7 (GPA7/GPB7) is an output.
pub const INPUT_MASK: u8 = 0x7F;

/// Both ports as one value: bit n is GPAn for n < 8, GPB(n-8) above.
pub type Ports = u16;

/// Every input open (no contact closed): what to use for an expander that
/// doesn't answer.
pub const ALL_OPEN: Ports = 0xFFFF;

/// Whether the contact on `pin` (0-15) is closed: inputs are active low.
pub const fn closed(ports: Ports, pin: u8) -> bool {
    ports & (1 << pin) == 0
}

pub struct Mcp23017 {
    address: u8,
}

impl Mcp23017 {
    /// `address` is 0x20-0x27 (A2..A0 strapping).
    pub const fn new(address: u8) -> Self {
        Self { address }
    }

    pub const fn address(&self) -> u8 {
        self.address
    }

    /// Configure for switch inputs. Safe to repeat (e.g. after the expander
    /// lost power).
    pub async fn init<I: I2c>(&self, i2c: &mut I) -> Result<(), I::Error> {
        // IOCON first: the other addresses assume BANK = 0, which is the
        // power-on default.
        i2c.write(self.address, &[IOCON, IOCON_MIRROR | IOCON_ODR])
            .await?;
        // Outputs low before they're made outputs.
        i2c.write(self.address, &[OLATA, 0, 0]).await?;
        i2c.write(self.address, &[IODIRA, INPUT_MASK, INPUT_MASK])
            .await?;
        i2c.write(self.address, &[GPPUA, INPUT_MASK, INPUT_MASK])
            .await?;
        // INTCON stays 0: interrupt on any change from the last read.
        i2c.write(self.address, &[DEFVALA, 0, 0]).await?;
        i2c.write(self.address, &[GPINTENA, INPUT_MASK, INPUT_MASK])
            .await
    }

    /// Read both ports in one transaction, so a selector's contacts all
    /// come from the same moment. Clears a pending interrupt.
    pub async fn read<I: I2c>(&self, i2c: &mut I) -> Result<Ports, I::Error> {
        let mut buf = [0u8; 2];
        i2c.write_read(self.address, &[GPIOA], &mut buf).await?;
        Ok(u16::from_le_bytes(buf))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_i2c::FakeI2c;
    use embassy_futures::block_on;

    #[test]
    fn init_sets_pull_ups_inputs_and_shared_open_drain_interrupt() {
        let mut bus = FakeI2c::default();
        block_on(Mcp23017::new(0x21).init(&mut bus)).unwrap();
        let w: Vec<Vec<u8>> = bus
            .writes
            .iter()
            .map(|(a, b)| {
                assert_eq!(*a, 0x21);
                b.clone()
            })
            .collect();
        assert_eq!(
            w,
            vec![
                vec![0x0A, 0x44],
                vec![0x14, 0, 0],
                vec![0x00, 0x7F, 0x7F],
                vec![0x0C, 0x7F, 0x7F],
                vec![0x06, 0, 0],
                vec![0x04, 0x7F, 0x7F],
            ]
        );
    }

    #[test]
    fn read_gets_both_ports_and_inputs_are_active_low() {
        let mut bus = FakeI2c::default();
        // GPA = 0b1111_1110 (GPA0 closed), GPB = 0b1011_1111 (GPB6 closed).
        bus.reads.push_back(vec![0xFE, 0xBF]);
        let ports = block_on(Mcp23017::new(0x20).read(&mut bus)).unwrap();
        assert_eq!(bus.writes, vec![(0x20, vec![0x12])]);
        assert!(closed(ports, 0));
        assert!(!closed(ports, 1));
        assert!(closed(ports, 14));
        assert!(!closed(ports, 13));
        assert!((0..16).all(|p| !closed(ALL_OPEN, p)));
    }

    #[test]
    fn a_missing_expander_is_an_error() {
        let mut bus = FakeI2c {
            absent: true,
            ..FakeI2c::default()
        };
        assert!(block_on(Mcp23017::new(0x23).read(&mut bus)).is_err());
    }
}
