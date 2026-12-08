-- Job search: what to search for, where, and the agent tasks that learn
-- sources, search the web and sort out new listings.

-- What to search for, as one JSON document (terms, places, exclusions).
-- There is only one search plan.
CREATE TABLE search_plan (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    data       TEXT    NOT NULL,
    updated_at INTEGER NOT NULL
);

-- A job site Questr searches.
CREATE TABLE sources (
    id            INTEGER PRIMARY KEY,
    name          TEXT    NOT NULL,
    -- The address the user gave, or the site's home page.
    url           TEXT    NOT NULL UNIQUE,
    -- 'recipe': Questr reads the site itself with `recipe`.
    -- 'web_search': an agent searches the web on every scan.
    kind          TEXT    NOT NULL,
    -- JSON: how to reach and read the results (see sources/recipe.rs).
    recipe        TEXT,
    -- 'learning', 'active' or 'failed'.
    status        TEXT    NOT NULL,
    status_detail TEXT,
    enabled       INTEGER NOT NULL DEFAULT 1,
    -- Hours between scans; NULL uses the setting.
    interval_hours INTEGER,
    next_scan_at  INTEGER,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
);

-- An agent task that belongs to no job: learning a source, searching the
-- web, or sorting out new listings ("triage").
CREATE TABLE tasks (
    id                  INTEGER PRIMARY KEY,
    kind                TEXT    NOT NULL,
    source_id           INTEGER REFERENCES sources (id) ON DELETE CASCADE,
    -- JSON input, for example the job ids of a triage task.
    input               TEXT,
    status              TEXT    NOT NULL,
    -- Secret part of the task's MCP URL; ties tool calls to this task.
    token               TEXT    UNIQUE,
    thread_id           TEXT,
    activity            TEXT,
    error               TEXT,
    -- A short line for the UI, for example "12 kept, 30 skipped".
    result              TEXT,
    input_tokens        INTEGER NOT NULL DEFAULT 0,
    cached_input_tokens INTEGER NOT NULL DEFAULT 0,
    output_tokens       INTEGER NOT NULL DEFAULT 0,
    created_at          INTEGER NOT NULL,
    started_at          INTEGER,
    finished_at         INTEGER
);
CREATE INDEX tasks_status ON tasks (status);
CREATE INDEX tasks_source ON tasks (source_id);

CREATE TABLE task_log (
    id      INTEGER PRIMARY KEY,
    task_id INTEGER NOT NULL REFERENCES tasks (id) ON DELETE CASCADE,
    at      INTEGER NOT NULL,
    kind    TEXT    NOT NULL,
    text    TEXT    NOT NULL,
    detail  TEXT
);
CREATE INDEX task_log_task ON task_log (task_id);

-- One scan of one source.
CREATE TABLE scans (
    id          INTEGER PRIMARY KEY,
    source_id   INTEGER NOT NULL REFERENCES sources (id) ON DELETE CASCADE,
    -- For a web search scan: the agent task that does it.
    task_id     INTEGER REFERENCES tasks (id) ON DELETE SET NULL,
    status      TEXT    NOT NULL,
    searches    INTEGER NOT NULL DEFAULT 0,
    found       INTEGER NOT NULL DEFAULT 0,
    new         INTEGER NOT NULL DEFAULT 0,
    error       TEXT,
    started_at  INTEGER NOT NULL,
    finished_at INTEGER
);
CREATE INDEX scans_source ON scans (source_id);

-- Where a job came from, and keys to recognise it again.
ALTER TABLE jobs ADD COLUMN source_id INTEGER REFERENCES sources (id) ON DELETE SET NULL;
-- The site's own id, for example the Bundesagentur's reference number.
ALTER TABLE jobs ADD COLUMN external_id TEXT;
-- Normalised company, title and place: the same job on two sites.
ALTER TABLE jobs ADD COLUMN dedup_key TEXT;
ALTER TABLE jobs ADD COLUMN posted_at TEXT;
CREATE INDEX jobs_dedup ON jobs (dedup_key);
CREATE INDEX jobs_external ON jobs (source_id, external_id);
CREATE INDEX jobs_status ON jobs (status);

-- Cover letter and CV only when the score reaches this; NULL = always.
ALTER TABLE runs ADD COLUMN min_score INTEGER;
