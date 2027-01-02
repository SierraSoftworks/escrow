//! Runs the built `escrow` binary the way a person would.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use escrow_proof::{Proof, Salt};
use rstest::rstest;
use tempfile::TempDir;

fn escrow(dir: &Path, args: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_escrow"))
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A command that fails before reading closes the pipe, which is fine.
    let _ = child.stdin.take().unwrap().write_all(stdin);
    child.wait_with_output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

/// Seals `content` as `original`, returning the folder and the proof.
fn sealed(content: &[u8]) -> (TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("original"), content).unwrap();

    let output = escrow(dir.path(), &["seal", "original"], b"");
    assert!(output.status.success(), "{}", stderr(&output));
    let proof = stdout(&output)
        .split_whitespace()
        .find(|word| word.starts_with("v1-"))
        .expect("the proof is shown")
        .to_string();
    (dir, proof)
}

const KEY: &str = "original.escrow-key.json";

fn salt(dir: &TempDir) -> String {
    let key = fs::read_to_string(dir.path().join(KEY)).unwrap();
    let (_, rest) = key.split_once("\"salt\": \"").unwrap();
    rest[..64].to_string()
}

#[rstest]
#[case::text(b"Northfield will win the cup final 2-1.\n".to_vec())]
#[case::binary((0..=255).cycle().take(3_000_000).collect())]
fn a_sealed_file_checks_out(#[case] content: Vec<u8>) {
    let (dir, proof) = sealed(&content);

    let link = format!("https://escrow.example.com/p/{}", &proof[3..]);
    let short = proof.parse::<Proof>().unwrap().to_base64url();
    let short = format!("https://escrow.example.com/s/{short}");
    for reference in [&proof, &link, &short] {
        let output = escrow(
            dir.path(),
            &["verify", reference, "original", "-k", KEY],
            b"",
        );
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        assert!(stdout(&output).starts_with("Yes, it's the same."));
    }

    let output = escrow(
        dir.path(),
        &["verify", &proof, "-", "--salt", &salt(&dir)],
        &content,
    );
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
}

#[test]
fn a_key_phrase_does_as_well_as_a_key_file() {
    let (dir, proof) = sealed(b"hello");
    let salt: Salt = salt(&dir).parse().unwrap();
    let phrase = salt.expose_phrase();
    let link = format!(
        "https://escrow.example.com/s/{}/{}",
        proof.parse::<Proof>().unwrap().words(),
        &proof[3..]
    );
    let check = |phrase: &str| {
        let args = ["verify", &link, "original", "--key-phrase", phrase];
        escrow(dir.path(), &args, b"")
    };
    let output = check(&phrase);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let output = check(&Salt::generate().unwrap().expose_phrase());
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));

    let short = phrase.rsplit_once(' ').unwrap().0;
    let output = check(short);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("24 words"), "{}", stderr(&output));
    assert!(!stderr(&output).contains(short));

    let both = ["verify", &link, "original", "-k", KEY, "--key-phrase", "x"];
    assert_eq!(escrow(dir.path(), &both, b"").status.code(), Some(2));
}

#[test]
fn a_changed_file_does_not() {
    let (dir, proof) = sealed(b"Northfield will win 2-1.");
    let check = |content: &[u8]| {
        let output = escrow(dir.path(), &["verify", &proof, "-", "-k", KEY], content);
        assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
        stdout(&output)
    };

    assert!(check(b"Northfield will win 3-1.").starts_with("No, this is different."));
    assert!(check(b"\xff\xfe").starts_with("No, this is different."));

    let near = check(b"Northfield will win 2-1.\n");
    assert!(near.contains("extra line break at the end"), "{near}");
}

#[test]
fn without_a_key_file_the_original_is_enough() {
    let dir = tempfile::tempdir().unwrap();
    let seal = |content: &[u8]| {
        let output = escrow(dir.path(), &["seal", "-", "--no-key-file"], content);
        assert!(output.status.success(), "{}", stderr(&output));
        let text = stdout(&output);
        assert!(text.contains("guesses the original"), "{text}");
        let proof = text.split_whitespace().find(|w| w.starts_with("v1-"));
        proof.unwrap().to_owned()
    };
    let proof = seal(b"heads");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    assert_eq!(proof, seal(b"heads"), "it depends on nothing else");

    for (content, code) in [("heads", 0), ("heads\n", 1), ("tails", 1)] {
        let args = ["verify", &proof, "-", "--no-key-file"];
        let output = escrow(dir.path(), &args, content.as_bytes());
        assert_eq!(output.status.code(), Some(code), "{content:?}");
    }
}

