-- Drafts cannot be selected as attachments while review or revision is in progress.
CREATE TABLE writing_drafts (
    step_id INTEGER PRIMARY KEY REFERENCES steps(id) ON DELETE CASCADE,
    data TEXT NOT NULL,
    pdf BLOB NOT NULL,
    pages INTEGER NOT NULL,
    reviewing INTEGER NOT NULL DEFAULT 0,
    verdict TEXT
);
ALTER TABLE documents ADD COLUMN review TEXT;
