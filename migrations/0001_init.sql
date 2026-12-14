CREATE TABLE users (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  username TEXT NOT NULL UNIQUE COLLATE NOCASE,
  password_hash TEXT NOT NULL,
  first_name TEXT NOT NULL DEFAULT '',
  last_name TEXT NOT NULL DEFAULT '',
  email TEXT NOT NULL DEFAULT '',
  is_superuser INTEGER NOT NULL DEFAULT 0,
  is_staff INTEGER NOT NULL DEFAULT 0,
  is_active INTEGER NOT NULL DEFAULT 1,
  date_joined TEXT NOT NULL,
  last_login TEXT,
  permissions TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE groups (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE,
  permissions TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE user_groups (
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  group_id INTEGER NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
  PRIMARY KEY (user_id, group_id)
);
CREATE TABLE tokens (
  key_hash TEXT PRIMARY KEY,
  user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created TEXT NOT NULL
);
CREATE TABLE object_perms (
  object_type TEXT NOT NULL,
  object_id INTEGER NOT NULL,
  subject_type TEXT NOT NULL,      -- 'user' | 'group'
  subject_id INTEGER NOT NULL,
  perm TEXT NOT NULL,              -- 'view' | 'change'
  PRIMARY KEY (object_type, object_id, subject_type, subject_id, perm)
);
CREATE INDEX object_perms_subject ON object_perms(subject_type, subject_id, object_type);

CREATE TABLE correspondents (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL COLLATE NOCASE,
  match TEXT NOT NULL DEFAULT '',
  matching_algorithm INTEGER NOT NULL DEFAULT 1,
  is_insensitive INTEGER NOT NULL DEFAULT 1,
  owner_id INTEGER REFERENCES users(id) ON DELETE SET NULL
);
CREATE TABLE document_types (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL COLLATE NOCASE,
  match TEXT NOT NULL DEFAULT '',
  matching_algorithm INTEGER NOT NULL DEFAULT 1,
  is_insensitive INTEGER NOT NULL DEFAULT 1,
  owner_id INTEGER REFERENCES users(id) ON DELETE SET NULL
);
CREATE TABLE storage_paths (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL COLLATE NOCASE,
  path TEXT NOT NULL DEFAULT '',
  match TEXT NOT NULL DEFAULT '',
  matching_algorithm INTEGER NOT NULL DEFAULT 1,
  is_insensitive INTEGER NOT NULL DEFAULT 1,
  owner_id INTEGER REFERENCES users(id) ON DELETE SET NULL
);
CREATE TABLE tags (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL COLLATE NOCASE,
  color TEXT NOT NULL DEFAULT '#a6cee3',
  match TEXT NOT NULL DEFAULT '',
  matching_algorithm INTEGER NOT NULL DEFAULT 1,
  is_insensitive INTEGER NOT NULL DEFAULT 1,
  is_inbox_tag INTEGER NOT NULL DEFAULT 0,
  owner_id INTEGER REFERENCES users(id) ON DELETE SET NULL
);

CREATE TABLE documents (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  title TEXT NOT NULL DEFAULT '',
  content TEXT NOT NULL DEFAULT '',
  mime_type TEXT NOT NULL,
  checksum TEXT NOT NULL,
  archive_checksum TEXT,
  created TEXT NOT NULL,
  modified TEXT NOT NULL,
  added TEXT NOT NULL,
  filename TEXT,
  archive_filename TEXT,
  original_filename TEXT,
  archive_serial_number INTEGER UNIQUE,
  correspondent_id INTEGER REFERENCES correspondents(id) ON DELETE SET NULL,
  document_type_id INTEGER REFERENCES document_types(id) ON DELETE SET NULL,
  storage_path_id INTEGER REFERENCES storage_paths(id) ON DELETE SET NULL,
  owner_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
  page_count INTEGER,
  ocr_confidence REAL,
  deleted_at TEXT
);
CREATE INDEX documents_checksum ON documents(checksum);
CREATE INDEX documents_created ON documents(created);
CREATE INDEX documents_added ON documents(added);
CREATE INDEX documents_corr ON documents(correspondent_id);
CREATE INDEX documents_type ON documents(document_type_id);
CREATE INDEX documents_deleted ON documents(deleted_at);
CREATE TABLE document_tags (
  document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  PRIMARY KEY (document_id, tag_id)
);
CREATE INDEX document_tags_tag ON document_tags(tag_id);

CREATE TABLE custom_fields (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL UNIQUE COLLATE NOCASE,
  data_type TEXT NOT NULL,
  extra_data TEXT,
  created TEXT NOT NULL
);
CREATE TABLE custom_field_instances (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  field_id INTEGER NOT NULL REFERENCES custom_fields(id) ON DELETE CASCADE,
  value TEXT,
  UNIQUE(document_id, field_id)
);
CREATE TABLE notes (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  note TEXT NOT NULL,
  created TEXT NOT NULL,
  user_id INTEGER REFERENCES users(id) ON DELETE SET NULL
);
CREATE TABLE share_links (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  slug TEXT NOT NULL UNIQUE,
  document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  created TEXT NOT NULL,
  expiration TEXT,
  file_version TEXT NOT NULL DEFAULT 'archive',
  owner_id INTEGER REFERENCES users(id) ON DELETE SET NULL
);
CREATE TABLE saved_views (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  show_on_dashboard INTEGER NOT NULL DEFAULT 0,
  show_in_sidebar INTEGER NOT NULL DEFAULT 0,
  sort_field TEXT,
  sort_reverse INTEGER NOT NULL DEFAULT 0,
  filter_rules TEXT NOT NULL DEFAULT '[]',
  page_size INTEGER,
  display_mode TEXT,
  display_fields TEXT,
  owner_id INTEGER REFERENCES users(id) ON DELETE CASCADE
);
CREATE TABLE ui_settings (
  user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
  settings TEXT NOT NULL DEFAULT '{}'
);
-- stored-only objects for dropped features (compat stubs)
CREATE TABLE stub_objects (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  kind TEXT NOT NULL,
  body TEXT NOT NULL
);
CREATE TABLE tasks (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  task_id TEXT NOT NULL UNIQUE,
  task_file_name TEXT,
  task_name TEXT,
  date_created TEXT NOT NULL,
  date_started TEXT,
  date_done TEXT,
  type TEXT NOT NULL DEFAULT 'file',
  status TEXT NOT NULL DEFAULT 'PENDING',
  result TEXT,
  acknowledged INTEGER NOT NULL DEFAULT 0,
  related_document INTEGER,
  owner_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
  payload TEXT NOT NULL DEFAULT '{}',
  source_path TEXT,
  attempts INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX tasks_status ON tasks(status);
CREATE TABLE classifier_model (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  trained TEXT NOT NULL,
  model BLOB NOT NULL
);
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);

CREATE VIRTUAL TABLE documents_fts USING fts5(
  title, content, correspondent, document_type, tags, notes, custom_fields,
  tokenize = 'unicode61 remove_diacritics 2', prefix = '2 3'
);
CREATE VIRTUAL TABLE documents_vocab USING fts5vocab(documents_fts, row);
