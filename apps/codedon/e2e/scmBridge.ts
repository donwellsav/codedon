/**
 * The git command layer for the SCM Playwright suite (phase B8.1).
 *
 * The shared bridge (`e2e/bridge.ts`, owned by B8.2 while the terminal fixtures are in flight) is
 * wrapped rather than edited: this module installs a second `addInitScript` that replaces
 * `window.__CODEDON_E2E__.invoke` with a git-aware dispatcher and delegates every other command to
 * the original bridge. Ordering is Playwright's init-script order, so install this after
 * `installBridge`.
 *
 * The fake is stateful on purpose: stage/unstage/discard move a hunk between the two sides, commit
 * clears the index and appends a commit, checkout switches the branch, so the panel's refetch rules
 * are exercised against a responsive engine instead of static JSON.
 */
import type { Page } from "@playwright/test";

import {
  SCM_BLAME,
  SCM_BRANCHES,
  SCM_COMMIT_DETAILS,
  SCM_CONFLICTS,
  SCM_CONFLICT_DATA,
  SCM_HISTORY,
  SCM_HUNKS,
  SCM_INFO,
  SCM_LOG,
  SCM_LSP_SYMBOLS,
  SCM_OPERATION_COMPLETED,
  SCM_OPERATION_CONFLICTED,
  SCM_OUTLINE,
  SCM_REMOTE_RESULTS,
  SCM_REMOTES,
  SCM_REVERT_COMPLETED,
  SCM_REVERT_CONFLICTED,
  SCM_SHOWS,
  SCM_STATUS,
  SCM_SUBMODULES,
  SCM_SUBMODULES_UNAVAILABLE,
  SCM_TAGS,
  SCM_WORKSPACE,
  SCM_WORKTREES,
} from "./scmFixtures";

/** The durable-job behaviour the fake engine simulates for the remote-verb specs. */
export type ScmJobMode = "ok" | "slow" | "fail" | "interrupted";

