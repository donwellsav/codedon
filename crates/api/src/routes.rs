//! The `/v1` route table.
//!
//! The engine step (3) mounts exactly these routes; the generated TypeScript bindings and the
//! UI's typed client are generated from the same table. Keeping it here means a route cannot
//! exist without a request/response type in this crate and a line in the contract golden
//! (`contract/v1/golden/Routes.json`).

/// The method of a route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HttpMethod {
    /// `GET`
    Get,
    /// `POST`
    Post,
    /// `PUT`
    Put,
    /// `PATCH` (schema revision 6: editing a queued prompt in place).
    Patch,
    /// `DELETE` (schema revision 6: closing/removing).
    Delete,
}

impl HttpMethod {
    /// The HTTP method name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

impl std::fmt::Display for HttpMethod {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// One route: method plus path template (`{id}` marks a path parameter).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Route {
    /// The HTTP method.
    pub method: HttpMethod,
    /// The path template, always beginning with [`API_PREFIX`].
    pub path: &'static str,
}

impl Route {
    /// `GET /v1/health` style rendering, used by the contract golden.
    #[must_use]
    pub fn repr(&self) -> String {
        format!("{} {}", self.method.as_str(), self.path)
    }
}

/// The prefix of every `/v1` route.
pub const API_PREFIX: &str = "/v1";

/// Every route the v1 contract defines.
pub const ROUTES: &[Route] = &[
    // ── health ────────────────────────────────────────────────────────────────────────────
    Route {
        method: HttpMethod::Get,
        path: "/v1/health",
    },
    // ── lifecycle ─────────────────────────────────────────────────────────────────────────
    // Authenticated `POST`, not a signal: the engine runs the graceful-shutdown sequence and
    // exits 0 (research §7.1, architecture E6). Added in scaffold step 3 as schema revision 2.
    Route {
        method: HttpMethod::Post,
        path: "/v1/shutdown",
    },
    // ── durable attention (schema revision 37) ─────────────────────────────────────────────
    Route {
        method: HttpMethod::Get,
        path: "/v1/attention",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/attention/dismiss",
    },
    // ── engine observability (schema revision 25) ───────────────────────────────────────────
    // The old product's status/engine/overview/connect/help/watch families, as read-only
    // observations. The scriptable `/api/watch/*` family is replaced by the core watcher plus
    // `GET /v1/events`; `GET /v1/watch` is the honest index of that replacement.
    Route {
        method: HttpMethod::Get,
        path: "/v1/status",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/engine",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/overview",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/connect",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/watch",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/help",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/help/{topic}",
    },
    // ── workspaces ────────────────────────────────────────────────────────────────────────
    Route {
        method: HttpMethod::Get,
        path: "/v1/workspaces",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/workspaces",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/workspaces/{id}",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/workspaces/{id}/open",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/workspaces/{id}/close",
    },
    // Schema revision 3 (scaffold step 5): the trust-grant flow. Trust was previously create-time
    // only, which could not express "open an untrusted folder, then trust it" (research §10.6/E36).
    Route {
        method: HttpMethod::Post,
        path: "/v1/workspaces/{id}/trust",
    },
    // ── files ─────────────────────────────────────────────────────────────────────────────
    Route {
        method: HttpMethod::Get,
        path: "/v1/files",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/files/stat",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/files/read",
    },
    Route {
        method: HttpMethod::Put,
        path: "/v1/files/write",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/files/rename",
    },
    // Phase B8.3 (schema revision 16): the Explorer's mutation verbs. mkdir/delete/replace/
    // rename_batch all need trust; find is a read. `rename_batch` is dry-run by default and
    // refuses to write without `confirm:true`; `replace` is a dry run by default too.
    Route {
        method: HttpMethod::Post,
        path: "/v1/files/mkdir",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/files/delete",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/files/replace",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/files/rename_batch",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/files/find",
    },
    // ── documents (schema revision 4, scaffold step 7) ─────────────────────────────────────
    // The editor seam: decode+meta in one call, save through the engine's encoding decision,
    // three-way merge regions, the explicit convert action, the session release, and the bounded
    // viewer window. `GET/PUT /v1/files/*` stay for non-editor callers (revision-3 clients keep
    // working; see contract/v1/CHANGELOG.md).
    Route {
        method: HttpMethod::Post,
        path: "/v1/documents/open",
    },
    Route {
        method: HttpMethod::Put,
        path: "/v1/documents/save",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/documents/merge",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/documents/close",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/documents/convert",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/documents/window",
    },
    // ── recent files (schema revision 13, phase B6) ───────────────────────────────────────
    // The read half of the `recent_files` table migration 0001 created: opening a document writes a
    // row, this route reads the newest ones for quick open and Home (research §10.2).
    Route {
        method: HttpMethod::Get,
        path: "/v1/recent/files",
    },
    // ── events ────────────────────────────────────────────────────────────────────────────
    Route {
        method: HttpMethod::Get,
        path: "/v1/events",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/events/replay",
    },
    // ── index (schema revision 5, scaffold step 8) ─────────────────────────────────────────
    Route {
        method: HttpMethod::Get,
        path: "/v1/index/status",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/index/rebuild",
    },
    // ── search (schema revision 5): three surfaces, three ranking rules ───────────────────
    Route {
        method: HttpMethod::Post,
        path: "/v1/search/content",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/search/symbols",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/search/paths",
    },
    // ── lsp (schema revision 5): status, request, document sync, edit safety ──────────────
    Route {
        method: HttpMethod::Get,
        path: "/v1/lsp/servers",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/servers/{id}/restart",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/request",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/did_open",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/did_change",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/did_close",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/edit/preview",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/edit/apply",
    },
    // Phase B8.5 follow-up: LSP depth overlays and the configuration/import surface.
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/workspace_symbols",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/inlay_hints",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/semantic_tokens",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/lsp/config",
    },
    Route {
        method: HttpMethod::Put,
        path: "/v1/lsp/config",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/config/import",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/config/detect",
    },
    // Schema revision 23: code lenses with command resolution, one allowlisted command execution,
    // pull diagnostics (`textDocument/diagnostic`) and the workspace-scope configuration layer.
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/code_lenses",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/execute_command",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/diagnostics",
    },
    // Schema revision 44: the code-lens Debug action is a durable B3 build job plus an
    // engine-held mapping that starts the DAP session once the job settles.
    Route {
        method: HttpMethod::Post,
        path: "/v1/lsp/code_lens/debug/start",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/lsp/code_lens/debug/{id}",
    },
    // ── agents (schema revision 6, scaffold step 10) ──────────────────────────────────────
    // The session machine, the prompt queue/outbox, the permission bridge, the transcript cursor,
    // the staged-copy operations, the registry/probe/tier/limits facts. The transcript's SSE/
    // wake-up path is the engine's existing `/v1/events`; the panel reads the rows here.
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/sessions",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/sessions/{id}",
    },
    Route {
        method: HttpMethod::Delete,
        path: "/v1/agents/sessions/{id}",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions/{id}/restart",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions/{id}/prompts",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/sessions/{id}/plan",
    },
    Route {
        method: HttpMethod::Put,
        path: "/v1/agents/sessions/{id}/plan",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions/{id}/plan/approve",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions/{id}/plan/start",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions/{id}/cancel",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/verifications",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/verifications",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/verifications/{id}",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/verifications/{id}/attach",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/egress",
    },
    Route {
        method: HttpMethod::Put,
        path: "/v1/egress",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/egress/ledger",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/sessions/{id}/events",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/sessions/{id}/turn_evidence",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions/{id}/policy_replay",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/sessions/{id}/turns/{turn}/checkpoint",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions/{id}/turns/{turn}/checkpoint/undo",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/sessions/{id}/queue",
    },
    Route {
        method: HttpMethod::Patch,
        path: "/v1/agents/sessions/{id}/queue/{item}",
    },
    Route {
        method: HttpMethod::Delete,
        path: "/v1/agents/sessions/{id}/queue/{item}",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions/{id}/queue/reorder",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions/{id}/queue/{item}/retry",
    },
    Route {
        method: HttpMethod::Delete,
        path: "/v1/agents/sessions/{id}/queue",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/sessions/{id}/permissions",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions/{id}/permissions",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/sessions/{id}/diff",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions/{id}/apply",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions/{id}/discard",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/harnesses",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/probe",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/tiers",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/limits",
    },
    // ── receipts (schema revision 9, phase B2): receipt/1 + receipt/2 evidence lifecycle ─────
    // The step-10 surface (create/list/get/verify/export/sign) plus dispatch/collect, re-check,
    // git-notes attachment, the local TOFU key store and the explicit notes fetch/push actions.
    Route {
        method: HttpMethod::Get,
        path: "/v1/receipts",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/receipts",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/receipts/keys",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/receipts/keys",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/receipts/keys/{id}/trust",
    },
    Route {
        method: HttpMethod::Delete,
        path: "/v1/receipts/keys/{id}",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/receipts/notes",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/receipts/notes/fetch",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/receipts/notes/push",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/receipts/{id}",
    },
    Route {
        method: HttpMethod::Delete,
        path: "/v1/receipts/{id}",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/receipts/{id}/collect",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/receipts/{id}/recheck",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/receipts/{id}/verify",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/receipts/{id}/export",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/receipts/{id}/sign",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/receipts/{id}/attachments",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/receipts/{id}/attachments",
    },
    // ── mcp (schema revision 6): the Streamable HTTP mount + its measured verify row ──────
    Route {
        method: HttpMethod::Get,
        path: "/v1/mcp",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/mcp",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/mcp/verify",
    },
    // ── terminal (schema revision 7): the engine's bounded proxy to codedon-terminald ──────
    // Step 9's terminal surface was the shell's direct Tauri IPC; an out-of-process agent cannot
    // use that, so these five routes are the MCP terminal tools' only path (no tool-side bypass).
    Route {
        method: HttpMethod::Get,
        path: "/v1/terminal/sessions",
    },
    // Schema revision 14 (phase B8.2): the control-API verbs an out-of-process agent needs to own a
    // session the same way the shell does — create/reattach, split, rename, focus, resize and the
    // transcript. They are the engine's proxy over the same daemon; no route kills a live daemon.
    Route {
        method: HttpMethod::Post,
        path: "/v1/terminal/sessions",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/terminal/sessions/{id}/screen",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/terminal/sessions/{id}/input",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/terminal/sessions/{id}/wait",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/terminal/sessions/{id}/split",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/terminal/sessions/{id}/rename",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/terminal/sessions/{id}/focus",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/terminal/sessions/{id}/resize",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/terminal/sessions/{id}/transcript",
    },
    Route {
        method: HttpMethod::Delete,
        path: "/v1/terminal/sessions/{id}",
    },
    // ── library (schema revision 8, phase B1) ──────────────────────────────────────────────
    // A read-only consumer of the old library's generated data (the source tree is never written),
    // plus the two licence-gated write paths, whose targets must be inside a registered workspace.
    // See docs/research/b1-library-stack.md §4 and `crates/library`.
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/status",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/entries",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/entries/{id}",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/entries/{id}/file",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/entries/{id}/context",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/evidence",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/plan",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/bundles",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/formats",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/claims",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/attribution",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/report",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/report.pdf",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/report.html",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/report.md",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/library/entries/{id}/copy",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/library/licence-bundle",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/library/verify",
    },
    // Phase B1b (schema revision 20): the old library's extras indexes and the record's real usage
    // snippets. Read-only projections of generated files the root may or may not carry.
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/extras",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/library/extras/{id}",
    },
    // ── jobs (schema revision 10, phase B3) ────────────────────────────────────────────────
    // Durable jobs: list/detail (bounded log tail), the persisted cancel flag, retry (refused for
    // interrupted/redacted/native rows) and the byte-offset log chunk.
    Route {
        method: HttpMethod::Get,
        path: "/v1/jobs",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/jobs/{id}",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/jobs/{id}/cancel",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/jobs/{id}/retry",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/jobs/{id}/log",
    },
    // ── checks (schema revision 10): the Problems panel's contract ─────────────────────────
    Route {
        method: HttpMethod::Get,
        path: "/v1/checks",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/checks",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/checks/{id}",
    },
    // ── workflows (schema revision 10): definitions, runs, gates, resume ───────────────────
    // Definitions are files; no route accepts an operator-supplied definition.
    Route {
        method: HttpMethod::Get,
        path: "/v1/workflows",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/workflows/{id}/run",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/workflows/runs",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/workflows/runs/{id}",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/workflows/runs/{id}/cancel",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/workflows/runs/{id}/resume",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/workflows/runs/{id}/gates/{gate}",
    },
    // ── stages (schema revision 10): the staged workspace behind Changes ───────────────────
    // `stage.json` is truth and the SQLite row is the index; discard/delete never touch the root.
    Route {
        method: HttpMethod::Get,
        path: "/v1/stages",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/stages",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/stages/{id}",
    },
    Route {
        method: HttpMethod::Delete,
        path: "/v1/stages/{id}",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/stages/{id}/diff",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/stages/{id}/apply",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/stages/{id}/discard",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/stages/{id}/refresh",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/stages/{id}/probe",
    },
    // ── phase B4 (schema revision 11): the debugger ─────────────────────────────────────────
    // The engine owns the adapter process and the DAP session; the shell gets typed requests and
    // `dap.*` events. No DAP message, command name, seq, pid or socket crosses this wire.
    Route {
        method: HttpMethod::Get,
        path: "/v1/dap/adapters",
    },
    // Phase B4c (schema revision 21): the attach process browser. Read-only, bounded, and
    // scoped to a real workspace; it never opens a handle or asks for elevation.
    Route {
        method: HttpMethod::Get,
        path: "/v1/dap/processes",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/dap/config",
    },
    Route {
        method: HttpMethod::Put,
        path: "/v1/dap/config",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/dap/sessions",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/dap/sessions",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/dap/sessions/{id}",
    },
    Route {
        method: HttpMethod::Delete,
        path: "/v1/dap/sessions/{id}",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/dap/sessions/{id}/breakpoints",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/dap/sessions/{id}/threads",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/dap/sessions/{id}/stack",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/dap/sessions/{id}/scopes",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/dap/sessions/{id}/variables",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/dap/sessions/{id}/evaluate",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/dap/sessions/{id}/step",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/dap/sessions/{id}/restart",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/dap/sessions/{id}/source",
    },
    // ── phase B4b (schema revision 19): debugger depth ────────────────────────────────────
    // `POST …/variables` is the DAP `setVariable` write (the GET stays the typed page read);
    // exception/function breakpoints are the whole set per request (DAP replaces a set), and the
    // launch.json import only reads and validates files — it never starts an adapter or a session.
    Route {
        method: HttpMethod::Post,
        path: "/v1/dap/sessions/{id}/variables",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/dap/sessions/{id}/exception_breakpoints",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/dap/sessions/{id}/function_breakpoints",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/dap/config/import",
    },
    // ── schema revision 45: compound launch configurations ──────────────────────────────────
    // A compound names stored configurations; starting it starts each of them as its own
    // independent session and reports per-configuration results. This is the `startDebugging`
    // semantics an adapter cannot request through a reverse request (the engine still refuses that
    // reverse request).
    Route {
        method: HttpMethod::Post,
        path: "/v1/dap/compounds/start",
    },
    // ── gaps-dap-source (schema revision 26): source-pane editing depth ─────────────────────
    // Inline values are the DAP `inlineValues` request at a stop; run-to-cursor installs a
    // temporary source breakpoint and continues. Neither writes a source file or a DAP message
    // across this wire.
    Route {
        method: HttpMethod::Post,
        path: "/v1/dap/sessions/{id}/inline_values",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/dap/sessions/{id}/run_to_cursor",
    },
    // ── phase B5: tasks, tools, convert, security and recipes (schema revision 12) ─────────
    // A task run names a task id + argument values; the engine re-detects (the client never
    // submits an argv). A tool action is data (`actions[].id`) behind one typed run route, so the
    // action set can grow without a route change.
    Route {
        method: HttpMethod::Get,
        path: "/v1/tasks",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/tasks/run",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/tools",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/tools/{id}",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/tools/{id}/run",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/tools/consent",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/convert/capabilities",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/convert",
    },
    // Phase B1b (schema revision 20): the three remaining fmtmcp tools and a path-based convert, so
    // the MCP server can declare the whole `fmt_*` family (the B1 refusal is gone).
    Route {
        method: HttpMethod::Post,
        path: "/v1/convert/detect",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/convert/inspect",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/convert/extract",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/convert/file",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/security/scan",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/security/scan",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/recipes",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/recipes/{id}",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/recipes/{id}/run",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/library/scaffold",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/library/entries/{id}/vend",
    },
    // ── git (schema revision 15, phase B8.1): the SCM panel ──────────────────────────────
    // Ten routes: five reads, the hunk decision and the four whole-path verbs. Every path is a
    // repository-relative `RootRelativePath`; the argv-only execution, confinement and stale
    // guards live in `codedon-core::git`.
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/status",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/diff",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/compare",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/hunks",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/hunks",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/stage",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/unstage",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/commit",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/checkout",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/log",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/branches",
    },
    // Gap phase (schema revision 27): the SCM inspector's Info/Outline and the per-line decision.
    // Three additive routes; the argv-only execution and the patch transform stay in
    // `codedon-core::git` (the line patch is built from the same content-derived hunk ids).
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/info",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/lines",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/outline",
    },
    // Gap phase git-history (schema revision 29): blame, the history graph, one commit's detail,
    // one file at a commit, the remote list and the three network verbs. All argv-only through
    // `codedon-core::git`; the verbs never prompt for a credential and never force.
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/blame",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/history",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/commit",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/show",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/remotes",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/fetch",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/pull",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/push",
    },
    // Gap phase remote jobs & branches (schema revision 31): branch create/rename/delete/upstream
    // management and the settled-result read for a durable remote job. The verbs themselves are
    // still `POST /v1/git/fetch|pull|push`, now answering a 202 + `JobView`.
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/branches",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/branches/rename",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/branches/delete",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/branches/upstream",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/remote-jobs/{id}",
    },
    // ── tags, worktrees and submodules (gap phase tags/worktrees/submodules): the SCM extras ──
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/tags",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/tags",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/tags/delete",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/worktrees",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/worktrees",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/worktrees/remove",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/worktrees/prune",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/submodules",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/submodules/init",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/submodules/update",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/submodules/sync",
    },
    // ── merge conflicts (gap phase merge-conflict editor, schema revision 33) ─────────────────
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/conflicts",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/git/conflict",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/conflict/resolve",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/conflict/action",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/conflicts/abort",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/conflicts/continue",
    },
    // ── history operations (schema revision 43) ─────────────────────────────────────────────
    // Start a merge/rebase/cherry-pick in-app and revert a commit. Both run git's own argv through
    // the guarded runner; a conflict is a typed `conflicted` response that opens the merge-conflict
    // editor above rather than an error.
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/operation",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/git/revert",
    },
    // ── projects (schema revision 17, phase B8.7): the library → project → artifact loop ──────
    Route {
        method: HttpMethod::Get,
        path: "/v1/projects",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/projects",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/projects/{id}",
    },
    Route {
        method: HttpMethod::Delete,
        path: "/v1/projects/{id}",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/projects/{id}/rebuild",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/projects/{id}/update",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/projects/{id}/spec",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/projects/{id}/spec",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/projects/{id}/download",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/projects/{id}/bundle",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/projects/{id}/licence-bundle",
    },
    // ── repos and clones (schema revision 17): the long git jobs ─────────────────────────────
    Route {
        method: HttpMethod::Post,
        path: "/v1/repos",
    },
    // Phase B1b (schema revision 20): the native repository scraper — a bounded index of an owned
    // clone or one registered workspace directory, and a search over its catalogue.
    Route {
        method: HttpMethod::Get,
        path: "/v1/repos/index",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/repos/index",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/repos/index/{id}",
    },
    Route {
        method: HttpMethod::Delete,
        path: "/v1/repos/index/{id}",
    },
    // Gap phase reposcrap (schema revision 28): the native four-phase repository scraper. `add`
    // clones a git URL into `<data>/reposcrap/<name>`, then scan/extract/refresh are durable native
    // jobs; search/context/list/report read the recorded scrapbook.
    Route {
        method: HttpMethod::Get,
        path: "/v1/repos/scrap",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/repos/scrap",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/repos/scrap/search",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/repos/scrap/{name}",
    },
    Route {
        method: HttpMethod::Delete,
        path: "/v1/repos/scrap/{name}",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/repos/scrap/{name}/scan",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/repos/scrap/{name}/extract",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/repos/scrap/{name}/refresh",
    },
    // Gap phase reposcrap watch/index (schema revision 30): the persisted per-book FTS5 index and
    // the clone watcher. `reindex` rebuilds one book's index as a durable job, `check` fetches and
    // records whether a refresh would change anything, and `watch` persists the auto-refresh
    // preference the watcher obeys (default off).
    Route {
        method: HttpMethod::Post,
        path: "/v1/repos/scrap/{name}/reindex",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/repos/scrap/{name}/check",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/repos/scrap/{name}/watch",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/repos/scrap/{name}/context/{id}",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/repos/scrap/{name}/report.md",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/repos/scrap/{name}/report.pdf",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/clones",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/clones",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/clones/{name}/pull",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/clones/{name}/checkout",
    },
    Route {
        method: HttpMethod::Delete,
        path: "/v1/clones/{name}",
    },
    // ── scrapbooks (schema revision 17): the native catalogue + report + bundle ──────────────
    Route {
        method: HttpMethod::Get,
        path: "/v1/scrapbooks",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/scrapbooks",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/scrapbooks/{id}",
    },
    Route {
        method: HttpMethod::Delete,
        path: "/v1/scrapbooks/{id}",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/scrapbooks/{id}/add",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/scrapbooks/{id}/import",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/scrapbooks/{id}/remove",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/scrapbooks/{id}/report.md",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/scrapbooks/{id}/report.pdf",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/scrapbooks/{id}/bundle.zip",
    },
    // ── agents terminal-launch + review workflow (schema revision 18, phase B8.8) ─────────────
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/presets",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/mcp",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/config",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/review",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/review/hunks",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/review/hunks",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/adapters",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/adapters/install",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/history",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/agents/sessions/{id}/history",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/sessions/{id}/resume",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/agents/receipt-draft",
    },
    // ── computer use (schema revision 22) ──────────────────────────────────────────────────────
    // The Inspect activity and the `computer_*` MCP tools. T0 reads (status/apps/windows/tree/
    // screenshot/wait/audit) plus two T2 verbs that require `consent:true` in the body; the engine
    // enforces the policy and appends every mutation to the action log.
    Route {
        method: HttpMethod::Get,
        path: "/v1/computer/status",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/computer/apps",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/computer/windows",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/computer/tree",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/computer/screenshot",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/computer/action",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/computer/type",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/computer/key",
    },
    Route {
        method: HttpMethod::Post,
        path: "/v1/computer/wait",
    },
    Route {
        method: HttpMethod::Get,
        path: "/v1/computer/audit",
    },
];

