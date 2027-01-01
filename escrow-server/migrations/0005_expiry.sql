-- When to forget all about it. Those made before this have no date, and are kept until their author
-- chooses one.
ALTER TABLE escrows ADD COLUMN expires_at TEXT;

CREATE INDEX escrows_by_expiry ON escrows (expires_at) WHERE expires_at IS NOT NULL;
