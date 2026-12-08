-- The guided setup: how the user rated example jobs. The rest of the
-- setup's state is a JSON document in `settings` (key 'setup').
CREATE TABLE job_ratings (
    job_id          INTEGER PRIMARY KEY REFERENCES jobs (id) ON DELETE CASCADE,
    -- 'like', 'maybe' or 'dislike'.
    rating          TEXT    NOT NULL,
    -- JSON list of short reasons the user picked ("Too far").
    reasons         TEXT    NOT NULL DEFAULT '[]',
    -- The job's status before a dislike dismissed it, to undo that.
    previous_status TEXT,
    at              INTEGER NOT NULL
);
