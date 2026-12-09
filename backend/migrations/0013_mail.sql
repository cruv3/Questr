-- Email: the inbox check reads Gmail (through the Codex Gmail app) and
-- saves the mails that belong to the job search here.

CREATE TABLE emails (
    id          INTEGER PRIMARY KEY,
    -- Gmail's ids. A message is saved once.
    message_id  TEXT    NOT NULL UNIQUE,
    thread_id   TEXT    NOT NULL,
    -- The job it belongs to; NULL when the agent could not tell.
    job_id      INTEGER REFERENCES jobs (id) ON DELETE SET NULL,
    task_id     INTEGER,
    sender      TEXT    NOT NULL,
    subject     TEXT    NOT NULL,
    received_at INTEGER NOT NULL,
    -- confirmation, rejection, interview, question, offer, other
    kind        TEXT    NOT NULL,
    summary     TEXT    NOT NULL,
    -- The sender waits for an answer from the user.
    needs_reply INTEGER NOT NULL DEFAULT 0,
    -- A reply draft the agent wrote in Gmail, if any.
    draft_id    TEXT,
    -- open: on the Needs you page; done: nothing to do (any more).
    status      TEXT    NOT NULL DEFAULT 'done',
    created_at  INTEGER NOT NULL,
    done_at     INTEGER
);
CREATE INDEX emails_job ON emails (job_id);
CREATE INDEX emails_status ON emails (status);

-- What the employer answered, from the mail: rejected, interview, offer.
ALTER TABLE jobs ADD COLUMN response TEXT;

-- An application sent by email: its Gmail thread, so replies are found.
ALTER TABLE applications ADD COLUMN email_thread_id TEXT;
