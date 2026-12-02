-- 0001_init.sql — the initial codedon database schema (architecture §8.2).
--
-- RULES (enforced by the hand-rolled runner, research §4.3):
--   * forward-only: this file is immutable once a release has shipped it. A hotfix is 0002_*.sql,
--     never an edit here (the SHA-256 of these bytes is recorded in `schema_migrations` and a
--     mismatch refuses engine startup with `db_migration_modified`);
--   * no data loss: additive/transformative only;
--   * one migration per transaction: the runner wraps this file in `BEGIN IMMEDIATE` and writes
--     its `schema_migrations` row and `PRAGMA user_version` in the same transaction, so a failed
--     migration rolls back in full and no half-migrated database can exist;
--   * timestamps are Unix milliseconds in INTEGER columns (the wire's canonical RFC 3339 form is
--     a presentation of this number);
--   * the tables are STRICT: SQLite rejects a value of the wrong storage class instead of
--     silently coercing it.

CREATE TABLE schema_migrations (
    version     INTEGER PRIMARY KEY,
    name        TEXT    NOT NULL,
    checksum    TEXT    NOT NULL,
    applied_at  INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    binary      TEXT    NOT NULL
) STRICT;

-- The workspace registry (the files are truth; this is the registration index).
CREATE TABLE workspaces (
    id             TEXT PRIMARY KEY,
    name           TEXT NOT NULL,
    root_path      TEXT NOT NULL UNIQUE,
    created_at     INTEGER NOT NULL,
    last_opened_at INTEGER
) STRICT;

CREATE INDEX idx_workspaces_last_opened ON workspaces(last_opened_at DESC);

-- Trust is a deliberate second record, not a boolean on the workspace: `codedon-core` decides
-- what "trusted" means and when it was granted.
CREATE TABLE workspace_trust (
    workspace_id TEXT PRIMARY KEY REFERENCES workspaces(id) ON DELETE CASCADE,
    trusted_at   INTEGER NOT NULL,
    note         TEXT
) STRICT;

CREATE TABLE recent_files (
    workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    path         TEXT NOT NULL,
    opened_at    INTEGER NOT NULL,
    PRIMARY KEY (workspace_id, path)
) STRICT;

CREATE INDEX idx_recent_files_opened ON recent_files(opened_at DESC);

-- A cache only: settings.json / .codedon/workspace.json are the truth (architecture §8.3).
CREATE TABLE settings_kv (
    key        TEXT PRIMARY KEY,
    value      TEXT NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE TABLE jobs (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT REFERENCES workspaces(id) ON DELETE SET NULL,
    kind         TEXT NOT NULL,
    phase        TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    payload      TEXT
) STRICT;

CREATE INDEX idx_jobs_workspace ON jobs(workspace_id, updated_at DESC);

CREATE TABLE job_logs_meta (
    job_id     TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE,
    log_path   TEXT NOT NULL,
    bytes      INTEGER NOT NULL DEFAULT 0 CHECK (bytes >= 0),
    truncated  INTEGER NOT NULL DEFAULT 0 CHECK (truncated IN (0, 1)),
    updated_at INTEGER NOT NULL
) STRICT;

-- The session/turn index is derived and rebuildable from events.jsonl (architecture §8.5): a torn
-- final JSONL line is discarded, and this index can be recomputed from the file.
CREATE TABLE agent_sessions (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT REFERENCES workspaces(id) ON DELETE SET NULL,
    adapter      TEXT NOT NULL,
    state        TEXT NOT NULL,
    events_path  TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    closed_at    INTEGER
) STRICT;

CREATE INDEX idx_agent_sessions_workspace ON agent_sessions(workspace_id, created_at DESC);

CREATE TABLE agent_turns (
    session_id  TEXT NOT NULL REFERENCES agent_sessions(id) ON DELETE CASCADE,
    seq         INTEGER NOT NULL CHECK (seq >= 0),
    started_at  INTEGER NOT NULL,
    finished_at INTEGER,
    outcome     TEXT,
    PRIMARY KEY (session_id, seq)
) STRICT;

-- The prompt queue/outbox: Tier-0 writes (committed with synchronous=FULL before any callback
-- that could observe them, architecture §8.2 / E19).
CREATE TABLE agent_queue_items (
    id         TEXT PRIMARY KEY,
    session_id TEXT NOT NULL REFERENCES agent_sessions(id) ON DELETE CASCADE,
    text       TEXT NOT NULL,
    state      TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_agent_queue_state ON agent_queue_items(state, created_at);

CREATE TABLE annotations (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
    path         TEXT NOT NULL,
    line         INTEGER NOT NULL CHECK (line >= 0),
    column       INTEGER NOT NULL CHECK (column >= 0),
    kind         TEXT NOT NULL,
    body         TEXT NOT NULL,
    created_at   INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_annotations_workspace_path ON annotations(workspace_id, path);

-- The receipt files and index.jsonl are truth (architecture §8.6); this is the queryable
-- projection. A seal is Tier-0.
CREATE TABLE receipts_index (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT REFERENCES workspaces(id) ON DELETE SET NULL,
    path         TEXT NOT NULL,
    verdict      TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    sealed_at    INTEGER
) STRICT;

CREATE TABLE terminal_layouts (
    id           TEXT PRIMARY KEY,
    workspace_id TEXT REFERENCES workspaces(id) ON DELETE CASCADE,
    layout       TEXT NOT NULL,
    updated_at   INTEGER NOT NULL
) STRICT;

CREATE TABLE harness_registry (
    harness     TEXT PRIMARY KEY,
    version     TEXT NOT NULL,
    detected_at INTEGER NOT NULL,
    path        TEXT
) STRICT;

-- Append-only audit trail: Tier-0, never coalesced (a dropped audit row would be a lie).
CREATE TABLE audit_log (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    at         INTEGER NOT NULL,
    kind       TEXT NOT NULL,
    detail     TEXT,
    session_id TEXT
) STRICT;

CREATE INDEX idx_audit_log_at ON audit_log(at DESC);
