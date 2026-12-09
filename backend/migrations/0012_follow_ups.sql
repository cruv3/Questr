-- The search places a learned recipe was made for (JSON list of places).
-- A recipe that cannot take a place as a parameter is learned again when
-- the plan's places change.
ALTER TABLE sources ADD COLUMN learned_places TEXT;
UPDATE sources SET learned_places = (SELECT json_extract(data, '$.places') FROM search_plan WHERE id = 1)
WHERE kind = 'recipe' AND recipe IS NOT NULL;
