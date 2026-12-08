-- Ideas: suggestions Questr makes on its own to improve the profile, the
-- search and the documents. An `ideas` task writes them (skill
-- review-profile); the Ideas page shows them. The latest review's grades
-- per area are a JSON document in `settings` (key 'ideas').
CREATE TABLE ideas (
    id          INTEGER PRIMARY KEY,
    task_id     INTEGER REFERENCES tasks (id) ON DELETE SET NULL,
    -- 'cv', 'preferences', 'search' or 'writing'.
    area        TEXT    NOT NULL,
    -- 1 important, 2 worth doing, 3 nice to have.
    priority    INTEGER NOT NULL,
    title       TEXT    NOT NULL,
    -- Why it matters, in one to three sentences.
    reason      TEXT    NOT NULL,
    -- What Questr needs to know from the user, if anything.
    question    TEXT,
    -- JSON: the change Apply makes, if any (see `IdeaAction`).
    action      TEXT,
    -- 'open', 'applied', 'discussed', 'dismissed' or 'resolved' (a later
    -- review found it done or no longer relevant).
    status      TEXT    NOT NULL DEFAULT 'open',
    -- JSON: what Apply changed, so it can be undone.
    undo        TEXT,
    created_at  INTEGER NOT NULL,
    resolved_at INTEGER
);
CREATE INDEX ideas_status ON ideas (status);
