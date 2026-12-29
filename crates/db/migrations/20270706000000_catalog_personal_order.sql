-- A preference, never a source of collection membership. A smart collection
-- can change for each viewer without a change to collection_works.
CREATE TABLE personal_collection_order (
    profile_id BLOB NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    collection_id BLOB NOT NULL REFERENCES collections (id) ON DELETE CASCADE,
    work_id BLOB NOT NULL REFERENCES works (id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position BETWEEN 0 AND 4999),
    PRIMARY KEY (profile_id, collection_id, position),
    UNIQUE (collection_id, profile_id, work_id)
) STRICT, WITHOUT ROWID;

CREATE INDEX personal_collection_order_by_work ON personal_collection_order (work_id);
