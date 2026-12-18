-- Lumora Vault metadata. Vectors live in LanceDB; this database keeps everything else.

CREATE TABLE collections (
    id              TEXT PRIMARY KEY NOT NULL,
    name            TEXT NOT NULL,
    embedding_model TEXT NOT NULL,
    created_at      TEXT NOT NULL
);

CREATE TABLE documents (
    id            TEXT PRIMARY KEY NOT NULL,
    collection_id TEXT NOT NULL REFERENCES collections (id) ON DELETE CASCADE,
    path          TEXT NOT NULL,
    title         TEXT NOT NULL,
    sha256        TEXT NOT NULL,
    bytes         INTEGER NOT NULL,
    chunk_count   INTEGER NOT NULL,
    ingested_at   TEXT NOT NULL,
    UNIQUE (collection_id, path)
);

CREATE TABLE conversations (
    id            TEXT PRIMARY KEY NOT NULL,
    collection_id TEXT REFERENCES collections (id) ON DELETE SET NULL,
    title         TEXT NOT NULL,
    created_at    TEXT NOT NULL,
    updated_at    TEXT NOT NULL
);

CREATE TABLE messages (
    id              TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
    role            TEXT NOT NULL,
    content         TEXT NOT NULL,
    citations       TEXT NOT NULL DEFAULT '[]',
    created_at      TEXT NOT NULL
);

CREATE INDEX messages_by_conversation ON messages (conversation_id, created_at);

CREATE TABLE workflow_runs (
    id            TEXT PRIMARY KEY NOT NULL,
    workflow_id   TEXT NOT NULL,
    collection_id TEXT REFERENCES collections (id) ON DELETE SET NULL,
    input         TEXT NOT NULL,
    model         TEXT NOT NULL,
    status        TEXT NOT NULL,
    error         TEXT,
    created_at    TEXT NOT NULL,
    finished_at   TEXT
);

CREATE TABLE workflow_steps (
    run_id      TEXT NOT NULL REFERENCES workflow_runs (id) ON DELETE CASCADE,
    ordinal     INTEGER NOT NULL,
    step_id     TEXT NOT NULL,
    role        TEXT NOT NULL,
    output      TEXT NOT NULL,
    finished_at TEXT NOT NULL,
    PRIMARY KEY (run_id, ordinal)
);

CREATE TABLE settings (
    key   TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL
);
