//! The typed command layer: one thin proxy per allowlisted command.
//!
//! Every command here does exactly three things — validate its arguments, call the engine or an OS
//! adapter, and map the result/error — and nothing else (research §10.2: "no domain rules"). The
//! allowlist itself lives in [`allowlist`] and is shared with `build.rs` (which turns it into Tauri
//! permissions) and with `tests/allowlist.rs` (which checks it against `tauri::command_metadata!`
//! and `capabilities/main.json`).
//!
//! The command registry generated for TypeScript (`apps/codedon/src/lib/api/generated/commands.json`)
//! is produced by `tests/bindings.rs` from `tauri::command_metadata!`, so a renamed argument is a
//! CI failure rather than a runtime "command not found".

/// Agent, receipt and MCP proxies (scaffold step 10).
pub mod agents;

/// The command allowlist — the single source of truth for what the webview may invoke.
///
/// This file is `include!`-ed by `build.rs` (which feeds it to
/// `tauri_build::AppManifest::commands`, autogenerating `allow-<command>` / `deny-<command>`
/// permissions) and by this module (which registers the handlers). `tests/allowlist.rs` asserts it
/// equals the names `tauri::command_metadata!` reports and matches `capabilities/main.json`.
pub mod allowlist;
pub mod app;
pub mod attention;
pub mod b5;
/// Schema revision 22: the computer-use proxies (the Inspect activity's ten `/v1/computer/*`
/// commands). The shell links no driver; the engine owns the policy and the action log.
pub mod computer;
pub mod crash;
pub mod dap;
pub mod dap_adapters;
pub mod diagnostics;
pub mod documents;
pub mod engine;
pub mod events;
pub mod files;
pub mod git;
/// Schema revision 25: the offline Help catalog proxies (`GET /v1/help`).
pub mod help;
pub mod index_lsp;
pub mod jobs;
pub mod keymap;
pub mod library;
pub mod projects;
/// Gap phase reposcrap: the native repository scraper's commands (`/v1/repos/scrap*`).
pub mod reposcrap;
pub mod settings;
pub mod terminal;
pub mod update;
pub mod workspaces;

pub use app::{AppInfo, AppState, ClipboardTextRequest, NotificationRequest, ReadyReport};
pub use documents::DocumentSaveMeta;
pub use events::{EventsSubscribeRequest, EventsSubscribeResponse};

use crate::error::ShellError;

/// The only signature shape in this module: the webview receives [`ShellError`] on rejection.
pub type CommandResult<T> = Result<T, ShellError>;

