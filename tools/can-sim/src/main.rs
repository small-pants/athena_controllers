//! can-sim command line. See the README for adapter setup and examples.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use can_sim::{bus, run};

#[derive(Parser)]
#[command(
    version,
    about = "Plays Athena CAN nodes, watches the bus and runs scripted bench tests"
)]
struct Cli {
    /// socketcan:<iface> (Linux), slcan:<serial port>, or mem.
    #[arg(long, env = "CAN_SIM_BUS")]
    bus: String,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Decode the bus live: every message's latest fields, period and
    /// staleness, a heartbeat table, unknown IDs and decode errors.
    Monitor {
        /// Also write every frame to this file in candump -L format.
        #[arg(long)]
        log: Option<PathBuf>,
    },
    /// Send one frame from named fields, e.g.
    /// `send HVAC_CMD set_temperature=21.0C auto=true fan=AUTO`.
    Send {
        message: String,
        /// field=value pairs; unset fields are 0.
        fields: Vec<String>,
    },
    /// Run scenario files (or every .toml in a directory). Exit code 0 if
    /// every check passed, 1 if any failed.
    Play {
        #[arg(required = true)]
        scenarios: Vec<PathBuf>,
        /// Also run scenarios marked slow = true.
        #[arg(long)]
        include_slow: bool,
        /// Don't wait for Enter after a scenario's setup note.
        #[arg(long, short)]
        yes: bool,
    },
    /// Send a candump -L log with its original timing.
    Replay { log: PathBuf },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run_cli(cli) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run_cli(cli: Cli) -> anyhow::Result<bool> {
    // Check scenario files before touching the bus, so a typo is reported
    // even with no adapter plugged in.
    if let Command::Play { scenarios, .. } = &cli.command {
        for f in run::scenario_files(scenarios)? {
            can_sim::scenario::load(&f)?;
        }
    }
    let mut bus = bus::open(&cli.bus)?;
    match cli.command {
        Command::Monitor { log } => run::monitor(bus.as_mut(), log.as_deref()).map(|_| true),
        Command::Send { message, fields } => {
            run::send(bus.as_mut(), &message, &fields).map(|_| true)
        }
        Command::Play {
            scenarios,
            include_slow,
            yes,
        } => run::play(
            bus.as_mut(),
            &scenarios,
            &run::PlayOptions { include_slow, yes },
        ),
        Command::Replay { log } => run::replay(bus.as_mut(), &log).map(|_| true),
    }
}
