-- Applying through the browser: the agent fills in the application form.

-- How an apply step treats the submit button: 'submit' (the user approved
-- the whole package) or 'fill_only' (the user submits in the live view).
ALTER TABLE runs ADD COLUMN apply_mode TEXT;

-- What an apply step ended with. Every attempt is kept.
CREATE TABLE applications (
    id         INTEGER PRIMARY KEY,
    job_id     INTEGER NOT NULL REFERENCES jobs (id) ON DELETE CASCADE,
    step_id    INTEGER REFERENCES steps (id) ON DELETE SET NULL,
    -- submitted, maybe_submitted, filled, not_possible
    outcome    TEXT    NOT NULL,
    details    TEXT    NOT NULL,
    -- The page that confirmed it, if any.
    url        TEXT,
    created_at INTEGER NOT NULL
);
CREATE INDEX applications_job ON applications (job_id);

-- Checkpoints while filling in a form, per job: the latest one is used to
-- continue after an interruption.
CREATE TABLE apply_progress (
    job_id     INTEGER PRIMARY KEY REFERENCES jobs (id) ON DELETE CASCADE,
    step_id    INTEGER,
    data       TEXT    NOT NULL,
    updated_at INTEGER NOT NULL
);

-- Things the agent needs from the user while a step runs: a login, a
-- captcha, a missing fact. The step waits for the answer.
CREATE TABLE requests (
    id          INTEGER PRIMARY KEY,
    step_id     INTEGER NOT NULL REFERENCES steps (id) ON DELETE CASCADE,
    job_id      INTEGER NOT NULL REFERENCES jobs (id) ON DELETE CASCADE,
    -- login, captcha, question, check
    kind        TEXT    NOT NULL,
    message     TEXT    NOT NULL,
    -- The tab the user should look at, if any.
    target_id   TEXT,
    url         TEXT,
    -- open, answered, cancelled, expired
    status      TEXT    NOT NULL DEFAULT 'open',
    answer      TEXT,
    created_at  INTEGER NOT NULL,
    answered_at INTEGER
);
CREATE INDEX requests_status ON requests (status);

-- Answers to form questions that are not in the profile (notice period,
-- salary, work permit). Used again for later forms.
CREATE TABLE answers (
    id         INTEGER PRIMARY KEY,
    question   TEXT    NOT NULL UNIQUE,
    answer     TEXT    NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

-- What the agent learned about a site, for example "asks for a login when
-- you click Apply". Read before the next form on the same site.
CREATE TABLE site_notes (
    id         INTEGER PRIMARY KEY,
    host       TEXT    NOT NULL,
    note       TEXT    NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE INDEX site_notes_host ON site_notes (host);
