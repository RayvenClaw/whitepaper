CREATE TABLE backup_runs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  started TEXT NOT NULL,
  finished TEXT,
  trigger_source TEXT NOT NULL,          -- 'schedule' | 'manual' | 'cli'
  status TEXT NOT NULL,                  -- 'running' | 'success' | 'partial' | 'failed'
  targets TEXT NOT NULL DEFAULT '[]',    -- JSON: per-target result objects
  error TEXT
);
