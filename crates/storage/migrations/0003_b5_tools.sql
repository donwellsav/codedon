-- 0003_b5_tools.sql — phase B5 (PARITY.md): the tool registry's durable state, the task/recipe run
-- records and the consent grants.
--
-- Additive and forward-only (the runner records this file's SHA-256; editing it after release
-- refuses startup). This migration **replaces** `<data>/b5/state.json`: consent grants, the last
-- run per tool and the last evidence run per recipe now live in SQLite, so a restart, a second
-- window and a crash all read the same rows.
--
-- Tier-0 (architecture §8.2): a consent grant/revoke, a tool run entry, a task run entry and a
-- recipe run entry are facts the product promises not to lose; they are submitted through
-- `WriteHandle::execute` (synchronous=FULL before the ack) and the audit line in `audit_log`
-- commits in the same transaction. There is no secret in any column here: a tool run stores the
-- job id (whose argv the job row already redacts), never an argument value; the security scan's
-- findings are not stored at all (the response is path/kind/line and the matched text never
-- leaves the scanner).

-- ── consent: the mutating/network tier, one row per tool ─────────────────────────────────────
CREATE TABLE tool_consents (
    tool       TEXT PRIMARY KEY,
    granted    INTEGER NOT NULL CHECK (granted IN (0, 1)),
    granted_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

-- ── the tools this build knows (the install/server record the old files held) ────────────────
-- One row per tool: the install directory and version for a tool we installed ourselves (REA),
-- and the launched server's pid/url so `stop` only ever kills a process we launched. A missing
-- row is the honest "not installed / not launched" state, never a fabricated `ready`.
CREATE TABLE tool_installs (
    tool        TEXT PRIMARY KEY,
    version     TEXT,
    install_dir TEXT,
    url         TEXT,
    pid         INTEGER,
    launched_at INTEGER,
    updated_at  INTEGER NOT NULL
) STRICT;

-- ── tool runs: at most the newest twelve per tool are kept (old research cap) ────────────────
CREATE TABLE tool_runs (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    tool        TEXT NOT NULL,
    action      TEXT NOT NULL,
    job_id      TEXT NOT NULL,
    root_label  TEXT,
    started_at  TEXT,
    finished_at TEXT,
    exit_code   INTEGER,
    ok          INTEGER NOT NULL CHECK (ok IN (0, 1)),
    created_at  INTEGER NOT NULL,
    UNIQUE (tool, job_id)
) STRICT;
CREATE INDEX idx_tool_runs_tool ON tool_runs(tool, created_at DESC);

-- ── task runs: an index of the tasks a root actually started (the job row is the truth) ─────
CREATE TABLE task_runs (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    root_label TEXT NOT NULL,
    task_id    TEXT NOT NULL,
    job_id     TEXT NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;
CREATE INDEX idx_task_runs_root ON task_runs(root_label, created_at DESC);

-- ── recipe runs: the evidence run per recipe (the `recipe-evidence/1` file is a path) ───────
CREATE TABLE recipe_runs (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    recipe        TEXT NOT NULL,
    job_id        TEXT NOT NULL,
    exit_code     INTEGER,
    duration_ms   INTEGER,
    ran_at        TEXT NOT NULL,
    allow_network INTEGER NOT NULL CHECK (allow_network IN (0, 1)),
    evidence_path TEXT,
    created_at    INTEGER NOT NULL,
    UNIQUE (recipe, job_id)
) STRICT;
CREATE INDEX idx_recipe_runs_recipe ON recipe_runs(recipe, created_at DESC);

-- ── audit: the B5 kinds share `audit_log`; this index makes the Settings view's kind history
--    cheap without a second store (tool.run, tool.consent, security.scan, task.run, recipe.run).
CREATE INDEX idx_audit_log_kind ON audit_log(kind, at DESC);
