//! `seda` CLI entry point: delegates to the shared library crate (`seda_cli::run_cli`).

use std::process::ExitCode;

fn main() -> ExitCode {
    seda_cli::run_cli()
}
