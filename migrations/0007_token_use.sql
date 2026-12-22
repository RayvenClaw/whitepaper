-- when a token was last used (to the day); '' counts as used when it was made
ALTER TABLE tokens ADD COLUMN last_used TEXT NOT NULL DEFAULT '';
