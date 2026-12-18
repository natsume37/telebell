CREATE TABLE state(k TEXT PRIMARY KEY, v TEXT NOT NULL) STRICT;
CREATE TABLE updates(id INTEGER PRIMARY KEY, handled INTEGER NOT NULL) STRICT;
CREATE INDEX updates_age ON updates(handled);
CREATE TABLE jobs(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source TEXT NOT NULL,
    event_key TEXT,
    fingerprint TEXT NOT NULL,
    owner INTEGER NOT NULL,
    body TEXT,
    created INTEGER NOT NULL,
    expires INTEGER NOT NULL,
    due INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    attempt_limit INTEGER NOT NULL,
    uncertain INTEGER NOT NULL DEFAULT 0,
    state TEXT NOT NULL DEFAULT 'queued'
        CHECK(state IN ('queued','sending','sent','expired','failed','unknown')),
    finished INTEGER,
    UNIQUE(source,event_key)
) STRICT;
CREATE INDEX jobs_schedule ON jobs(state,owner,due);
CREATE INDEX jobs_age ON jobs(finished);
PRAGMA user_version=1;
