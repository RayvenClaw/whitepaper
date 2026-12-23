-- the part of a page to keep: found by the server and proposed, or set by a user. The original file is never cut.
CREATE TABLE page_crops (
  document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
  page INTEGER NOT NULL,
  -- JSON: [[x, y], …] from the top left clockwise, as fractions of the page's picture
  corners TEXT NOT NULL,
  state TEXT NOT NULL CHECK (state IN ('suggested', 'applied', 'dismissed')),
  PRIMARY KEY (document_id, page)
);
