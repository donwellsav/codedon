-- 0002_jobs_workflows.sql — phase B3 (PARITY.md): durable jobs, workflow runs/gates, check runs
-- and the staged-workspace index.
--
-- Additive and forward-only (the runner records this file's SHA-256; editing it after release
-- refuses startup). The files stay truth where §8.1 says so: a job log is a file under
-- `logs/jobs/`, a stage's `stage.json` is the record and this table is its index, and a workflow
-- receipt is a file under `workflows/<run-id>/receipt.json`.
--
-- Tier-0 (architecture §8.2): every `jobs` phase transition and `cancel_requested` write commits
-- with synchronous=FULL before the SSE frame is published; so do workflow run/step/gate decisions.
-- The coalesced writes in this file are only the running log byte counter and indexes.

-- ── jobs: the columns the old row lacked (research B3 §3.3 D2) ────────────────────────────────
ALTER TABLE jobs ADD COLUMN label TEXT;
ALTER TABLE jobs ADD COLUMN started_at INTEGER;
ALTER TABLE jobs ADD COLUMN finished_at INTEGER;
ALTER TABLE jobs ADD COLUMN exit_code INTEGER;
ALTER TABLE jobs ADD COLUMN error TEXT;
ALTER TABLE jobs ADD COLUMN cancel_requested INTEGER NOT NULL DEFAULT 0
    CHECK (cancel_requested IN (0, 1));
-- The stored argv is a JSON array; `argv_redacted = 1` means a value was masked and retry is
-- refused (`job_argv_redacted`). Raw argv is only kept when redaction changed nothing, and it
-- lives in the same column for a retryable row (no second copy of a secret can exist: the raw
-- argv is the one that was safe to store).
ALTER TABLE jobs ADD COLUMN argv_json TEXT;
ALTER TABLE jobs ADD COLUMN argv_redacted INTEGER NOT NULL DEFAULT 0
    CHECK (argv_redacted IN (0, 1));
ALTER TABLE jobs ADD COLUMN cwd_label TEXT;
-- Environment *names* only; values are never persisted (architecture §8.4).
ALTER TABLE jobs ADD COLUMN env_names_json TEXT;
-- `result_json` carries `exit_code`/`timed_out`/`interrupted`/`limits`; `payload` stays for
-- kind-specific data.
ALTER TABLE jobs ADD COLUMN result_json TEXT;
ALTER TABLE jobs ADD COLUMN retried_from TEXT;
-- The derived phase check pins the closed vocabulary at the storage layer (G-B3-1).
CREATE INDEX idx_jobs_phase_kind ON jobs(phase, kind, updated_at DESC);
CREATE INDEX idx_jobs_created ON jobs(workspace_id, created_at DESC);

-- ── checks: `check-result/1` records (the job row also carries the record) ───────────────────
CREATE TABLE checks (
    id             TEXT PRIMARY KEY,
    workspace_id   TEXT REFERENCES workspaces(id) ON DELETE SET NULL,
    job_id         TEXT REFERENCES jobs(id) ON DELETE SET NULL,
    root_label     TEXT NOT NULL,
    kind           TEXT NOT NULL,
    status         TEXT NOT NULL CHECK (status IN ('pass', 'fail', 'error')),
    errors         INTEGER NOT NULL DEFAULT 0 CHECK (errors >= 0),
    warnings       INTEGER NOT NULL DEFAULT 0 CHECK (warnings >= 0),
    cached         INTEGER NOT NULL DEFAULT 0 CHECK (cached IN (0, 1)),
    duration_ms    INTEGER NOT NULL DEFAULT 0 CHECK (duration_ms >= 0),
    result_json    TEXT NOT NULL,
    created_at     INTEGER NOT NULL
) STRICT;

CREATE INDEX idx_checks_created ON checks(created_at DESC);
CREATE INDEX idx_checks_root ON checks(root_label, kind, created_at DESC);

-- ── workflow runs (Tier-0 at every status change) ─────────────────────────────────────────────
CREATE TABLE workflow_runs (
    id                  TEXT PRIMARY KEY,
    workflow_id         TEXT NOT NULL,
    definition_sha256   TEXT NOT NULL,
    status              TEXT NOT NULL,
    root_label          TEXT NOT NULL,
    inputs_json         TEXT NOT NULL,
    job_id              TEXT,
    resumed_from        TEXT,
    resume_mode         TEXT,
    error               TEXT,
    created_at          INTEGER NOT NULL,
    updated_at          INTEGER NOT NULL,
    started_at          INTEGER,
    finished_at         INTEGER
) STRICT;

CREATE INDEX idx_workflow_runs_created ON workflow_runs(created_at DESC);
CREATE INDEX idx_workflow_runs_status ON workflow_runs(status, updated_at DESC);

CREATE TABLE workflow_run_steps (
    run_id       TEXT NOT NULL REFERENCES workflow_runs(id) ON DELETE CASCADE,
    step_id      TEXT NOT NULL,
    seq          INTEGER NOT NULL CHECK (seq >= 0),
    status       TEXT NOT NULL,
    attempt      INTEGER NOT NULL DEFAULT 0 CHECK (attempt >= 0),
    exit_code    INTEGER,
    note         TEXT,
    produces_json TEXT,
    result_json  TEXT,
    started_at   INTEGER,
    finished_at  INTEGER,
    PRIMARY KEY (run_id, step_id)
) STRICT;

-- A gate decision is bound to the run/step/definition/inputs/nonce; the row is the durable pause.
CREATE TABLE workflow_gates (
    id                 TEXT PRIMARY KEY,
    run_id             TEXT NOT NULL REFERENCES workflow_runs(id) ON DELETE CASCADE,
    step_id            TEXT NOT NULL,
    definition_sha256  TEXT NOT NULL,
    inputs_sha256      TEXT NOT NULL,
    nonce              TEXT NOT NULL,
    status             TEXT NOT NULL,
    prompt             TEXT NOT NULL,
    note               TEXT,
    decided_by         TEXT,
    action_sha256      TEXT,
    created_at         INTEGER NOT NULL,
    expires_at         INTEGER NOT NULL,
    decided_at         INTEGER
) STRICT;

CREATE INDEX idx_workflow_gates_run ON workflow_gates(run_id, status);
CREATE INDEX idx_workflow_gates_pending ON workflow_gates(status, expires_at);

-- ── staged workspaces: the index only (stage.json is truth, S2) ──────────────────────────────
CREATE TABLE sandbox_stages (
    id            TEXT PRIMARY KEY,
    workspace_id  TEXT REFERENCES workspaces(id) ON DELETE SET NULL,
    root_path     TEXT NOT NULL,
    kind          TEXT NOT NULL CHECK (kind IN ('git-worktree', 'copy')),
    status        TEXT NOT NULL CHECK (status IN ('ready', 'applying', 'stale', 'deleted')),
    files         INTEGER NOT NULL DEFAULT 0 CHECK (files >= 0),
    bytes         INTEGER NOT NULL DEFAULT 0 CHECK (bytes >= 0),
    changed       INTEGER NOT NULL DEFAULT 0 CHECK (changed >= 0),
    copy_mode     TEXT,
    label         TEXT,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    applied_at    INTEGER
) STRICT;

CREATE INDEX idx_sandbox_stages_workspace ON sandbox_stages(workspace_id, created_at DESC);
CREATE INDEX idx_sandbox_stages_status ON sandbox_stages(status, updated_at DESC);
