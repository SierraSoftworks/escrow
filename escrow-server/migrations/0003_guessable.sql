-- Whether it was sealed without a salt, so that the original alone is enough to check it. Public.
ALTER TABLE escrows ADD COLUMN guessable INTEGER NOT NULL DEFAULT 0 CHECK (guessable IN (0, 1));
