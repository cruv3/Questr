-- For a question on Needs you: save the answer for later forms. The agent
-- suggests it when it asks; the user's tick when answering decides.
ALTER TABLE requests ADD COLUMN remember INTEGER NOT NULL DEFAULT 1;
