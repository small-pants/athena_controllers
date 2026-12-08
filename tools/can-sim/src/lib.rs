//! can-sim: joins the Athena CAN bus from a laptop to play any node, watch
//! the bus, and run scripted tests. The binary is a thin shell over these
//! modules, which are tested on their own.

pub mod bus;
pub mod codec;
pub mod frame;
pub mod monitor;
pub mod names;
pub mod player;
pub mod run;
pub mod scenario;
pub mod sched;
pub mod value;
