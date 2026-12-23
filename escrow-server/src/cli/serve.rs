use std::path::PathBuf;
use std::process::ExitCode;

use human_errors::{Error, ResultExt};
use tracing_batteries::{OpenTelemetry, Session};

use crate::config::Config;
use crate::web;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// The configuration file. See config.example.toml for what goes in it.
    #[arg(
        long,
        short,
        value_name = "FILE",
        default_value = "config.toml",
        env = "ESCROW_CONFIG"
    )]
    config: PathBuf,

    /// Environment variables for the configuration to use, one NAME=value on each line.
    #[arg(long, value_name = "FILE", default_value = ".env")]
    env: PathBuf,

    /// Check the configuration, then stop without starting the server.
    #[arg(long)]
    check: bool,
}

impl Args {
    pub fn run(self) -> Result<ExitCode, Error> {
        if self.env.is_file() {
            dotenvy::from_path_override(&self.env).wrap_user_err(
                format!("We could not read '{}'.", self.env.display()),
                &["Check that each line looks like NAME=value."],
            )?;
        }
        let config = Config::load(&self.config)?;
        if self.check {
            println!("'{}' is ready to use.", self.config.display());
            return Ok(ExitCode::SUCCESS);
        }

        actix_web::rt::System::new().block_on(async {
            // Logs go to standard output, and further only if the operator sets
            // OTEL_EXPORTER_OTLP_ENDPOINT.
            let session = Session::new("escrow", env!("CARGO_PKG_VERSION"))
                .with_debug_builds()
                .with_battery(OpenTelemetry::new("").with_stdout(true));
            let result = web::serve(config).await;
            session.shutdown();
            result
        })?;
        Ok(ExitCode::SUCCESS)
    }
}
