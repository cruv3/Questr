-- The reply Questr suggests for a mail (JSON): the user reads and edits
-- it, asks for changes or sends it. Cleared when sent or discarded.
ALTER TABLE emails ADD COLUMN reply_draft TEXT;
