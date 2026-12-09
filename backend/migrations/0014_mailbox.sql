-- Questr reads and sends mail itself (IMAP and SMTP) instead of through
-- the Codex Gmail app. Every mail it sends or saves as a draft is logged
-- here; an apply step may send only one.

CREATE TABLE mail_log (
    id          INTEGER PRIMARY KEY,
    -- sent or draft
    kind        TEXT    NOT NULL,
    step_id     INTEGER,
    task_id     INTEGER,
    chat_id     INTEGER,
    -- Without angle brackets.
    message_id  TEXT    NOT NULL,
    thread_id   TEXT    NOT NULL,
    recipients  TEXT    NOT NULL,
    subject     TEXT    NOT NULL,
    created_at  INTEGER NOT NULL
);
CREATE INDEX mail_log_step ON mail_log (step_id);

