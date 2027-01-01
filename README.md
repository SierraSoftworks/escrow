# Escrow

**Seal something now, and show later that it never changed.**

Escrow makes a short proof of any file or message. The proof gives nothing away, so you can share
it immediately. When you later reveal the original, anyone can check that it is exactly what you
sealed.

> **Status: early development.** The command line, the server and its web pages work. Anyone can
> seal something, open a link or check something without an account.

## Installing

Download the program for Linux or Windows from the
[releases page](https://github.com/SierraSoftworks/escrow/releases). The server is also published as
an image, `ghcr.io/sierrasoftworks/escrow`.

On a Mac, or to build it yourself, you need a stable [Rust toolchain](https://rustup.rs) and
[Trunk](https://trunkrs.dev). The web pages are built first, because they are embedded in the program:

```sh
rustup target add wasm32-unknown-unknown
(cd escrow-ui && trunk build --release)
cargo install --path escrow-server
```

If you only want the command line, you can skip the first two.

## Using the command line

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

If they gave you a key phrase instead of a key file, use `--key-phrase` with its 24 words in quotes.

If it isn't sensitive and you don't mind people guessing, you can do without the key file. The original
is then all anyone needs, but anyone who guesses it can tell that they are right:

```sh
escrow seal --no-key-file prediction.txt
escrow verify v1-3614… prediction.txt --no-key-file
```

`verify` exits with 0 if the file is exactly what was sealed, 1 if it isn't, and 2 if it couldn't be
checked.

You don't have to trust Escrow to check a proof. OpenSSL gives the same 64 digits, using the salt
from the key file:

```sh
openssl dgst -sha256 -mac HMAC -macopt hexkey:<salt> prediction.txt
```

## Running the server

The server registers proofs for people who have an account, so that they can show when they made them,
and gives each one a link. If you want, it also keeps the original for you, encrypted, until you release
it. Each seal expires on a date that you choose, and then the server deletes everything it has about it.
The full link still works, but no longer shows when it was sealed.

People without an account can seal things on its pages too. The server stores nothing about those, so
nothing shows when they were made.

```sh
cp config.example.toml config.toml
escrow serve
```

[config.example.toml](config.example.toml) describes every setting. The first time it starts, the
server writes two files to its data folder:

- `escrow.sqlite.key` encrypts everything secret. **Back it up separately from the databases.**
  Without it, nothing the server holds can ever be read.
- `setup-token` makes the first account, and stops working once you have used it.

Then open the address you set as `base_url`, and use the code in `setup-token` to make your account.
You sign in with a passkey, so there is no password.

After that, `sign_ups` in the `[accounts]` section decides who else can have an account:

- `invite`, the default, needs a link that you make on the **Your account** page. Each one lets one
  person in, and works for a week.
- `open` lets in anyone who can reach the server. Look at the storage limits in `[limits]` first.
- `closed` lets in nobody.

`max_keep_days` in `[limits]` is the longest that a seal can be kept, which is a year unless you change
it. Seals made before there were expiry dates are kept until their author chooses one.

When someone pastes a link to a seal into a chat app, the app can show its picture and six words, and
its title if the server has a record of it. The app fetches those from Escrow itself, so `base_url` has
to be an address it can reach.

To let people use single sign-on as well as passkeys, register Escrow with an OpenID Connect provider,
using `<base_url>/sign-in/return` as the redirect address, and fill in the `[oidc]` section. It can
have its own `sign_ups`, for example to let in everyone at your organisation. Anyone can link it to an
account they already have, or add a passkey to an account they made with it, on the
**Your account** page. If you remove or change the provider, only those who have a passkey can still get
in, so ask everyone to add one first.

To run it as a container, put `config.toml` in `/config` and keep `/data` on a volume. The
configuration needs `listen = "0.0.0.0:8080"` and `data_dir = "/data"`. Only run one copy at a time on
the same data.

What the server promises, and its API, are described in [docs/server.md](docs/server.md).

## How it works

A proof is an HMAC-SHA-256 of the content, keyed with 32 random bytes. The exact format, and what a
proof does *not* show, are described in [docs/proof-format.md](docs/proof-format.md).

| Crate | Holds |
| --- | --- |
| `escrow-proof` | Salts, proofs, words, seal artwork, key files and key phrases. No I/O, and builds for the browser. |
| `escrow-api` | What the server and its clients say to each other. Builds for the browser too. |
| `escrow-server` | The `escrow` command, which includes the web service. |
| `escrow-ui` | The web pages. It is built by Trunk, outside the workspace. |

## Developing

```sh
cargo test --workspace -- --include-ignored   # the ignored tests need openssl
cargo clippy --workspace --all-targets -- -D warnings
```

To work on the web pages, run `escrow serve` with `base_url = "http://localhost:8080"`, then
`trunk serve` in `escrow-ui`, and open <http://localhost:8081>. Check them with:

```sh
cd escrow-ui
cargo test
cargo clippy --target wasm32-unknown-unknown --all-targets -- -D warnings
```

The tests in `e2e` drive a real browser against a real server. Build the pages and the server first:

```sh
(cd escrow-ui && trunk build --release) && cargo build
cd e2e && npm ci && npm run install-browsers && npm test
```

To cut a release, run the **Release** workflow on `main` once its tests have passed. It chooses the next
version, and publishes nothing unless everything builds and starts.
