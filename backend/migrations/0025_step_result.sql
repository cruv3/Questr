-- Retries reuse a step. Only a save in the current attempt counts.
ALTER TABLE steps ADD COLUMN result_saved INTEGER NOT NULL DEFAULT 0;
