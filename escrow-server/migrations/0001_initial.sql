-- Accounts have no name, email or password. A passkey is all there is.
CREATE TABLE users (
  id         INTEGER PRIMARY KEY,
  handle     BLOB NOT NULL UNIQUE CHECK (length(handle) = 16), -- what the passkey remembers
  admin      INTEGER NOT NULL CHECK (admin IN (0, 1)),
  created_at TEXT NOT NULL
) STRICT;

CREATE TABLE passkeys (
  id              INTEGER PRIMARY KEY,
  user_id         INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  credential_id   BLOB NOT NULL UNIQUE,
  public_key      BLOB NOT NULL,
  sign_count      INTEGER NOT NULL,
  backup_eligible INTEGER NOT NULL CHECK (backup_eligible IN (0, 1)),
  backup_state    INTEGER NOT NULL CHECK (backup_state IN (0, 1)),
  created_at      TEXT NOT NULL,
  last_used_at    TEXT
) STRICT;

CREATE INDEX passkeys_by_user ON passkeys (user_id);

-- Only a hash of each token is kept, so reading the database doesn't sign anybody in. Removing a
-- passkey ends the sessions it started.
CREATE TABLE sessions (
  token_hash BLOB PRIMARY KEY CHECK (length(token_hash) = 32),
  user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  passkey_id INTEGER NOT NULL REFERENCES passkeys(id) ON DELETE CASCADE,
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL
) STRICT;

CREATE INDEX sessions_by_user ON sessions (user_id);
CREATE INDEX sessions_by_passkey ON sessions (passkey_id);
CREATE INDEX sessions_by_expiry ON sessions (expires_at);

CREATE TABLE escrows (
  proof           BLOB PRIMARY KEY CHECK (length(proof) = 32),
  version         INTEGER NOT NULL DEFAULT 1,
  user_id         INTEGER REFERENCES users(id) ON DELETE SET NULL,
  words           BLOB NOT NULL UNIQUE CHECK (length(words) = 9), -- first 66 bits of the proof
  label           TEXT NOT NULL,                                  -- public from the start
  custody         TEXT NOT NULL CHECK (custody IN ('held', 'salt', 'none')),
  state           TEXT NOT NULL CHECK (state IN ('sealed', 'released', 'withdrawn', 'erased')),
  key_id          BLOB CHECK (length(key_id) = 16), -- its key is in the other database
  sealed_salt     TEXT,
  sealed_key      TEXT,
  sealed_original TEXT, -- the original's name, kind and size, hidden until release
  created_at      TEXT NOT NULL,
  released_at     TEXT,
  ended_at        TEXT,

  CHECK (sealed_salt IS NULL OR key_id IS NOT NULL),
  -- An original can't be read without its key or checked without its salt.
  CHECK ((sealed_key IS NULL) = (sealed_original IS NULL)),
  CHECK (sealed_key IS NULL OR sealed_salt IS NOT NULL),
  -- Nothing secret outlives a withdrawal or an erasure.
  CHECK (state IN ('sealed', 'released') OR (sealed_salt IS NULL AND sealed_key IS NULL)),
  -- The server never holds what the author chose to keep, until they release it.
  CHECK (state != 'sealed' OR (sealed_salt IS NOT NULL) = (custody != 'none')),
  CHECK (state != 'sealed' OR (sealed_key IS NOT NULL) = (custody = 'held'))
) STRICT;

CREATE INDEX escrows_by_user ON escrows (user_id, created_at DESC, proof DESC);

-- Those whose key is still to be destroyed.
CREATE INDEX escrows_ended ON escrows (key_id)
  WHERE key_id IS NOT NULL AND state IN ('withdrawn', 'erased');

CREATE TABLE escrow_segments (
  proof BLOB NOT NULL REFERENCES escrows(proof) ON DELETE CASCADE,
  seq   INTEGER NOT NULL,
  data  BLOB NOT NULL,
  PRIMARY KEY (proof, seq)
) STRICT;
