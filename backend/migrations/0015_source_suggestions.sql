-- Job sites an agent suggests as new sources (a `discover` task). The
-- user adds one (it is learned like any address) or dismisses it; a site
-- is suggested only once.
CREATE TABLE source_suggestions (
    id         INTEGER PRIMARY KEY,
    task_id    INTEGER REFERENCES tasks (id) ON DELETE SET NULL,
    name       TEXT    NOT NULL,
    url        TEXT    NOT NULL,
    -- The host without "www.", to tell sites apart.
    host       TEXT    NOT NULL UNIQUE,
    -- Why it fits the user, in English.
    reason     TEXT    NOT NULL,
    -- 'open', 'added' or 'dismissed'.
    status     TEXT    NOT NULL,
    created_at INTEGER NOT NULL
);
