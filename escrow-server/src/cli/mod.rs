mod input;
mod seal;
mod serve;
mod verify;

use std::process::ExitCode;

use clap::Subcommand;

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Make a proof you can share, and a key file to keep.
    Seal(seal::Args),

    /// Check whether something is exactly what was sealed.
    ///
    /// Exits with 0 if it is, 1 if it isn't, and 2 if it couldn't be checked.
    Verify(verify::Args),

    /// Run the web service.
    Serve(serve::Args),
}

impl Command {
    pub fn run(self) -> Result<ExitCode, human_errors::Error> {
        match self {
            Self::Seal(args) => args.run(),
            Self::Verify(args) => args.run(),
            Self::Serve(args) => args.run(),
        }
    }
}
