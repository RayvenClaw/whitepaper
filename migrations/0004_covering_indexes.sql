-- covering indexes for the grouped document counts of the entity list endpoints (rows are wide: content is inline)
CREATE INDEX IF NOT EXISTS documents_corr_created ON documents(correspondent_id, created) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS documents_type_live ON documents(document_type_id) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS documents_path_live ON documents(storage_path_id) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS document_tags_tag_doc ON document_tags(tag_id, document_id);
