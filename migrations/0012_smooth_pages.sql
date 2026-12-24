-- a cleaned up page whose creases are to go, too (mobile/core/src/creases.rs)
ALTER TABLE page_looks ADD COLUMN smooth INTEGER NOT NULL DEFAULT 0;