#[cfg(test)]
mod tests {
    use super::{API_PREFIX, HttpMethod, ROUTES};

    #[test]
    fn every_route_is_under_v1_and_unique() {
        let mut seen = std::collections::BTreeSet::new();
        for route in ROUTES {
            assert!(
                route.path.starts_with(API_PREFIX),
                "{} is not under {API_PREFIX}",
                route.path
            );
            assert!(
                !route.path.ends_with('/'),
                "{} has a trailing slash",
                route.path
            );
            let key = format!("{} {}", route.method.as_str(), route.path);
            assert!(seen.insert(key.clone()), "duplicate route {key}");
        }
    }

    #[test]
    fn all_methods_are_used() {
        for method in [
            HttpMethod::Get,
            HttpMethod::Post,
            HttpMethod::Put,
            HttpMethod::Patch,
            HttpMethod::Delete,
        ] {
            assert!(
                ROUTES.iter().any(|route| route.method == method),
                "{method} is unused"
            );
        }
    }

    #[test]
    fn route_repr_is_stable() {
        assert_eq!(ROUTES[0].repr(), "GET /v1/health");
        assert_eq!(
            ROUTES
                .iter()
                .find(|route| route.path == "/v1/files/write")
                .expect("write route")
                .repr(),
            "PUT /v1/files/write"
        );
    }
}
