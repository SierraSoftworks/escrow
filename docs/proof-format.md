# Proof format, version 1

Everything here is permanent: proofs, words and pictures that people have already saved must keep
their meaning. A different construction needs a new version.

## Proof

```text
proof = "v1-" + hex(HMAC-SHA-256(key = salt, message = content))
```

- **Salt:** exactly 32 bytes from the operating system's random source, or Web Crypto in a browser.
  Other lengths are rejected. HMAC pads short keys with zeros and hashes long ones, so with free
  lengths two salts could give one proof. Nobody can choose their own salt, but they can choose
  to have none.
- **Content:** the exact bytes. Files are never altered. Text typed into the browser is UTF-8 with
  `\n` line endings, and is not trimmed or normalised.
- **Not covered:** file names, titles and dates. Anything that matters belongs inside the content.

While the salt is secret, the proof reveals nothing, even about a one-word message. Once it is
public anyone can test guesses, so a salt must never be published without its content.

### No salt

An author who doesn't mind people guessing can leave the salt out. It is then 32 zero bytes, which
HMAC treats the same as an empty key. The original alone is enough to check the proof, so there is no
key file. In return:

- Anyone who guesses the content can tell that they are right, before it is opened. A score, a name or
  a date is easy to guess.
- Everybody who seals the same content gets the same proof, words and picture.

The proof itself doesn't show whether it has a salt. A server's record says so in `guessable`, and never
accepts zeros as the salt of a seal that is supposed to be protected.

## Six words

The first 66 bits of the proof, most significant first, as six 11-bit indexes into the
[BIP-39 English list](https://github.com/bitcoin/bips/blob/master/bip-0039/english.txt).

Words are for reading aloud and looking a seal up. An author who tries about 2^33 salts can find two
contents that share the same six, so they are never accepted as proof.

## Picture

Drawn from `SHA-256("escrow-seal-v1" || proof)`, where `proof` is the 32 raw bytes. Quarters run left
to right, then top to bottom.

| Bytes | Bits | Choose |
| --- | --- | --- |
| 0 | 0-2, 3-5 | Base colour, large shape |
| 1-4, one per quarter | 0-2, 3-4 | Quarter's shape, highlight colour |
| 5-16, three per quarter | first byte 0-2, then 16 bits | Kind of texture, its light and dark detail |

The palettes and paths are in [`seal.rs`](../escrow-proof/src/seal.rs), pinned by golden files.
Pictures help people notice a difference, and are never accepted as proof either.

## Links

| Link | Carries |
| --- | --- |
| `/p/<six-words>` | 66 bits, enough to look up a seal that a server has a record of |
| `/p/<six-words>/<64 hex digits>` | The whole proof, of a seal that a server had a record of when it was shared |
| `/s/<43 characters>` | The whole proof, of a seal that never had a record |

The 43 characters are the 32 raw bytes in base64url, without padding. The last one's two spare bits are
zero, and anything else is refused. Their case matters, unlike that of hex digits and words. Nothing looks
this kind of seal up, so its link leaves out the words to stay short. The page shows them, and they are how
people notice that a link was altered.

At first it was `/s/<six-words>/<64 hex digits>`, and those links must go on working. Six words can also be
43 characters long and valid base64url, so a reader tries words first. After `/s/` they aren't enough.

If the words and digits of a link disagree, it is refused.

A record adds a title and a date, and may hold the original and the salt. It can expire, and then the
second kind of link still has all that is needed to check an original, but nothing shows when it was
sealed. The third kind is for seals made without an account, and never shows that.

Never look for a record of the third kind. Without a salt, a stranger may have sealed the same content,
with the same proof but their own title and date.

## Key file

JSON holding what is needed, besides the original, to open a seal without a server.

| Field | Meaning |
| --- | --- |
| `format` | Always `escrow-key` |
| `version` | `1` |
| `proof` | The proof |
| `salt` | 64 hex digits, secret until the seal is opened |
| `name` | Optional file name, as a reminder |
| `about` | A note for whoever finds the file, ignored when reading |

The proof inside a key file shows which seal it belongs to and nothing more. Checking always starts
from the proof the recipient already had, since an author could supply a matching key file for
something else.

## Key phrase

The salt as 24 words, for someone who would rather write it down than keep a file. Take the 32 bytes of
the salt followed by the first byte of their SHA-256, and read them as 24 indexes of 11 bits, most
significant first, into the same list as the six words. This is how BIP-39 writes 256 bits, so other
tools can read it. It is only another way to write a random salt: a phrase that somebody made up won't
do.

The last 8 bits show up most mistakes in copying it, but not all. Unlike a key file, a phrase doesn't say
which seal it belongs to. It is just as secret until the seal is opened.

## What a proof does not show

- That the author has the content now. Until a seal is opened, a proof could be 32 random bytes.
- When it was made. The proof carries no time. Only a server's record says that, and only until it
  expires.
- Who made it. Anyone can copy a proof and claim it.
- That it is the only one. Someone could seal ten predictions and open the one that came true.
