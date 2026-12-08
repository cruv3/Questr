-- The user's profile as one JSON document (contact data, master CV,
-- preferences, writing style). There is only one profile.
CREATE TABLE profile (
    id         INTEGER PRIMARY KEY CHECK (id = 1),
    data       TEXT    NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE jobs (
    id            INTEGER PRIMARY KEY,
    url           TEXT    NOT NULL UNIQUE,
    title         TEXT,
    company       TEXT,
    location      TEXT,
    language      TEXT,
    description   TEXT,
    status        TEXT    NOT NULL DEFAULT 'found',
    score         INTEGER,
    score_summary TEXT,
    -- JSON: { "pros": [...], "cons": [...] }
    score_details TEXT,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
);

-- One pipeline run for one job.
CREATE TABLE runs (
    id          INTEGER PRIMARY KEY,
    job_id      INTEGER NOT NULL REFERENCES jobs (id) ON DELETE CASCADE,
    status      TEXT    NOT NULL,
    created_at  INTEGER NOT NULL,
    started_at  INTEGER,
    finished_at INTEGER
);
CREATE INDEX runs_job ON runs (job_id);
CREATE INDEX runs_status ON runs (status);

-- One Codex run inside a pipeline run.
CREATE TABLE steps (
    id                  INTEGER PRIMARY KEY,
    run_id              INTEGER NOT NULL REFERENCES runs (id) ON DELETE CASCADE,
    kind                TEXT    NOT NULL,
    status              TEXT    NOT NULL,
    -- Secret part of the step's MCP URL; ties tool calls to this step.
    token               TEXT    UNIQUE,
    thread_id           TEXT,
    activity            TEXT,
    error               TEXT,
    input_tokens        INTEGER NOT NULL DEFAULT 0,
    cached_input_tokens INTEGER NOT NULL DEFAULT 0,
    output_tokens       INTEGER NOT NULL DEFAULT 0,
    started_at          INTEGER,
    finished_at         INTEGER
);
CREATE INDEX steps_run ON steps (run_id);

-- The transcript of a step: messages, commands and tool calls.
CREATE TABLE step_log (
    id      INTEGER PRIMARY KEY,
    step_id INTEGER NOT NULL REFERENCES steps (id) ON DELETE CASCADE,
    at      INTEGER NOT NULL,
    kind    TEXT    NOT NULL,
    text    TEXT    NOT NULL,
    detail  TEXT
);
CREATE INDEX step_log_step ON step_log (step_id);

-- Cover letters and CVs. Every version is kept.
CREATE TABLE documents (
    id         INTEGER PRIMARY KEY,
    job_id     INTEGER NOT NULL REFERENCES jobs (id) ON DELETE CASCADE,
    step_id    INTEGER REFERENCES steps (id) ON DELETE SET NULL,
    kind       TEXT    NOT NULL,
    version    INTEGER NOT NULL,
    data       TEXT    NOT NULL,
    pdf        BLOB    NOT NULL,
    pages      INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE (job_id, kind, version)
);
