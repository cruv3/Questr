-- Only non-secret scope and policy metadata are listed in the web UI.
CREATE TABLE site_logins (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    origin TEXT NOT NULL,
    company TEXT NOT NULL DEFAULT '',
    credentials TEXT NOT NULL,
    automatic INTEGER NOT NULL CHECK (automatic IN (0, 1)),
    last_attempt INTEGER,
    UNIQUE (origin, company)
);