#[test]
fn sealing_never_reveals_the_salt() {
    let (dir, _) = sealed(b"secret");
    let args = ["seal", "original", "--key-file", "second.json"];
    let output = escrow(dir.path(), &args, b"");
    let key = fs::read_to_string(dir.path().join("second.json")).unwrap();
    let (_, rest) = key.split_once("\"salt\": \"").unwrap();
    assert!(!stdout(&output).contains(&rest[..64]));
    assert_ne!(rest[..64], salt(&dir), "each seal gets its own salt");
}

#[cfg(unix)]
#[test]
fn only_the_owner_can_read_a_key_file() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, _) = sealed(b"secret");
    let mode = fs::metadata(dir.path().join(KEY))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn an_existing_key_file_is_never_replaced() {
    let (dir, _) = sealed(b"secret");
    let before = salt(&dir);
    let output = escrow(dir.path(), &["seal", "original"], b"");
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("already exists"));
    assert_eq!(stdout(&output), "", "no proof is shown without a key");
    assert_eq!(salt(&dir), before);
}

#[test]
fn a_key_file_for_another_seal_is_noticed() {
    let (dir, _) = sealed(b"what I now claim");
    let (_, promised) = sealed(b"what I promised");
    let output = escrow(
        dir.path(),
        &["verify", &promised, "original", "-k", KEY],
        b"",
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("different seal"));
}

#[rstest]
#[case::words("current parade vintage snake detect word", "aren't enough")]
#[case::short_link(
    "https://escrow.example.com/p/current-parade-vintage-snake-detect-word",
    "aren't enough"
)]
#[case::damaged("v1-1234", "couldn't read the proof")]
fn only_a_full_proof_will_do(#[case] reference: &str, #[case] expected: &str) {
    let (dir, _) = sealed(b"secret");
    let output = escrow(
        dir.path(),
        &["verify", reference, "original", "-k", KEY],
        b"",
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains(expected), "{}", stderr(&output));
}

#[rstest]
#[case::missing(&["seal", "missing"], "couldn't read missing")]
#[case::stdin_without_a_key_path(&["seal", "-"], "--key-file")]
#[case::nothing(&["seal", "-", "-k", "key.json"], "nothing in standard input")]
fn sealing_mistakes_are_explained(#[case] args: &[&str], #[case] expected: &str) {
    let dir = tempfile::tempdir().unwrap();
    let output = escrow(dir.path(), args, b"");
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains(expected), "{}", stderr(&output));
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_bad_salt_is_not_repeated_back() {
    let (dir, proof) = sealed(b"secret");
    let bad = &salt(&dir)[..62];
    let output = escrow(
        dir.path(),
        &["verify", &proof, "original", "--salt", bad],
        b"",
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(!stderr(&output).contains(bad));
}

/// The promise that nobody has to trust this program: OpenSSL must agree.
///
/// Run with `cargo test -- --ignored`, which CI does.
#[rstest]
#[case::empty_line(b"\n".to_vec())]
#[case::text("Caf\u{e9}, 2-1.\n".as_bytes().to_vec())]
#[case::binary((0..=255).cycle().take(200_000).collect())]
#[ignore = "needs the openssl command"]
fn openssl_agrees(#[case] content: Vec<u8>) {
    let (dir, proof) = sealed(&content);
    let output = Command::new("openssl")
        .args(["dgst", "-sha256", "-mac", "HMAC", "-macopt"])
        .arg(format!("hexkey:{}", salt(&dir)))
        .arg("original")
        .current_dir(dir.path())
        .output()
        .expect("openssl is installed");
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stdout(&output).trim_end().ends_with(&proof[3..]),
        "{proof} is not {}",
        stdout(&output)
    );
}
