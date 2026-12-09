-- Documents the user uploads once and the agent adds to applications when
-- the form or the mail allows it: references, certificates, transcripts.
CREATE TABLE extra_documents (
    id         INTEGER PRIMARY KEY,
    label      TEXT    NOT NULL,
    file_name  TEXT    NOT NULL,
    pdf        BLOB    NOT NULL,
    created_at INTEGER NOT NULL
);
