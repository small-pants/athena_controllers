//! A fake I²C bus for driver tests: records writes and answers reads from
//! a queue.

use std::collections::VecDeque;
use std::vec::Vec;

use embedded_hal_async::i2c::{ErrorKind, ErrorType, I2c, Operation};

#[derive(Default)]
pub struct FakeI2c {
    /// (address, bytes) of every write, in order.
    pub writes: Vec<(u8, Vec<u8>)>,
    /// Bytes returned by reads, in order.
    pub reads: VecDeque<Vec<u8>>,
    /// Every transaction fails (device missing).
    pub absent: bool,
}

impl ErrorType for FakeI2c {
    type Error = ErrorKind;
}

impl I2c for FakeI2c {
    async fn transaction(
        &mut self,
        address: u8,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Self::Error> {
        if self.absent {
            return Err(ErrorKind::NoAcknowledge(
                embedded_hal_async::i2c::NoAcknowledgeSource::Address,
            ));
        }
        for op in operations {
            match op {
                Operation::Write(bytes) => self.writes.push((address, bytes.to_vec())),
                Operation::Read(buf) => {
                    let data = self.reads.pop_front().unwrap_or_default();
                    for (b, d) in buf.iter_mut().zip(data) {
                        *b = d;
                    }
                }
            }
        }
        Ok(())
    }
}
