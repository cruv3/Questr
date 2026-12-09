-- Applying on its own: a job that scored well waits for the user's
-- approval ("waiting"), was approved or declined, or Questr applied by
-- itself ("auto"). NULL: nothing automatic happened.
ALTER TABLE jobs ADD COLUMN approval TEXT;
-- A run Questr started by itself (for the daily limit).
ALTER TABLE runs ADD COLUMN auto INTEGER NOT NULL DEFAULT 0;
-- A reply the user asked Questr to write and send, by the mail it answers.
ALTER TABLE emails ADD COLUMN reply_task_id INTEGER REFERENCES tasks (id) ON DELETE SET NULL;
