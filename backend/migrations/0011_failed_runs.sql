-- A failed run the user put aside: it no longer shows under "Needs you".
ALTER TABLE runs ADD COLUMN hidden_at INTEGER;
