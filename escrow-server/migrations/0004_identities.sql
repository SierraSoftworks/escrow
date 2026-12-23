-- Accounts at an identity provider. Only a hash of who somebody is there is kept, never a name.
CREATE TABLE identities (
  id           INTEGER PRIMARY KEY,
  user_id      INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  issuer       TEXT NOT NULL,
  subject_hash BLOB NOT NULL CHECK (length(subject_hash) = 32),
  created_at   TEXT NOT NULL,
  last_used_at TEXT,
  UNIQUE (issuer, subject_hash)
) STRICT;

CREATE INDEX identities_by_user ON identities (user_id);

-- A session is now started by a passkey or by one of these, and removing either ends it.
CREATE TABLE new_sessions (
  token_hash  BLOB PRIMARY KEY CHECK (length(token_hash) = 32),
  user_id     INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  passkey_id  INTEGER REFERENCES passkeys(id) ON DELETE CASCADE,
  identity_id INTEGER REFERENCES identities(id) ON DELETE CASCADE,
  created_at  TEXT NOT NULL,
  expires_at  TEXT NOT NULL,
  CHECK ((passkey_id IS NULL) != (identity_id IS NULL))
) STRICT;

INSERT INTO new_sessions (token_hash, user_id, passkey_id, created_at, expires_at)
  SELECT token_hash, user_id, passkey_id, created_at, expires_at FROM sessions;
DROP TABLE sessions;
ALTER TABLE new_sessions RENAME TO sessions;

CREATE INDEX sessions_by_user ON sessions (user_id);
CREATE INDEX sessions_by_passkey ON sessions (passkey_id);
CREATE INDEX sessions_by_identity ON sessions (identity_id);
CREATE INDEX sessions_by_expiry ON sessions (expires_at);
