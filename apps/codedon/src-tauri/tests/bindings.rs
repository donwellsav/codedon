//! The bindings drift gate: generates `apps/codedon/src/lib/api/generated/commands.json` from
//! `tauri::command_metadata!` and proves the command registry, the allowlist and the capability file
//! agree.
//!
//! Run by `pnpm bindings:export` and `pnpm bindings:check`; the check fails if regeneration changes
//! the committed JSON (the TypeScript drift gate), and these assertions fail if a command is renamed,
//! an argument is added, or a command is added on one side only (G6-3).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use codedon_shell::commands::allowlist::COMMAND_ALLOWLIST;
use serde::Serialize;
use tauri::ipc::CommandMetadata;

#[derive(Debug, Serialize)]
struct CommandSpec {
    name: String,
    arguments: Vec<String>,
}

/// Every command's metadata, in the same order as the allowlist.
fn command_specs() -> Vec<CommandSpec> {
    let metadata = [
        tauri::command_metadata!(codedon_shell::commands::app::app_exit),
        tauri::command_metadata!(codedon_shell::commands::attention::attention_list),
        tauri::command_metadata!(codedon_shell::commands::attention::attention_dismiss),
        tauri::command_metadata!(codedon_shell::commands::engine::engine_status),
        tauri::command_metadata!(codedon_shell::commands::engine::engine_health),
        tauri::command_metadata!(codedon_shell::commands::engine::engine_restart),
        tauri::command_metadata!(codedon_shell::commands::engine::engine_info),
        tauri::command_metadata!(codedon_shell::commands::help::help_index),
        tauri::command_metadata!(codedon_shell::commands::help::help_topic),
        tauri::command_metadata!(codedon_shell::commands::workspaces::workspace_list),
        tauri::command_metadata!(codedon_shell::commands::workspaces::workspace_create),
        tauri::command_metadata!(codedon_shell::commands::workspaces::workspace_open),
        tauri::command_metadata!(codedon_shell::commands::workspaces::workspace_close),
        tauri::command_metadata!(codedon_shell::commands::workspaces::workspace_trust),
        tauri::command_metadata!(codedon_shell::commands::files::files_list),
        tauri::command_metadata!(codedon_shell::commands::files::files_stat),
        tauri::command_metadata!(codedon_shell::commands::files::files_read),
        tauri::command_metadata!(codedon_shell::commands::files::files_write),
        tauri::command_metadata!(codedon_shell::commands::files::files_rename),
        tauri::command_metadata!(codedon_shell::commands::files::files_mkdir),
        tauri::command_metadata!(codedon_shell::commands::files::files_delete),
        tauri::command_metadata!(codedon_shell::commands::files::files_replace),
        tauri::command_metadata!(codedon_shell::commands::files::files_rename_batch),
        tauri::command_metadata!(codedon_shell::commands::files::files_find),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::search_content),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_servers),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_request),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_did_open),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_did_change),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_did_close),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_edit_preview),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_edit_apply),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_workspace_symbols),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_inlay_hints),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_semantic_tokens),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_config),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_config_set),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_config_import),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_config_detect),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_code_lenses),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_execute_command),
        // Schema revision 44: the job-based code-lens Debug flow.
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_debug_lens_start),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_debug_lens_status),
        tauri::command_metadata!(codedon_shell::commands::index_lsp::lsp_pull_diagnostics),
        tauri::command_metadata!(codedon_shell::commands::git::git_status),
        tauri::command_metadata!(codedon_shell::commands::git::git_diff),
        tauri::command_metadata!(codedon_shell::commands::git::git_compare),
        tauri::command_metadata!(codedon_shell::commands::git::git_hunks),
        tauri::command_metadata!(codedon_shell::commands::git::git_hunk_decision),
        tauri::command_metadata!(codedon_shell::commands::git::git_stage),
        tauri::command_metadata!(codedon_shell::commands::git::git_unstage),
        tauri::command_metadata!(codedon_shell::commands::git::git_commit),
        tauri::command_metadata!(codedon_shell::commands::git::git_checkout),
        tauri::command_metadata!(codedon_shell::commands::git::git_log),
        tauri::command_metadata!(codedon_shell::commands::git::git_branches),
        tauri::command_metadata!(codedon_shell::commands::git::git_info),
        tauri::command_metadata!(codedon_shell::commands::git::git_outline),
        tauri::command_metadata!(codedon_shell::commands::git::git_line_decision),
        tauri::command_metadata!(codedon_shell::commands::git::git_blame),
        tauri::command_metadata!(codedon_shell::commands::git::git_history),
        tauri::command_metadata!(codedon_shell::commands::git::git_commit_detail),
        tauri::command_metadata!(codedon_shell::commands::git::git_show),
        tauri::command_metadata!(codedon_shell::commands::git::git_remotes),
        tauri::command_metadata!(codedon_shell::commands::git::git_fetch),
        tauri::command_metadata!(codedon_shell::commands::git::git_pull),
        tauri::command_metadata!(codedon_shell::commands::git::git_push),
        tauri::command_metadata!(codedon_shell::commands::git::git_remote_job),
        tauri::command_metadata!(codedon_shell::commands::git::git_branch_create),
        tauri::command_metadata!(codedon_shell::commands::git::git_branch_rename),
        tauri::command_metadata!(codedon_shell::commands::git::git_branch_delete),
        tauri::command_metadata!(codedon_shell::commands::git::git_branch_upstream),
        // Gap phase tags/worktrees/submodules: the tag, worktree and submodule proxies.
        tauri::command_metadata!(codedon_shell::commands::git::git_tags),
        tauri::command_metadata!(codedon_shell::commands::git::git_tag_create),
        tauri::command_metadata!(codedon_shell::commands::git::git_tag_delete),
        tauri::command_metadata!(codedon_shell::commands::git::git_worktrees),
        tauri::command_metadata!(codedon_shell::commands::git::git_worktree_add),
        tauri::command_metadata!(codedon_shell::commands::git::git_worktree_remove),
        tauri::command_metadata!(codedon_shell::commands::git::git_worktree_prune),
        tauri::command_metadata!(codedon_shell::commands::git::git_submodules),
        tauri::command_metadata!(codedon_shell::commands::git::git_submodule_init),
        tauri::command_metadata!(codedon_shell::commands::git::git_submodule_update),
        tauri::command_metadata!(codedon_shell::commands::git::git_submodule_sync),
        // Gap phase merge-conflict editor: the conflict listing/data and the three mutations.
        tauri::command_metadata!(codedon_shell::commands::git::git_conflicts),
        tauri::command_metadata!(codedon_shell::commands::git::git_conflict),
        tauri::command_metadata!(codedon_shell::commands::git::git_conflict_resolve),
        tauri::command_metadata!(codedon_shell::commands::git::git_conflict_action),
        tauri::command_metadata!(codedon_shell::commands::git::git_conflict_abort),
        tauri::command_metadata!(codedon_shell::commands::git::git_conflict_continue),
        // Schema revision 43: the in-app start verbs and revert.
        tauri::command_metadata!(codedon_shell::commands::git::git_operation),
        tauri::command_metadata!(codedon_shell::commands::git::git_revert),
        tauri::command_metadata!(codedon_shell::commands::documents::document_open),
        tauri::command_metadata!(codedon_shell::commands::documents::document_save),
        tauri::command_metadata!(codedon_shell::commands::documents::document_close),
        tauri::command_metadata!(codedon_shell::commands::documents::document_merge),
        tauri::command_metadata!(codedon_shell::commands::documents::document_convert),
        tauri::command_metadata!(codedon_shell::commands::documents::document_window),
        tauri::command_metadata!(codedon_shell::commands::events::events_subscribe),
        tauri::command_metadata!(codedon_shell::commands::events::events_unsubscribe),
        tauri::command_metadata!(codedon_shell::commands::app::app_info),
        tauri::command_metadata!(codedon_shell::commands::app::app_ready),
        tauri::command_metadata!(codedon_shell::commands::app::dialog_pick_folder),
        tauri::command_metadata!(codedon_shell::commands::app::clipboard_write_text),
        tauri::command_metadata!(codedon_shell::commands::app::notification_show),
        tauri::command_metadata!(codedon_shell::commands::terminal::terminal_backend),
        tauri::command_metadata!(codedon_shell::commands::terminal::terminal_start_daemon),
        tauri::command_metadata!(codedon_shell::commands::terminal::terminal_list),
        tauri::command_metadata!(codedon_shell::commands::terminal::terminal_attach),
        tauri::command_metadata!(codedon_shell::commands::terminal::terminal_write),
        tauri::command_metadata!(codedon_shell::commands::terminal::terminal_resize),
        tauri::command_metadata!(codedon_shell::commands::terminal::terminal_detach),
        tauri::command_metadata!(codedon_shell::commands::terminal::terminal_kill),
        tauri::command_metadata!(codedon_shell::commands::terminal::terminal_transcript),
        tauri::command_metadata!(codedon_shell::commands::terminal::terminal_wait),
        tauri::command_metadata!(codedon_shell::commands::terminal::terminal_fallback_state),
        tauri::command_metadata!(codedon_shell::commands::terminal::terminal_fallback_restore),
        tauri::command_metadata!(codedon_shell::commands::terminal::terminal_fallback_promote),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_sessions),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_harnesses),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_probe),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_tiers),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_limits),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_start),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_get),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_close),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_restart),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_prompt),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_plan),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_plan_write),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_plan_approve),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_plan_start),
        tauri::command_metadata!(codedon_shell::commands::agents::verification_run),
        tauri::command_metadata!(codedon_shell::commands::agents::verification_list),
        tauri::command_metadata!(codedon_shell::commands::agents::verification_get),
        tauri::command_metadata!(codedon_shell::commands::agents::verification_attach),
        tauri::command_metadata!(codedon_shell::commands::agents::egress_status),
        tauri::command_metadata!(codedon_shell::commands::agents::egress_set_mode),
        tauri::command_metadata!(codedon_shell::commands::agents::egress_ledger),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_cancel),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_events),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_turn_evidence),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_checkpoint_preview),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_checkpoint_undo),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_policy_replay),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_queue),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_queue_edit),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_queue_remove),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_queue_reorder),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_queue_retry),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_queue_clear),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_permissions),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_answer_permission),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_diff),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_apply),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_discard),
        tauri::command_metadata!(codedon_shell::commands::agents::receipt_list),
        tauri::command_metadata!(codedon_shell::commands::agents::receipt_create),
        tauri::command_metadata!(codedon_shell::commands::agents::receipt_get),
        tauri::command_metadata!(codedon_shell::commands::agents::receipt_verify),
        tauri::command_metadata!(codedon_shell::commands::agents::receipt_export),
        tauri::command_metadata!(codedon_shell::commands::agents::receipt_recheck),
        tauri::command_metadata!(codedon_shell::commands::agents::receipt_collect),
        tauri::command_metadata!(codedon_shell::commands::agents::receipt_sign),
        tauri::command_metadata!(codedon_shell::commands::agents::receipt_attachments),
        tauri::command_metadata!(codedon_shell::commands::agents::receipt_attach),
        tauri::command_metadata!(codedon_shell::commands::agents::receipt_keys),
        tauri::command_metadata!(codedon_shell::commands::agents::receipt_key_generate),
        tauri::command_metadata!(codedon_shell::commands::agents::receipt_key_trust),
        tauri::command_metadata!(codedon_shell::commands::agents::mcp_status),
        tauri::command_metadata!(codedon_shell::commands::agents::mcp_verify),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_presets),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_mcp_wiring),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_config_write),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_review),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_review_hunks),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_review_hunk_decision),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_adapters),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_adapter_install),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_history),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_session_history),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_session_resume),
        tauri::command_metadata!(codedon_shell::commands::agents::agent_receipt_draft),
        tauri::command_metadata!(codedon_shell::commands::library::library_status),
        tauri::command_metadata!(codedon_shell::commands::library::library_search),
        tauri::command_metadata!(codedon_shell::commands::library::library_record),
        tauri::command_metadata!(codedon_shell::commands::library::library_file),
        tauri::command_metadata!(codedon_shell::commands::library::library_context),
        tauri::command_metadata!(codedon_shell::commands::library::library_evidence),
        tauri::command_metadata!(codedon_shell::commands::library::library_bundles),
        tauri::command_metadata!(codedon_shell::commands::library::library_formats),
        tauri::command_metadata!(codedon_shell::commands::library::library_claims),
        tauri::command_metadata!(codedon_shell::commands::library::library_attribution),
        tauri::command_metadata!(codedon_shell::commands::library::library_verify),
        tauri::command_metadata!(codedon_shell::commands::library::library_copy),
        tauri::command_metadata!(codedon_shell::commands::library::library_licence_bundle),
        // Phase B1b: the extras indexes (read-only projections of the old library's data).
        tauri::command_metadata!(codedon_shell::commands::library::library_extras),
        tauri::command_metadata!(codedon_shell::commands::library::library_extra),
        // Phase B3: the Jobs/Problems/Workflows/Changes panels.
        tauri::command_metadata!(codedon_shell::commands::jobs::jobs_list),
        tauri::command_metadata!(codedon_shell::commands::jobs::job_get),
        tauri::command_metadata!(codedon_shell::commands::jobs::job_cancel),
        tauri::command_metadata!(codedon_shell::commands::jobs::job_retry),
        tauri::command_metadata!(codedon_shell::commands::jobs::job_log_chunk),
        tauri::command_metadata!(codedon_shell::commands::jobs::checks_start),
        tauri::command_metadata!(codedon_shell::commands::jobs::checks_list),
        tauri::command_metadata!(codedon_shell::commands::jobs::check_get),
        tauri::command_metadata!(codedon_shell::commands::jobs::workflows_list),
        tauri::command_metadata!(codedon_shell::commands::jobs::workflow_run),
        tauri::command_metadata!(codedon_shell::commands::jobs::workflow_runs),
        tauri::command_metadata!(codedon_shell::commands::jobs::workflow_run_get),
        tauri::command_metadata!(codedon_shell::commands::jobs::workflow_run_cancel),
        tauri::command_metadata!(codedon_shell::commands::jobs::workflow_run_resume),
        tauri::command_metadata!(codedon_shell::commands::jobs::workflow_gate_decide),
        tauri::command_metadata!(codedon_shell::commands::jobs::stages_list),
        tauri::command_metadata!(codedon_shell::commands::jobs::stage_create),
        tauri::command_metadata!(codedon_shell::commands::jobs::stage_get),
        tauri::command_metadata!(codedon_shell::commands::jobs::stage_diff),
        tauri::command_metadata!(codedon_shell::commands::jobs::stage_apply),
        tauri::command_metadata!(codedon_shell::commands::jobs::stage_discard),
        tauri::command_metadata!(codedon_shell::commands::jobs::stage_refresh),
        tauri::command_metadata!(codedon_shell::commands::jobs::stage_probe),
        // Phase B4: the Debug dock's 16 `/v1/dap/*` proxies.
        tauri::command_metadata!(codedon_shell::commands::dap::dap_adapters),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_processes),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_config),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_config_set),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_session_create),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_sessions),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_session),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_session_close),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_breakpoints),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_threads),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_stack),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_scopes),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_variables),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_evaluate),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_step),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_restart),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_source),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_variable_set),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_exception_breakpoints),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_function_breakpoints),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_config_import),
        // Schema revision 45: the compound batch start.
        tauri::command_metadata!(codedon_shell::commands::dap::dap_compound_start),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_inline_values),
        tauri::command_metadata!(codedon_shell::commands::dap::dap_run_to_cursor),
        // gaps-adapter-install: the shell-side, digest-pinned adapter installer.
        tauri::command_metadata!(codedon_shell::commands::dap_adapters::dap_adapter_list),
        tauri::command_metadata!(codedon_shell::commands::dap_adapters::dap_adapter_install),
        tauri::command_metadata!(codedon_shell::commands::dap_adapters::dap_adapter_job),
        tauri::command_metadata!(codedon_shell::commands::dap_adapters::dap_adapter_cancel),
        tauri::command_metadata!(codedon_shell::commands::dap_adapters::dap_adapter_remove),
        // Phase B5: the task/tool/convert/scan/recipe proxies.
        tauri::command_metadata!(codedon_shell::commands::b5::tasks_list),
        tauri::command_metadata!(codedon_shell::commands::b5::task_run),
        tauri::command_metadata!(codedon_shell::commands::b5::tools_list),
        tauri::command_metadata!(codedon_shell::commands::b5::tool_get),
        tauri::command_metadata!(codedon_shell::commands::b5::tool_run),
        tauri::command_metadata!(codedon_shell::commands::b5::tool_consent),
        tauri::command_metadata!(codedon_shell::commands::b5::convert_capabilities),
        tauri::command_metadata!(codedon_shell::commands::b5::convert),
        tauri::command_metadata!(codedon_shell::commands::b5::security_scan),
        tauri::command_metadata!(codedon_shell::commands::b5::recipes_list),
        tauri::command_metadata!(codedon_shell::commands::b5::recipe_get),
        tauri::command_metadata!(codedon_shell::commands::b5::recipe_run),
        tauri::command_metadata!(codedon_shell::commands::settings::settings_get),
        tauri::command_metadata!(codedon_shell::commands::settings::settings_set),
        tauri::command_metadata!(codedon_shell::commands::settings::settings_remove),
        tauri::command_metadata!(codedon_shell::commands::settings::settings_reset),
        tauri::command_metadata!(codedon_shell::commands::settings::settings_schema),
        tauri::command_metadata!(codedon_shell::commands::settings::settings_open_file),
        tauri::command_metadata!(codedon_shell::commands::settings::settings_import_old),
        tauri::command_metadata!(codedon_shell::commands::keymap::keymap_get),
        tauri::command_metadata!(codedon_shell::commands::keymap::keymap_set_binding),
        tauri::command_metadata!(codedon_shell::commands::keymap::keymap_remove_binding),
        tauri::command_metadata!(codedon_shell::commands::keymap::keymap_reset),
        tauri::command_metadata!(codedon_shell::commands::keymap::keymap_inspect),
        tauri::command_metadata!(codedon_shell::commands::keymap::keymap_open_file),
        tauri::command_metadata!(codedon_shell::commands::keymap::keymap_import_old),
        tauri::command_metadata!(codedon_shell::commands::update::update_status),
        tauri::command_metadata!(codedon_shell::commands::update::update_check),
        tauri::command_metadata!(codedon_shell::commands::update::update_download),
        tauri::command_metadata!(codedon_shell::commands::update::update_install),
        tauri::command_metadata!(codedon_shell::commands::update::update_cancel),
        tauri::command_metadata!(codedon_shell::commands::crash::crash_status),
        tauri::command_metadata!(codedon_shell::commands::crash::crash_acknowledge),
        tauri::command_metadata!(codedon_shell::commands::diagnostics::diagnostics_probe),
        tauri::command_metadata!(codedon_shell::commands::diagnostics::recent_files),
        tauri::command_metadata!(codedon_shell::commands::diagnostics::search_paths),
        tauri::command_metadata!(codedon_shell::commands::diagnostics::search_symbols),
        // Phase B8.7: projects, clones/scrapbooks and the RecordView scaffold/vend jobs.
        tauri::command_metadata!(codedon_shell::commands::projects::projects_list),
        tauri::command_metadata!(codedon_shell::commands::projects::project_create),
        tauri::command_metadata!(codedon_shell::commands::projects::project_rebuild),
        tauri::command_metadata!(codedon_shell::commands::projects::project_update),
        tauri::command_metadata!(codedon_shell::commands::projects::project_delete),
        tauri::command_metadata!(codedon_shell::commands::projects::project_licence_bundle),
        tauri::command_metadata!(codedon_shell::commands::projects::clones_list),
        tauri::command_metadata!(codedon_shell::commands::projects::clone_create),
        tauri::command_metadata!(codedon_shell::commands::projects::clone_pull),
        tauri::command_metadata!(codedon_shell::commands::projects::clone_checkout),
        tauri::command_metadata!(codedon_shell::commands::projects::clone_delete),
        tauri::command_metadata!(codedon_shell::commands::projects::scrapbooks_list),
        tauri::command_metadata!(codedon_shell::commands::projects::scrapbook_get),
        tauri::command_metadata!(codedon_shell::commands::projects::scrapbook_create),
        tauri::command_metadata!(codedon_shell::commands::projects::scrapbook_delete),
        tauri::command_metadata!(codedon_shell::commands::projects::scrapbook_report),
        tauri::command_metadata!(codedon_shell::commands::projects::library_scaffold),
        tauri::command_metadata!(codedon_shell::commands::projects::library_vend),
        // Phase B1b: the native repository scraper.
        tauri::command_metadata!(codedon_shell::commands::projects::repo_index_list),
        tauri::command_metadata!(codedon_shell::commands::projects::repo_index_create),
        tauri::command_metadata!(codedon_shell::commands::projects::repo_index_get),
        tauri::command_metadata!(codedon_shell::commands::projects::repo_index_delete),
        // Gap phase reposcrap: the native add → scan → extract → refresh pipeline.
        tauri::command_metadata!(codedon_shell::commands::reposcrap::reposcrap_list),
        tauri::command_metadata!(codedon_shell::commands::reposcrap::reposcrap_add),
        tauri::command_metadata!(codedon_shell::commands::reposcrap::reposcrap_get),
        tauri::command_metadata!(codedon_shell::commands::reposcrap::reposcrap_delete),
        tauri::command_metadata!(codedon_shell::commands::reposcrap::reposcrap_scan),
        tauri::command_metadata!(codedon_shell::commands::reposcrap::reposcrap_extract),
        tauri::command_metadata!(codedon_shell::commands::reposcrap::reposcrap_refresh),
        tauri::command_metadata!(codedon_shell::commands::reposcrap::reposcrap_reindex),
        tauri::command_metadata!(codedon_shell::commands::reposcrap::reposcrap_check),
        tauri::command_metadata!(codedon_shell::commands::reposcrap::reposcrap_watch),
        tauri::command_metadata!(codedon_shell::commands::reposcrap::reposcrap_search),
        tauri::command_metadata!(codedon_shell::commands::reposcrap::reposcrap_context),
        tauri::command_metadata!(codedon_shell::commands::reposcrap::reposcrap_report),
        // Schema revision 22: the Inspect activity's ten `/v1/computer/*` proxies.
        tauri::command_metadata!(codedon_shell::commands::computer::computer_status),
        tauri::command_metadata!(codedon_shell::commands::computer::computer_list_apps),
        tauri::command_metadata!(codedon_shell::commands::computer::computer_list_windows),
        tauri::command_metadata!(codedon_shell::commands::computer::computer_tree),
        tauri::command_metadata!(codedon_shell::commands::computer::computer_screenshot),
        tauri::command_metadata!(codedon_shell::commands::computer::computer_action),
        tauri::command_metadata!(codedon_shell::commands::computer::computer_type),
        tauri::command_metadata!(codedon_shell::commands::computer::computer_key),
        tauri::command_metadata!(codedon_shell::commands::computer::computer_wait),
        tauri::command_metadata!(codedon_shell::commands::computer::computer_audit),
    ];
    metadata
        .iter()
        .map(|metadata: &CommandMetadata| CommandSpec {
            name: metadata.name.to_string(),
            // Tauri injects `State`/`AppHandle`/window arguments; only the webview-supplied ones are
            // part of the JS call surface (and therefore of the TS drift check).
            //
            // `document_save` is the one exception: its only argument is the raw-IPC `Request`, and
            // the webview passes an ArrayBuffer as the *whole payload* with the metadata in a
            // header — there is no named argument. Its metadata shape is covered by the ts-rs
            // `DocumentSaveMeta` export and the shell's `save_request` unit test instead.
            arguments: if metadata.name == "document_save" {
                Vec::new()
            } else {
                metadata
                    .arguments
                    .iter()
                    .filter(|name| !matches!(**name, "state" | "app" | "window" | "webview"))
                    .map(|name| name.to_string())
                    .collect()
            },
        })
        .collect()
}

