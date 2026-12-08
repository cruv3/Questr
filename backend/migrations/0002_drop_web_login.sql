-- The web UI has no login. Questr is reached only from localhost or a
-- private network, so the password and session tables are gone.
DROP TABLE IF EXISTS sessions;
DROP TABLE IF EXISTS auth;
