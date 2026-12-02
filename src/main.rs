mod app;
mod catalog;
mod cli;
mod config;
mod doctor;
mod local;
mod player;
mod provider;
mod providers;
mod tui;
mod updates;

use std::process::ExitCode;

use clap::Parser;

fn main() -> ExitCode {
    match app::run(cli::Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}
