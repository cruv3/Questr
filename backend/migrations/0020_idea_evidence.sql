-- Search-term ideas carry what each term finds now (sources/terms.rs):
-- counts and example postings, as JSON.
ALTER TABLE ideas ADD COLUMN evidence TEXT;