/** Install the git-aware command layer on top of the shared bridge. Call after `installBridge`. */
export async function installScmBridge(
  page: Page,
  overrides?: {
    remotes?: unknown;
    jobMode?: ScmJobMode;
    submodules?: "ready" | "unavailable";
    worktreeRemove?: "ok" | "dirty";
    conflicts?: unknown;
    conflictData?: Record<string, unknown>;
    /** How the fake answers `git_operation` (a completed start or a conflicted one). */
    startMode?: "complete" | "conflict";
    /** How the fake answers `git_revert` (a completed revert or a conflicted one). */
    revertMode?: "complete" | "conflict";
  },
): Promise<void> {
  await page.addInitScript(
    ({
      status,
      hunks,
      branches,
      log,
      workspace,
      info,
      outline,
      lspSymbols,
      history,
      commitDetails,
      shows,
      blame,
      remotes,
      remoteResults,
      jobMode,
      tags,
      worktrees,
      submodules,
      worktreeRemove,
      conflicts,
      conflictData,
      startMode,
      revertMode,
      operationCompleted,
      operationConflicted,
      revertCompleted,
      revertConflicted,
    }) => {
      type Query = {
        workspace?: string;
        path?: string;
        staged?: boolean;
        sha?: string;
        branch?: string;
        limit?: number;
        remote?: string;
        from?: string;
        to?: string;
      };
      type Request = {
        workspace?: string;
        path?: string;
        hunk_id?: string;
        decision?: string;
        branch?: string;
        create?: boolean;
        message?: string;
        amend?: boolean;
        staged?: boolean;
        base_sha256?: string;
        paths?: Array<{ path: string }>;
        selection?: Array<{ hunk_id: string; lines: number[] }>;
        name?: string;
        from?: string;
        to?: string;
        start_point?: string;
        upstream?: string;
        remote_tracking?: boolean;
        target?: string;
        create_branch?: boolean;
        text?: string;
        confirm?: boolean;
        operation?: string;
        action?: string;
        kind?: string;
      };
      type Hunk = {
        id: string;
        header: string;
        old_start: number;
        old_lines: number;
        new_start: number;
        new_lines: number;
        lines: Array<{ kind: string; text: string; no_newline: boolean }>;
      };
      type FileRow = {
        path: string;
        status: string;
        staged: boolean;
        added: number;
        removed: number;
        binary: boolean;
        truncated: boolean;
        base_sha256: string;
        hunks: Hunk[];
        agent_session?: string;
        agent_session_confidence?: string;
        agent_session_source?: string;
        agent_session_at?: string;
      };
      type Hunks = {
        workspace: string;
        branch?: string;
        files: FileRow[];
        total_hunks: number;
        files_total: number;
        files_truncated: boolean;
        hunks_truncated: boolean;
        limits: { files: number; hunks: number; patch_bytes: number };
        attribution: { source: string; rows: number; note: string };
        generated_at: string;
      };
      type StatusRow = { path: string; status: string; staged: boolean; old_path?: string };
      type Status = {
        workspace: string;
        branch?: string;
        upstream?: string;
        ahead: number;
        behind: number;
        clean: boolean;
        files: StatusRow[];
        summary: { changed: number; staged: number; untracked: number };
        state_sha256: string;
        staged_sha256?: string;
      };
      type Branches = {
        workspace: string;
        current?: string;
        locals: Array<{
          name: string;
          upstream?: string;
          ahead: number;
          behind: number;
          current: boolean;
        }>;
        remotes: Array<{
          name: string;
          remote: string;
          branch: string;
          ahead: number;
          behind: number;
        }>;
      };
      type Log = {
        workspace: string;
        commits: Array<{
          sha: string;
          short: string;
          author: string;
          date: string;
          subject: string;
        }>;
      };

      type Tags = {
        workspace: string;
        tags: Array<{
          name: string;
          target: string;
          short: string;
          date: string;
          annotated: boolean;
          subject?: string;
        }>;
        remote: string;
        remote_tags: Array<{
          remote: string;
          name: string;
          target: string;
          annotated: boolean;
        }>;
        remote_truncated: boolean;
      };
      type Worktrees = {
        workspace: string;
        root: string;
        worktrees: Array<{
          path: string;
          head: string;
          short: string;
          branch?: string;
          detached: boolean;
          bare: boolean;
          locked: boolean;
          lock_reason?: string;
          prunable: boolean;
          prune_reason?: string;
          main: boolean;
          current: boolean;
        }>;
      };
      type Submodules = {
        workspace: string;
        available: boolean;
        submodules: Array<{
          path: string;
          url?: string;
          pin: string;
          short: string;
          commit?: string;
          dirty: boolean;
          state: string;
          branch?: string;
        }>;
      };
      type Conflicts = {
        workspace: string;
        operation?: string;
        truncated: boolean;
        files: Array<{
          path: string;
          code: string;
          kind: string;
          worktree_present: boolean;
        }>;
      };
      const state = {
        status: structuredClone(status) as Status,
        hunks: structuredClone(hunks) as Hunks,
        branches: structuredClone(branches) as Branches,
        log: structuredClone(log) as Log,
        history: structuredClone(history) as typeof history,
        tags: structuredClone(tags) as Tags,
        worktrees: structuredClone(worktrees) as Worktrees,
        submodules: structuredClone(submodules) as Submodules,
        conflicts: structuredClone(conflicts) as Conflicts,
        conflictData: structuredClone(conflictData ?? {}) as Record<string, unknown>,
        resolved: [] as string[],
        aborted: undefined as string | undefined,
        continued: undefined as string | undefined,
      };
      (window as unknown as { __CODEDON_SCM_STATE__: typeof state }).__CODEDON_SCM_STATE__ = state;
      const digest = state.status.state_sha256;

      const recount = (): void => {
        const staged = state.hunks.files.filter((row) => row.staged);
        const worktree = state.hunks.files.filter(
          (row) => !row.staged && row.status !== "untracked",
        );
        state.hunks.total_hunks = state.hunks.files.reduce((sum, row) => sum + row.hunks.length, 0);
        state.hunks.files_total = state.hunks.files.length;
        state.hunks.attribution.rows = state.hunks.files.filter((row) => row.agent_session).length;
        state.status.files = state.hunks.files.map((row) => ({
          path: row.path,
          status: row.status,
          staged: row.staged,
        }));
        for (const row of state.status.files) {
          if (row.status !== "untracked") {
            row.status = "modified";
          }
        }
        state.status.summary = {
          changed: worktree.length,
          staged: staged.length,
          untracked: state.status.files.filter((row) => row.status === "untracked").length,
        };
        state.status.clean = state.status.files.length === 0;
        if (staged.length === 0) {
          delete state.status.staged_sha256;
        } else {
          state.status.staged_sha256 = digest;
        }
      };

      const rowFor = (path: string, staged: boolean): FileRow | undefined =>
        state.hunks.files.find((row) => row.path === path && row.staged === staged);

      const ensureRow = (path: string, staged: boolean, template: FileRow): FileRow => {
        const existing = rowFor(path, staged);
        if (existing !== undefined) {
          return existing;
        }
        const created: FileRow = {
          path,
          status: template.status,
          staged,
          added: 0,
          removed: 0,
          binary: template.binary,
          truncated: template.truncated,
          base_sha256: digest,
          hunks: [],
        };
        state.hunks.files.push(created);
        return created;
      };

      const countedHunk = (hunk: Hunk): { added: number; removed: number } => {
        let added = 0;
        let removed = 0;
        for (const line of hunk.lines) {
          if (line.kind === "added") added += 1;
          if (line.kind === "removed") removed += 1;
        }
        return { added, removed };
      };

      const moveHunk = (request: Request, decision: string): unknown => {
        const path = request.path ?? "";
        const hunkId = request.hunk_id ?? "";
        const source =
          request.decision === "stage" || request.decision === "discard" ? false : true;
        const row = rowFor(path, source);
        if (row === undefined) {
          throw {
            ok: false,
            code: "git_hunk_conflict",
            message: "the file changed since these hunks were listed",
            retryable: true,
          };
        }
        const index = row.hunks.findIndex((hunk) => hunk.id === hunkId);
        if (index < 0) {
          throw {
            ok: false,
            code: "git_hunk_conflict",
            message: "the file changed since these hunks were listed",
            retryable: true,
          };
        }
        const hunk = row.hunks[index] as Hunk;
        const counts = countedHunk(hunk);
        if (decision === "discard") {
          row.hunks.splice(index, 1);
          row.removed = Math.max(0, row.removed - counts.removed);
          row.added = Math.max(0, row.added - counts.added);
          recount();
          return {
            workspace,
            path,
            hunk_id: hunkId,
            decision,
            applied: true,
            already_staged: false,
            staged: false,
            target: "worktree",
            hunk,
          };
        }
        row.hunks.splice(index, 1);
        const target = ensureRow(path, decision === "stage", row);
        target.hunks.push(hunk);
        target.added += counts.added;
        target.removed += counts.removed;
        if (row.hunks.length === 0) {
          state.hunks.files = state.hunks.files.filter((candidate) => candidate !== row);
        }
        recount();
        return {
          workspace,
          path,
          hunk_id: hunkId,
          decision,
          applied: true,
          already_staged: false,
          staged: decision !== "stage",
          target: decision === "stage" ? "index" : "worktree",
          hunk,
        };
      };

      // ── the durable remote/submodule-job fake ─────────────────────────────────────────
      type JobVerb =
        "fetch" | "pull" | "push" | "submodule-init" | "submodule-update" | "submodule-sync";
      type JobRecord = {
        id: string;
        verb: JobVerb;
        phase: string;
        polls: number;
        cancel_requested: boolean;
        mode: ScmJobMode;
      };
      const jobs: Record<string, JobRecord> = {};
      let jobSeq = 0;
      const at = "2026-12-03T21:00:00.000Z";
      const submoduleArgv = (verb: JobVerb): string[] => {
        const action = verb.replace("submodule-", "");
        if (action === "update") {
          return ["git", "submodule", "update", "--init", "--checkout"];
        }
        return ["git", "submodule", action];
      };
      const jobView = (record: JobRecord): Record<string, unknown> => ({
        id: record.id,
        workspace,
        kind: "git",
        label: record.verb.startsWith("submodule-")
          ? `git submodule ${record.verb.replace("submodule-", "")}`
          : `git ${record.verb} origin`,
        phase: record.phase,
        cancel_requested: record.cancel_requested,
        argv: record.verb.startsWith("submodule-")
          ? submoduleArgv(record.verb)
          : ["git", record.verb, "--progress", "origin"],
        argv_redacted: false,
        cwd: `workspace:${workspace}`,
        env_names: ["GIT_TERMINAL_PROMPT", "GCM_INTERACTIVE", "LC_ALL"],
        created_at: at,
        ...(record.phase === "queued" ? {} : { started_at: at }),
        ...(["queued", "running"].includes(record.phase)
          ? {}
          : { finished_at: at, duration_ms: 42 }),
        ...(record.phase === "failed" ? { exit_code: 1, error: "git submodule failed" } : {}),
        retryable:
          record.phase !== "queued" && record.phase !== "running" && record.phase !== "interrupted",
        log: {
          path: `/data/logs/jobs/${record.id}.log`,
          bytes: 120,
          truncated: false,
        },
      });
      const settledPhase = (mode: ScmJobMode): string => {
        if (mode === "fail") {
          return "failed";
        }
        if (mode === "interrupted") {
          return "interrupted";
        }
        return "succeeded";
      };
      const startJob = (verb: JobVerb): Record<string, unknown> => {
        jobSeq += 1;
        const record: JobRecord = {
          id: `job-e2e-${jobSeq}`,
          verb,
          phase: "running",
          polls: 0,
          cancel_requested: false,
          mode: jobMode,
        };
        jobs[record.id] = record;
        return {
          workspace,
          operation: verb,
          remote: "origin",
          ...(verb === "fetch" ? {} : { branch: "main" }),
          ahead: 2,
          behind: 0,
          job: jobView(record),
        };
      };
      /** Schema revision 45: a submodule action is a durable job (`202` + the submitted row). */
      const startSubmoduleJob = (verb: JobVerb): Record<string, unknown> => {
        jobSeq += 1;
        const record: JobRecord = {
          id: `job-e2e-${jobSeq}`,
          verb,
          phase: "running",
          polls: 0,
          cancel_requested: false,
          mode: jobMode,
        };
        jobs[record.id] = record;
        return {
          workspace,
          action: verb.replace("submodule-", ""),
          job: jobView(record),
        };
      };
      const jobOutcome = (record: JobRecord): Record<string, unknown> => ({
        ...(structuredClone(remoteResults[record.verb as "fetch" | "pull" | "push"]) as Record<
          string,
          unknown
        >),
        ahead: 0,
        behind: 0,
      });
      const jobLog = (record: JobRecord): string => {
        if (record.phase === "failed") {
          return "[stderr] fatal: Authentication failed for 'https://example.test/org/repo.git/'\n";
        }
        if (record.verb.startsWith("submodule-")) {
          const path = state.submodules.submodules[0]?.path ?? "vendor/thing";
          return [
            `[stdout] Submodule path '${path}': checked out '0123456789abcdef0123456789abcdef01234567'`,
            "[stderr] git submodule output is the progress here",
            "",
          ].join("\n");
        }
        return record.verb === "push"
          ? "[stdout] To https://example.test/org/repo.git\n[stdout]   aaaaaaa..ddddddd  main -> main\n"
          : "[stdout] From https://example.test/org/repo.git\n";
      };

      const scmInvoke = (
        command: string,
        args: Record<string, unknown> | undefined,
      ): { handled: boolean; value?: unknown } => {
        const query = (args?.query ?? {}) as Query;
        const request = (args?.request ?? {}) as Request;
        switch (command) {
          case "git_status":
            return { handled: true, value: structuredClone(state.status) };
          case "verification_list":
            return { handled: true, value: { verifications: [] } };
          case "verification_run": {
            const request = (args?.request ?? {}) as {
              checks?: Array<{ id: string; argv: string[] }>;
              paths?: string[];
            };
            const checks = (request.checks ?? []).map((check) => ({
              id: check.id,
              argv: check.argv,
              cwd: "",
              status: check.id === "failure" ? "failed" : "passed",
              exit_code: check.id === "failure" ? 1 : 0,
              duration_ms: 12,
              output_sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
              output_tail: "ok",
            }));
            return {
              handled: true,
              value: {
                verification: {
                  id: "ver-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
                  workspace,
                  created_at: "2026-12-02T11:41:42.000Z",
                  finished_at: "2026-12-02T11:41:43.000Z",
                  verdict: checks.some((check) => check.status === "failed") ? "failed" : "passed",
                  paths: (request.paths ?? []).map((path) => ({
                    path,
                    before_digest:
                      "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                    after_digest:
                      "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                    state: "unchanged",
                  })),
                  checks,
                  limitations: ["a passing check proves only that the argv exited 0 at this time"],
                },
              },
            };
          }
          case "verification_attach": {
            const request = (args?.request ?? {}) as { receipt?: string };
            return {
              handled: true,
              value: {
                verification: {
                  id: "ver-0192f3c4a5b67c8d9e0fa1b2c3d4e5f6",
                  workspace,
                  created_at: "2026-12-02T11:41:42.000Z",
                  finished_at: "2026-12-02T11:41:43.000Z",
                  verdict: "passed",
                  paths: [],
                  checks: [],
                  receipt: request.receipt,
                  limitations: [],
                },
              },
            };
          }
          case "git_hunks":
            return { handled: true, value: structuredClone(state.hunks) };
          case "git_branches":
            return { handled: true, value: structuredClone(state.branches) };
          case "git_log":
            return { handled: true, value: structuredClone(state.log) };
          case "git_diff": {
            const file = state.hunks.files.find(
              (row) => row.path === query.path && row.staged === (query.staged ?? false),
            );
            const hunks = file?.hunks ?? [];
            const patch = hunks
              .map((hunk) => {
                const lines = hunk.lines.map((line) => {
                  const prefix = line.kind === "added" ? "+" : line.kind === "removed" ? "-" : " ";
                  return `${prefix}${line.text}`;
                });
                return [`@@ ${hunk.header.slice(3)}`, ...lines].join("\n");
              })
              .join("\n");
            return {
              handled: true,
              value: {
                workspace,
                path: query.path ?? "",
                staged: query.staged ?? false,
                patch: `diff --git a/${query.path ?? ""} b/${query.path ?? ""}\n${patch}\n`,
                binary: file?.binary ?? false,
                truncated: false,
                bytes: patch.length,
                base_sha256: digest,
                hunks,
              },
            };
          }
          case "git_hunk_decision":
            return { handled: true, value: moveHunk(request, request.decision ?? "stage") };
          case "git_stage": {
            for (const target of request.paths ?? []) {
              const row = rowFor(target.path, false);
              if (row !== undefined) row.staged = true;
            }
            recount();
            return {
              handled: true,
              value: { workspace, staged: (request.paths ?? []).map((path) => path.path) },
            };
          }
          case "git_unstage": {
            for (const target of request.paths ?? []) {
              const row = rowFor(target.path, true);
              if (row !== undefined) row.staged = false;
            }
            recount();
            return {
              handled: true,
              value: { workspace, unstaged: (request.paths ?? []).map((path) => path.path) },
            };
          }
          case "git_commit": {
            const message = request.message ?? "";
            state.log.commits.unshift({
              sha: "f".repeat(40),
              short: "fffffff",
              author: "Codedon Test",
              date: "2026-12-02T11:42:00+00:00",
              subject: message.split(/\r?\n/)[0] ?? "",
            });
            state.hunks.files = state.hunks.files.filter((row) => !row.staged);
            delete state.status.staged_sha256;
            recount();
            return {
              handled: true,
              value: {
                workspace,
                commit: "f".repeat(40),
                summary: message.split(/\r?\n/)[0] ?? "",
                files_changed: 1,
                amended: request.amend ?? false,
              },
            };
          }
          case "git_checkout": {
            const branch = request.branch ?? "";
            if (
              request.create !== true &&
              !state.branches.locals.some((row) => row.name === branch)
            ) {
              throw {
                ok: false,
                code: "git_checkout_failed",
                message: "pathspec did not match any file(s) known to git",
                retryable: false,
              };
            }
            if (
              request.create === true &&
              !state.branches.locals.some((row) => row.name === branch)
            ) {
              state.branches.locals.push({ name: branch, ahead: 0, behind: 0, current: false });
            }
            state.status.branch = branch;
            state.branches.current = branch;
            for (const row of state.branches.locals) {
              row.current = row.name === branch;
            }
            return {
              handled: true,
              value: { workspace, branch, created: request.create === true },
            };
          }
          case "git_tags": {
            const cloned = structuredClone(state.tags);
            if (query.remote !== undefined) {
              cloned.remote = query.remote;
            } else {
              delete (cloned as { remote?: string }).remote;
              cloned.remote_tags = [];
              cloned.remote_truncated = false;
            }
            return { handled: true, value: cloned };
          }
          case "git_tag_create": {
            const name = String(request.name ?? "").trim();
            if (name.length === 0 || name.startsWith("-") || name.includes("..")) {
              throw { ok: false, code: "git_invalid_tag", message: "invalid tag name" };
            }
            if (state.tags.tags.some((tag) => tag.name === name)) {
              throw { ok: false, code: "git_tag_exists", message: `tag ${name} exists` };
            }
            const message = request.message;
            const annotated = typeof message === "string" && message.trim().length > 0;
            const tag = {
              name,
              target: "d".repeat(40),
              short: "ddddddd",
              date: "2026-12-04T01:00:00.000Z",
              annotated,
              ...(annotated ? { subject: message as string } : {}),
            };
            state.tags.tags.push(tag);
            return { handled: true, value: { workspace, tag, annotated } };
          }
          case "git_tag_delete": {
            const name = String(request.name ?? "");
            const index = state.tags.tags.findIndex((tag) => tag.name === name);
            if (index < 0) {
              throw { ok: false, code: "git_tag_not_found", message: "no such tag" };
            }
            state.tags.tags.splice(index, 1);
            return { handled: true, value: { workspace, name } };
          }
          case "git_worktrees":
            return { handled: true, value: structuredClone(state.worktrees) };
          case "git_worktree_add": {
            const branch = String(request.branch ?? "").trim();
            if (branch.length === 0) {
              throw { ok: false, code: "invalid_request", message: "name a branch" };
            }
            if (state.worktrees.worktrees.some((row) => row.branch === branch)) {
              throw request.create_branch === true
                ? { ok: false, code: "git_branch_exists", message: "branch exists" }
                : {
                    ok: false,
                    code: "git_branch_checked_out",
                    message: "branch is already checked out",
                  };
            }
            const name = branch.replace(/[^A-Za-z0-9._-]+/g, "-").replace(/^-+|-+$/g, "");
            const path = `${state.worktrees.root}/${name}`;
            if (state.worktrees.worktrees.some((row) => row.path === path)) {
              throw { ok: false, code: "git_worktree_exists", message: "worktree exists" };
            }
            const row = {
              path,
              head: "d".repeat(40),
              short: "ddddddd",
              branch,
              detached: false,
              bare: false,
              locked: false,
              prunable: false,
              main: false,
              current: false,
            };
            state.worktrees.worktrees.push(row);
            return { handled: true, value: { workspace, worktree: structuredClone(row) } };
          }
          case "git_worktree_remove": {
            const path = String(request.path ?? "");
            const row = state.worktrees.worktrees.find((candidate) => candidate.path === path);
            if (row === undefined) {
              throw { ok: false, code: "git_worktree_not_found", message: "no such worktree" };
            }
            if (row.current || row.main) {
              throw { ok: false, code: "git_worktree_current", message: "the worktree is current" };
            }
            if (row.locked) {
              throw { ok: false, code: "git_worktree_locked", message: "the worktree is locked" };
            }
            if (worktreeRemove === "dirty") {
              throw {
                ok: false,
                code: "git_worktree_dirty",
                message: "the worktree has uncommitted changes",
              };
            }
            state.worktrees.worktrees = state.worktrees.worktrees.filter(
              (candidate) => candidate.path !== path,
            );
            return { handled: true, value: { workspace, path } };
          }
          case "git_worktree_prune": {
            const pruned = state.worktrees.worktrees
              .filter((row) => row.prunable)
              .map(
                (row) =>
                  `Removing worktrees/${row.short}: gitdir file points to non-existent location`,
              );
            state.worktrees.worktrees = state.worktrees.worktrees.filter((row) => !row.prunable);
            return { handled: true, value: { workspace, pruned } };
          }
          case "git_submodules":
            return { handled: true, value: structuredClone(state.submodules) };
          case "git_submodule_init":
            if (!state.submodules.available) {
              throw {
                ok: false,
                code: "git_submodule_unavailable",
                message: "this repository has no .gitmodules",
              };
            }
            return { handled: true, value: startSubmoduleJob("submodule-init") };
          case "git_submodule_update":
            if (!state.submodules.available) {
              throw {
                ok: false,
                code: "git_submodule_unavailable",
                message: "this repository has no .gitmodules",
              };
            }
            return { handled: true, value: startSubmoduleJob("submodule-update") };
          case "git_submodule_sync":
            if (!state.submodules.available) {
              throw {
                ok: false,
                code: "git_submodule_unavailable",
                message: "this repository has no .gitmodules",
              };
            }
            return { handled: true, value: startSubmoduleJob("submodule-sync") };
          // ── merge-conflict editor (gap phase merge-conflict editor, schema revision 33) ──
          case "git_conflicts":
            return { handled: true, value: structuredClone(state.conflicts) };
          case "git_conflict": {
            const fixture = (state.conflictData as Record<string, unknown>)[query.path ?? ""];
            if (fixture === undefined) {
              const row = state.conflicts.files.find((file) => file.path === query.path);
              if (row !== undefined && row.kind !== "text") {
                throw {
                  ok: false,
                  code: "git_conflict_unsupported",
                  message: `a ${row.kind} conflict is not editable here; resolve it in the terminal`,
                  retryable: false,
                };
              }
              throw {
                ok: false,
                code: "git_not_conflicted",
                message: "this path has no unmerged (conflicted) index entries",
                retryable: false,
              };
            }
            return { handled: true, value: structuredClone(fixture) };
          }
          case "git_conflict_resolve": {
            const path = String(request.path ?? "");
            const fixture = (state.conflictData as Record<string, unknown>)[path] as
              { worktree?: { sha256?: string } } | undefined;
            const worktree = fixture?.worktree;
            if (fixture === undefined || worktree === undefined) {
              throw {
                ok: false,
                code: "git_not_conflicted",
                message: "this path has no unmerged (conflicted) index entries",
                retryable: false,
              };
            }
            if (request.confirm !== true) {
              throw {
                ok: false,
                code: "invalid_request",
                message: "writing a conflict resolution requires confirm:true; nothing was written",
              };
            }
            if (
              typeof request.base_sha256 === "string" &&
              worktree.sha256 !== undefined &&
              request.base_sha256 !== worktree.sha256
            ) {
              throw {
                ok: false,
                code: "git_stale",
                message: `${path} changed since the listing; refresh and try again`,
                details: { expected: worktree.sha256, current: request.base_sha256 },
                retryable: true,
              };
            }
            const text = String(request.text ?? "");
            if (/^<{7}(?: |\t|$)/m.test(text)) {
              throw {
                ok: false,
                code: "git_conflict_markers",
                message:
                  "the resolution still contains a conflict start marker; refusing to stage an unresolved file",
                retryable: false,
              };
            }
            state.conflicts.files = state.conflicts.files.filter((row) => row.path !== path);
            delete (state.conflictData as Record<string, unknown>)[path];
            state.resolved.push(path);
            return {
              handled: true,
              value: {
                workspace,
                path,
                digest: "f".repeat(64),
                staged: true,
                remaining: state.conflicts.files.length,
              },
            };
          }
          case "git_conflict_action": {
            const path = String(request.path ?? "");
            const action = String(request.action ?? "");
            const fixture = (state.conflictData as Record<string, unknown>)[path] as
              | {
                  ours?: { oid?: string };
                  theirs?: { oid?: string };
                  code?: string;
                }
              | undefined;
            const row = state.conflicts.files.find((file) => file.path === path);
            if (fixture === undefined || row === undefined) {
              throw {
                ok: false,
                code: "git_not_conflicted",
                message: "this path has no unmerged (conflicted) entries",
                retryable: false,
              };
            }
            if (request.confirm !== true) {
              throw {
                ok: false,
                code: "invalid_request",
                message:
                  "resolving a conflict by choosing a side or deleting the path requires confirm:true; nothing was changed",
              };
            }
            if (action === "keep_ours" && fixture.ours === undefined) {
              throw {
                ok: false,
                code: "git_conflict_unsupported",
                message: "this conflict has no ours stage, so that side cannot be kept",
                retryable: false,
              };
            }
            if (action === "keep_theirs" && fixture.theirs === undefined) {
              throw {
                ok: false,
                code: "git_conflict_unsupported",
                message: "this conflict has no theirs stage, so that side cannot be kept",
                retryable: false,
              };
            }
            if (!["keep_ours", "keep_theirs", "delete"].includes(action)) {
              throw { ok: false, code: "invalid_request", message: "unknown conflict action" };
            }
            state.conflicts.files = state.conflicts.files.filter((file) => file.path !== path);
            delete (state.conflictData as Record<string, unknown>)[path];
            state.resolved.push(path);
            return {
              handled: true,
              value: {
                workspace,
                path,
                action,
                staged: true,
                deleted: action === "delete",
                remaining: state.conflicts.files.length,
              },
            };
          }
          case "git_conflict_abort": {
            const operation = state.conflicts.operation;
            if (operation === undefined) {
              throw {
                ok: false,
                code: "git_no_operation",
                message:
                  "no merge, rebase or cherry-pick is in progress; there is nothing to abort",
              };
            }
            if (request.operation !== operation) {
              throw {
                ok: false,
                code: "git_operation_mismatch",
                message: `a ${operation} is in progress, not a ${String(request.operation)}`,
              };
            }
            delete state.conflicts.operation;
            state.conflicts.files = [];
            state.conflictData = {};
            state.aborted = operation;
            return { handled: true, value: { workspace, operation, aborted: true } };
          }
          case "git_conflict_continue": {
            if (state.conflicts.operation === undefined) {
              throw {
                ok: false,
                code: "git_no_operation",
                message:
                  "no merge, rebase or cherry-pick is in progress; there is nothing to continue",
              };
            }
            if (state.conflicts.files.length > 0) {
              throw {
                ok: false,
                code: "git_conflict_unresolved",
                message: `${state.conflicts.files.length} conflicted file(s) are still unmerged`,
              };
            }
            const operation = state.conflicts.operation;
            delete state.conflicts.operation;
            state.continued = operation;
            return {
              handled: true,
              value: { workspace, operation, remaining: 0 },
            };
          }
          case "git_operation": {
            const kind = String(request.kind ?? "merge");
            if (startMode === "conflict") {
              state.conflicts.operation = kind;
              return { handled: true, value: structuredClone(operationConflicted) };
            }
            const sha = "9".repeat(40);
            state.history.commits.unshift({
              sha,
              short: "9999999",
              parents: [],
              refs: [],
              author: "Codedon Test",
              author_email: "test@example.invalid",
              author_time: "2026-12-02T11:43:00+00:00",
              subject: `${kind} ${String(request.target ?? "")}`.trim(),
              lane: 0,
            });
            return {
              handled: true,
              value: { ...structuredClone(operationCompleted), kind, head: sha },
            };
          }
          case "git_revert": {
            if (revertMode === "conflict") {
              state.conflicts.operation = "revert";
              return { handled: true, value: structuredClone(revertConflicted) };
            }
            const sha = "8".repeat(40);
            state.history.commits.unshift({
              sha,
              short: "8888888",
              parents: [],
              refs: [],
              author: "Codedon Test",
              author_email: "test@example.invalid",
              author_time: "2026-12-02T11:44:00+00:00",
              subject: "Revert the selected commit",
              lane: 0,
            });
            return {
              handled: true,
              value: { ...structuredClone(revertCompleted), head: sha },
            };
          }
          case "git_info": {
            const fixture = (info as Record<string, unknown>)[query.path ?? ""];
            if (fixture === undefined) {
              throw {
                ok: false,
                code: "file_not_found",
                message: "this path has no change on either side",
                retryable: false,
              };
            }
            return { handled: true, value: structuredClone(fixture) };
          }
          case "git_outline": {
            const symbols =
              (outline as Record<string, Array<Record<string, unknown>>>)[query.path ?? ""] ?? [];
            return {
              handled: true,
              value: {
                workspace,
                path: query.path ?? "",
                symbols: structuredClone(symbols),
                source: "tree_sitter",
                truncated: false,
              },
            };
          }
          case "git_history":
            return { handled: true, value: structuredClone(state.history) };
          case "git_compare":
            return {
              handled: true,
              value: {
                workspace: query.workspace,
                from: query.from,
                to: query.to,
                files: [
                  {
                    path: "README.md",
                    status: "modified",
                  },
                ],
                files_truncated: false,
                patch:
                  "diff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1 +1 @@\n+The SCM panel is here.\n",
                truncated: false,
                bytes: 106,
              },
            };
          case "git_commit_detail": {
            const fixture = (commitDetails as Record<string, unknown>)[query.sha ?? ""];
            if (fixture === undefined) {
              throw {
                ok: false,
                code: "git_invalid_revision",
                message: "this revision is not a valid commit selector",
                retryable: false,
              };
            }
            return { handled: true, value: structuredClone(fixture) };
          }
          case "git_show": {
            const fixture = (shows as Record<string, unknown>)[
              `${query.sha ?? ""}:${query.path ?? ""}`
            ];
            if (fixture === undefined) {
              throw {
                ok: false,
                code: "file_not_found",
                message: "this path does not exist at that commit",
                retryable: false,
              };
            }
            return { handled: true, value: structuredClone(fixture) };
          }
          case "git_blame": {
            const fixture = (blame as Record<string, unknown>)[query.path ?? ""];
            if (fixture === undefined) {
              throw {
                ok: false,
                code: "file_not_found",
                message: "this path has no blame",
                retryable: false,
              };
            }
            return { handled: true, value: structuredClone(fixture) };
          }
          case "git_remotes":
            return { handled: true, value: structuredClone(remotes) };
          // The remote verbs answer a 202 + JobView; the panel then polls the job routes.
          case "git_fetch":
            return { handled: true, value: startJob("fetch") };
          case "git_pull":
            return { handled: true, value: startJob("pull") };
          case "git_push":
            return { handled: true, value: startJob("push") };
          case "job_get": {
            const record = jobs[String(args?.id ?? "")];
            if (record === undefined) {
              throw { ok: false, code: "job_not_found", message: "no such job" };
            }
            if (record.phase === "running") {
              record.polls += 1;
              const settle = record.mode === "slow" ? record.polls > 1 : record.polls > 0;
              if (settle) {
                record.phase = settledPhase(record.mode);
              }
            }
            return { handled: true, value: jobView(record) };
          }
          case "job_log_chunk": {
            const record = jobs[String(args?.id ?? "")];
            if (record === undefined) {
              throw { ok: false, code: "job_not_found", message: "no such job" };
            }
            const full = ["queued", "running"].includes(record.phase) ? "" : jobLog(record);
            const offset = Number((args?.query as { offset?: number } | undefined)?.offset ?? 0);
            const data = full.slice(Math.max(0, Math.min(offset, full.length)));
            return {
              handled: true,
              value: {
                data,
                next_offset: full.length,
                eof: true,
                truncated: false,
                bytes: data.length,
                lines: data.length === 0 ? 0 : data.split("\n").length,
              },
            };
          }
          case "job_cancel": {
            const record = jobs[String(args?.id ?? "")];
            if (record === undefined) {
              throw { ok: false, code: "job_not_found", message: "no such job" };
            }
            record.cancel_requested = true;
            record.phase = "cancelled";
            return {
              handled: true,
              value: { job: record.id, phase: "cancelled", cancel_requested: true },
            };
          }
          case "job_retry": {
            const previous = jobs[String(args?.id ?? "")];
            if (previous === undefined) {
              throw { ok: false, code: "job_not_found", message: "no such job" };
            }
            const accepted = startJob(previous.verb);
            const job = accepted.job as { id: string };
            // A retried job succeeds: the point is that the panel follows the new row.
            jobs[job.id]!.mode = "ok";
            return {
              handled: true,
              value: { job: job.id, retried_from: previous.id },
            };
          }
          case "git_remote_job": {
            const record = jobs[String(String(args?.id ?? ""))];
            if (record === undefined) {
              throw { ok: false, code: "job_not_found", message: "no such job" };
            }
            const settled = !["queued", "running"].includes(record.phase);
            const result: Record<string, unknown> = {
              workspace,
              operation: record.verb,
              remote: "origin",
              ...(record.verb === "fetch" ? {} : { branch: "main" }),
              job: jobView(record),
              settled,
            };
            if (settled && record.phase === "succeeded") {
              result.outcome = jobOutcome(record);
            }
            if (settled && record.phase === "failed") {
              result.refusal = {
                code: "git_auth_failed",
                message: "fatal: Authentication failed for 'https://example.test/org/repo.git/'",
                exit_code: 128,
                stderr: "fatal: Authentication failed",
              };
            }
            return { handled: true, value: result };
          }
          case "git_branch_create": {
            const name = String(request.name ?? "");
            state.branches.locals.push({
              name,
              upstream: undefined,
              ahead: 0,
              behind: 0,
              current: false,
            } as never);
            return {
              handled: true,
              value: { workspace, branch: name, current: state.branches.current },
            };
          }
          case "git_branch_rename": {
            const from = String(request.from ?? "");
            const to = String(request.to ?? "");
            const row = state.branches.locals.find((branch) => branch.name === from);
            if (row === undefined) {
              throw { ok: false, code: "git_branch_not_found", message: "no such branch" };
            }
            row.name = to;
            if (state.branches.current === from) {
              state.branches.current = to;
            }
            return {
              handled: true,
              value: { workspace, from, to, current: state.branches.current },
            };
          }
          case "git_branch_delete": {
            const name = String(request.name ?? "");
            const remoteTracking = request.remote_tracking === true;
            if (remoteTracking) {
              state.branches.remotes = state.branches.remotes.filter((row) => row.name !== name);
            } else {
              const row = state.branches.locals.find((branch) => branch.name === name);
              if (row === undefined) {
                throw { ok: false, code: "git_branch_not_found", message: "no such branch" };
              }
              if (row.current) {
                throw {
                  ok: false,
                  code: "git_branch_checked_out",
                  message: "the checked-out branch is protected",
                };
              }
              state.branches.locals = state.branches.locals.filter(
                (branch) => branch.name !== name,
              );
            }
            return { handled: true, value: { workspace, name, remote_tracking: remoteTracking } };
          }
          case "git_branch_upstream": {
            const branch = String(request.branch ?? state.branches.current ?? "");
            const upstream = request.upstream;
            const row = state.branches.locals.find((candidate) => candidate.name === branch);
            if (row === undefined) {
              throw { ok: false, code: "git_branch_not_found", message: "no such branch" };
            }
            if (typeof upstream === "string") {
              row.upstream = upstream;
            } else {
              delete row.upstream;
            }
            return {
              handled: true,
              value: {
                workspace,
                branch,
                upstream: typeof upstream === "string" ? upstream : undefined,
                current: state.branches.current,
              },
            };
          }
          case "lsp_request": {
            const request = (args?.request ?? {}) as { method?: string; path?: string };
            if (request.method === "documentSymbol") {
              if (request.path === "src/lib.rs") {
                return {
                  handled: true,
                  value: { result: structuredClone(lspSymbols), cancelled: false, duration_ms: 2 },
                };
              }
              throw {
                ok: false,
                code: "lsp_capability_missing",
                message: "this language has no documentSymbol provider",
                retryable: false,
              };
            }
            return {
              handled: true,
              value: { result: [], cancelled: false, duration_ms: 1 },
            };
          }
          case "git_line_decision": {
            const selection = request.selection ?? [];
            const lines = selection.reduce((sum, entry) => sum + entry.lines.length, 0);
            return {
              handled: true,
              value: {
                workspace,
                path: request.path ?? "",
                decision: request.decision ?? "stage",
                applied: true,
                target: request.decision === "discard" ? "worktree" : "index",
                staged: request.staged ?? false,
                lines,
              },
            };
          }
          default:
            return { handled: command.startsWith("git_") };
        }
      };

      const bridge = (
        window as unknown as {
          __CODEDON_E2E__?: { invoke: (...args: unknown[]) => Promise<unknown> };
        }
      ).__CODEDON_E2E__;
      if (bridge === undefined) {
        return;
      }
      const originalInvoke = bridge.invoke.bind(bridge);
      bridge.invoke = async (command: unknown, args?: unknown): Promise<unknown> => {
        if (
          typeof command === "string" &&
          (command.startsWith("git_") ||
            command.startsWith("job_") ||
            command.startsWith("verification_") ||
            command === "lsp_request")
        ) {
          // Mirror the shared bridge's call log (git commands bypass its `invoke`, so the specs
          // would otherwise see no record of them).
          const calls = (
            window as unknown as {
              __CODEDON_E2E_CALLS__?: Array<{ command: string; at: number; args?: unknown }>;
            }
          ).__CODEDON_E2E_CALLS__;
          calls?.push({ command, at: performance.now(), args });
          const result = scmInvoke(
            command,
            (typeof args === "object" && args !== null && !Array.isArray(args)
              ? args
              : undefined) as Record<string, unknown> | undefined,
          );
          if (result.handled) {
            return result.value;
          }
        }
        return originalInvoke(command, args);
      };
    },
    {
      status: SCM_STATUS,
      hunks: SCM_HUNKS,
      branches: SCM_BRANCHES,
      log: SCM_LOG,
      workspace: SCM_WORKSPACE,
      info: SCM_INFO,
      outline: SCM_OUTLINE,
      lspSymbols: SCM_LSP_SYMBOLS,
      history: SCM_HISTORY,
      commitDetails: SCM_COMMIT_DETAILS,
      shows: SCM_SHOWS,
      blame: SCM_BLAME,
      remotes: overrides?.remotes ?? SCM_REMOTES,
      remoteResults: SCM_REMOTE_RESULTS,
      jobMode: overrides?.jobMode ?? "ok",
      tags: SCM_TAGS,
      worktrees: SCM_WORKTREES,
      submodules:
        overrides?.submodules === "unavailable" ? SCM_SUBMODULES_UNAVAILABLE : SCM_SUBMODULES,
      worktreeRemove: overrides?.worktreeRemove ?? "ok",
      conflicts: overrides?.conflicts ?? SCM_CONFLICTS,
      conflictData: overrides?.conflictData ?? SCM_CONFLICT_DATA,
      startMode: overrides?.startMode ?? "complete",
      revertMode: overrides?.revertMode ?? "complete",
      operationCompleted: SCM_OPERATION_COMPLETED,
      operationConflicted: SCM_OPERATION_CONFLICTED,
      revertCompleted: SCM_REVERT_COMPLETED,
      revertConflicted: SCM_REVERT_CONFLICTED,
    },
  );
}
