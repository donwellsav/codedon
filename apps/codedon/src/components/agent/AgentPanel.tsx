/**
 * The agent panel: session rail, transcript, permission cards, queue strip, receipts and MCP status.
 *
 * The panel is a **projection of engine rows** (research §9.2). It polls the cursor route every
 * 1.2 s (the research's interval; the SSE `agent.event` wake-up is a later optimisation), keeps only
 * the applied-seq cursor and open/collapsed UI state, and mutates exclusively through the command
 * layer — a queue edit is a `PATCH`, never a local splice.
 *
 * Accessibility: the transcript is a labelled `log` region; permission cards are a modal `Dialog`
 * with a labelled title and focus trapped by React Aria (so a card and a focused composer cannot
 * coexist); the A/Shift+A/D/Esc matrix is handled on a capture-phase listener because the modal's
 * overlay stops the bubbled keydown. The tier badge's limitation sentences are visible text, not a
 * tooltip.
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { JSX } from "react";
import {
  Dialog,
  Heading,
  Input,
  Modal,
  ModalOverlay,
  Tab,
  TabList,
  TabPanel,
  Tabs,
} from "react-aria-components";

import { commandClient } from "../../lib/api/commands";
import type { AgentIsolation } from "../../lib/agent/wire";
import { quickAskChipLabel, takeQuickAsk, type QuickAskDraft } from "../../lib/agent/quickAsk";
import type { CommandClient } from "../../lib/api/commands";
import {
  actionEvidenceRows,
  actionEvidenceSummary,
  applyEvents,
  emptyProjection,
  mcpCard,
  newSessionModel,
  permissionCard,
  policyBanner,
  probeRows,
  queueStrip,
  sessionRail,
  tierRows,
  composerModel,
} from "../../lib/agent/panelModel";
import type { TranscriptProjection } from "../../lib/agent/panelModel";
import {
  MATRIX_ROWS,
  POLICY_LABELS,
  ROUTE_LABELS,
  policyRoute,
  previewPending,
} from "../../lib/agent/policyPreview";
import type { PolicyRoute } from "../../lib/agent/policyPreview";
import type {
  AgentEventsResponse,
  AgentHarnessView,
  AgentLimitsResponse,
  AgentPermissionDecision,
  AgentPermissionsResponse,
  AgentPolicy,
  AgentProbeResponse,
  AgentQueueView,
  AgentSessionView,
  AgentTierView,
  AgentAdaptersResponse,
  AgentConfigResponse,
  AgentHistoryResponse,
  AgentInstallResponse,
  AgentMcpResponse,
  AgentPresetsResponse,
  AgentReceiptDraftResponse,
  AgentReviewResponse,
  AgentSessionHistoryResponse,
  AgentCheckpointPreviewResponse,
  AgentPolicyReplayResponse,
  AgentTurnEvidenceResponse,
  McpStatusResponse,
  McpVerifyResponse,
} from "../../lib/agent/wire";
import {
  AGENT_TABS,
  adapterRows,
  attributionLabel,
  configResultModel,
  configTrustModel,
  decisionLabel,
  decisionVerb,
  historyRows,
  installJobModel,
  jobProgressLine,
  mcpWiringModel,
  presetDetectionLine,
  presetRows,
  receiptDraftModel,
  reviewHeadline,
} from "../../lib/agent/workflow";
import type { ReviewDecision } from "../../lib/agent/workflow";
import type { GitHunksResponse } from "../../lib/api/generated/GitHunksResponse";
import type { GitHunkDecisionRequest } from "../../lib/api/generated/GitHunkDecisionRequest";
import type { JobView } from "../../lib/api/generated/JobView";
import type {
  ReceiptExportResponse,
  ReceiptListResponse,
  ReceiptVerifyResponse,
} from "../../lib/receipts/types";
import { coverageShort as receiptCoverageShort } from "../../lib/receipts/view";
import { AgentPlanPanel } from "./AgentPlanPanel";
import { AgentContextPanel } from "./AgentContextPanel";
import {
  MCP_PROJECT_PATH,
  RULES_PATH,
  SKILLS_DIR,
  expandSkill,
  parseMcpServers,
  parseSkill,
  slashCommand,
  withRules,
  type McpServerSummary,
  type RulesFile,
  type SkillFile,
} from "../../lib/agent/contextFiles";

/** The poll interval the research specifies for the cursor route. */
export const POLL_MS = 1200;

export interface AgentContext {
  activePath?: string;
  activeTitle?: string;
  workspaceName?: string;
}

export interface AgentPanelProps {
  /** The command layer, injected by tests; the product uses the Tauri transport. */
  client?: CommandClient;
  /** Optional editor/workspace context for the composer chips (absent in component tests). */
  context?: AgentContext;
}

