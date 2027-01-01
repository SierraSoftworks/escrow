use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use escrow_proof::{KeyFile, Proof, Reference, Salt, explain_match};
use human_errors::{Error, user, wrap_user};
use zeroize::Zeroizing;

use super::input::{self, Hashed};

/// Key files are a few hundred bytes. This stops a mix-up from reading a video.
const MAX_KEY_FILE: u64 = 64 * 1024;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// The proof or full link you were given when it was sealed.
    proof: String,

    /// What you were given to check, or - to read standard input.
    file: PathBuf,

    #[command(flatten)]
    salt: SaltSource,
}

#[derive(Debug, clap::Args)]
#[group(required = true, multiple = false)]
struct SaltSource {
    /// The key file that came with it.
    #[arg(long, short, value_name = "FILE")]
    key_file: Option<PathBuf>,

    /// The salt, if you were given that instead of a key file.
    #[arg(long, value_name = "HEX")]
    salt: Option<String>,

    /// The key phrase, which is 24 words in quotes, if you were given that instead of a key file.
    #[arg(long, value_name = "WORDS")]
    key_phrase: Option<String>,

    /// It was sealed without a key file, so there is nothing else to give.
    #[arg(long)]
    no_key_file: bool,
}

impl Args {
    pub fn run(self) -> Result<ExitCode, Error> {
        let proof = read_proof(&self.proof)?;
        let salt = self.salt.read(&proof)?;
        let keyless = salt.is_none();
        let given = input::hash(&self.file, &salt)?;

        if given.proof == proof {
            println!("Yes, it's the same. This is exactly what was sealed.");
            return Ok(ExitCode::SUCCESS);
        }

        match near_match(&proof, &salt, &given) {
            Some(differences) => {
                println!("Almost. The text is what was sealed, but {differences}.");
                println!("That often happens when text is copied and pasted.");
            }
            None => {
                println!("No, this is different. Something has changed since it was sealed.");
                if keyless {
                    println!(
                        "Ask for the original file, exactly as it was, and whether it has a key file or a key phrase."
                    );
                } else {
                    println!(
                        "Ask for the original file, exactly as it was, and its key file or key phrase."
                    );
                }
            }
        }
        Ok(ExitCode::FAILURE)
    }
}

/// Reads the proof, insisting on a full one.
///
/// It has to come from whoever is checking. The key file holds a proof too, but
/// an author could hand over a matching key file for something else entirely.
fn read_proof(given: &str) -> Result<Proof, Error> {
    match Reference::parse(given) {
        Ok(Reference::Proof(proof)) => Ok(proof),
        Ok(Reference::Words(_)) => Err(user(
            "Six words or a short link aren't enough to check against.",
            &[
                "Use the full proof, which starts with v1-, or the full link.",
                "Someone determined could make two things that share the same six words.",
            ],
        )),
        Err(error) => Err(wrap_user(
            error,
            "We couldn't read the proof you gave.",
            &["Copy the whole proof, which is v1- followed by 64 characters."],
        )),
    }
}

impl SaltSource {
    fn read(self, proof: &Proof) -> Result<Salt, Error> {
        if self.no_key_file {
            return Ok(Salt::NONE);
        }
        if let Some(path) = self.key_file {
            let key = read_key_file(&path)?;
            if key.proof != *proof {
                return Err(user(
                    format!("{} belongs to a different seal.", path.display()),
                    &["Ask for the key file that goes with the proof you were given."],
                ));
            }
            return Ok(key.salt);
        }
        if let Some(phrase) = self.key_phrase {
            return Salt::from_phrase(&Zeroizing::new(phrase)).map_err(|error| {
                wrap_user(
                    error,
                    "We couldn't read the key phrase you gave.",
                    &["Copy all 24 words in order, and put quotes around them."],
                )
            });
        }

        let salt = Zeroizing::new(self.salt.unwrap_or_default());
        salt.parse().map_err(|error| {
            wrap_user(
                error,
                "We couldn't read the salt you gave.",
                &["Copy the whole salt, which is exactly 64 characters."],
            )
        })
    }
}

fn read_key_file(path: &Path) -> Result<KeyFile, Error> {
    let failed = |error| {
        wrap_user(
            error,
            format!("We couldn't read the key file {}.", path.display()),
            &["Check that the file exists and that you are allowed to read it."],
        )
    };

    let unusable = |error: escrow_proof::KeyFileError| {
        wrap_user(
            error,
            format!("We couldn't use {}.", path.display()),
            &["Check that you chose the key file and not the original, or ask for it again."],
        )
    };

    if fs::metadata(path).map_err(failed)?.len() > MAX_KEY_FILE {
        return Err(unusable(escrow_proof::KeyFileError::NotAKeyFile));
    }

    let bytes = Zeroizing::new(fs::read(path).map_err(failed)?);
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| unusable(escrow_proof::KeyFileError::NotAKeyFile))?;
    KeyFile::from_json(text).map_err(unusable)
}

fn near_match(proof: &Proof, salt: &Salt, given: &Hashed) -> Option<String> {
    let text = std::str::from_utf8(given.short.as_ref()?).ok()?;
    let differences: Vec<_> = explain_match(proof, salt, text)?
        .iter()
        .map(ToString::to_string)
        .collect();
    Some(differences.join(", and "))
}
