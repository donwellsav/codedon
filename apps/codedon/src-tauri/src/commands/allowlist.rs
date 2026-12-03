// The command allowlist — the single source of truth for what the webview may invoke.
//
// This file is `include!`-ed by `build.rs` (which feeds it to
// `tauri_build::AppManifest::commands`, autogenerating `allow-<command>` / `deny-<command>`
// permissions) and by `src/commands/mod.rs` (which registers the handlers). A test in
// `tests/allowlist.rs` asserts:
//
// 1. this list equals the names `tauri::command_metadata!` reports for every registered handler;
// 2. `capabilities/main.json` grants exactly `allow-<name>` for this list plus the two core event
//    permissions — and nothing else, in particular no `plugin:*` permission (research §3.3, E50).
//
// Adding a command is therefore a three-line change (handler, registration, this list) and CI
// rejects a mismatch in either direction.

/// Every command the main window's capability grants, in registration order.
///
/// Order matters only for readability; `generate_handler!` and this list are compared as sets.
pub const COMMAND_ALLOWLIST: &[&str] = &[
    // Engine lifecycle + health (the shell's supervisor surface).
    "engine_status",
    "engine_health",
    "engine_restart",
    // Schema revision 25: the engine build/process/limits view and the offline Help catalog.
    "engine_info",
    "help_index",
    "help_topic",
    // Workspaces (thin proxies to the engine's `/v1/workspaces` routes).
    "workspace_list",
    "workspace_create",
    "workspace_open",
    "workspace_close",
    "workspace_trust",
    // Files (thin proxies to `/v1/files`).
    "files_list",
    "files_stat",
    "files_read",
    "files_write",
    // Phase B8.3/B8.4: the Explorer's mutations, the replace plan and the path finder.
    "files_rename",
    "files_mkdir",
    "files_delete",
    "files_replace",
    "files_rename_batch",
    "files_find",
    // Phase B8.4/B8.5: the index content search and the LSP depth verbs (one generic request plus
    // document sync and the two edit-plan commands; the method table is the engine's contract).
    "search_content",
    "lsp_servers",
    "lsp_request",
    "lsp_did_open",
    "lsp_did_change",
    "lsp_did_close",
    "lsp_edit_preview",
    "lsp_edit_apply",
    // Phase B8.5 follow-up: workspace symbols, inlay hints, semantic tokens and the LSP config
    // surface (read, per-server change, old-config import, detection re-probe).
    "lsp_workspace_symbols",
    "lsp_inlay_hints",
    "lsp_semantic_tokens",
    "lsp_config",
    "lsp_config_set",
    "lsp_config_import",
    "lsp_config_detect",
    // Schema revision 23: code lenses with command execution and pull diagnostics.
    "lsp_code_lenses",
    "lsp_execute_command",
    "lsp_pull_diagnostics",
    // Git (phase B8.1): the SCM panel's ten proxies to `/v1/git/*`.
    "git_status",
    "git_diff",
    "git_hunks",
    "git_hunk_decision",
    "git_stage",
    "git_unstage",
    "git_commit",
    "git_checkout",
    "git_log",
    "git_branches",
    // Gap phase (schema revision 27): the SCM inspector and the per-line decision.
    "git_info",
    "git_outline",
    "git_line_decision",
    // Documents (scaffold step 7): the editor seam. `document_save` takes a raw IPC body; the rest
    // are metadata calls. The engine token stays in Rust for all of them.
    "document_open",
    "document_save",
    "document_close",
    "document_merge",
    "document_convert",
    "document_window",
    // Events: one SSE subscription forwarded to the webview over a Tauri Channel.
    "events_subscribe",
    "events_unsubscribe",
    // App-level facts, the webview-ready handshake, and the three native services the shell uses
    // from Rust (research §3.5: the webview gets a capability request, never the plugin).
    "app_info",
    "app_ready",
    "dialog_pick_folder",
    "clipboard_write_text",
    "notification_show",
    // Durable terminal (scaffold step 9). The attach command takes the two Channels; every other
    // command is a plain typed proxy. No command accepts a token or a raw daemon request.
    "terminal_backend",
    "terminal_start_daemon",
    "terminal_list",
    "terminal_attach",
    "terminal_write",
    "terminal_resize",
    "terminal_detach",
    "terminal_kill",
    "terminal_transcript",
    "terminal_wait",
    // Scaffold step 10: the agent panel (sessions/transcript/queue/permissions/stage).
    "agent_sessions",
    "agent_harnesses",
    "agent_probe",
    "agent_tiers",
    "agent_limits",
    "agent_start",
    "agent_get",
    "agent_close",
    "agent_restart",
    "agent_prompt",
    "agent_cancel",
    "agent_events",
    "agent_queue",
    "agent_queue_edit",
    "agent_queue_remove",
    "agent_queue_reorder",
    "agent_queue_retry",
    "agent_queue_clear",
    "agent_permissions",
    "agent_answer_permission",
    "agent_diff",
    "agent_apply",
    "agent_discard",
    // Receipts and the MCP card.
    "receipt_list",
    "receipt_create",
    "receipt_get",
    "receipt_verify",
    "receipt_export",
    "receipt_recheck",
    "receipt_collect",
    "receipt_sign",
    "receipt_attachments",
    "receipt_attach",
    "receipt_keys",
    "receipt_key_generate",
    "receipt_key_trust",
    "mcp_status",
    "mcp_verify",
    // Phase B8.8 (PARITY.md): the terminal-agent workflow layer. Detection, snippets, the config
    // writer, review/hunks, adapter install, history/resume and the receipt-bridge draft — every
    // one a thin engine proxy; the install and config commands take an activity lease.
    "agent_presets",
    "agent_mcp_wiring",
    "agent_config_write",
    "agent_review",
    "agent_review_hunks",
    "agent_review_hunk_decision",
    "agent_adapters",
    "agent_adapter_install",
    "agent_history",
    "agent_session_history",
    "agent_session_resume",
    "agent_receipt_draft",
    // Phase B1 (PARITY.md): the library consumer. Reads are proxies to `/v1/library/*`; the two
    // write commands are licence-gated by the engine and target a registered workspace; verify is
    // the explicit bounded re-hash.
    "library_status",
    "library_search",
    "library_record",
    "library_file",
    "library_context",
    "library_evidence",
    "library_bundles",
    "library_formats",
    "library_claims",
    "library_attribution",
    "library_verify",
    "library_copy",
    "library_licence_bundle",
    // Phase B1b: the old library's extras indexes (read-only projections of generated files).
    "library_extras",
    "library_extra",
    // Phase B3 (PARITY.md): durable jobs, check runs, workflow runs/gates and staged workspaces.
    "jobs_list",
    "job_get",
    "job_cancel",
    "job_retry",
    "job_log_chunk",
    "checks_start",
    "checks_list",
    "check_get",
    "workflows_list",
    "workflow_run",
    "workflow_runs",
    "workflow_run_get",
    "workflow_run_cancel",
    "workflow_run_resume",
    "workflow_gate_decide",
    "stages_list",
    "stage_create",
    "stage_get",
    "stage_diff",
    "stage_apply",
    "stage_discard",
    "stage_refresh",
    "stage_probe",
    // Phase B4: the Debug dock. Adapters/config/sessions/breakpoints/stack/scopes/variables,
    // evaluate/step/restart/source — every one a thin typed proxy; no DAP message or socket crosses.
    "dap_adapters",
    "dap_processes",
    "dap_config",
    "dap_config_set",
    "dap_session_create",
    "dap_sessions",
    "dap_session",
    "dap_session_close",
    "dap_breakpoints",
    "dap_threads",
    "dap_stack",
    "dap_scopes",
    "dap_variables",
    "dap_evaluate",
    "dap_step",
    "dap_restart",
    "dap_source",
    // Phase B4b: debugger depth — setVariable, exception filters, function breakpoints and the
    // launch.json import. Every one a thin typed proxy; the engine still owns every rule.
    "dap_variable_set",
    "dap_exception_breakpoints",
    "dap_function_breakpoints",
    "dap_config_import",
    // gaps-dap-source: the Source pane's DAP inlineValues read and the run-to-cursor primitive.
    "dap_inline_values",
    "dap_run_to_cursor",
    // gaps-adapter-install: the shell-side installer (download → digest → extract → atomic install).
    // These four are shell-local (the engine has no HTTP client); a `detect_only` row (lldb-dap)
    // is refused with its typed reason and never downloaded.
    "dap_adapter_list",
    "dap_adapter_install",
    "dap_adapter_job",
    "dap_adapter_cancel",
    "dap_adapter_remove",
    // Phase B5 (PARITY.md): the Tools activity, the Tasks/Tools/Output dock, the convert sheet,
    // the recipes view and the security-scan table. Every one a thin typed proxy; consent and the
    // confirmation token are engine rules, not shell rules.
    "tasks_list",
    "task_run",
    "tools_list",
    "tool_get",
    "tool_run",
    "tool_consent",
    "convert_capabilities",
    "convert",
    "security_scan",
    "recipes_list",
    "recipe_get",
    "recipe_run",
    // Phase B6 (PARITY.md): settings/keymap files, diagnostics, and the quick-open feeds.
    "settings_get",
    "settings_set",
    "settings_remove",
    "settings_reset",
    "settings_schema",
    "settings_open_file",
    "settings_import_old",
    "keymap_get",
    "keymap_set_binding",
    "keymap_remove_binding",
    "keymap_reset",
    "keymap_inspect",
    "keymap_open_file",
    "keymap_import_old",
    // Phase B7 (PARITY.md): the updater and local crash reporting. `update_install` is refused while
    // the app is busy unless `force` is set; `crash_status`/`crash_acknowledge` only read/write the
    // local crash directory (nothing is uploaded).
    "update_status",
    "update_check",
    "update_download",
    "update_install",
    "update_cancel",
    "crash_status",
    "crash_acknowledge",
    "diagnostics_probe",
    "recent_files",
    "search_paths",
    "search_symbols",
    // Phase B8.7: projects, clones/scrapbooks and the RecordView scaffold/vend jobs.
    "projects_list",
    "project_create",
    "project_rebuild",
    "project_update",
    "project_delete",
    "project_licence_bundle",
    "clones_list",
    "clone_create",
    "clone_pull",
    "clone_checkout",
    "clone_delete",
    "scrapbooks_list",
    "scrapbook_get",
    "scrapbook_create",
    "scrapbook_delete",
    // Gap phase: the scrapbook report as a real download (Markdown or the in-process PDF).
    "scrapbook_report",
    "library_scaffold",
    "library_vend",
    // Phase B1b: the native repository scraper (index list/create/get/delete; no Python worker).
    "repo_index_list",
    "repo_index_create",
    "repo_index_get",
    "repo_index_delete",
    // Schema revision 22: computer use (the Inspect activity). Ten thin proxies to
    // `/v1/computer/*`; the engine owns the driver, the safety/consent policy and the action log.
    "computer_status",
    "computer_list_apps",
    "computer_list_windows",
    "computer_tree",
    "computer_screenshot",
    "computer_action",
    "computer_type",
    "computer_key",
    "computer_wait",
    "computer_audit",
];