export function AgentPanel({ client = commandClient, context }: AgentPanelProps): JSX.Element {
  const [sessions, setSessions] = useState<AgentSessionView[]>([]);
  const [harnesses, setHarnesses] = useState<AgentHarnessView[]>([]);
  const [tiers, setTiers] = useState<AgentTierView[]>([]);
  const [probe, setProbe] = useState<AgentProbeResponse | null>(null);
  const [limits, setLimits] = useState<AgentLimitsResponse | null>(null);
  const [activeId, setActiveId] = useState<string | undefined>(undefined);
  const [projection, setProjection] = useState<TranscriptProjection>(emptyProjection);
  const [queue, setQueue] = useState<AgentQueueView | null>(null);
  const [permissions, setPermissions] = useState<AgentPermissionsResponse["permissions"]>([]);
  const [receipts, setReceipts] = useState<ReceiptListResponse | null>(null);
  const [mcpStatus, setMcpStatus] = useState<McpStatusResponse | null>(null);
  const [mcpVerified, setMcpVerified] = useState<McpVerifyResponse | null>(null);
  const [receiptVerified, setReceiptVerified] = useState<ReceiptVerifyResponse | null>(null);
  const [receiptExport, setReceiptExport] = useState<ReceiptExportResponse | null>(null);
  const [text, setText] = useState("");
  const [quickAsk, setQuickAsk] = useState<QuickAskDraft | null>(null);
  const [surface, setSurface] = useState("chat");
  const [editing, setEditing] = useState<{ item: string; text: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [startHarness, setStartHarness] = useState("claude-code");
  const [startModel, setStartModel] = useState("");
  const [startEffort, setStartEffort] = useState("");
  const [startIsolation, setStartIsolation] = useState<AgentIsolation>("staged");
  const [rules, setRules] = useState<RulesFile>({
    path: RULES_PATH,
    content: "",
    exists: false,
  });
  const [rulesEnabled, setRulesEnabled] = useState(true);
  const [skills, setSkills] = useState<SkillFile[]>([]);
  const [mcpServers, setMcpServers] = useState<McpServerSummary[]>([]);
  const [startPolicy, setStartPolicy] = useState<AgentPolicy>("workspace-write");
  const [startStaged, setStartStaged] = useState(true);
  const [proposedPolicy, setProposedPolicy] = useState<AgentPolicy>("workspace-write");
  const [turnEvidence, setTurnEvidence] = useState<AgentTurnEvidenceResponse | null>(null);
  const [policyReplay, setPolicyReplay] = useState<AgentPolicyReplayResponse | null>(null);
  const [checkpointPreview, setCheckpointPreview] = useState<{
    turn: string;
    preview: AgentCheckpointPreviewResponse;
    result: string | null;
    removeCreated: boolean;
  } | null>(null);
  const composerRef = useRef<HTMLTextAreaElement | null>(null);

  // An inline selection action hands its formatted draft to this composer. The panel mounts when
  // the activity switches, so this is the one consumer of the queue.
  useEffect(() => {
    const draft = takeQuickAsk();
    if (draft === null) {
      return;
    }
    setText(draft.prompt);
    setQuickAsk(draft);
    window.setTimeout(() => composerRef.current?.focus(), 0);
  }, []);
  // ── phase B8.8: the terminal-agent workflow tabs (Chat / Review / Changes) ────────────────
  const [presets, setPresets] = useState<AgentPresetsResponse | null>(null);
  const [wiring, setWiring] = useState<AgentMcpResponse | null>(null);
  const [trustPreset, setTrustPreset] = useState<string | null>(null);
  const [configResult, setConfigResult] = useState<AgentConfigResponse | null>(null);
  const [review, setReview] = useState<AgentReviewResponse | null>(null);
  const [hunks, setHunks] = useState<GitHunksResponse | null>(null);
  const [decisionNote, setDecisionNote] = useState<string | null>(null);
  const [history, setHistory] = useState<AgentHistoryResponse | null>(null);
  const [historyDetail, setHistoryDetail] = useState<AgentSessionHistoryResponse | null>(null);
  const [resumeNote, setResumeNote] = useState<string | null>(null);
  const [adapters, setAdapters] = useState<AgentAdaptersResponse | null>(null);
  const [installJob, setInstallJob] = useState<AgentInstallResponse | null>(null);
  const [installJobState, setInstallJobState] = useState<{ row: JobView; log: string } | null>(
    null,
  );
  const [presetsRefreshing, setPresetsRefreshing] = useState(false);
  const [draft, setDraft] = useState<AgentReceiptDraftResponse | null>(null);

  const activeTab =
    context?.activePath === undefined
      ? null
      : { path: context.activePath, title: context.activeTitle ?? context.activePath };
  const activeRootName = context?.workspaceName ?? null;
  const appendContext = (token: string): void => {
    setText((previous) => `${previous}${previous.trim().length === 0 ? "" : " "}${token} `);
    composerRef.current?.focus();
  };
  const evidence = useMemo(() => actionEvidenceRows(projection.rows), [projection.rows]);
  const evidenceSummary = useMemo(() => actionEvidenceSummary(evidence), [evidence]);
  const active = useMemo(
    () => sessions.find((session) => session.id === activeId) ?? null,
    [sessions, activeId],
  );
  useEffect(() => {
    // A dialog/preview belongs to one session; never carry it across a session switch.
    setPolicyReplay(null);
    setCheckpointPreview(null);
  }, [activeId]);
  useEffect(() => {
    // A replay is tied to the proposed policy that produced it.
    setPolicyReplay(null);
  }, [proposedPolicy]);
  useEffect(() => {
    let cancelled = false;
    if (activeId === undefined) {
      setTurnEvidence(null);
      return;
    }
    void client
      .agentTurnEvidence(activeId)
      .then((response) => {
        if (!cancelled) {
          setTurnEvidence(response);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setTurnEvidence(null);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [client, activeId]);
  const turnCost =
    turnEvidence?.evidence === undefined
      ? undefined
      : projection.turnCosts[turnEvidence.evidence.turn_id];
  const turnDurationMs =
    turnEvidence?.evidence === undefined
      ? null
      : Date.parse(turnEvidence.evidence.ended_at) - Date.parse(turnEvidence.evidence.started_at);
  const policyPreview = useMemo(
    () => previewPending(permissions, active?.policy ?? null, proposedPolicy),
    [permissions, active?.policy, proposedPolicy],
  );
  const rail = useMemo(() => sessionRail(sessions, activeId), [sessions, activeId]);
  const strip = useMemo(() => (queue === null ? null : queueStrip(queue)), [queue]);
  const newSession = useMemo(() => newSessionModel(harnesses), [harnesses]);
  const selectedHarness = useMemo(
    () => newSession.harnesses.find((harness) => harness.id === startHarness) ?? null,
    [newSession, startHarness],
  );
  const mcp = useMemo(() => mcpCard(mcpStatus), [mcpStatus]);
  const composer = useMemo(() => composerModel(text, active, limits), [text, active, limits]);
  const firstCard = permissions[0];
  const workspaceId = active?.workspace ?? sessions[0]?.workspace;

  const reloadContext = useCallback(async (): Promise<void> => {
    if (workspaceId === undefined) {
      setRules({ path: RULES_PATH, content: "", exists: false });
      setSkills([]);
      setMcpServers([]);
      return;
    }
    try {
      const response = await client.filesRead({
        workspace: workspaceId,
        path: RULES_PATH,
        max_bytes: 16_000,
      });
      setRules({
        path: RULES_PATH,
        content: response.content,
        ...(response.entry.meta.digest === undefined ? {} : { digest: response.entry.meta.digest }),
        exists: true,
      });
    } catch {
      setRules({ path: RULES_PATH, content: "", exists: false });
    }
    try {
      const listing = await client.filesList({ workspace: workspaceId, path: SKILLS_DIR });
      const files = listing.entries
        .filter((entry) => entry.kind === "file" && entry.path.toLowerCase().endsWith(".md"))
        .slice(0, 50);
      const loaded = await Promise.all(
        files.map(async (entry) => {
          try {
            const response = await client.filesRead({
              workspace: workspaceId,
              path: entry.path,
              max_bytes: 20_000,
            });
            return parseSkill(entry.path, response.content);
          } catch {
            return null;
          }
        }),
      );
      setSkills(loaded.filter((skill): skill is SkillFile => skill !== null));
    } catch {
      setSkills([]);
    }
    try {
      const response = await client.filesRead({ workspace: workspaceId, path: MCP_PROJECT_PATH });
      setMcpServers(parseMcpServers(response.content));
    } catch {
      setMcpServers([]);
    }
  }, [client, workspaceId]);

  useEffect(() => {
    void reloadContext();
  }, [reloadContext]);
  const presetModel = useMemo(() => (presets === null ? [] : presetRows(presets)), [presets]);
  const wiringModel = useMemo(() => (wiring === null ? null : mcpWiringModel(wiring)), [wiring]);
  const historyModel = useMemo(() => (history === null ? [] : historyRows(history)), [history]);
  const adapterModel = useMemo(() => (adapters === null ? [] : adapterRows(adapters)), [adapters]);
  const trustRow =
    trustPreset === null || wiringModel === null
      ? null
      : (wiringModel.rows.find((row) => row.preset === trustPreset) ?? null);
  const trust = trustRow === null ? null : configTrustModel(trustRow);

  // A harness change selects its declared defaults, so the form never sends a value the harness
  // does not accept. The engine still validates every selection.
  useEffect(() => {
    if (selectedHarness === null) {
      return;
    }
    setStartModel(selectedHarness.defaultModel);
    setStartEffort(selectedHarness.defaultReasoningEffort);
  }, [selectedHarness]);

  const report = useCallback((failure: unknown) => {
    setError(
      typeof failure === "object" && failure !== null && "message" in failure
        ? String((failure as { message: unknown }).message)
        : String(failure),
    );
  }, []);

  const loadSessions = useCallback(async () => {
    const response = await client.agentSessions();
    setSessions(response.sessions);
    // A closed session disappears from the picker but its rows stay readable until forgotten.
    if (activeId !== undefined && !response.sessions.some((row) => row.id === activeId)) {
      setActiveId(response.sessions[0]?.id);
    }
  }, [client, activeId]);

  const loadSession = useCallback(
    async (sessionId: string, since: number) => {
      const [page, queueResponse, permissionResponse] = await Promise.all([
        client.agentEvents(sessionId, since) as Promise<AgentEventsResponse>,
        client.agentQueue(sessionId),
        client.agentPermissions(sessionId),
      ]);
      setProjection((previous) =>
        since === 0 ? applyEvents(emptyProjection(), page) : applyEvents(previous, page),
      );
      setQueue(queueResponse.queue);
      setPermissions(permissionResponse.permissions);
    },
    [client],
  );

  // One mount: the rail, the registry/probe/limits facts, receipts and the MCP card.
  useEffect(() => {
    let cancelled = false;
    void (async () => {
      try {
        const [sessionList, harnessList, probeResponse, tierResponse, limitResponse] =
          await Promise.all([
            client.agentSessions(),
            client.agentHarnesses(),
            client.agentProbe(),
            client.agentTiers(),
            client.agentLimits(),
          ]);
        if (cancelled) {
          return;
        }
        setSessions(sessionList.sessions);
        setHarnesses(harnessList.harnesses);
        setProbe(probeResponse);
        setTiers(tierResponse.tiers);
        setLimits(limitResponse);
        setActiveId(sessionList.sessions[0]?.id);
        const [receiptList, status] = await Promise.all([client.receiptList(), client.mcpStatus()]);
        if (!cancelled) {
          setReceipts(receiptList);
          setMcpStatus(status);
        }
      } catch (failure) {
        report(failure);
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [client, report]);

  // Poll: the rail, and the selected session's cursor + queue + pending cards.
  useEffect(() => {
    const timer = setInterval(() => {
      void (async () => {
        try {
          await loadSessions();
          if (activeId !== undefined) {
            await loadSession(activeId, projection.appliedSeq);
          }
        } catch (failure) {
          report(failure);
        }
      })();
    }, POLL_MS);
    return () => {
      clearInterval(timer);
    };
  }, [activeId, loadSession, loadSessions, projection.appliedSeq, report]);

  // A selection change reads that session from the first available seq.
  useEffect(() => {
    if (activeId === undefined) {
      return;
    }
    setProjection(emptyProjection());
    setQueue(null);
    setPermissions([]);
    void loadSession(activeId, 0).catch(report);
  }, [activeId, loadSession, report]);

  const run = useCallback(
    (action: () => Promise<unknown>) => {
      setError(null);
      void action().catch(report);
    },
    [report],
  );

  // Phase B8.8/B8.2 follow-up: the workflow half loads once (and again on Refresh/workspace change).
  // Each read is independent: a non-git workspace must not blank the preset/MCP cards. The preset
  // read carries the workspace so the engine can project the exact launch argv (the documented MCP
  // injection when the project file is wired).
  const loadPresets = useCallback(
    async (refresh: boolean) => {
      const response = await client.agentPresets({
        ...(workspaceId === undefined ? {} : { workspace: workspaceId }),
        ...(refresh ? { refresh: true } : {}),
      });
      setPresets(response);
    },
    [client, workspaceId],
  );

  const loadWorkflow = useCallback(async () => {
    const [presetResult, wiringResult, adapterResult, historyResult] = await Promise.allSettled([
      loadPresets(false),
      client.agentMcpWiring(),
      client.agentAdapters({ ...(workspaceId === undefined ? {} : { workspace: workspaceId }) }),
      client.agentHistory({
        ...(workspaceId === undefined ? {} : { workspace: workspaceId }),
        limit: 50,
      }),
    ]);
    if (presetResult.status === "rejected") report(presetResult.reason);
    if (wiringResult.status === "fulfilled") setWiring(wiringResult.value);
    if (adapterResult.status === "fulfilled") setAdapters(adapterResult.value);
    if (historyResult.status === "fulfilled") setHistory(historyResult.value);
    if (workspaceId !== undefined) {
      const reviewResult = await Promise.allSettled([
        client.agentReview({ workspace: workspaceId }),
        client.agentReviewHunks({ workspace: workspaceId }),
      ]);
      if (reviewResult[0].status === "fulfilled") setReview(reviewResult[0].value);
      if (reviewResult[1].status === "fulfilled") setHunks(reviewResult[1].value);
    }
  }, [client, loadPresets, report, workspaceId]);

  const refreshPresets = useCallback(() => {
    setPresetsRefreshing(true);
    void loadPresets(true)
      .catch(report)
      .finally(() => setPresetsRefreshing(false));
  }, [loadPresets, report]);

  useEffect(() => {
    void loadWorkflow().catch(report);
  }, [loadWorkflow, report]);

  const wireConfig = useCallback(
    (preset: string) => {
      if (workspaceId === undefined) {
        setError("Register and select a workspace before wiring an MCP server.");
        return;
      }
      run(async () => {
        const response = await client.agentConfigWrite({
          preset,
          workspace: workspaceId,
          scope: "project",
          confirm: "write",
          overwrite: true,
        });
        setConfigResult(response);
        setTrustPreset(null);
        setWiring(await client.agentMcpWiring());
      });
    },
    [client, run, workspaceId],
  );

  const decide = useCallback(
    (path: string, hunkId: string, baseSha: string | undefined, decision: ReviewDecision) => {
      if (workspaceId === undefined) {
        return;
      }
      run(async () => {
        const request: GitHunkDecisionRequest = {
          workspace: workspaceId,
          path,
          hunk_id: hunkId,
          decision,
          ...(baseSha === undefined ? {} : { base_sha256: baseSha }),
        } as GitHunkDecisionRequest;
        const response = await client.agentReviewHunkDecision(request);
        setDecisionNote(
          `${decisionVerb(decision)} ${response.path} hunk ${response.hunk_id.slice(0, 8)}`,
        );
        setReview(await client.agentReview({ workspace: workspaceId }));
        setHunks(await client.agentReviewHunks({ workspace: workspaceId }));
      });
    },
    [client, run, workspaceId],
  );

  const resumeSession = useCallback(
    (session: string, mode: "load" | "replay") => {
      run(async () => {
        try {
          const response = await client.agentSessionResume(session, { mode });
          setSessions((previous) => [response.session, ...previous]);
          setActiveId(response.session.id);
          setResumeNote(
            mode === "replay"
              ? "replay started a fresh agent process and re-sent the recorded prompts"
              : "resumed with session/load",
          );
          setHistory(
            await client.agentHistory({
              ...(workspaceId === undefined ? {} : { workspace: workspaceId }),
              limit: 50,
            }),
          );
        } catch (failure) {
          setResumeNote(
            failure instanceof Error
              ? failure.message
              : "the engine refused the resume; the row stays a history row",
          );
        }
      });
    },
    [client, run, workspaceId],
  );

  const openHistory = useCallback(
    (session: string) => {
      run(async () => {
        setHistoryDetail(await client.agentSessionHistory(session));
      });
    },
    [client, run],
  );

  const installAdapter = useCallback(
    (adapter: string) => {
      if (workspaceId === undefined) {
        setError("Register and select a workspace before installing an adapter.");
        return;
      }
      run(async () => {
        const response = await client.agentAdapterInstall({ adapter, workspace: workspaceId });
        setInstallJob(response);
        setInstallJobState(null);
        // The route answers a queued job; the adapter status is re-read when it settles, not now.
      });
    },
    [client, run, workspaceId],
  );

  // Poll the durable install job while it is live: its phase, bounded log and exit code are the
  // progress facts (there is no synchronous npm run any more). A settled job refreshes the adapter
  // rows so an installed binary appears without a restart.
  const installJobId = installJob?.job.id ?? null;
  useEffect(() => {
    if (installJobId === null) return;
    let cancelled = false;
    const tick = async (): Promise<void> => {
      try {
        const [row, log] = await Promise.all([
          client.jobGet(installJobId),
          client.jobLog(installJobId, { lines: 40 }),
        ]);
        if (cancelled) return;
        setInstallJobState({ row, log: log.data });
        if (row.phase !== "queued" && row.phase !== "running") {
          setAdapters(
            await client.agentAdapters({
              ...(workspaceId === undefined ? {} : { workspace: workspaceId }),
            }),
          );
        }
      } catch (failure) {
        if (!cancelled) report(failure);
      }
    };
    void tick();
    const timer = window.setInterval(() => void tick(), 1000);
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [client, installJobId, report, workspaceId]);

  const cancelInstall = useCallback(() => {
    if (installJob === null) return;
    run(async () => {
      await client.jobCancel(installJob.job.id);
      setInstallJobState((current) =>
        current === null
          ? current
          : { ...current, row: { ...current.row, cancel_requested: true } },
      );
    });
  }, [client, installJob, run]);

  const retryInstall = useCallback(() => {
    if (installJob === null) return;
    run(async () => {
      const retried = await client.jobRetry(installJob.job.id);
      const row = await client.jobGet(retried.job);
      setInstallJob({ ...installJob, job: row });
      setInstallJobState(null);
    });
  }, [client, installJob, run]);

  const draftFromSession = useCallback(
    (session: AgentSessionView) => {
      if (session.workspace === undefined) {
        return;
      }
      run(async () => {
        setDraft(
          await client.agentReceiptDraft({
            workspace: session.workspace as string,
            command: `${session.harness} (${session.adapter})`,
            cwd: session.cwd,
            exit_code: session.exit_code ?? 0,
            output: "",
            started_at: session.created_at,
            ended_at: session.updated_at,
          }),
        );
      });
    },
    [client, run],
  );

  const answer = useCallback(
    (decision: AgentPermissionDecision) => {
      if (activeId === undefined || firstCard === undefined) {
        return;
      }
      run(async () => {
        await client.agentAnswerPermission(activeId, firstCard.request_id, decision);
        setPermissions((previous) =>
          previous.filter((card) => card.request_id !== firstCard.request_id),
        );
      });
    },
    [activeId, client, firstCard, run],
  );

  // The permission keyboard matrix: only while the composer does not hold focus.
  useEffect(() => {
    if (firstCard === undefined) {
      return;
    }
    const onKeyDown = (event: KeyboardEvent): void => {
      const target = event.target as HTMLElement | null;
      if (target !== null && /^(INPUT|TEXTAREA|SELECT)$/.test(target.tagName)) {
        return;
      }
      const key = event.key.toLowerCase();
      if (key === "a" && !event.shiftKey) {
        event.preventDefault();
        answer("allow_once");
      } else if (
        key === "a" &&
        event.shiftKey &&
        permissionCard(firstCard, active?.policy ?? "workspace-write").allowAlways
      ) {
        event.preventDefault();
        answer("allow_always");
      } else if (key === "d" || key === "escape") {
        event.preventDefault();
        answer("deny");
      }
    };
    // Capture phase: React Aria's modal overlay stops the bubbling keydown, but a capture-phase
    // listener on the window still sees it, which is what makes Esc/A/D work while focus is trapped.
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [active?.policy, answer, firstCard]);

  const sendPrompt = (): void => {
    if (activeId === undefined || text.trim().length === 0) {
      return;
    }
    const command = slashCommand(text, skills);
    const expanded = command === null ? text : expandSkill(command.skill, command.request);
    const outgoing = rulesEnabled ? withRules(rules.content, expanded) : expanded;
    run(async () => {
      await client.agentPrompt(activeId, { text: outgoing, queue: composer.willQueue });
      setText("");
      setQuickAsk(null);
    });
  };

  const move = (item: string, direction: -1 | 1): void => {
    if (activeId === undefined || queue === null) {
      return;
    }
    const ids = queue.items
      .filter((row) => row.state === "queued")
      .sort((left, right) => left.position - right.position)
      .map((row) => row.id);
    const at = ids.indexOf(item);
    const to = at + direction;
    if (at === -1 || to < 0 || to >= ids.length) {
      return;
    }
    [ids[at], ids[to]] = [ids[to] as string, ids[at] as string];
    run(async () => {
      const response = await client.agentQueueReorder(activeId, ids);
      setQueue(response.queue);
    });
  };

  const saveEdit = (): void => {
    if (activeId === undefined || editing === null) {
      return;
    }
    run(async () => {
      const response = await client.agentQueueEdit(activeId, editing.item, editing.text);
      setQueue(response.queue);
      setEditing(null);
    });
  };

  return (
    <section className="cd-agent" aria-label="Agents">
      <header className="cd-agent-header">
        <div>
          <h1 className="cd-agent-title">Agents</h1>
          <p className="cd-muted cd-agent-subtitle">
            ACP sessions run as local processes. Nothing here claims a model turn; the transcript is
            what the adapter reported.
          </p>
        </div>
        <button
          type="button"
          className="cd-button"
          onClick={() =>
            run(async () => {
              const response = await client.agentSessions();
              setSessions(response.sessions);
            })
          }
        >
          Refresh
        </button>
      </header>

      <p className="cd-agent-banner" role="note">
        {policyBanner(probe)}
      </p>
      {error === null ? null : (
        <p className="cd-agent-error" role="alert">
          {error}
        </p>
      )}

      <Tabs
        className="cd-agent-tabs"
        selectedKey={surface}
        onSelectionChange={(key) => setSurface(String(key))}
      >
        <TabList className="cd-agent-tablist" aria-label="Agent surfaces">
          {AGENT_TABS.map((tab) => (
            <Tab key={tab.id} id={tab.id}>
              {tab.label}
            </Tab>
          ))}
        </TabList>

        <TabPanel id="plan" className="cd-agent-tabpanel">
          <AgentPlanPanel session={activeId} />
        </TabPanel>

        <TabPanel id="context" className="cd-agent-tabpanel">
          <AgentContextPanel
            workspaceId={workspaceId}
            rules={rules}
            rulesEnabled={rulesEnabled}
            skills={skills}
            mcpServers={mcpServers}
            onRulesEnabled={setRulesEnabled}
            onReload={() => void reloadContext()}
          />
        </TabPanel>

        <TabPanel id="chat" className="cd-agent-tabpanel">
          <div className="cd-agent-layout">
            <aside className="cd-agent-rail" aria-label="Sessions">
              <form
                className="cd-agent-new"
                onSubmit={(event) => {
                  event.preventDefault();
                  const workspace = sessions[0]?.workspace;
                  if (workspace === undefined) {
                    setError("No workspace is registered; register one before starting an agent.");
                    return;
                  }
                  run(async () => {
                    const response = await client.agentStart({
                      harness: startHarness,
                      workspace,
                      policy: startPolicy,
                      staged: startStaged,
                      isolation: startIsolation,
                      ...(startModel === "" ? {} : { model: startModel }),
                      ...(startEffort === "" ? {} : { reasoning_effort: startEffort }),
                    });
                    setSessions((previous) => [response.session, ...previous]);
                    setActiveId(response.session.id);
                  });
                }}
              >
                <label className="cd-field">
                  <span className="cd-field-label">Harness</span>
                  <select
                    value={startHarness}
                    onChange={(event) => {
                      const nextId = event.target.value;
                      const next = newSession.harnesses.find((harness) => harness.id === nextId);
                      setStartHarness(nextId);
                      setStartModel(next?.defaultModel ?? "");
                      setStartEffort(next?.defaultReasoningEffort ?? "");
                    }}
                  >
                    {newSession.harnesses.map((harness) => (
                      <option key={harness.id} value={harness.id} disabled={harness.disabled}>
                        {harness.label}
                        {harness.disabled ? " (not detected)" : ""}
                      </option>
                    ))}
                  </select>
                </label>
                {selectedHarness === null || selectedHarness.models.length === 0 ? null : (
                  <label className="cd-field">
                    <span className="cd-field-label">Model</span>
                    <select
                      value={startModel}
                      onChange={(event) => setStartModel(event.target.value)}
                    >
                      {selectedHarness.defaultModel === "" ? (
                        <option value="">Choose a model…</option>
                      ) : null}
                      {selectedHarness.models.map((model) => (
                        <option key={model} value={model}>
                          {model}
                        </option>
                      ))}
                    </select>
                  </label>
                )}
                {selectedHarness === null ||
                selectedHarness.reasoningEfforts.length === 0 ? null : (
                  <label className="cd-field">
                    <span className="cd-field-label">Reasoning effort</span>
                    <select
                      value={startEffort}
                      onChange={(event) => setStartEffort(event.target.value)}
                    >
                      {selectedHarness.defaultReasoningEffort === "" ? (
                        <option value="">Choose an effort…</option>
                      ) : null}
                      {selectedHarness.reasoningEfforts.map((effort) => (
                        <option key={effort} value={effort}>
                          {effort}
                        </option>
                      ))}
                    </select>
                  </label>
                )}
                <label className="cd-field">
                  <span className="cd-field-label">Policy</span>
                  <select
                    value={startPolicy}
                    onChange={(event) => {
                      setStartPolicy(event.target.value as AgentPolicy);
                    }}
                  >
                    {newSession.policies.map((policy) => (
                      <option key={policy.id} value={policy.id} title={policy.detail}>
                        {policy.label}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="cd-field">
                  <span className="cd-field-label">Isolation</span>
                  <select
                    value={startIsolation}
                    onChange={(event) => {
                      setStartIsolation(event.target.value as AgentIsolation);
                    }}
                  >
                    <option value="staged">Staged copy</option>
                    <option value="worktree">Git worktree (real branch)</option>
                  </select>
                </label>
                {startIsolation === "worktree" ? (
                  <p className="cd-muted">
                    A worktree checkout runs on codedon/agent/&lt;session&gt;. Apply merges that
                    branch into the current branch; a dirty workspace or a conflict is refused.
                  </p>
                ) : (
                  <label className="cd-checkbox">
                    <input
                      type="checkbox"
                      checked={startStaged}
                      onChange={(event) => {
                        setStartStaged(event.target.checked);
                      }}
                    />
                    <span>Staged copy (recommended for write sessions)</span>
                  </label>
                )}
                <button type="submit" className="cd-button cd-button-primary">
                  Start session
                </button>
                {newSession.harnesses.every((harness) => harness.disabled) ? (
                  <p className="cd-muted">
                    No adapter is detected. Install one of the harnesses or set its path; the panel
                    says which rows are missing rather than guessing.
                  </p>
                ) : null}
              </form>

              <ul className="cd-agent-sessions" aria-label="Open sessions">
                {rail.map((row) => (
                  <li key={row.id}>
                    <button
                      type="button"
                      className="cd-agent-session"
                      aria-pressed={row.active}
                      onClick={() => {
                        setActiveId(row.id);
                      }}
                    >
                      <span className="cd-agent-session-title">{row.title}</span>
                      <span className="cd-agent-chip">{row.state}</span>
                      <span className="cd-agent-chip">{row.policyLabel}</span>
                      <span className="cd-agent-chip">{row.isolationLabel}</span>
                      <span className="cd-agent-tier">{row.tierBadge}</span>
                      <span className="cd-muted">{row.queueLabel}</span>
                    </button>
                  </li>
                ))}
              </ul>
              {sessions.length === 0 ? (
                <p className="cd-muted">No sessions yet. Start one above.</p>
              ) : null}
            </aside>

            <div className="cd-agent-main">
              {active === null ? (
                <p className="cd-muted">Select or start a session.</p>
              ) : (
                <>
                  <section className="cd-agent-session-head" aria-label="Selected session">
                    <div className="cd-agent-session-facts">
                      <span className="cd-agent-chip">{active.state}</span>
                      <span className="cd-agent-mode" data-policy={active.policy}>
                        {active.policy === "read-only" ? "Read only" : "Workspace write"}
                      </span>
                      <span className="cd-agent-mode">Sandbox {active.tier}</span>
                      <span className="cd-muted">{active.harness}</span>
                      {active.model === undefined ? null : (
                        <span className="cd-agent-chip">model {active.model}</span>
                      )}
                      {active.reasoning_effort === undefined ? null : (
                        <span className="cd-agent-chip">effort {active.reasoning_effort}</span>
                      )}
                      {active.worktree_branch === undefined ? null : (
                        <span className="cd-agent-chip">branch {active.worktree_branch}</span>
                      )}
                    </div>
                    <p className="cd-agent-limits">{active.limits.limitations.join(" · ")}</p>
                    <div className="cd-agent-actions">
                      <button
                        type="button"
                        className="cd-button"
                        onClick={() => {
                          run(async () => {
                            await client.agentCancel(active.id);
                          });
                        }}
                      >
                        Cancel turn
                      </button>
                      <button
                        type="button"
                        className="cd-button"
                        onClick={() => {
                          run(async () => {
                            const response = await client.agentRestart(active.id);
                            setSessions((previous) =>
                              previous.map((row) =>
                                row.id === response.session.id ? response.session : row,
                              ),
                            );
                          });
                        }}
                      >
                        Restart
                      </button>
                      <button
                        type="button"
                        className="cd-button"
                        onClick={() => {
                          run(async () => {
                            const response = await client.agentClose(active.id);
                            setSessions((previous) =>
                              previous.map((row) =>
                                row.id === response.session.id ? response.session : row,
                              ),
                            );
                          });
                        }}
                      >
                        Close
                      </button>
                    </div>
                  </section>

                  {projection.gap ? (
                    <p className="cd-agent-warning" role="alert">
                      The transcript gap is unrecoverable from the ring; the pane reset. Reload the
                      session to re-read from the first retained sequence.
                    </p>
                  ) : null}
                  {projection.dropped > 0 ? (
                    <p className="cd-muted">
                      … {projection.dropped} older entries dropped by the transcript ring
                    </p>
                  ) : null}
                  {projection.unknown > 0 ? (
                    <p className="cd-muted">
                      {projection.unknown} update kind(s) this build does not render
                    </p>
                  ) : null}
                  {projection.persistError === undefined ? null : (
                    <p className="cd-agent-warning" role="alert">
                      Transcript write failed: {projection.persistError}
                    </p>
                  )}

                  <section
                    className="cd-agent-transcript"
                    role="log"
                    aria-label="Transcript"
                    aria-live="polite"
                    aria-relevant="additions"
                  >
                    {projection.rows.length === 0 ? (
                      <p className="cd-muted">No transcript rows yet.</p>
                    ) : (
                      projection.rows.map((row, index) => (
                        <TranscriptRowView key={`${row.seq}-${row.kind}-${index}`} row={row} />
                      ))
                    )}
                  </section>

                  {permissions.length > 1 ? (
                    <p className="cd-agent-chip">
                      {permissions.length - 1} more permission request(s) queued
                    </p>
                  ) : null}

                  {strip === null ? null : (
                    <section className="cd-agent-queue" aria-label="Prompt queue">
                      <header className="cd-agent-queue-head">
                        <strong>Queue</strong>
                        <span className="cd-muted">{strip.header}</span>
                        {strip.haltedReason === undefined ? null : (
                          <span className="cd-agent-warning">halted: {strip.haltedReason}</span>
                        )}
                        <button
                          type="button"
                          className="cd-button"
                          disabled={!strip.canClear}
                          onClick={() => {
                            if (activeId === undefined) {
                              return;
                            }
                            run(async () => {
                              const response = await client.agentQueueClear(activeId);
                              setQueue(response.queue);
                            });
                          }}
                        >
                          Clear
                        </button>
                      </header>
                      {strip.rows.length === 0 ? (
                        <p className="cd-muted">No queued prompts.</p>
                      ) : (
                        <ul className="cd-agent-queue-rows">
                          {strip.rows.map((row) => (
                            <li key={row.id} className="cd-agent-queue-row" data-state={row.state}>
                              {editing?.item === row.id ? (
                                <form
                                  className="cd-agent-queue-edit"
                                  onSubmit={(event) => {
                                    event.preventDefault();
                                    saveEdit();
                                  }}
                                >
                                  <Input
                                    aria-label="Edit queued prompt"
                                    value={editing.text}
                                    onChange={(event) => {
                                      setEditing({ item: row.id, text: event.target.value });
                                    }}
                                  />
                                  <button type="submit" className="cd-button">
                                    Save
                                  </button>
                                  <button
                                    type="button"
                                    className="cd-button"
                                    onClick={() => setEditing(null)}
                                  >
                                    Cancel
                                  </button>
                                </form>
                              ) : (
                                <>
                                  <span className="cd-agent-queue-text">{row.text}</span>
                                  <span className="cd-agent-chip">{row.state}</span>
                                  {row.attempts > 0 ? (
                                    <span className="cd-muted">
                                      {row.attempts} attempt(s), retry in {row.retryAfterMs} ms
                                    </span>
                                  ) : null}
                                  {row.error === undefined ? null : (
                                    <span className="cd-agent-warning">{row.error}</span>
                                  )}
                                  <span className="cd-agent-row-actions">
                                    <button
                                      type="button"
                                      className="cd-button"
                                      disabled={!row.canEdit}
                                      onClick={() => setEditing({ item: row.id, text: row.text })}
                                    >
                                      Edit
                                    </button>
                                    <button
                                      type="button"
                                      className="cd-button"
                                      disabled={!row.canMoveUp}
                                      onClick={() => move(row.id, -1)}
                                    >
                                      ↑
                                    </button>
                                    <button
                                      type="button"
                                      className="cd-button"
                                      disabled={!row.canMoveDown}
                                      onClick={() => move(row.id, 1)}
                                    >
                                      ↓
                                    </button>
                                    <button
                                      type="button"
                                      className="cd-button"
                                      disabled={!row.canRetry}
                                      onClick={() => {
                                        if (activeId === undefined) {
                                          return;
                                        }
                                        run(async () => {
                                          const response = await client.agentQueueRetry(
                                            activeId,
                                            row.id,
                                          );
                                          setQueue(response.queue);
                                        });
                                      }}
                                    >
                                      Retry
                                    </button>
                                    <button
                                      type="button"
                                      className="cd-button"
                                      disabled={!row.canRemove}
                                      onClick={() => {
                                        if (activeId === undefined) {
                                          return;
                                        }
                                        run(async () => {
                                          const response = await client.agentQueueRemove(
                                            activeId,
                                            row.id,
                                          );
                                          setQueue(response.queue);
                                        });
                                      }}
                                    >
                                      Remove
                                    </button>
                                  </span>
                                </>
                              )}
                            </li>
                          ))}
                        </ul>
                      )}
                    </section>
                  )}

                  <form
                    className="cd-agent-composer"
                    onSubmit={(event) => {
                      event.preventDefault();
                      sendPrompt();
                    }}
                  >
                    <div className="cd-agent-context" aria-label="Context">
                      {quickAsk === null ? null : (
                        <button
                          type="button"
                          className="cd-agent-context-chip cd-agent-context-selection"
                          title={`Selection SHA-256 ${quickAsk.context.sha256}; the prompt text carries the path, range and selected code`}
                          onClick={() => {
                            setQuickAsk(null);
                          }}
                        >
                          selection: {quickAskChipLabel(quickAsk.context)}
                        </button>
                      )}
                      {activeTab === null ? null : (
                        <button
                          type="button"
                          className="cd-agent-context-chip"
                          onClick={() => appendContext(`@${activeTab.path}`)}
                          title={`Attach ${activeTab.path}`}
                        >
                          @ {activeTab.title}
                        </button>
                      )}
                      {activeRootName === null ? null : (
                        <button
                          type="button"
                          className="cd-agent-context-chip"
                          onClick={() => appendContext(`@${activeRootName}`)}
                          title={`Attach ${activeRootName}`}
                        >
                          @ {activeRootName}
                        </button>
                      )}
                      {active?.policy === "read-only" ? null : (
                        <button
                          type="button"
                          className="cd-agent-context-chip"
                          onClick={() => setSurface("plan")}
                          title="Edit and approve a plan before the next write-capable turn"
                        >
                          Plan first
                        </button>
                      )}
                      {rulesEnabled && rules.content.trim().length > 0 ? (
                        <button
                          type="button"
                          className="cd-agent-context-chip"
                          onClick={() => setSurface("context")}
                          title="Repository rules are prefixed to the next prompt"
                        >
                          rules: {RULES_PATH}
                        </button>
                      ) : null}
                    </div>
                    <label className="cd-field">
                      <span className="cd-field-label">Prompt</span>
                      <textarea
                        ref={composerRef}
                        value={text}
                        rows={3}
                        onChange={(event) => setText(event.target.value)}
                        onKeyDown={(event) => {
                          if (event.key === "Enter" && !event.shiftKey) {
                            event.preventDefault();
                            sendPrompt();
                          }
                        }}
                      />
                    </label>
                    {text.trim().startsWith("/") ? (
                      <p className="cd-muted">
                        {(() => {
                          const command = slashCommand(text, skills);
                          return command === null
                            ? `No skill named ${text.trim().split(/\s/)[0] ?? ""}.`
                            : `Skill /${command.skill.slug} expands on send.`;
                        })()}
                      </p>
                    ) : null}
                    <div className="cd-agent-composer-foot">
                      <span className={composer.over ? "cd-agent-warning" : "cd-muted"}>
                        {composer.count} / {composer.max}
                        {composer.willQueue ? " · sends after the current turn" : ""}
                      </span>
                      <button
                        type="submit"
                        className="cd-button cd-button-primary"
                        disabled={composer.over}
                      >
                        {composer.label}
                      </button>
                    </div>
                    <p className="cd-muted">Enter sends; Shift+Enter adds a line.</p>
                  </form>

                  <details className="cd-agent-stage">
                    <summary>Staged copy</summary>
                    <div className="cd-agent-actions">
                      <button
                        type="button"
                        className="cd-button"
                        onClick={() => {
                          run(async () => {
                            await client.agentDiff(active.id);
                          });
                        }}
                      >
                        Diff
                      </button>
                      <button
                        type="button"
                        className="cd-button"
                        onClick={() => {
                          run(async () => {
                            await client.agentApply(active.id);
                          });
                        }}
                      >
                        Apply
                      </button>
                      <button
                        type="button"
                        className="cd-button"
                        onClick={() => {
                          run(async () => {
                            await client.agentDiscard(active.id);
                          });
                        }}
                      >
                        Discard
                      </button>
                    </div>
                  </details>
                </>
              )}
            </div>
          </div>

          {firstCard === undefined || active === null ? null : (
            <PermissionDialog card={permissionCard(firstCard, active.policy)} onAnswer={answer} />
          )}
        </TabPanel>

        <TabPanel id="evidence" className="cd-agent-tabpanel">
          <section aria-label="Action evidence" className="cd-agent-evidence">
            <h2 className="cd-agent-title">Action evidence</h2>
            <div className="cd-agent-usage" data-testid="agent-usage">
              <span>
                Context:{" "}
                {projection.usage === null
                  ? "not reported by the adapter"
                  : `${projection.usage.used.toLocaleString()} / ${projection.usage.size.toLocaleString()} tokens`}
              </span>
              <span>
                Session cost:{" "}
                {projection.usage?.cost === undefined
                  ? "not reported by the adapter"
                  : `${projection.usage.cost.amount} ${projection.usage.cost.currency}`}
              </span>
              <span>
                Turn cost:{" "}
                {turnCost === undefined
                  ? "no cumulative baseline"
                  : `${turnCost.amount} ${turnCost.currency}`}
              </span>
              <span>
                Turn latency:{" "}
                {turnDurationMs === null || !Number.isFinite(turnDurationMs)
                  ? "no settled turn"
                  : turnDurationMs < 1000
                    ? `${turnDurationMs} ms`
                    : `${(turnDurationMs / 1000).toFixed(1)} s`}
              </span>
            </div>
            <div className="cd-agent-actions">
              <button
                type="button"
                className="cd-button"
                disabled={active === null}
                onClick={() => {
                  if (active === null) {
                    return;
                  }
                  run(async () => {
                    const response = await client.agentTurnEvidence(active.id);
                    setTurnEvidence(response);
                  });
                }}
              >
                Refresh evidence
              </button>
              <button
                type="button"
                className="cd-button"
                disabled={active === null || turnEvidence?.evidence === undefined}
                onClick={() => {
                  if (active === null || turnEvidence?.evidence === undefined) {
                    return;
                  }
                  const turn = turnEvidence.evidence.turn_id;
                  run(async () => {
                    const preview = await client.agentCheckpointPreview(active.id, turn);
                    setCheckpointPreview({ turn, preview, result: null, removeCreated: false });
                  });
                }}
              >
                Preview undo
              </button>
            </div>

            {turnEvidence?.evidence === undefined ? (
              <p className="cd-muted" data-testid="turn-evidence-empty">
                No settled turn evidence yet; the transcript index below is all the engine has.
              </p>
            ) : (
              <div className="cd-agent-turn-evidence" data-testid="turn-evidence">
                <h3 className="cd-agent-subtitle">Turn evidence</h3>
                <p className="cd-muted">
                  {turnEvidence.evidence.turn_id} · {turnEvidence.evidence.status} ·{" "}
                  {turnEvidence.evidence.stop_reason} · {turnEvidence.evidence.started_at} →{" "}
                  {turnEvidence.evidence.ended_at}
                </p>
                {turnEvidence.evidence.plan === undefined ? null : (
                  <div className="cd-agent-plan-evidence" data-testid="turn-evidence-plan">
                    <h4 className="cd-agent-subtitle">
                      Approved plan: {turnEvidence.evidence.plan.title} (revision{" "}
                      {turnEvidence.evidence.plan.revision})
                    </h4>
                    <p className="cd-muted">
                      Approved {turnEvidence.evidence.plan.approved_at}. This turn was started from
                      the approved plan below.
                    </p>
                    <ol>
                      {turnEvidence.evidence.plan.steps.map((step, index) => (
                        <li key={`${index}:${step}`}>{step}</li>
                      ))}
                    </ol>
                  </div>
                )}
                <dl className="cd-agent-evidence-facts">
                  <div>
                    <dt>Policy</dt>
                    <dd>{turnEvidence.evidence.policy}</dd>
                  </div>
                  <div>
                    <dt>Prompt SHA-256</dt>
                    <dd>
                      <code>{turnEvidence.evidence.prompt_sha256}</code>
                    </dd>
                  </div>
                  <div>
                    <dt>Transcript SHA-256</dt>
                    <dd>
                      <code>{turnEvidence.evidence.transcript_sha256}</code>
                    </dd>
                  </div>
                  <div>
                    <dt>Changed paths</dt>
                    <dd>
                      {turnEvidence.evidence.changed_paths.length === 0
                        ? "none reported"
                        : turnEvidence.evidence.changed_paths.join(" · ")}
                    </dd>
                  </div>
                </dl>
                <ul className="cd-agent-evidence-list" aria-label="Engine tool calls">
                  {turnEvidence.evidence.tool_calls.map((call) => (
                    <li key={call.id} className="cd-agent-evidence-row" data-status={call.status}>
                      <div className="cd-agent-evidence-head">
                        <strong>{call.title}</strong>
                        <span className="cd-agent-chip">{call.status}</span>
                        {call.kind === undefined ? null : (
                          <span className="cd-muted">{call.kind}</span>
                        )}
                      </div>
                      <code className="cd-agent-evidence-id">{call.id}</code>
                      {call.raw_input_sha256 === undefined ? null : (
                        <span
                          className="cd-muted"
                          title="SHA-256 of the adapter's raw arguments; the arguments are not stored"
                        >
                          arguments SHA-256 <code>{call.raw_input_sha256}</code>
                        </span>
                      )}
                      {call.permission === undefined ? (
                        <span className="cd-muted">no permission answered</span>
                      ) : (
                        <span className="cd-muted">
                          permission {call.permission.request_id} · {call.permission.decision} ·
                          policy {call.permission.policy_sha256.slice(0, 12)}…
                        </span>
                      )}
                    </li>
                  ))}
                </ul>
              </div>
            )}
            {projection.turns.length === 0 ? null : (
              <section aria-label="Turn history">
                <h3 className="cd-agent-subtitle">Turn history</h3>
                <p className="cd-muted">
                  The last five checkpointed turns are restorable. Each row is the engine&apos;s
                  observed turn window.
                </p>
                <ul className="cd-agent-evidence-list">
                  {[...projection.turns].reverse().map((turn) => (
                    <li key={turn.turn_id} className="cd-agent-evidence-row">
                      <strong>{turn.turn_id}</strong>
                      <span className="cd-agent-chip">{turn.stop_reason ?? "active"}</span>
                      <span className="cd-muted">
                        {turn.started_at ?? "start not observed"} → {turn.ended_at ?? "open"}
                      </span>
                      <button
                        type="button"
                        className="cd-button"
                        onClick={() => {
                          if (active === null) {
                            return;
                          }
                          run(async () => {
                            const preview = await client.agentCheckpointPreview(
                              active.id,
                              turn.turn_id,
                            );
                            setCheckpointPreview({
                              turn: turn.turn_id,
                              preview,
                              result: null,
                              removeCreated: false,
                            });
                          });
                        }}
                      >
                        Preview undo {turn.turn_id}
                      </button>
                    </li>
                  ))}
                </ul>
              </section>
            )}
            <h3 className="cd-agent-subtitle">Transcript index</h3>
            <p className="cd-muted">
              Every tool card the adapter reported, indexed by call id. This is an index, not a
              receipt: the transcript does not carry argument hashes, durations, or permission
              decisions.
            </p>
            <div className="cd-agent-actions" aria-label="Action evidence counts">
              <span className="cd-agent-chip">
                {evidenceSummary.total} action{evidenceSummary.total === 1 ? "" : "s"}
              </span>
              <span className="cd-agent-chip">{evidenceSummary.completed} completed</span>
              <span className="cd-agent-chip">{evidenceSummary.failed} failed</span>
              <span className="cd-agent-chip">{evidenceSummary.open} open</span>
            </div>
            {evidence.length === 0 ? (
              <p className="cd-muted">No tool calls in this session's transcript yet.</p>
            ) : (
              <ol className="cd-agent-evidence-list" aria-label="Tool calls">
                {evidence.map((row) => (
                  <li key={row.id} className="cd-agent-evidence-row" data-status={row.status}>
                    <div className="cd-agent-evidence-head">
                      <strong>{row.title}</strong>
                      <span className="cd-agent-chip">{row.status}</span>
                      {row.kind === undefined ? null : <span className="cd-muted">{row.kind}</span>}
                      {row.observedMs === undefined ? null : (
                        <span
                          className="cd-muted"
                          title="observed from transcript event timestamps, not reported by ACP"
                        >
                          observed{" "}
                          {row.observedMs < 1000
                            ? `${row.observedMs} ms`
                            : `${(row.observedMs / 1000).toFixed(1)} s`}
                        </span>
                      )}
                    </div>
                    <code className="cd-agent-evidence-id">{row.id}</code>
                    {row.locations.length === 0 ? null : (
                      <span className="cd-muted">{row.locations.join(" · ")}</span>
                    )}
                  </li>
                ))}
              </ol>
            )}
            <p className="cd-muted" data-testid="action-evidence-limits">
              Settled actions can be turned into a receipt from the Changes tab; the rails are
              separate so the index never wears the receipt's authority.
            </p>
          </section>
        </TabPanel>

        <TabPanel id="policy" className="cd-agent-tabpanel">
          <section aria-label="Policy dry-run" className="cd-agent-policy">
            <h2 className="cd-agent-title">Policy dry-run</h2>
            <p className="cd-muted">
              No action runs and no request is answered. This mirrors the engine's 18-cell consent
              matrix so a proposed policy can be read before a session uses it.
            </p>
            <label className="cd-field">
              <span className="cd-field-label">Proposed policy</span>
              <select
                value={proposedPolicy}
                onChange={(event) => {
                  setProposedPolicy(event.target.value as AgentPolicy);
                }}
              >
                {(Object.keys(POLICY_LABELS) as AgentPolicy[]).map((policy) => (
                  <option key={policy} value={policy}>
                    {POLICY_LABELS[policy]}
                  </option>
                ))}
              </select>
            </label>
            <table className="cd-agent-policy-table">
              <caption>
                Engine matrix; current column is {active?.policy ?? "no active session"}.
              </caption>
              <thead>
                <tr>
                  <th scope="col">Request kind</th>
                  <th scope="col">Current</th>
                  <th scope="col">Proposed</th>
                </tr>
              </thead>
              <tbody>
                {MATRIX_ROWS.map((row) => {
                  const current =
                    active === null
                      ? null
                      : policyRoute(active.policy, row.category, row.inside ?? false);
                  const proposed = policyRoute(proposedPolicy, row.category, row.inside ?? false);
                  return (
                    <tr key={row.label}>
                      <th scope="row">{row.label}</th>
                      <td>{current === null ? "—" : <RouteLabel route={current} />}</td>
                      <td>
                        <RouteLabel route={proposed} />
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            <div className="cd-agent-actions">
              <button
                type="button"
                className="cd-button"
                disabled={active === null}
                onClick={() => {
                  if (active === null) {
                    return;
                  }
                  run(async () => {
                    const response = await client.agentPermissions(active.id);
                    setPermissions(response.permissions);
                  });
                }}
              >
                Refresh pending
              </button>
            </div>
            <div className="cd-agent-actions">
              <button
                type="button"
                className="cd-button"
                disabled={active === null}
                onClick={() => {
                  if (active === null) {
                    return;
                  }
                  run(async () => {
                    setPolicyReplay(await client.agentPolicyReplay(active.id, proposedPolicy));
                  });
                }}
              >
                Replay settled actions
              </button>
            </div>
            {policyReplay === null ? null : (
              <section aria-label="Settled policy replay">
                <h3 className="cd-agent-subtitle">
                  Settled actions under{" "}
                  {POLICY_LABELS[policyReplay.policy as AgentPolicy] ?? policyReplay.policy}
                </h3>
                <p className="cd-muted">{policyReplay.note}</p>
                {policyReplay.items.length === 0 ? (
                  <p className="cd-muted">No settled tool calls in this session yet.</p>
                ) : (
                  <ul className="cd-agent-policy-pending" aria-label="Settled policy replay rows">
                    {policyReplay.items.map((row) => (
                      <li key={row.tool_call_id}>
                        <strong>{row.title}</strong>
                        <span className="cd-agent-chip">{row.category}</span>
                        <span className="cd-agent-chip">
                          {row.inside_cwd ? "inside" : "outside"}
                        </span>
                        <span className="cd-muted">
                          observed: {row.observed_decision ?? "no permission"} → proposed:{" "}
                          {ROUTE_LABELS[row.proposed_route as keyof typeof ROUTE_LABELS] ??
                            row.proposed_route}
                        </span>
                        <p className="cd-muted">{row.reason}</p>
                      </li>
                    ))}
                  </ul>
                )}
              </section>
            )}
            {policyPreview.length === 0 ? (
              <p className="cd-muted">No pending permission requests to replay.</p>
            ) : (
              <ul className="cd-agent-policy-pending" aria-label="Pending request previews">
                {policyPreview.map((row) => (
                  <li key={row.permission.request_id} data-changed={row.changed}>
                    <strong>{row.permission.tool_title}</strong>
                    <span className="cd-agent-chip">{row.category}</span>
                    <span className="cd-agent-chip">
                      {row.permission.inside_cwd ? "inside" : "outside"}
                    </span>
                    <span className="cd-muted">
                      current: {ROUTE_LABELS[row.current]} → proposed: {ROUTE_LABELS[row.proposed]}
                    </span>
                    <p className="cd-muted">{row.reason}</p>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </TabPanel>

        <TabPanel id="review" className="cd-agent-tabpanel">
          <section aria-label="Agent review">
            <h2 className="cd-agent-title">Review</h2>
            <p className="cd-muted">
              A Git snapshot of the opened folder, not a diff of one session. Per-hunk accept stages
              the hunk; revert discards it. Attribution is a heuristic and says so.
            </p>
            <div className="cd-agent-actions">
              <button
                type="button"
                className="cd-button"
                onClick={() => {
                  void (async () => {
                    try {
                      await loadWorkflow();
                    } catch (failure) {
                      report(failure);
                    }
                  })();
                }}
              >
                Refresh review
              </button>
              {review?.summary.check_hint === undefined ? null : (
                <span className="cd-agent-chip">{review.summary.check_hint}</span>
              )}
            </div>
            {review === null ? (
              <p className="cd-muted">
                Select a workspace to snapshot its changes. A non-Git folder has no review.
              </p>
            ) : (
              <>
                <p className="cd-agent-review-summary">{reviewHeadline(review)}</p>
                <p className="cd-muted">{review.attribution_note}</p>
                {review.rows.length === 0 ? (
                  <p className="cd-muted">No changed paths.</p>
                ) : (
                  <ul className="cd-agent-review-rows" aria-label="Changed paths">
                    {review.rows.map((row) => (
                      <li key={`${row.path}-${String(row.staged)}`}>
                        <code>{row.path}</code>
                        <span className="cd-agent-chip">{row.status}</span>
                        <span className="cd-agent-chip">{row.staged ? "staged" : "worktree"}</span>
                        <span className="cd-muted">
                          +{row.added} / -{row.removed}
                        </span>
                        <span className="cd-agent-attribution">{attributionLabel(row)}</span>
                      </li>
                    ))}
                  </ul>
                )}
                <h3 className="cd-agent-subtitle">Hunks</h3>
                {hunks === null || hunks.files.filter((file) => !file.binary).length === 0 ? (
                  <p className="cd-muted">No hunks to decide (binary or empty changes).</p>
                ) : (
                  <ul className="cd-agent-hunks" aria-label="Hunks">
                    {hunks.files
                      .filter((file) => !file.binary)
                      .map((file) =>
                        file.hunks.map((hunk) => (
                          <li key={`${file.path}-${file.staged}-${hunk.id}`}>
                            <details>
                              <summary>
                                <code>{file.path}</code> · {file.staged ? "staged" : "worktree"} ·{" "}
                                {hunk.header}
                              </summary>
                              <pre className="cd-agent-hunk-lines">
                                {hunk.lines
                                  .map((line) =>
                                    line.kind === "added"
                                      ? `+ ${line.text}`
                                      : line.kind === "removed"
                                        ? `- ${line.text}`
                                        : `  ${line.text}`,
                                  )
                                  .join("\n")}
                              </pre>
                            </details>
                            <span className="cd-agent-row-actions">
                              <button
                                type="button"
                                className="cd-button"
                                onClick={() =>
                                  decide(file.path as string, hunk.id, file.base_sha256, "stage")
                                }
                              >
                                {decisionLabel("stage")}
                              </button>
                              <button
                                type="button"
                                className="cd-button"
                                onClick={() =>
                                  decide(file.path as string, hunk.id, file.base_sha256, "discard")
                                }
                              >
                                {decisionLabel("discard")}
                              </button>
                            </span>
                          </li>
                        )),
                      )}
                  </ul>
                )}
                {decisionNote === null ? null : (
                  <p className="cd-agent-result" role="status">
                    {decisionNote}
                  </p>
                )}
              </>
            )}
          </section>
        </TabPanel>

        <TabPanel id="changes" className="cd-agent-tabpanel">
          <section aria-label="Changes and agent setup">
            <h2 className="cd-agent-title">Changes</h2>
            <p className="cd-muted">
              Terminal presets launch a real CLI in a PTY (the terminal launcher does that; this
              panel never spawns one). MCP wiring writes the CLI's own project file inside the
              trusted folder. Installing an adapter is the agent vendor's npm package.
            </p>

            <h3 className="cd-agent-subtitle">Terminal presets</h3>
            <p className="cd-muted">
              The terminal launcher's Agents rows come from this catalogue. A resume is offered only
              where the CLI documents one; the command shown is the engine's exact launch argv
              (Claude Code adds the documented <code>--mcp-config &lt;abs&gt;</code> only when the
              project .mcp.json is wired).
            </p>
            {presets === null ? (
              <p className="cd-muted">Loading the preset detection…</p>
            ) : (
              <p className="cd-muted" role="status" aria-live="polite">
                {presetsRefreshing ? "re-probing PATH…" : presetDetectionLine(presets)}
              </p>
            )}
            <button
              type="button"
              className="cd-button"
              disabled={presetsRefreshing}
              onClick={refreshPresets}
            >
              Refresh detection
            </button>
            <ul className="cd-agent-presets" aria-label="Terminal presets">
              {presetModel.map((preset) => (
                <li key={preset.id}>
                  <strong>{preset.label}</strong>
                  <span className="cd-agent-chip">{preset.detected ? "detected" : "missing"}</span>
                  <span className="cd-muted">{preset.detail}</span>
                  {preset.command === undefined ? null : (
                    <code className="cd-agent-command" title="the exact argv the terminal launches">
                      {preset.command}
                    </code>
                  )}
                  {preset.wiredNote === undefined ? null : (
                    <span className="cd-muted">{preset.wiredNote}</span>
                  )}
                  {preset.resumeCommand === undefined ? null : (
                    <span className="cd-muted">{preset.resumeLabel}</span>
                  )}
                </li>
              ))}
            </ul>
            <button
              type="button"
              className="cd-button"
              onClick={() => {
                window.dispatchEvent(new CustomEvent("codedon:open-terminal-launcher"));
              }}
            >
              Open the terminal launcher
            </button>

            <h3 className="cd-agent-subtitle">MCP wiring</h3>
            {wiringModel === null ? (
              <p className="cd-muted">Loading the MCP wiring snapshot…</p>
            ) : (
              <>
                <p className="cd-muted">
                  <code>{wiringModel.serverLine}</code> · {wiringModel.sourceLine}
                </p>
                <ul className="cd-agent-wiring" aria-label="MCP wiring">
                  {wiringModel.rows.map((row) => (
                    <li key={row.preset}>
                      <strong>{row.label}</strong>
                      <span className="cd-agent-chip">{row.scope}</span>
                      {row.path === undefined ? null : <code>{row.path}</code>}
                      <span className="cd-muted">{row.note ?? ""}</span>
                      <button
                        type="button"
                        className="cd-button"
                        disabled={!row.writable}
                        onClick={() => setTrustPreset(row.preset)}
                      >
                        Wire MCP…
                      </button>
                    </li>
                  ))}
                </ul>
              </>
            )}
            {configResult === null ? null : (
              <section aria-label="Config result" className="cd-agent-result">
                <p role="status">{configResultModel(configResult).headline}</p>
                <ul>
                  {configResultModel(configResult).facts.map((fact) => (
                    <li key={fact} className="cd-muted">
                      {fact}
                    </li>
                  ))}
                </ul>
              </section>
            )}

            <h3 className="cd-agent-subtitle">History and resume</h3>
            {historyModel.length === 0 ? (
              <p className="cd-muted">No persisted sessions yet.</p>
            ) : (
              <ul className="cd-agent-history" aria-label="Session history">
                {historyModel.map((row) => (
                  <li key={row.session}>
                    <strong>{row.label}</strong>
                    <span className="cd-agent-chip">{row.live ? "live" : "persisted"}</span>
                    <span className="cd-muted">{row.detail}</span>
                    <span className="cd-agent-row-actions">
                      <button
                        type="button"
                        className="cd-button"
                        disabled={!row.canResume}
                        title={
                          row.activeReason ?? "session/load against the persisted conversation"
                        }
                        onClick={() => resumeSession(row.session, "load")}
                      >
                        Resume
                      </button>
                      <button
                        type="button"
                        className="cd-button"
                        disabled={row.live}
                        title="replay is refused when the engine cannot rebuild the prompts"
                        onClick={() => resumeSession(row.session, "replay")}
                      >
                        Replay
                      </button>
                      <button
                        type="button"
                        className="cd-button"
                        onClick={() => openHistory(row.session)}
                      >
                        Transcript
                      </button>
                    </span>
                  </li>
                ))}
              </ul>
            )}
            {resumeNote === null ? null : (
              <p className="cd-agent-result" role="status">
                {resumeNote}
              </p>
            )}
            {historyDetail === null ? null : (
              <section aria-label="Persisted transcript" className="cd-agent-history-detail">
                <p className="cd-muted">
                  {historyDetail.events.length} persisted row(s)
                  {historyDetail.truncated ? " (older rows were cut)" : ""} ·{" "}
                  {historyDetail.live ? "live" : "not live"}
                </p>
                <ol>
                  {historyDetail.events.map((event) => (
                    <li key={`${event.seq}-${event.kind}`}>
                      <code>#{event.seq}</code> <span className="cd-agent-chip">{event.kind}</span>
                    </li>
                  ))}
                </ol>
              </section>
            )}

            <h3 className="cd-agent-subtitle">ACP adapters</h3>
            {adapters === null ? (
              <p className="cd-muted">Loading adapters…</p>
            ) : (
              <ul className="cd-agent-adapters" aria-label="ACP adapters">
                {adapterModel.map((row) => (
                  <li key={row.id}>
                    <strong>{row.label}</strong>
                    <code>{row.pin}</code>
                    <span className="cd-muted">{row.detail}</span>
                    <button
                      type="button"
                      className="cd-button"
                      disabled={row.action === undefined}
                      title={row.disabledReason ?? row.installHint}
                      onClick={() => installAdapter(row.id)}
                    >
                      Install
                    </button>
                  </li>
                ))}
              </ul>
            )}
            {installJob === null ? null : (
              <section aria-label="Install job" className="cd-agent-result">
                {(() => {
                  const current = installJobState?.row ?? installJob.job;
                  const model = installJobModel({ ...installJob, job: current });
                  return (
                    <>
                      <p role="status">{model.headline}</p>
                      <p className="cd-muted">{jobProgressLine(current)}</p>
                      <ul>
                        {model.facts.map((fact) => (
                          <li key={fact} className="cd-muted">
                            {fact}
                          </li>
                        ))}
                      </ul>
                      <p className="cd-muted">{model.note}</p>
                      <div className="cd-dialog-actions">
                        {model.running ? (
                          <button
                            type="button"
                            className="cd-button"
                            disabled={current.cancel_requested}
                            onClick={cancelInstall}
                          >
                            {current.cancel_requested ? "Cancelling…" : "Cancel install"}
                          </button>
                        ) : current.phase === "succeeded" ? null : (
                          <button type="button" className="cd-button" onClick={retryInstall}>
                            Retry install
                          </button>
                        )}
                      </div>
                      <pre
                        className="cd-terminal-transcript-preview"
                        aria-label="Install job log tail"
                      >
                        {installJobState?.log ?? ""}
                      </pre>
                    </>
                  );
                })()}
              </section>
            )}

            <h3 className="cd-agent-subtitle">Receipt bridge</h3>
            <p className="cd-muted">
              A draft carries the command, cwd, exit code and the SHA-256 of the bounded captured
              output. It is never painted as verified.
            </p>
            <button
              type="button"
              className="cd-button"
              disabled={active === null}
              onClick={() => {
                if (active !== null) draftFromSession(active);
              }}
            >
              Draft from the selected session
            </button>
            {draft === null ? null : (
              <section aria-label="Receipt draft" className="cd-agent-result">
                <p role="status">{receiptDraftModel(draft.draft).headline}</p>
                <ul>
                  {receiptDraftModel(draft.draft).facts.map((fact) => (
                    <li key={fact} className="cd-muted">
                      {fact}
                    </li>
                  ))}
                </ul>
                <p className="cd-muted">{receiptDraftModel(draft.draft).note}</p>
              </section>
            )}
          </section>

          <details className="cd-agent-section">
            <summary>Receipts</summary>
            <section aria-label="Receipts">
              <h2 className="cd-agent-title">Receipts</h2>
              <p className="cd-muted">
                A receipt is derived from a settled turn's T4 evidence; the engine never upgrades a
                claim on its own. Independent checks are what move a receipt to{" "}
                <code>verified</code>.
              </p>
              <div className="cd-agent-actions">
                <button
                  type="button"
                  className="cd-button"
                  disabled={active === null}
                  onClick={() => {
                    if (active === null || active.workspace === undefined) {
                      setError("Select a session with a workspace to create a receipt.");
                      return;
                    }
                    run(async () => {
                      await client.receiptCreate({
                        workspace: active.workspace as string,
                        session: active.id,
                        claim: {
                          outcome: `the turn "${active.turn?.id ?? "turn"}" did what it reported`,
                          kind: "behaviour",
                          truth_condition: "an independent verifier re-runs the required checks",
                          required_checks: ["test"],
                        },
                      });
                      setReceiptVerified(null);
                      setReceiptExport(null);
                      setReceipts(await client.receiptList());
                    });
                  }}
                >
                  Create from the selected turn
                </button>
                <button
                  type="button"
                  className="cd-button"
                  onClick={() =>
                    run(async () => {
                      setReceipts(await client.receiptList());
                    })
                  }
                >
                  Refresh
                </button>
              </div>
              {receipts === null || receipts.receipts.length === 0 ? (
                <p className="cd-muted">No receipts.</p>
              ) : (
                <ul className="cd-agent-receipts">
                  {receipts.receipts.map((row) => (
                    <li key={row.id} className="cd-agent-receipt">
                      <span className="cd-agent-chip">{row.verdict}</span>
                      <code>{row.id}</code>
                      <span className="cd-muted">
                        {row.claim}
                        {row.coverage ? ` · ${receiptCoverageShort(row.coverage)}` : ""}
                      </span>
                      <span className="cd-agent-row-actions">
                        <button
                          type="button"
                          className="cd-button"
                          onClick={() =>
                            run(async () => {
                              setReceiptVerified(await client.receiptVerify(row.id));
                            })
                          }
                        >
                          Verify
                        </button>
                        <button
                          type="button"
                          className="cd-button"
                          onClick={() =>
                            run(async () => {
                              setReceiptExport(await client.receiptExport(row.id));
                            })
                          }
                        >
                          Export
                        </button>
                      </span>
                    </li>
                  ))}
                </ul>
              )}
              {receiptVerified === null ? null : (
                <p className="cd-agent-result" role="status">
                  verify → {receiptVerified.state} · matches seal:{" "}
                  {String(receiptVerified.matches_stored)} · {receiptVerified.reasons.join(", ")}
                </p>
              )}
              {receiptExport === null ? null : (
                <p className="cd-agent-result" role="status">
                  exported in-toto Statement + DSSE
                  {receiptExport.signed ? " (signed DSSE)" : " (unsigned; no VSA is ever emitted)"}
                </p>
              )}
            </section>
          </details>

          <details className="cd-agent-section">
            <summary>MCP server</summary>
            <section aria-label="MCP server">
              <h2 className="cd-agent-title">MCP server</h2>
              <dl className="cd-agent-facts">
                <dt>Mounted</dt>
                <dd>{String(mcp.mounted)}</dd>
                <dt>Endpoint</dt>
                <dd>
                  <code>{mcp.endpoint}</code>
                </dd>
                <dt>Tools</dt>
                <dd>{mcp.tools}</dd>
                <dt>Tool digest</dt>
                <dd>
                  <code>{mcp.digest}</code>
                </dd>
                <dt>Resources / templates</dt>
                <dd>
                  {mcp.resources} / {mcp.templates}
                </dd>
              </dl>
              <h3 className="cd-agent-subtitle">Deliberately not declared</h3>
              <ul>
                {mcp.refusals.map((refusal) => (
                  <li key={refusal} className="cd-muted">
                    {refusal}
                  </li>
                ))}
              </ul>
              <button
                type="button"
                className="cd-button"
                onClick={() =>
                  run(async () => {
                    setMcpVerified(await client.mcpVerify());
                  })
                }
              >
                Verify round trip
              </button>
              {mcpVerified === null ? null : (
                <p className="cd-agent-result" role="status">
                  {mcpVerified.era} · {mcpVerified.protocol_version} · {mcpVerified.tools} tools ·{" "}
                  {mcpVerified.latency_ms} ms
                </p>
              )}
            </section>
          </details>
        </TabPanel>
      </Tabs>

      {checkpointPreview === null ? null : (
        <ModalOverlay className="cd-agent-modal" isOpen isDismissable>
          <Modal className="cd-agent-dialog">
            <Dialog aria-label="Undo turn">
              <Heading slot="title" className="cd-agent-title">
                Undo {checkpointPreview.turn}
              </Heading>
              <p className="cd-muted">{checkpointPreview.preview.note}</p>
              {checkpointPreview.preview.available ? (
                <>
                  <p>
                    {checkpointPreview.preview.files.length === 0
                      ? "No files changed since the checkpoint."
                      : `${checkpointPreview.preview.files.length} file(s) would be restored.`}
                  </p>
                  {checkpointPreview.preview.files.length === 0 ? null : (
                    <ul aria-label="Files to restore">
                      {checkpointPreview.preview.files.map((file) => (
                        <li key={file.path}>
                          <code>{file.path}</code> · {file.status} · +{file.insertions} −
                          {file.deletions}
                        </li>
                      ))}
                    </ul>
                  )}
                  {checkpointPreview.preview.created.length === 0 ? null : (
                    <div>
                      <p className="cd-muted">
                        Created during the turn (kept by default):{" "}
                        {checkpointPreview.preview.created.join(" · ")}
                      </p>
                      <label className="cd-checkbox">
                        <input
                          type="checkbox"
                          checked={checkpointPreview.removeCreated}
                          onChange={(event) =>
                            setCheckpointPreview((previous) =>
                              previous === null
                                ? null
                                : {
                                    ...previous,
                                    removeCreated: event.target.checked,
                                  },
                            )
                          }
                        />
                        Also remove these {checkpointPreview.preview.created.length} created file(s)
                      </label>
                    </div>
                  )}
                  {checkpointPreview.preview.truncated ? (
                    <p className="cd-terminal-warning" role="alert">
                      The checkpoint hit its cap; some files are not covered.
                    </p>
                  ) : null}
                </>
              ) : null}
              {active === null || active.state === "idle" ? null : (
                <p className="cd-agent-warning">
                  Wait for the active turn to settle before restoring.
                </p>
              )}
              {checkpointPreview.result === null ? null : (
                <p role="status">{checkpointPreview.result}</p>
              )}
              <div className="cd-dialog-actions">
                <button
                  type="button"
                  className="cd-button"
                  onClick={() => setCheckpointPreview(null)}
                >
                  Cancel
                </button>
                <button
                  type="button"
                  className="cd-button cd-button-primary"
                  disabled={
                    !checkpointPreview.preview.available ||
                    checkpointPreview.preview.files.length === 0 ||
                    checkpointPreview.result !== null ||
                    active?.state !== "idle"
                  }
                  onClick={() => {
                    if (active === null) {
                      return;
                    }
                    run(async () => {
                      const restored = await client.agentCheckpointUndo(
                        active.id,
                        checkpointPreview.turn,
                        true,
                        checkpointPreview.removeCreated ? checkpointPreview.preview.created : [],
                      );
                      const removed =
                        restored.removed.length === 0
                          ? ""
                          : ` Removed ${restored.removed.length} created file(s).`;
                      const refreshed = await client.agentCheckpointPreview(
                        active.id,
                        checkpointPreview.turn,
                      );
                      setCheckpointPreview((previous) =>
                        previous === null
                          ? null
                          : {
                              ...previous,
                              preview: refreshed,
                              removeCreated: false,
                              result: `${restored.note}${removed}`,
                            },
                      );
                    });
                  }}
                >
                  Restore checkpoint
                </button>
              </div>
            </Dialog>
          </Modal>
        </ModalOverlay>
      )}

      {trust === null ? null : (
        <ModalOverlay
          className="cd-agent-modal"
          isOpen
          onOpenChange={(open) => {
            if (!open) setTrustPreset(null);
          }}
        >
          <Modal className="cd-agent-dialog">
            <Dialog aria-labelledby="cd-agent-trust-title">
              <Heading slot="title" id="cd-agent-trust-title" className="cd-agent-title">
                {trust.title}
              </Heading>
              <p className="cd-muted">{trust.target}</p>
              <ul>
                {trust.lines.map((line) => (
                  <li key={line}>{line}</li>
                ))}
              </ul>
              <div className="cd-agent-actions">
                <button
                  type="button"
                  className="cd-button cd-button-primary"
                  disabled={trust.disabledReason !== undefined}
                  onClick={() => wireConfig(trust.preset)}
                >
                  Write the config
                </button>
                <button type="button" className="cd-button" onClick={() => setTrustPreset(null)}>
                  Cancel
                </button>
              </div>
              {trust.disabledReason === undefined ? null : (
                <p className="cd-muted">{trust.disabledReason}</p>
              )}
            </Dialog>
          </Modal>
        </ModalOverlay>
      )}

      <details className="cd-agent-probe">
        <summary>Tier table and sandbox probe</summary>
        <table className="cd-agent-table">
          <thead>
            <tr>
              <th scope="col">Tier</th>
              <th scope="col">Name</th>
              <th scope="col">Available</th>
              <th scope="col">Reason</th>
            </tr>
          </thead>
          <tbody>
            {tierRows(tiers).map((tier) => (
              <tr key={tier.tier}>
                <td>{tier.tier}</td>
                <td>{tier.badge}</td>
                <td>{String(tier.available)}</td>
                <td>{tier.reason ?? ""}</td>
              </tr>
            ))}
          </tbody>
        </table>
        <ul className="cd-agent-probe-rows">
          {probeRows(probe).map((row) => (
            <li key={row.id}>
              <strong>{row.id}</strong>: expected {row.expected}, observed {row.observed} (
              {row.pass ? "pass" : "fail"}) — {row.detail}
            </li>
          ))}
        </ul>
      </details>
    </section>
  );
}

function TranscriptRowView({ row }: { row: TranscriptProjection["rows"][number] }): JSX.Element {
  switch (row.kind) {
    case "message":
      return <p className="cd-agent-row cd-agent-row-message">{row.text}</p>;
    case "thought":
      return (
        <details className="cd-agent-row cd-agent-row-thought">
          <summary>▸ thought · {row.text.length} chars hidden</summary>
          <p>{row.text}</p>
        </details>
      );
    case "tool":
      return (
        <article className="cd-agent-row cd-agent-row-tool" data-status={row.tool?.status}>
          <header>
            <strong>{row.tool?.title}</strong>
            <span className="cd-agent-chip">{row.tool?.status}</span>
            {row.tool?.toolKind === undefined ? null : (
              <span className="cd-muted">{row.tool.toolKind}</span>
            )}
          </header>
          {row.tool === undefined || row.tool.locations.length === 0 ? null : (
            <ul>
              {row.tool.locations.map((location) => (
                <li key={location}>
                  <code>{location}</code>
                </li>
              ))}
            </ul>
          )}
        </article>
      );
    case "plan":
      return (
        <div className="cd-agent-row cd-agent-row-plan">
          <strong>Plan</strong>
          <ul>
            {(row.plan ?? []).map((entry, index) => (
              <li key={`${entry.content}-${index}`}>
                [{entry.status}] {entry.content}
              </li>
            ))}
          </ul>
        </div>
      );
    case "child":
      return (
        <p className="cd-agent-row cd-agent-row-child">
          child · {row.child?.label} · {row.child?.state}
        </p>
      );
    case "compact":
      return <p className="cd-agent-row cd-agent-row-compact">context compacted</p>;
    case "notice":
      return <p className="cd-agent-row cd-agent-row-notice">{row.text}</p>;
    case "error":
      return (
        <p className="cd-agent-row cd-agent-row-error" role="alert">
          {row.text}
        </p>
      );
    case "status":
      return <p className="cd-agent-row cd-agent-row-status">— {row.text}</p>;
    case "unknown-count":
      return <p className="cd-agent-row cd-agent-row-unknown">unknown update kind: {row.text}</p>;
  }
}

function PermissionDialog({
  card,
  onAnswer,
}: {
  card: ReturnType<typeof permissionCard>;
  onAnswer: (decision: AgentPermissionDecision) => void;
}): JSX.Element {
  return (
    <ModalOverlay className="cd-agent-modal" isOpen isDismissable={false}>
      <Modal className="cd-agent-dialog">
        <Dialog
          aria-labelledby="cd-agent-permission-title"
          aria-describedby="cd-agent-permission-body"
        >
          <Heading slot="title" id="cd-agent-permission-title" className="cd-agent-title">
            Permission: {card.title}
          </Heading>
          <p id="cd-agent-permission-body" className="cd-muted">
            {card.category} ·{" "}
            {card.insideCwd
              ? "adapter reports it inside the session folder"
              : "adapter reports it outside the session folder"}
          </p>
          {card.locations.length === 0 ? null : (
            <ul>
              {card.locations.map((location) => (
                <li key={location}>
                  <code>{location}</code>
                </li>
              ))}
            </ul>
          )}
          {card.denyReason === undefined ? null : (
            <p className="cd-agent-warning">{card.denyReason}</p>
          )}
          <div className="cd-agent-actions">
            {card.decisions.map((entry) => (
              <button
                type="button"
                key={entry.decision}
                className="cd-button"
                aria-keyshortcuts={entry.hint}
                onClick={() => onAnswer(entry.decision)}
              >
                {entry.label} ({entry.hint})
              </button>
            ))}
          </div>
          <p className="cd-muted">
            The engine chooses the adapter's option by kind; this panel never sends an option id.
          </p>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function RouteLabel({ route }: { route: PolicyRoute }): JSX.Element {
  return (
    <span className="cd-agent-route" data-route={route}>
      {ROUTE_LABELS[route]}
    </span>
  );
}
