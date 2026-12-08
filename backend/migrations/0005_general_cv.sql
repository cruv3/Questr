-- CVs that belong to no job: built by the Assistant from the master CV,
-- for example for recruiters or job fairs. Every version is kept.
CREATE TABLE profile_documents (
    id         INTEGER PRIMARY KEY,
    kind       TEXT    NOT NULL,
    version    INTEGER NOT NULL,
    data       TEXT    NOT NULL,
    pdf        BLOB    NOT NULL,
    pages      INTEGER NOT NULL,
    chat_id    INTEGER REFERENCES chats (id) ON DELETE SET NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (kind, version)
);

-- A chat entry can point to something to open, for example a PDF.
ALTER TABLE chat_log ADD COLUMN link TEXT;
