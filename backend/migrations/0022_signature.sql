-- The user's handwritten signature, drawn once in Questr. Cover letters and
-- German CVs carry it.
CREATE TABLE signature (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    png        BLOB    NOT NULL,
    updated_at INTEGER NOT NULL
);
