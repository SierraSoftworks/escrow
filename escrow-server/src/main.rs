//! `escrow`: seal something now, and show later that it never changed.

// This is a command line tool, so its answers belong on standard output.
#![allow(clippy::print_stdout)]

mod auth;
mod cli;
mod config;
mod crypto;
mod db;
mod web;

use std::process::ExitCode;

use clap::Parser;

#[derive(Debug, Parser)]
#[command(name = "escrow", version, arg_required_else_help = true)]
#[command(about = "Seal something now, and show later that it never changed.")]
struct Args {
    #[command(subcommand)]
    command: cli::Command,
}

fn main() -> ExitCode {
    match Args::parse().command.run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("{}", human_errors::pretty(&error));
            ExitCode::from(2)
        }
    }
}
