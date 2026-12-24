-- how a scanned page is cleaned up, if somebody asked for it (src/looks.rs). The original file is never changed.
CREATE TABLE page_looks (
  document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  page INTEGER NOT NULL,
  -- color: white paper, colours kept; gray; bw: black and white only
  look TEXT NOT NULL CHECK (look IN ('color', 'gray', 'bw')),
  PRIMARY KEY (document_id, page)
);
