# Escrow

**Seal something now, and show later that it never changed.**

Escrow makes a short proof of any file or message. The proof gives nothing away, so you can share
it immediately. When you later reveal the original, anyone can check that it is exactly what you
sealed.

> **Status: early development.** The proof library and the `seal` and `verify` commands work. The
> web service (SQLite storage, sign-in, links and the browser UI) has not been built yet.

## Using the command line

Build it with a stable [Rust toolchain](https://rustup.rs):

```sh
cargo install --path escrow-server
```

Seal a file, then share the proof it prints:

```sh
escrow seal prediction.txt
```

This also writes `prediction.txt.escrow-key.json`. Keep it secret, along with an exact copy of the
original, until you want to open the seal. If you lose either one, nobody can ever open it.

To open the seal, send someone both files. They check them against the proof you gave them earlier:

```sh
escrow verify v1-3614… prediction.txt --key-file prediction.txt.escrow-key.json
```

It exits with 0 if the file is exactly what was sealed, 1 if it isn't, and 2 if it couldn't be
checked.

You don't have to trust Escrow to check a proof. OpenSSL gives the same 64 digits, using the salt
from the key file:

```sh
openssl dgst -sha256 -mac HMAC -macopt hexkey:<salt> prediction.txt
```

## How it works

A proof is an HMAC-SHA-256 of the content, keyed with 32 random bytes. The exact format, and what a
proof does *not* show, are described in [docs/proof-format.md](docs/proof-format.md).

| Crate | Holds |
| --- | --- |
| `escrow-proof` | Salts, proofs, words, seal artwork and key files. No I/O, and builds for the browser. |
| `escrow-server` | The `escrow` command, and in future the web service. |

## Developing

```sh
cargo test --workspace -- --include-ignored   # the ignored tests need openssl
cargo clippy --workspace --all-targets -- -D warnings
```
