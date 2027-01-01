# The server

## What it promises

- **Nothing secret is shown before release.** Until then, only the author can see the salt, the
  original, or the original's name, kind and size. The title is public from the start.
- **It says if a seal can be guessed.** An author can turn off "Prevent guessing", which leaves out
  the salt. The page of that seal tells everyone so. The server still keeps the original to itself
  until release.
- **It never says whether something matches.** If the server compared guesses with a sealed proof, the
  secret salt would protect nothing. Checking happens on your own device, once the salt is released.
  The exception is a seal with no salt. The server keeps only one record for each proof, so sealing the
  same thing in an account while there is one is refused.
- **Authors are anonymous.** An account is a passkey, with no name or email. Public records never
  mention or link accounts. The server's operator can see which seals share an account.
- **You don't need an account to seal something.** The browser makes the seal, and the server stores
  nothing. The link carries the whole proof, so you show it by sending people the original, and the salt
  if there is one. In return, nothing says when it was sealed.
- **Seals in an account expire.** The author chooses when, and can change it until then. After that, the
  server deletes the record, the original and the salt. See [Expiry](#expiry) for what still works.
- **Single sign-on is less private.** Escrow asks the identity provider for no name or email, and
  stores only a hash of its ID for the person. But the provider knows who signs in to Escrow, and an
  operator who knows someone's ID there can work out which account is theirs. A passkey avoids this.
- **An invite doesn't say who used it.** The administrator sees that it was used, but not when or by
  which account.
- **What it keeps, it has checked.** An original is stored only if it makes the proof.
- **Withdrawing and erasing destroy the contents.** The key that everything secret was encrypted with
  is removed from the server's files before the request succeeds. The record stays until it expires,
  and says what happened. Backups are the operator's to look after, and so are traces that a disk may keep of
  files that have changed.

It does not protect against its operator, who can read whatever it holds. If that matters, keep the
original yourself.

## The web pages

- **Seals are made and checked in the browser.** The server is asked for a seal by its six words, and
  the page makes sure that the answer has those words. If the link holds the full proof, it compares
  that too. An opened original is shown only once the page has worked out its proof again.
- **Seals without an account have links of their own**, which start with `/s/`. The page never looks for
  a record of one. Without a salt, somebody else who sealed the same thing has the same proof, and their
  title and date aren't this seal's.
- **What someone checks is never sent anywhere.** The page's security policy lets it talk only to its
  own server.
- **Files are never opened in the page**, apart from ordinary pictures. Everything else is a download.

The pages come from the server too, so an operator who wanted to could change what they do. To check a
seal without trusting the server at all, use `escrow verify` or OpenSSL.

## The life of a seal

```text
sealed ──release──▶ released ──erase──▶ erased
   └────withdraw──▶ withdrawn
```

Nothing ever goes back to sealed. In any of these states, it is forgotten when it expires.

| `custody` | The server keeps | To release it, send |
| --- | --- | --- |
| `held` | The original and the salt | Nothing |
| `salt` | The salt | Nothing, or the original |
| `none` | Neither | The salt, or both |

If `guessable` is true there is no salt, so it is never sent. `custody` is then `held` or `none`, and
releasing a `none` one takes nothing, or the original.

### Expiry

`expires_at` says when a seal will be forgotten. The author can choose a time from 1 day away up to
`max_keep_days` in `/config`. If they don't, it is 90 days, or `max_keep_days` if that is less. They can
change it at any time before then, by the same rules, but can't bring a seal back once it has expired.

From that moment, the server answers as if the seal had never been there. Within about ten minutes it
destroys the seal's key, and then deletes the original, the salt, the title and everything else. Like
any deleted row, the public part can leave traces in the database's file.

What works after that:

- **The full link** still shows the words and the picture, and checks the original against the proof.
  The short link has only the words, so it finds nothing.
- **Nothing says when it was sealed**, what its title was, or whether it was opened.
- **If only the server had the salt, nobody can ever check that seal again**, even with the original.
  Save the key file or key phrase first. The same goes for an original that only the server had.
- **Somebody else can seal the same proof.** It is free again, so anyone who has the link can register
  it in their own account, with a title of their own. The link then shows their record, with the later
  date when they made it.

Seals made before there were dates have no `expires_at`. They are kept until their author chooses one.
Old ones made without an account belong to nobody, so they are kept for good.

## API

Everything is under `/api/v1`, and the types are in the `escrow-api` crate. Errors are JSON, with a
`code` for programs and a `message` for people.

| Request | Who | What it does |
| --- | --- | --- |
| `GET /config` | Anyone | Shows the size limit, how long seals can be kept, who can join, and whether setup is needed |
| `GET /escrows/{proof}` | Anyone | Shows the public record, with the salt once released |
| `GET /words/{six-words}` | Anyone | The same, found by its words |
| `GET /escrows/{proof}/content` | Author, or anyone once released | Downloads the original |
| `GET /escrows/{proof}/opening` | Author | Shows the salt and details of what the server holds |
| `GET /escrows?sealed={true or false}&before={proof}` | Signed in | Lists your own seals, newest first. `sealed` picks those still sealed, or the rest by when they last changed |
| `POST /escrows` | Signed in | Seals something |
| `POST /escrows/{proof}/release` | Author | Opens it to everyone |
| `POST /escrows/{proof}/withdraw` | Author | Destroys a sealed one's contents |
| `POST /escrows/{proof}/erase` | Author | Destroys a released one's contents |
| `POST /escrows/{proof}/expiry` | Author | Changes when it expires, with `{ "expires_at": "…" }` |
| `POST /auth/register/start`, `/finish` | Depends: see below | Makes an account |
| `POST /auth/sign-in/start`, `/finish` | Anyone | Signs in with a passkey |
| `POST /auth/single-sign-on/start`, `/finish` | Depends: see below | Signs in, or makes an account, with the identity provider |
| `POST /auth/sign-out` | Signed in | Signs out |
| `GET /me` | Signed in | Shows your account and CSRF token |
| `GET /passkeys` | Signed in | Lists your passkeys |
| `POST /passkeys/start`, `/finish` | Signed in | Adds another passkey |
| `DELETE /passkeys/{id}` | Signed in | Removes one, and ends the sessions it started |
| `GET /identities` | Signed in | Lists your links to an identity provider |
| `POST /identities/start` | Signed in | Links your account to the identity provider |
| `DELETE /identities/{id}` | Signed in | Removes a link, and ends the sessions it started |
| `GET /invites` | Administrator | Lists invites that haven't expired |
| `POST /invites` | Administrator | Makes one, and shows its token this once |
| `DELETE /invites/{id}` | Administrator | Cancels one |
| `GET /health` | Anyone | Succeeds if the database is working |

When you are signed in, send the `csrf_token` from `/me` in an `x-csrf-token` header with every `POST`
and `DELETE`.

When you look something up by its words, check that the proof you get back makes those same words.
Then the server can't show you a different record without you noticing.

### Making an account

The first account needs `setup_token`, and belongs to the administrator. After that, `sign_ups` in
`/config` says what to send to `/auth/register/start`:

| `sign_ups` | Send |
| --- | --- |
| `invite` | `{ "invite": "…" }` |
| `open` | `{}`, or an invite |
| `closed` | Nothing works |

An invite is used up only when the account is made, so giving up part way doesn't waste it. A link to
`/join#<token>` opens the page for it. The token comes after a `#` so that browsers don't send it with
the address, which keeps it out of the logs of any proxy. Only its hash is stored.

### Single sign-on

If `/config` has a `single_sign_on`, people can also sign in with that OpenID Connect provider:

1. `POST` to `/auth/single-sign-on/start`. Send `{}` to sign in, or `{ "create": { … } }` to make an
   account, with what the table above asks for. Someone who has an account already is only signed in.
   To link the account you are signed in to, `POST` to `/identities/start` instead.
2. Go to the `url` in the answer. The provider sends the browser back to `/sign-in/return`, with a
   `state` and a `code`.
3. `POST` those to `/auth/single-sign-on/finish` within 15 minutes, from the same browser.

Signing in never makes an account by itself, so that someone who has a passkey doesn't end up with a
second account by mistake. `single_sign_on.sign_ups` is the rule for who can make one this way.

An account can have any number of passkeys and links, but the last one that works can't be removed.
Removing someone at the provider stops them signing in that way again. It doesn't end a session that
they already have, which can last 30 days, and doesn't affect their passkeys.

### Link previews

`/p/{words}` and `/p/{words}/{proof}` have Open Graph tags with the seal's title, its words, the day
it was sealed (in UTC) and the address of a picture. They don't say whether it has been opened, because
apps keep previews and wouldn't notice the change.

A full link with no record, and every `/s/{words}/{proof}` link, has tags made from the proof alone: the
title "Something sealed", the words and the picture. An `/s/` link gets those even if there is a record
with the same proof. A short link with no record has no tags.

Pictures are at `/preview/{words}.png`, which needs a record, and `/preview/{proof}.png`, which draws
any proof without looking it up. Write the proof as its 64 hex digits.

`robots.txt` allows only these pages and pictures, because some apps won't preview a page that is off
limits to them. Both say `noindex`, so that search engines still leave them out.

### Limits

`[limits]` sets how much each account can store, how much everyone can store together, and how many
seals an account can make in 24 hours. Going over gets the code `over_limit`. Only originals count
towards storage, so people can always seal something by keeping the original themselves. Withdrawing a
seal or erasing its original frees the space, and so does deleting one that has expired.

`max_keep_days` is the longest that a seal can be kept. Lowering it doesn't change the dates of existing
seals.

Older versions had `anonymous_seals_per_day`. It no longer does anything, and the server logs a reminder
that you can remove it.

On an open server, each address can start 10 accounts at once, and then one more every 10 minutes.

### Sending an original

`POST /escrows` and `/release` take JSON. To include the original, send `multipart/form-data` instead,
with that JSON in a part called `details`, followed by the exact bytes in a part called `original`:

```json
{
  "proof": "v1-…",
  "label": "My prediction",
  "custody": "held",
  "expires_at": "2027-03-01T12:00:00Z",
  "salt": "…",
  "original": { "kind": "file", "name": "prediction.txt" }
}
```

A request that contradicts itself is refused, and nothing in it is stored. For example, the server
won't accept a salt if `custody` is `none`.

To seal something without an account, there is nothing to send: make the proof yourself, and share an
`/s/` link to it. In public records, `anonymous` is true only for old seals, from when the server kept
those too.

## Storage

There are two SQLite databases in the data folder:

- `escrow.sqlite` has the accounts, the public records, and everything secret in encrypted form.
- `escrow-keys.sqlite` has a random key for each seal, encrypted under the server's own key.

A seal's key encrypts its salt, the original's details, and another key that encrypts the original in
256 KiB pieces with AES-256-GCM. The pieces are chained, so they can't be altered, reordered or cut
short without being noticed. Every encrypted value is tied to the seal it belongs to.

The seals' keys are kept apart so that they can be destroyed for certain. SQLite can leave copies of a
deleted row in its file, even when told to overwrite it. Only rebuilding the file removes them all,
and this one is small enough to rebuild every time.

Back up both databases, `escrow.sqlite` first, so that every seal in the copy has its key. A backup of
the keys can still open whatever was withdrawn or expired after it was made, so don't keep one longer than you
need to.

To replace the server's key, set the new one as `secret_key` and add the old one to
`previous_secret_keys`. Existing seals stay under the old key, so keep it listed.
