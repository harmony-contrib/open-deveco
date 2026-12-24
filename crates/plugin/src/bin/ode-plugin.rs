//! Developer CLI. `open_deveco_plugin::cli` owns validation, scaffolding,
//! builds, dev-watch, signing, index publishing and Zed import previews.
use std::process::ExitCode;

fn main() -> ExitCode {
    match open_deveco_plugin::cli::run(std::env::args_os().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
