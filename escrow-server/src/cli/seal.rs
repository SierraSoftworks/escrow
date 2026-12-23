use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use escrow_proof::{KeyFile, Salt, SealArt};
use human_errors::{Error, user, wrap_system, wrap_user};

use super::input;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// The file to seal, or - to read standard input.
    file: PathBuf,

    /// Where to save the key file. Defaults to the file's name followed by
    /// `.escrow-key.json`.
    #[arg(long, short, value_name = "FILE")]
    key_file: Option<PathBuf>,

    /// Seal it without a key file, so that the original alone is enough to check it.
    ///
    /// Anyone who guesses the content can then tell that they are right, so don't use this for
    /// anything secret that is short or predictable.
    #[arg(long, conflicts_with = "key_file")]
    no_key_file: bool,
}

impl Args {
    pub fn run(self) -> Result<ExitCode, Error> {
        let (key_path, salt) = if self.no_key_file {
            (None, Salt::NONE)
        } else {
            let salt = Salt::generate().map_err(|error| {
                wrap_system(
                    error,
                    "We couldn't make a secure seal.",
                    &["Try again, and report this if it keeps happening."],
                )
            })?;
            (Some(self.key_path()?), salt)
        };

        let sealed = input::hash(&self.file, &salt)?;
        if sealed.length == 0 {
            return Err(user(
                format!(
                    "There is nothing in {} to seal.",
                    input::describe(&self.file)
                ),
                &["Check that you chose the right file, and that it has been saved."],
            ));
        }

        if let Some(key_path) = &key_path {
            let key = KeyFile {
                proof: sealed.proof,
                salt,
                name: (!input::is_stdin(&self.file))
                    .then(|| self.file.file_name())
                    .flatten()
                    .map(|name| name.to_string_lossy().into_owned()),
            };
            // Saved before anything is shown: a proof nobody can open is worthless.
            save(key_path, key.to_json().as_bytes())?;
        }

        println!("Sealed {}.", input::describe(&self.file));
        println!();
        println!("  Words    {}", sealed.proof.words().spaced());
        println!("  Picture  {}", SealArt::new(&sealed.proof).describe());
        println!("  Proof    {}", sealed.proof);
        let Some(key_path) = key_path else {
            println!();
            println!(
                "Share the proof now. Anyone who guesses the original can tell they're right."
            );
            println!("Keep an exact copy of the original, and share it to open the seal.");
            return Ok(ExitCode::SUCCESS);
        };
        println!("  Key file {}", key_path.display());
        println!();
        println!("Share the proof now. It gives nothing away.");
        println!(
            "Keep the key file and an exact copy of the original, and share both to open the seal."
        );
        println!("If you lose either one, nobody can ever open it.");
        Ok(ExitCode::SUCCESS)
    }

    fn key_path(&self) -> Result<PathBuf, Error> {
        if let Some(path) = &self.key_file {
            return Ok(path.clone());
        }
        if input::is_stdin(&self.file) {
            return Err(user(
                "Choose where to save the key file when sealing standard input.",
                &["Add an option such as --key-file message.escrow-key.json."],
            ));
        }

        let mut path = self.file.clone().into_os_string();
        path.push(".escrow-key.json");
        Ok(path.into())
    }
}

/// Saves the key file, readable only by its owner, and never over another one:
/// replacing a key would leave an earlier seal impossible to open.
fn save(path: &Path, content: &[u8]) -> Result<(), Error> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);

    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    let mut file = options.open(path).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            user(
                format!("{} already exists, so we left it alone.", path.display()),
                &[
                    "It may be the only way to open an earlier seal, so keep it.",
                    "Use --key-file to save this one somewhere else.",
                ],
            )
        } else {
            cannot_save(path, error)
        }
    })?;

    file.write_all(content)
        .and_then(|()| file.sync_all())
        .map_err(|error| cannot_save(path, error))
}

fn cannot_save(path: &Path, error: io::Error) -> Error {
    wrap_user(
        error,
        format!("We couldn't save the key file to {}.", path.display()),
        &[
            "Check that the folder exists, has space, and that you are allowed to write to it.",
            "Use --key-file to save it somewhere else.",
        ],
    )
}