/// Build the `generate_handler!` registration.
///
/// This macro keeps the handler literal paths next to the allowlist names they must match: adding a
/// command is one edit here plus one in [`allowlist`], and the drift test (`tests/allowlist.rs`)
/// rejects a registry that disagrees with the capability file or with `command_metadata!`.
#[macro_export]
macro_rules! codedon_commands {
    () => {
        tauri::generate_handler![
            $crate::commands::app::app_exit,
            $crate::commands::engine::engine_status,
            $crate::commands::engine::engine_health,
            $crate::commands::engine::engine_restart,
            // Schema revision 25: the engine's own build/process/limits view (`GET /v1/engine`).
            $crate::commands::engine::engine_info,
            // Schema revision 25: the offline Help catalog (`GET /v1/help`).
            $crate::commands::help::help_index,
            $crate::commands::help::help_topic,
            $crate::commands::workspaces::workspace_list,
            $crate::commands::workspaces::workspace_create,
            $crate::commands::workspaces::workspace_open,
            $crate::commands::workspaces::workspace_close,
            $crate::commands::workspaces::workspace_trust,
            $crate::commands::files::files_list,
            $crate::commands::files::files_stat,
            $crate::commands::files::files_read,
            $crate::commands::files::files_write,
            // Phase B8.3/B8.4: the Explorer's mutations, the replace plan and the path finder.
            $crate::commands::files::files_rename,
            $crate::commands::files::files_mkdir,
            $crate::commands::files::files_delete,
            $crate::commands::files::files_replace,
            $crate::commands::files::files_rename_batch,
            $crate::commands::files::files_find,
            // Phase B8.4/B8.5: index content search and the LSP depth verbs.
            $crate::commands::index_lsp::search_content,
            $crate::commands::index_lsp::lsp_servers,
            $crate::commands::index_lsp::lsp_request,
            $crate::commands::index_lsp::lsp_did_open,
            $crate::commands::index_lsp::lsp_did_change,
            $crate::commands::index_lsp::lsp_did_close,
            $crate::commands::index_lsp::lsp_edit_preview,
            $crate::commands::index_lsp::lsp_edit_apply,
            // Phase B8.5 follow-up: the LSP depth overlays and the configuration surface.
            $crate::commands::index_lsp::lsp_workspace_symbols,
            $crate::commands::index_lsp::lsp_inlay_hints,
            $crate::commands::index_lsp::lsp_semantic_tokens,
            $crate::commands::index_lsp::lsp_config,
            $crate::commands::index_lsp::lsp_config_set,
            $crate::commands::index_lsp::lsp_config_import,
            $crate::commands::index_lsp::lsp_config_detect,
            $crate::commands::index_lsp::lsp_code_lenses,
            $crate::commands::index_lsp::lsp_execute_command,
            // Schema revision 44: the job-based code-lens Debug flow.
            $crate::commands::index_lsp::lsp_debug_lens_start,
            $crate::commands::index_lsp::lsp_debug_lens_status,
            $crate::commands::index_lsp::lsp_pull_diagnostics,
            // Phase B8.1: the SCM panel's ten `/v1/git/*` proxies.
            $crate::commands::git::git_status,
            $crate::commands::git::git_diff,
            $crate::commands::git::git_compare,
            $crate::commands::git::git_hunks,
            $crate::commands::git::git_hunk_decision,
            $crate::commands::git::git_stage,
            $crate::commands::git::git_unstage,
            $crate::commands::git::git_commit,
            $crate::commands::git::git_checkout,
            $crate::commands::git::git_log,
            $crate::commands::git::git_branches,
            // Gap phase (schema revision 27): the SCM inspector and the per-line decision.
            $crate::commands::git::git_info,
            $crate::commands::git::git_outline,
            $crate::commands::git::git_line_decision,
            // Gap phase git-history (schema revision 29): blame, the history graph, a commit's
            // detail, a file at a commit, the remotes and the three network verbs.
            $crate::commands::git::git_blame,
            $crate::commands::git::git_history,
            $crate::commands::git::git_commit_detail,
            $crate::commands::git::git_show,
            $crate::commands::git::git_remotes,
            $crate::commands::git::git_fetch,
            $crate::commands::git::git_pull,
            $crate::commands::git::git_push,
            // Gap phase remote jobs & branches (schema revision 31): the durable remote job's
            // settled result and the four branch mutations.
            $crate::commands::git::git_remote_job,
            $crate::commands::git::git_branch_create,
            $crate::commands::git::git_branch_rename,
            $crate::commands::git::git_branch_delete,
            $crate::commands::git::git_branch_upstream,
            // Gap phase tags/worktrees/submodules: the tags, worktrees and submodules.
            $crate::commands::git::git_tags,
            $crate::commands::git::git_tag_create,
            $crate::commands::git::git_tag_delete,
            $crate::commands::git::git_worktrees,
            $crate::commands::git::git_worktree_add,
            $crate::commands::git::git_worktree_remove,
            $crate::commands::git::git_worktree_prune,
            $crate::commands::git::git_submodules,
            $crate::commands::git::git_submodule_init,
            $crate::commands::git::git_submodule_update,
            $crate::commands::git::git_submodule_sync,
            // Gap phase merge-conflict editor: the conflict listing/data plus the three mutations.
            $crate::commands::git::git_conflicts,
            $crate::commands::git::git_conflict,
            $crate::commands::git::git_conflict_resolve,
            $crate::commands::git::git_conflict_action,
            $crate::commands::git::git_conflict_abort,
            $crate::commands::git::git_conflict_continue,
            // Schema revision 43: the in-app start verbs and revert.
            $crate::commands::git::git_operation,
            $crate::commands::git::git_revert,
            $crate::commands::documents::document_open,
            $crate::commands::documents::document_save,
            $crate::commands::documents::document_close,
            $crate::commands::documents::document_merge,
            $crate::commands::documents::document_convert,
            $crate::commands::documents::document_window,
            $crate::commands::events::events_subscribe,
            $crate::commands::events::events_unsubscribe,
            $crate::commands::app::app_info,
            $crate::commands::app::app_ready,
            $crate::commands::app::dialog_pick_folder,
            $crate::commands::app::clipboard_write_text,
            $crate::commands::app::notification_show,
            // Scaffold step 9: the durable terminal (raw Channel bytes + control JSON Channel).
            $crate::commands::terminal::terminal_backend,
            $crate::commands::terminal::terminal_start_daemon,
            $crate::commands::terminal::terminal_list,
            $crate::commands::terminal::terminal_attach,
            $crate::commands::terminal::terminal_write,
            $crate::commands::terminal::terminal_resize,
            $crate::commands::terminal::terminal_detach,
            $crate::commands::terminal::terminal_kill,
            $crate::commands::terminal::terminal_transcript,
            $crate::commands::terminal::terminal_wait,
            // The in-process fallback's durable journal + heuristic attention + Promote: state,
            // read-only journal restore, and relaunch-in-daemon (all fallback-only facts).
            $crate::commands::terminal::terminal_fallback_state,
            $crate::commands::terminal::terminal_fallback_restore,
            $crate::commands::terminal::terminal_fallback_promote,
            // Scaffold step 10: the agent panel, the receipt view and the MCP card.
            $crate::commands::agents::agent_sessions,
            $crate::commands::agents::agent_harnesses,
            $crate::commands::agents::agent_probe,
            $crate::commands::agents::agent_tiers,
            $crate::commands::agents::agent_limits,
            $crate::commands::agents::agent_start,
            $crate::commands::agents::agent_get,
            $crate::commands::agents::agent_close,
            $crate::commands::agents::agent_restart,
            $crate::commands::agents::agent_prompt,
            $crate::commands::agents::agent_plan,
            $crate::commands::agents::agent_plan_write,
            $crate::commands::agents::agent_plan_approve,
            $crate::commands::agents::agent_plan_start,
            $crate::commands::agents::verification_run,
            $crate::commands::agents::verification_list,
            $crate::commands::agents::verification_get,
            $crate::commands::agents::verification_attach,
            $crate::commands::agents::egress_status,
            $crate::commands::agents::egress_set_mode,
            $crate::commands::agents::egress_ledger,
            $crate::commands::agents::agent_cancel,
            $crate::commands::agents::agent_events,
            $crate::commands::agents::agent_turn_evidence,
            $crate::commands::agents::agent_checkpoint_preview,
            $crate::commands::agents::agent_checkpoint_undo,
            $crate::commands::agents::agent_policy_replay,
            $crate::commands::attention::attention_list,
            $crate::commands::attention::attention_dismiss,
            $crate::commands::agents::agent_queue,
            $crate::commands::agents::agent_queue_edit,
            $crate::commands::agents::agent_queue_remove,
            $crate::commands::agents::agent_queue_reorder,
            $crate::commands::agents::agent_queue_retry,
            $crate::commands::agents::agent_queue_clear,
            $crate::commands::agents::agent_permissions,
            $crate::commands::agents::agent_answer_permission,
            $crate::commands::agents::agent_diff,
            $crate::commands::agents::agent_apply,
            $crate::commands::agents::agent_discard,
            $crate::commands::agents::receipt_list,
            $crate::commands::agents::receipt_create,
            $crate::commands::agents::receipt_get,
            $crate::commands::agents::receipt_verify,
            $crate::commands::agents::receipt_export,
            $crate::commands::agents::receipt_recheck,
            $crate::commands::agents::receipt_collect,
            $crate::commands::agents::receipt_sign,
            $crate::commands::agents::receipt_attachments,
            $crate::commands::agents::receipt_attach,
            $crate::commands::agents::receipt_keys,
            $crate::commands::agents::receipt_key_generate,
            $crate::commands::agents::receipt_key_trust,
            $crate::commands::agents::mcp_status,
            $crate::commands::agents::mcp_verify,
            // Phase B8.8: the terminal-agent workflow layer (presets, MCP wiring, config writer,
            // review/hunks, adapters/install, history/resume and the receipt-bridge draft).
            $crate::commands::agents::agent_presets,
            $crate::commands::agents::agent_mcp_wiring,
            $crate::commands::agents::agent_config_write,
            $crate::commands::agents::agent_review,
            $crate::commands::agents::agent_review_hunks,
            $crate::commands::agents::agent_review_hunk_decision,
            $crate::commands::agents::agent_adapters,
            $crate::commands::agents::agent_adapter_install,
            $crate::commands::agents::agent_history,
            $crate::commands::agents::agent_session_history,
            $crate::commands::agents::agent_session_resume,
            $crate::commands::agents::agent_receipt_draft,
            // Phase B1: the library consumer's UI surface.
            $crate::commands::library::library_status,
            $crate::commands::library::library_search,
            $crate::commands::library::library_record,
            $crate::commands::library::library_file,
            $crate::commands::library::library_context,
            $crate::commands::library::library_evidence,
            $crate::commands::library::library_bundles,
            $crate::commands::library::library_formats,
            $crate::commands::library::library_claims,
            $crate::commands::library::library_attribution,
            $crate::commands::library::library_verify,
            $crate::commands::library::library_copy,
            $crate::commands::library::library_licence_bundle,
            // Phase B1b: the old library's extras indexes.
            $crate::commands::library::library_extras,
            $crate::commands::library::library_extra,
            // Phase B3: the Jobs, Problems, Workflows and Changes panels.
            $crate::commands::jobs::jobs_list,
            $crate::commands::jobs::job_get,
            $crate::commands::jobs::job_cancel,
            $crate::commands::jobs::job_retry,
            $crate::commands::jobs::job_log_chunk,
            $crate::commands::jobs::checks_start,
            $crate::commands::jobs::checks_list,
            $crate::commands::jobs::check_get,
            $crate::commands::jobs::workflows_list,
            $crate::commands::jobs::workflow_run,
            $crate::commands::jobs::workflow_runs,
            $crate::commands::jobs::workflow_run_get,
            $crate::commands::jobs::workflow_run_cancel,
            $crate::commands::jobs::workflow_run_resume,
            $crate::commands::jobs::workflow_gate_decide,
            $crate::commands::jobs::stages_list,
            $crate::commands::jobs::stage_create,
            $crate::commands::jobs::stage_get,
            $crate::commands::jobs::stage_diff,
            $crate::commands::jobs::stage_apply,
            $crate::commands::jobs::stage_discard,
            $crate::commands::jobs::stage_refresh,
            $crate::commands::jobs::stage_probe,
            // Phase B4: the Debug dock's 16 `/v1/dap/*` proxies. (They were allowlisted and
            // binding-generated in B4 but missing from this registry; B5 found it — the runtime
            // "command not found" is exactly what this macro prevents.)
            $crate::commands::dap::dap_adapters,
            // Phase B4c: the attach process browser (read-only, unprivileged).
            $crate::commands::dap::dap_processes,
            $crate::commands::dap::dap_config,
            $crate::commands::dap::dap_config_set,
            $crate::commands::dap::dap_session_create,
            $crate::commands::dap::dap_sessions,
            $crate::commands::dap::dap_session,
            $crate::commands::dap::dap_session_close,
            $crate::commands::dap::dap_breakpoints,
            $crate::commands::dap::dap_threads,
            $crate::commands::dap::dap_stack,
            $crate::commands::dap::dap_scopes,
            $crate::commands::dap::dap_variables,
            $crate::commands::dap::dap_evaluate,
            $crate::commands::dap::dap_step,
            $crate::commands::dap::dap_restart,
            $crate::commands::dap::dap_source,
            // Phase B4b: the debugger depth proxies (setVariable, exception filters, function
            // breakpoints and the launch.json import). Still typed data only — no DAP message.
            $crate::commands::dap::dap_variable_set,
            $crate::commands::dap::dap_exception_breakpoints,
            $crate::commands::dap::dap_function_breakpoints,
            $crate::commands::dap::dap_config_import,
            // Schema revision 45: a stored compound starts every member as its own session.
            $crate::commands::dap::dap_compound_start,
            // gaps-dap-source: the source pane's inline values and run-to-cursor.
            $crate::commands::dap::dap_inline_values,
            $crate::commands::dap::dap_run_to_cursor,
            // gaps-adapter-install: the shell-side installer (download, digest pin, atomic install).
            // Shell-local commands: the engine has no HTTP client and never fetches an adapter.
            $crate::commands::dap_adapters::dap_adapter_list,
            $crate::commands::dap_adapters::dap_adapter_install,
            $crate::commands::dap_adapters::dap_adapter_job,
            $crate::commands::dap_adapters::dap_adapter_cancel,
            $crate::commands::dap_adapters::dap_adapter_remove,
            // Phase B5: the Tools activity, the Tasks/Tools/Output dock and the B5 sheets.
            $crate::commands::b5::tasks_list,
            $crate::commands::b5::task_run,
            $crate::commands::b5::tools_list,
            $crate::commands::b5::tool_get,
            $crate::commands::b5::tool_run,
            $crate::commands::b5::tool_consent,
            $crate::commands::b5::convert_capabilities,
            $crate::commands::b5::convert,
            $crate::commands::b5::security_scan,
            $crate::commands::b5::recipes_list,
            $crate::commands::b5::recipe_get,
            $crate::commands::b5::recipe_run,
            // Phase B6: settings, keymap, diagnostics and the quick-open feeds.
            $crate::commands::settings::settings_get,
            $crate::commands::settings::settings_set,
            $crate::commands::settings::settings_remove,
            $crate::commands::settings::settings_reset,
            $crate::commands::settings::settings_schema,
            $crate::commands::settings::settings_open_file,
            $crate::commands::settings::settings_import_old,
            $crate::commands::keymap::keymap_get,
            $crate::commands::keymap::keymap_set_binding,
            $crate::commands::keymap::keymap_remove_binding,
            $crate::commands::keymap::keymap_reset,
            $crate::commands::keymap::keymap_inspect,
            $crate::commands::keymap::keymap_open_file,
            $crate::commands::keymap::keymap_import_old,
            // Phase B7: the updater (check/download/install/cancel) and the local crash records.
            $crate::commands::update::update_status,
            $crate::commands::update::update_check,
            $crate::commands::update::update_download,
            $crate::commands::update::update_install,
            $crate::commands::update::update_cancel,
            $crate::commands::crash::crash_status,
            $crate::commands::crash::crash_acknowledge,
            $crate::commands::diagnostics::diagnostics_probe,
            $crate::commands::diagnostics::recent_files,
            $crate::commands::diagnostics::search_paths,
            $crate::commands::diagnostics::search_symbols,
            // Phase B8.7: projects/clones/scrapbooks plus the B5 scaffold/vend jobs (RecordView).
            $crate::commands::projects::projects_list,
            $crate::commands::projects::project_create,
            $crate::commands::projects::project_rebuild,
            $crate::commands::projects::project_update,
            $crate::commands::projects::project_delete,
            $crate::commands::projects::project_licence_bundle,
            $crate::commands::projects::clones_list,
            $crate::commands::projects::clone_create,
            $crate::commands::projects::clone_pull,
            $crate::commands::projects::clone_checkout,
            $crate::commands::projects::clone_delete,
            $crate::commands::projects::scrapbooks_list,
            $crate::commands::projects::scrapbook_get,
            $crate::commands::projects::scrapbook_create,
            $crate::commands::projects::scrapbook_delete,
            $crate::commands::projects::scrapbook_report,
            $crate::commands::projects::library_scaffold,
            $crate::commands::projects::library_vend,
            // Phase B1b: the native repository scraper.
            $crate::commands::projects::repo_index_list,
            $crate::commands::projects::repo_index_create,
            $crate::commands::projects::repo_index_get,
            $crate::commands::projects::repo_index_delete,
            // Gap phase reposcrap: the native four-phase repository scraper.
            $crate::commands::reposcrap::reposcrap_list,
            $crate::commands::reposcrap::reposcrap_add,
            $crate::commands::reposcrap::reposcrap_get,
            $crate::commands::reposcrap::reposcrap_delete,
            $crate::commands::reposcrap::reposcrap_scan,
            $crate::commands::reposcrap::reposcrap_extract,
            $crate::commands::reposcrap::reposcrap_refresh,
            $crate::commands::reposcrap::reposcrap_reindex,
            $crate::commands::reposcrap::reposcrap_check,
            $crate::commands::reposcrap::reposcrap_watch,
            $crate::commands::reposcrap::reposcrap_search,
            $crate::commands::reposcrap::reposcrap_context,
            $crate::commands::reposcrap::reposcrap_report,
            // Schema revision 22: the Inspect activity's ten `/v1/computer/*` proxies. The shell
            // links no driver; the engine owns the policy and the action log.
            $crate::commands::computer::computer_status,
            $crate::commands::computer::computer_list_apps,
            $crate::commands::computer::computer_list_windows,
            $crate::commands::computer::computer_tree,
            $crate::commands::computer::computer_screenshot,
            $crate::commands::computer::computer_action,
            $crate::commands::computer::computer_type,
            $crate::commands::computer::computer_key,
            $crate::commands::computer::computer_wait,
            $crate::commands::computer::computer_audit,
        ]
    };
}
