use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use escrow_proof::{MAX_COMPARED_TEXT, Proof, Prover, Salt};
use human_errors::{Error, wrap_user};
use zeroize::Zeroizing;

const ADVICE: &[&str] = &["Check that the file exists and that you are allowed to read it."];

/// Content which has been hashed once, straight through.
pub struct Hashed {
    pub proof: Proof,
    pub length: u64,
    /// The content itself, if it is short enough to look for near matches in.
    pub short: Option<Zeroizing<Vec<u8>>>,
}

/// Whether a path means standard input.
pub fn is_stdin(path: &Path) -> bool {
    path.as_os_str() == "-"
}

/// What to call the content when talking about it.
pub fn describe(path: &Path) -> String {
    if is_stdin(path) {
        "standard input".to_string()
    } else {
        path.display().to_string()
    }
}

/// Hashes a file, or standard input for `-`, without holding large ones in memory.
pub fn hash(path: &Path, salt: &Salt) -> Result<Hashed, Error> {
    let failed = |error| {
        wrap_user(
            error,
            format!("We couldn't read {}.", describe(path)),
            ADVICE,
        )
    };

    let mut source: Box<dyn Read> = if is_stdin(path) {
        Box::new(io::stdin().lock())
    } else {
        Box::new(File::open(path).map_err(failed)?)
    };

    let mut prover = Prover::new(salt);
    let mut length = 0;
    let mut short = Some(Zeroizing::new(Vec::new()));
    let mut buffer = Zeroizing::new(vec![0; 64 * 1024]);

    loop {
        let count = match source.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(failed(error)),
        };

        prover.update(&buffer[..count]);
        length += count as u64;

        if length > MAX_COMPARED_TEXT as u64 {
            short = None;
        } else if let Some(short) = &mut short {
            short.extend_from_slice(&buffer[..count]);
        }
    }

    Ok(Hashed {
        proof: prover.finish(),
        length,
        short,
    })
}
