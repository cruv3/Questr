-- A page of the source that shows a check only a person can pass (a
-- captcha) in Questr's browser. Set by a search, cleared by the next good
-- one. The user solves it on the Browser page.
ALTER TABLE sources ADD COLUMN check_url TEXT;
