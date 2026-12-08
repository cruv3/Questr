-- The Assistant: chats with the agent, their transcripts, and the profile
-- changes the agent made (so each one can be undone).

CREATE TABLE chats (
    id         INTEGER PRIMARY KEY,
    -- Secret part of the chat's MCP URL; ties tool calls to this chat.
    token      TEXT    NOT NULL UNIQUE,
    -- The Codex thread, resumed for every message.
    thread_id  TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

-- Changed fields only: `before` and `after` are JSON objects keyed by the
-- profile's field names.
CREATE TABLE profile_changes (
    id            INTEGER PRIMARY KEY,
    chat_id       INTEGER REFERENCES chats (id) ON DELETE SET NULL,
    at            INTEGER NOT NULL,
    summary       TEXT    NOT NULL,
    before        TEXT    NOT NULL,
    after         TEXT    NOT NULL,
    undone_at     INTEGER,
    -- Set once the agent has been told about the undo.
    undo_reported INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE chat_log (
    id        INTEGER PRIMARY KEY,
    chat_id   INTEGER NOT NULL REFERENCES chats (id) ON DELETE CASCADE,
    at        INTEGER NOT NULL,
    kind      TEXT    NOT NULL,
    text      TEXT    NOT NULL,
    detail    TEXT,
    change_id INTEGER REFERENCES profile_changes (id) ON DELETE SET NULL
);
CREATE INDEX chat_log_chat ON chat_log (chat_id);

-- A run can be asked for by the Assistant: only some steps, with a note
-- from the user ("less formal").
ALTER TABLE runs ADD COLUMN note TEXT;
