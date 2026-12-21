use std::process::ExitCode;

use clap::Parser;
use ctx::cli::{Cli, run};
use ctx::config::XdgPaths;
use ctx::ui::{TerminalUi, Ui};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("prompt") {
        if let Some((format, bare)) = ctx::shell::parse_fast_prompt_args(&args[2..]) {
            return ctx::shell::fast_prompt_main(&format, bare);
        }
    }

    let cli = Cli::parse_from(args);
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
