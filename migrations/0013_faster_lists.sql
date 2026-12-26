-- Rows of documents are wide, as their text is in them. These have everything that lists, counts and the statistics need:
-- the order, who may see a document, and for the statistics its kind and length. Only of documents that are not in the trash.
DROP INDEX documents_created;
DROP INDEX documents_created_id;
DROP INDEX documents_added;
DROP INDEX documents_corr_created;
DROP INDEX documents_type_live;
DROP INDEX documents_path_live;
CREATE INDEX documents_by_created ON documents(created, id, owner_id) WHERE deleted_at IS NULL;
CREATE INDEX documents_by_added ON documents(added, id, owner_id) WHERE deleted_at IS NULL;
CREATE INDEX documents_corr_created ON documents(correspondent_id, created, owner_id) WHERE deleted_at IS NULL;
CREATE INDEX documents_type_live ON documents(document_type_id, created, owner_id) WHERE deleted_at IS NULL;
CREATE INDEX documents_path_live ON documents(storage_path_id, created, owner_id) WHERE deleted_at IS NULL;
CREATE INDEX documents_facts ON documents(mime_type, owner_id, length(content)) WHERE deleted_at IS NULL;
-- almost all documents are not deleted: with those in it, this one was chosen where it helps least
DROP INDEX documents_deleted;
CREATE INDEX documents_trash ON documents(deleted_at) WHERE deleted_at IS NOT NULL;
