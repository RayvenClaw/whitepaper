-- paperless-ngx 3.x / API v10 compatibility
ALTER TABLE saved_views ADD COLUMN icon TEXT;
ALTER TABLE tasks ADD COLUMN trigger_source TEXT NOT NULL DEFAULT 'api_upload';
ALTER TABLE tasks ADD COLUMN result_data TEXT;
ALTER TABLE notes ADD COLUMN format TEXT NOT NULL DEFAULT 'plain';
