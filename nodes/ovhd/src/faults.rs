//! OVHD's own fault codes (athena-node's start at 1; node codes at 0x100).

use athena_node::faults::FaultCode;

/// U1-U4 not answering: their controls read as open (Invalid or OFF).
pub const EXPANDER: [FaultCode; 4] = [
    FaultCode(0x100),
    FaultCode(0x101),
    FaultCode(0x102),
    FaultCode(0x103),
];
/// PCA9685 not answering: every lamp off.
pub const LAMP_DRIVER: FaultCode = FaultCode(0x110);
pub const CABIN_SET_DISPLAY: FaultCode = FaultCode(0x120);
pub const DC_VOLTS_DISPLAY: FaultCode = FaultCode(0x121);
