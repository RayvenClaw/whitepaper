-- TOTP two-factor authentication
CREATE TABLE mfa_totp (
  user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
  secret TEXT NOT NULL,                 -- base32
  recovery_codes TEXT NOT NULL DEFAULT '[]',  -- JSON array of sha256 hashes of unused codes
  last_step INTEGER NOT NULL DEFAULT 0, -- last accepted 30 s time step (replay protection)
  created TEXT NOT NULL
);
-- browser sessions (HttpOnly cookie), separate from API tokens
CREATE TABLE sessions (
  key_hash TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created TEXT NOT NULL,
  last_used TEXT NOT NULL,
  expires TEXT NOT NULL,
  user_agent TEXT NOT NULL DEFAULT '',
  ip TEXT NOT NULL DEFAULT ''
);
CREATE INDEX sessions_user ON sessions(user_id);
