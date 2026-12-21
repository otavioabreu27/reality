use std::process::ExitCode;

use clap::Parser;
use ctx::cli::{Cli, run};
use ctx::config::XdgPaths;
use ctx::ui::{TerminalUi, Ui};

fn main() -> ExitCode {
    let cli = Cli::parse();
    let ui = TerminalUi::new(cli.quiet, cli.json);
    let paths = match XdgPaths::from_env() {
        Ok(paths) => paths,
        Err(err) => {
            ui.error(&format!("{err:#}"));
            return ExitCode::FAILURE;
        }
    };

    match run(cli, &paths, &ui) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            ui.error(&format!("{err:#}"));
            ExitCode::FAILURE
        }
    }
}
