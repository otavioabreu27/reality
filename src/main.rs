use std::process::ExitCode;

use clap::Parser;
use reality::cli::{run, Cli};
use reality::config::XdgPaths;
use reality::ui::{TerminalUi, Ui};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("prompt") {
        if let Some((format, bare)) = reality::shell::parse_fast_prompt_args(&args[2..]) {
            return reality::shell::fast_prompt_main(&format, bare);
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

    reality::update::maybe_auto_update(cli.quiet, cli.json, &paths);

    match run(cli, &paths, &ui) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            ui.error(&format!("{err:#}"));
            ExitCode::FAILURE
        }
    }
}