fn generated_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("src")
        .join("lib")
        .join("api")
        .join("generated")
}

fn render_commands_json() -> String {
    let specs = command_specs();
    let mut json = serde_json::to_string_pretty(&specs).expect("commands serialize");
    json.push('\n');
    json
}

#[test]
fn the_command_registry_matches_the_allowlist() {
    let specs = command_specs();
    let names: Vec<&str> = specs.iter().map(|spec| spec.name.as_str()).collect();
    assert_eq!(
        names, COMMAND_ALLOWLIST,
        "the registered commands and the allowlist disagree (order included)"
    );
    let unique: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(unique.len(), names.len(), "a command is registered twice");
}

#[test]
fn the_capability_grants_exactly_the_allowlist_and_no_plugin_permission() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("capabilities")
        .join("main.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    let value: serde_json::Value = serde_json::from_str(&text).expect("capability is JSON");
    assert_eq!(value["identifier"], "main");
    assert_eq!(value["windows"], serde_json::json!(["main"]));
    let permissions: Vec<String> = value["permissions"]
        .as_array()
        .expect("permissions")
        .iter()
        .map(|entry| entry.as_str().expect("permission string").to_string())
        .collect();

    let expected_commands: BTreeSet<String> = COMMAND_ALLOWLIST
        .iter()
        .map(|name| format!("allow-{}", name.replace('_', "-")))
        .collect();
    let actual_commands: BTreeSet<String> = permissions
        .iter()
        .filter(|permission| permission.starts_with("allow-"))
        .cloned()
        .collect();
    assert_eq!(
        actual_commands, expected_commands,
        "the capability and the allowlist disagree"
    );

    for permission in &permissions {
        assert!(
            !permission.starts_with("plugin:"),
            "the webview must not be granted a plugin permission: {permission}"
        );
        assert!(
            !permission.contains("fs")
                && !permission.contains("shell")
                && !permission.contains("http:")
                && !permission.contains("window:"),
            "the main window must not be granted an OS capability: {permission}"
        );
    }
    assert!(permissions.contains(&"core:event:allow-listen".to_string()));
    assert!(permissions.contains(&"core:event:allow-unlisten".to_string()));
}

/// Write (or overwrite) the committed registry. Run by `pnpm bindings:export`.
#[test]
fn export_commands_registry() {
    let dir = generated_dir();
    std::fs::create_dir_all(&dir).expect("generated dir");
    std::fs::write(dir.join("commands.json"), render_commands_json()).expect("write commands.json");
}

/// The drift check itself: the committed file must equal what the macro produces now.
#[test]
fn the_committed_command_registry_is_current() {
    let path = generated_dir().join("commands.json");
    let committed = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    assert_eq!(
        committed,
        render_commands_json(),
        "commands.json is stale; run `pnpm bindings:export`"
    );
}
