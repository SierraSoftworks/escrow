-- Only a hash of each link's token is kept, so reading the database doesn't let anybody in. A used
-- one doesn't say when, or by which account, so it can't tell an administrator who somebody is.
CREATE TABLE invites (
  id         INTEGER PRIMARY KEY,
  token_hash BLOB NOT NULL UNIQUE CHECK (length(token_hash) = 32),
  used       INTEGER NOT NULL DEFAULT 0 CHECK (used IN (0, 1)),
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL
) STRICT;

-- How much room its original takes up, so that accounts can be held to a limit.
ALTER TABLE escrows ADD COLUMN stored_bytes INTEGER NOT NULL DEFAULT 0;

UPDATE escrows SET stored_bytes =
  (SELECT COALESCE(SUM(length(data)), 0) FROM escrow_segments WHERE proof = escrows.proof);

CREATE INDEX escrows_stored ON escrows (user_id, stored_bytes) WHERE stored_bytes > 0;
