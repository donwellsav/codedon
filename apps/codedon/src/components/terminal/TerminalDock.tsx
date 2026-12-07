/**
 * The terminal dock panel (phase B8.2).
 *
 * `TerminalDock` is the app-level surface: it owns the tab set (durable `term-<ULID>` sessions in a
 * presentation tree), the launcher, the paste-guard / restore / needs-you / transcript dialogs, the
 * captured-output search and the side-tab layout. It mounts in the shared bottom dock, so there is
 * one panel container in the product, not a second one.
 *
 * What is real here and what is not, stated once:
 *
 * - the PTY is the daemon's; this panel attaches/detaches and never owns a process;
 * - a saved layout + tail is offered back by an explicit **Restore terminals?** prompt (nothing is
 *   relaunched automatically); the prompt says "the processes are gone" when the daemon no longer
 *   holds the session;
 * - the search, the transcript and the mirror run over the **captured output**, not a VT
 *   re-render; the UI says so;
 * - the launcher's agent rows run the CLI without invented flags, and Resume is offered only where
 *   the CLI documents it.
 */
import {
  Button,
  Dialog,
  Heading,
  Input,
  Label,
  Modal,
  ModalOverlay,
  Text,
  TextField,
  ToggleButton,
} from "react-aria-components";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { useCommandClient, useShellState } from "../useShell";
import type {
  FallbackJournalRow,
  FallbackPromotion,
  FallbackRestore,
  TerminalBackend,
  TerminalFallbackState,
  TerminalTranscript,
} from "../../lib/api/transport";
import {
  terminalDetach,
  terminalFallbackPromote,
  terminalFallbackRestore,
  terminalFallbackState,
  terminalKill,
  terminalList,
  terminalStartDaemon,
  terminalTranscript,
  terminalWrite,
  terminalBackend,
} from "../../lib/api/transport";
import { judge, withoutLastBreak } from "../../lib/terminal/pasteGuard";
import { parseArgvLine } from "../../lib/terminal/argv";
import {
  CONTROL_ENV_FALLBACK_HELP,
  CONTROL_ENV_HELP,
  CONTROL_ENV_TAB_HINT,
  controlEnvStatus,
} from "../../lib/terminal/controlEnv";
import { argvLine, presetDetectionLine } from "../../lib/agent/workflow";
import type { AgentReceiptDraftResponse } from "../../lib/agent/wire";
import {
  AGENT_SKIP_NOTE,
  ALT_SCREEN_SKIP_NOTE,
  captureLayout,
  parseLayout,
  PROCESSES_GONE_BANNER,
  restorePlan,
  restoreSummary,
  serializeLayout,
  type LayoutTabInput,
  type PersistedLayout,
  type RestoreRow,
} from "../../lib/terminal/layout";
import {
  DEFAULT_GEOMETRY,
  newTermSessionId,
  removeLeaf,
  sessions as treeSessions,
  singlePaneTab,
  splitLeaf,
  type PaneNode,
  type PaneTree,
  type SplitDirection,
} from "../../lib/terminal/panes";
import {
  defaultLabel,
  inboxBadge,
  inboxRows,
  launcherRows,
  presetLauncherRows,
  presetResumeRow,
  recentLauncherRows,
  paneStatusLine,
  resolveTabLayout,
  sideListTarget,
  sideTabAccessibleName,
  sideTabRows,
  statusDot,
  statusFromSession,
  statusWord,
  statusWordWithSource,
  tabForKey,
  unfocusedNotice,
  type InboxRow,
  type LauncherRow,
  type PaneStatus,
  type PresetLaunchRow,
  type TerminalKind,
  type TerminalSessionFacts,
  type TerminalTabModel,
} from "../../lib/terminal/session";
import {
  attentionLine,
  attentionStatus,
  fallbackAttention,
  fallbackRestoreRows,
  journalLabel,
  journalPolicyLine,
  liveFallbackSessions,
  reopenLaunch,
  restorableJournals,
  type FallbackRestoreRow,
} from "../../lib/terminal/fallback";
import { searchSummary, searchText } from "../../lib/terminal/text";
import { FallbackScrollback } from "./FallbackScrollback";
import { PasteGuardDialog } from "./PasteGuardDialog";
import { TerminalPane, type PaneSearchHandle, type PendingPaste } from "./TerminalPane";

/** The storage key of the persisted layout (versioned; the rules live in `layout.ts`). */
export const TERMINAL_LAYOUT_KEY = "codedon:terminal-layout/v1";

/** One open tab: its presentation model plus the pane tree. */
interface OpenTab {
  model: TerminalTabModel;
  tree: PaneTree;
  cwd?: string | undefined;
  command?: string | undefined;
  /** The verbatim argv the tab was launched with (`exec-argv-v1`), when it has one. */
  argv?: string[] | undefined;
  /** Extra environment variables the tab's PTY inherits. */
  env?: Record<string, string> | undefined;
  preset?: string | undefined;
  seedText?: string | undefined;
  /**
   * A read-only fallback journal tab: no process, no attach, no input. It renders the persisted
   * scrollback and offers Reopen (a fresh session). Such a tab is never persisted as a live layout.
   */
  readOnly?: {
    journal: FallbackJournalRow;
    text: string;
    note: string;
    truncated: boolean;
  };
}

type DialogState =
  | { kind: "none" }
  | { kind: "launcher" }
  | { kind: "inbox"; rows: InboxRow[] }
  | { kind: "restore"; rows: RestoreRow[] }
  | { kind: "fallback-restore"; rows: FallbackRestoreRow[] }
  | {
      kind: "paste";
      pending: PendingPaste;
      reason: string;
      sendText: string;
      tabLabel: string;
    }
  | {
      kind: "transcript";
      fileName: string;
      text: string;
      truncated: boolean;
      altScreenSeen: boolean;
    }
  | { kind: "rename"; tabId: string; value: string }
  | { kind: "draft"; draft: AgentReceiptDraftResponse["draft"] }
  | { kind: "save-error"; message: string };

function readStoredLayout(): PersistedLayout | null {
  try {
    return parseLayout(window.localStorage.getItem(TERMINAL_LAYOUT_KEY));
  } catch {
    return null;
  }
}

function storeLayout(layout: PersistedLayout): void {
  try {
    window.localStorage.setItem(TERMINAL_LAYOUT_KEY, serializeLayout(layout));
  } catch {
    // A full/denied webview store is not a terminal failure: the layout simply is not offered back.
  }
}

function actionWord(action: RestoreRow["action"]): string {
  switch (action) {
    case "reattach":
      return "Reattach";
    case "reopen":
      return "Reopen";
    case "resume":
      return "Resume";
    case "relaunch":
      return "Relaunch";
    case "skip":
      return "Skip";
  }
}

/** The panel. */
export function TerminalDock(): React.JSX.Element {
  const state = useShellState();
  const client = useCommandClient();
  const workspace =
    state.workspaces.items.find((candidate) => candidate.id === state.activeWorkspace) ??
    state.workspaces.items[0];
  const workspaceId = workspace?.id;
  const initialCwd = workspace?.root.path;

  const [tabs, setTabs] = useState<OpenTab[]>([]);
  const [activeTabId, setActiveTabId] = useState<string | null>(null);
  const [backend, setBackend] = useState<TerminalBackend | null>(null);
  const [backendError, setBackendError] = useState<string | null>(null);
  const [facts, setFacts] = useState<TerminalSessionFacts[]>([]);
  const [dialog, setDialog] = useState<DialogState>({ kind: "none" });
  const [statuses, setStatuses] = useState<Record<string, PaneStatus>>({});
  const [search, setSearch] = useState<{ open: boolean; query: string; current: number }>({
    open: false,
    query: "",
    current: 1,
  });
  const [harnesses, setHarnesses] = useState<LauncherRow[]>([]);
  const [detectionLine, setDetectionLine] = useState<string | null>(null);
  const [launcherBusy, setLauncherBusy] = useState(false);
  const [customArgv, setCustomArgv] = useState("");
  const [customError, setCustomError] = useState<string | null>(null);
  const [restoreOffered, setRestoreOffered] = useState(false);
  const [announcement, setAnnouncement] = useState("Terminal panel ready.");
  const [notices, setNotices] = useState<string[]>([]);
  const [daemonStarting, setDaemonStarting] = useState(false);
  const [fallback, setFallback] = useState<TerminalFallbackState | null>(null);
  const [fallbackError, setFallbackError] = useState<string | null>(null);
  const [relaunching, setRelaunching] = useState<string | null>(null);
  const [paneEpoch, setPaneEpoch] = useState(0);
  const [sideFocusRequest, setSideFocusRequest] = useState<{ target: string; seq: number } | null>(
    null,
  );
  const sideFocusSeq = useRef(0);
  const notified = useRef(new Set<string>());
  const mirrors = useRef(new Map<string, string>());
  const mirrorsVersion = useRef(0);
  const searchHandles = useRef(new Map<string, PaneSearchHandle>());
  const searchInput = useRef<HTMLInputElement | null>(null);
  const sideRowRefs = useRef(new Map<string, HTMLElement | null>());

  const activeTab = tabs.find((tab) => tab.model.tabId === activeTabId) ?? null;
  const agentTabs = tabs.filter((tab) => tab.model.kind !== "shell");
  const focusedSession = activeTab ? (treeSessions(activeTab.tree)[0] ?? null) : null;
  const focusedStatus = focusedSession ? statuses[focusedSession] : undefined;
  const requestedFocus =
    facts.find((fact) => fact.focused === true && fact.sessionId !== focusedSession) ?? null;
  const inbox = useMemo(
    () =>
      inboxRows(
        tabs.map((tab) => tab.model),
        facts,
      ),
    [tabs, facts],
  );
  const badge = inboxBadge(inbox);
  const layout = useMemo(() => resolveTabLayout(tabs.length, 1200, "auto"), [tabs.length]);
  // The capture-phase key handler is re-registered on every state change, but a chord pressed in the
  // same frame as a restore/render must still see the *current* gate values (dialog, layout, tabs).
  // Refs avoid acting on a listener closure that was registered one render earlier.
  const dialogRef = useRef(dialog);
  dialogRef.current = dialog;
  const layoutRef = useRef(layout);
  layoutRef.current = layout;
  const activeTabIdRef = useRef(activeTabId);
  activeTabIdRef.current = activeTabId;

  // A chord that selects a side row asks for DOM focus here. The newly active pane focuses its
  // xterm grid on activation (asynchronously, after its attach resolves), so the request re-asserts
  // the row focus for a short window; the last writer is the side list, as the chord intends.
  useEffect(() => {
    const request = sideFocusRequest;
    if (request === null) return;
    const timers = Array.from({ length: 12 }, (_unused, index) =>
      window.setTimeout(() => {
        const element = sideRowRefs.current.get(request.target);
        if (element !== null && element !== undefined && document.activeElement !== element) {
          element.focus();
        }
      }, index * 20),
    );
    return () => {
      for (const timer of timers) window.clearTimeout(timer);
    };
  }, [sideFocusRequest]);

  // Phase B8.8: one toast/log line when an agent/app tab needs a human or finishes while its tab
  // is not focused, deduped per tab and status kind by `unfocusedNotice` (a polling status cannot
  // raise twice for the same state). It is one line per raise, never a loop.
  useEffect(() => {
    for (const tab of tabs) {
      const notice = unfocusedNotice(tab.model, activeTabId);
      if (notice === null || notified.current.has(notice.key)) continue;
      notified.current.add(notice.key);
      setNotices((previous) => [notice.line, ...previous].slice(0, 3));
      void client.notificationShow({ title: notice.title, body: notice.line }).catch(() => {
        // An OS refusal is a state, not an error; the in-panel notice already said it.
      });
    }
    if (tabs.length === 0) {
      notified.current.clear();
    }
  }, [activeTabId, client, tabs]);
  const focusedMirror = focusedSession ? (mirrors.current.get(focusedSession) ?? "") : "";
  const hits = useMemo(
    () => (search.open ? searchText(focusedMirror, search.query) : []),
    [focusedMirror, search.open, search.query],
  );

  // ── backend diagnostics and the daemon's session facts ────────────────────────────────────
  useEffect(() => {
    let cancelled = false;
    void terminalBackend()
      .then((value) => {
        if (!cancelled) setBackend(value);
      })
      .catch((error: unknown) => {
        if (!cancelled) setBackendError(errorMessage(error));
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const refreshFacts = useCallback(async (): Promise<TerminalSessionFacts[]> => {
    try {
      const rows = await terminalList(true, workspaceId);
      const mapped: TerminalSessionFacts[] = rows.map((row) => ({
        sessionId: row.sessionId,
        isAlive: row.isAlive,
        state: row.state,
        ...(row.exitCode === undefined ? {} : { exitCode: row.exitCode }),
        ...(row.declaredStatus === undefined ? {} : { declaredStatus: row.declaredStatus }),
        statusSource: row.statusSource,
        ...(row.cwd === undefined ? {} : { cwd: row.cwd }),
        commandLine: row.commandLine,
        cols: row.cols,
        rows: row.rows,
        ...(row.focused === true ? { focused: true } : {}),
      }));
      setFacts(mapped);
      return mapped;
    } catch {
      return [];
    }
  }, [workspaceId]);

  // The fallback's own facts: live in-process sessions (with the heuristic-labelled attention fact
  // and journal counters) and the journals left by a previous run. A failure is a state, not an
  // invented list.
  const refreshFallback = useCallback(async (): Promise<TerminalFallbackState | null> => {
    try {
      const state = await terminalFallbackState();
      setFallback(state);
      setFallbackError(null);
      return state;
    } catch (failure) {
      setFallbackError(errorMessage(failure));
      return null;
    }
  }, []);

  // ── the restore offer: read the record, match against the daemon, ask before launching ───
  useEffect(() => {
    let cancelled = false;
    const boot = async (): Promise<void> => {
      const stored = readStoredLayout();
      const daemonSessions = await refreshFacts();
      const fallbackState = await refreshFallback();
      if (cancelled) return;
      if (stored !== null && stored.tabs.length > 0) {
        const rows = restorePlan(
          stored,
          daemonSessions.map((row) => ({
            sessionId: row.sessionId,
            isAlive: row.isAlive,
            ...(row.exitCode === undefined ? {} : { exitCode: row.exitCode }),
            ...(row.cwd === undefined ? {} : { cwd: row.cwd }),
            commandLine: row.commandLine,
          })),
        );
        if (rows.length > 0) {
          setRestoreOffered(true);
          setDialog({ kind: "restore", rows });
          setAnnouncement("A saved terminal layout is available to restore.");
          return;
        }
      }
      // A previous app instance's fallback journals survive: offer their read-only scrollback.
      // Nothing is relaunched automatically, and the offer says the processes are gone.
      const recovered = fallbackRestoreRows(fallbackState);
      if (recovered.length > 0) {
        setDialog({ kind: "fallback-restore", rows: recovered });
        setAnnouncement(
          "Fallback terminal output from a previous run is available as read-only scrollback.",
        );
        return;
      }
      addTab({ kind: "shell" });
    };
    void boot();
    return () => {
      cancelled = true;
    };
    // The boot offer runs once per panel mount; addTab is stable in behaviour (see below).
  }, []);

  // Poll the daemon's facts and the fallback state while the panel is mounted so the status model,
  // the heuristic attention flag and the inbox are live.
  useEffect(() => {
    const timer = window.setInterval(() => {
      void refreshFacts();
      void refreshFallback();
    }, 4000);
    return () => window.clearInterval(timer);
  }, [refreshFacts, refreshFallback]);

  // Derive the tab statuses from the daemon's facts (declared status first, then facts), then merge
  // the fallback's documented attention heuristic. A heuristic flag can raise a live tab to
  // `attention`/`heuristic`; it can never turn a certain exited/done status into attention.
  useEffect(() => {
    setTabs((current) => {
      let changed = false;
      const next = current.map((tab) => {
        if (tab.readOnly !== undefined) return tab;
        const fact = facts.find((row) => row.sessionId === tab.model.sessionId);
        if (fact === undefined) return tab;
        const derived = statusFromSession(fact);
        const merged = attentionStatus(derived, fallbackAttention(fallback, tab.model.sessionId));
        if (merged.status === tab.model.status && merged.source === tab.model.statusSource) {
          return tab;
        }
        changed = true;
        return {
          ...tab,
          model: { ...tab.model, status: merged.status, statusSource: merged.source },
        };
      });
      return changed ? next : current;
    });
  }, [facts, fallback]);

  // ── persistence: bounded identity + tail, written debounced on every change ───────────────
  const persistTimer = useRef<number | null>(null);
  const persist = useCallback(
    (latest: OpenTab[]) => {
      if (persistTimer.current !== null) window.clearTimeout(persistTimer.current);
      persistTimer.current = window.setTimeout(() => {
        // Read-only journal tabs are history, not live sessions: they are never written back as a
        // layout to reattach (and the persisted active tab always names a live tab).
        const live = latest.filter((tab) => tab.readOnly === undefined);
        const inputs: LayoutTabInput[] = live.map((tab) => ({
          tabId: tab.model.tabId,
          sessionId: tab.model.sessionId,
          label: tab.model.label,
          kind: tab.model.kind,
          ...(tab.preset === undefined ? {} : { preset: tab.preset }),
          ...(tab.cwd === undefined ? {} : { cwd: tab.cwd }),
          ...(tab.command === undefined ? {} : { command: tab.command }),
          ...(tab.argv === undefined ? {} : { argv: [...tab.argv] }),
          rawTail: mirrors.current.get(tab.model.sessionId) ?? "",
          altScreenSeen: false,
        }));
        const persistedActive =
          live.find((tab) => tab.model.tabId === activeTabId)?.model.tabId ?? live[0]?.model.tabId;
        storeLayout(captureLayout(inputs, new Date(), persistedActive));
      }, 300);
    },
    [activeTabId],
  );

  useEffect(() => {
    persist(tabs);
    return () => {
      if (persistTimer.current !== null) window.clearTimeout(persistTimer.current);
    };
  }, [persist, tabs]);

  useEffect(() => {
    // Detach on unmount: a daemon keeps every session (reopening the dock reattaches it); a fallback
    // session is closed when its last subscriber detaches — the journal keeps its output, so the
    // fallback history can still offer read-only scrollback / Reopen. A read-only journal tab has no
    // session to detach.
    return () => {
      for (const tab of tabsRef.current) {
        if (tab.readOnly !== undefined) continue;
        void terminalDetach(tab.model.sessionId).catch(() => undefined);
      }
    };
  }, []);
  const tabsRef = useRef<OpenTab[]>([]);
  tabsRef.current = tabs;

  // ── tab operations ────────────────────────────────────────────────────────────────────────
  const addTab = useCallback(
    (options: {
      kind: TerminalKind;
      preset?: string | undefined;
      label?: string | undefined;
      cwd?: string | undefined;
      command?: string | undefined;
      argv?: string[] | undefined;
      env?: Record<string, string> | undefined;
      sessionId?: string | undefined;
      seedText?: string | undefined;
    }) => {
      const sessionId = options.sessionId ?? newTermSessionId();
      const cwd = options.cwd ?? initialCwd;
      // A launcher row's label comes from its argv[0] when it has a verbatim argv (the command
      // string is deliberately unset then: the two exec forms are mutually exclusive).
      const argvLabel = options.argv?.[0];
      const label =
        options.label ??
        defaultLabel(options.command ?? argvLabel ?? options.preset ?? "terminal", cwd);
      const tabId = `tab-${newTermSessionId().slice(5)}`;
      const model: TerminalTabModel = {
        tabId,
        sessionId,
        label,
        kind: options.kind,
        ...(options.preset === undefined ? {} : { preset: options.preset }),
        ...(cwd === undefined ? {} : { cwd }),
        ...(options.command === undefined ? {} : { command: options.command }),
        status: "starting",
        statusSource: "derived",
      };
      const tab: OpenTab = {
        model,
        tree: singlePaneTab(tabId, sessionId, DEFAULT_GEOMETRY),
        ...(cwd === undefined ? {} : { cwd }),
        ...(options.command === undefined ? {} : { command: options.command }),
        ...(options.argv === undefined ? {} : { argv: [...options.argv] }),
        ...(options.env === undefined ? {} : { env: { ...options.env } }),
        ...(options.preset === undefined ? {} : { preset: options.preset }),
        ...(options.seedText === undefined ? {} : { seedText: options.seedText }),
      };
      setTabs((current) => [...current, tab]);
      setActiveTabId(tabId);
      return tab;
    },
    [initialCwd],
  );

  // ── the fallback journal: read-only scrollback + Reopen + Promote ─────────────────────────
  //
  // A journal is history: it is opened as a read-only tab (no attach, no input), and Reopen starts a
  // **fresh** session from the recorded argv/cwd/env. Nothing here claims a reattach.
  const addReadOnlyTab = useCallback((restore: FallbackRestore) => {
    const journal = restore.journal;
    const label = journalLabel(journal);
    const tabId = `tab-${newTermSessionId().slice(5)}`;
    const model: TerminalTabModel = {
      tabId,
      sessionId: journal.sessionId,
      label,
      kind: "shell",
      status: "unknown",
      statusSource: "derived",
    };
    const tab: OpenTab = {
      model,
      tree: singlePaneTab(tabId, journal.sessionId, DEFAULT_GEOMETRY),
      readOnly: {
        journal,
        text: restore.text,
        note: restore.note,
        truncated: restore.textTruncated,
      },
    };
    setTabs((current) => [...current, tab]);
    setActiveTabId(tabId);
    return tab;
  }, []);

  const restoreScrollback = useCallback(
    async (row: FallbackJournalRow) => {
      try {
        const restore = await terminalFallbackRestore(row.sessionId);
        addReadOnlyTab(restore);
        setDialog({ kind: "none" });
        setAnnouncement(
          `Read-only journal scrollback for ${journalLabel(restore.journal)} — the process is gone.`,
        );
      } catch (failure) {
        setAnnouncement(`Journal unavailable: ${errorMessage(failure)}`);
      }
    },
    [addReadOnlyTab],
  );

  const reopenFromJournal = useCallback(
    (journal: FallbackJournalRow) => {
      // Reopen keeps the launch exactly: the recorded argv (or legacy command), cwd and env.
      addTab({ kind: "shell", label: journalLabel(journal), ...reopenLaunch(journal) });
      // The history tab for this journal is replaced by the fresh session's tab.
      setTabs((current) =>
        current.filter(
          (tab) =>
            tab.readOnly === undefined || tab.readOnly.journal.sessionId !== journal.sessionId,
        ),
      );
      setDialog({ kind: "none" });
      setAnnouncement(
        `Reopened ${journalLabel(journal)} as a fresh session with the recorded argv, cwd and environment; the old process is gone.`,
      );
    },
    [addTab],
  );

  const openFallbackHistory = useCallback(() => {
    setDialog({ kind: "fallback-restore", rows: fallbackRestoreRows(fallback) });
  }, [fallback]);

  // One-click Promote: the shell creates a NEW daemon session with the same argv/cwd/env and only
  // then ends the fallback PTY. A failure keeps the fallback running and says exactly why.
  const relaunchInDaemon = useCallback(
    async (sessionId: string) => {
      setRelaunching(sessionId);
      try {
        const promotion: FallbackPromotion = await terminalFallbackPromote(sessionId);
        const previous = tabsRef.current.find(
          (tab) => tab.readOnly === undefined && tab.model.sessionId === sessionId,
        );
        addTab({
          kind: previous?.model.kind ?? "shell",
          ...(previous === undefined ? {} : { label: previous.model.label }),
          sessionId: promotion.sessionId,
          ...(promotion.cwd === null || promotion.cwd === undefined ? {} : { cwd: promotion.cwd }),
          ...(promotion.argv === null || promotion.argv === undefined
            ? {}
            : { argv: [...promotion.argv] }),
          ...(promotion.command === null || promotion.command === undefined
            ? {}
            : { command: promotion.command }),
          ...(promotion.env === null || promotion.env === undefined
            ? {}
            : { env: { ...promotion.env } }),
          ...(previous?.preset === undefined ? {} : { preset: previous.preset }),
        });
        setTabs((current) =>
          current.filter((tab) => tab.readOnly !== undefined || tab.model.sessionId !== sessionId),
        );
        setAnnouncement(promotion.line);
        void refreshFallback();
        void refreshFacts();
        try {
          setBackend(await terminalBackend());
        } catch {
          // The promote already said what happened; a diagnostics refresh failure changes nothing.
        }
      } catch (failure) {
        setAnnouncement(
          `Relaunch in the daemon failed: ${errorMessage(failure)} The fallback session was left running.`,
        );
      } finally {
        setRelaunching(null);
      }
    },
    [addTab, refreshFacts, refreshFallback],
  );

  // One-click recovery when the diagnostics reported no daemon: re-run the shell's attach-or-spawn
  // probe. If it still fails, the exact reason is shown; a live in-process fallback session is never
  // dropped (new sessions use the daemon, the old panes stay in-process).
  const startDaemon = useCallback(async () => {
    setDaemonStarting(true);
    try {
      const status = await terminalStartDaemon();
      setBackend(status);
      if (status.backend === "daemon") {
        setBackendError(null);
        if ((backend?.inProcessSessions ?? 0) === 0) {
          // Nothing was open in the fallback: remount so panes reattach their durable sessions.
          setPaneEpoch((current) => current + 1);
        }
        setAnnouncement(
          "Terminal daemon started; new terminals are durable. In-process fallback panes keep running; Relaunch in the daemon moves one over.",
        );
        void refreshFacts();
        void refreshFallback();
        if (tabsRef.current.length === 0) addTab({ kind: "shell" });
      } else {
        setAnnouncement(`terminal daemon still unavailable: ${status.line}`);
      }
    } catch (failure) {
      setBackendError(errorMessage(failure));
    } finally {
      setDaemonStarting(false);
    }
  }, [addTab, backend?.inProcessSessions, refreshFacts, refreshFallback]);

  const closePane = useCallback((sessionId: string) => {
    const tab = tabsRef.current.find((candidate) =>
      treeSessions(candidate.tree).includes(sessionId),
    );
    if (tab === undefined) return;
    // A read-only journal tab has no process to kill.
    if (tab.readOnly === undefined) {
      void terminalKill(sessionId).catch(() => undefined);
    }
    setTabs((current) => {
      const next: OpenTab[] = [];
      for (const candidate of current) {
        if (candidate.model.tabId !== tab.model.tabId) {
          next.push(candidate);
          continue;
        }
        const tree: PaneTree = structuredClone(candidate.tree);
        removeLeaf(tree, sessionId);
        const remaining = treeSessions(tree);
        if (remaining.length === 0) continue;
        next.push({ ...candidate, tree });
      }
      return next;
    });
    setActiveTabId((current) => {
      if (current !== tab.model.tabId) return current;
      const remainingTabs = tabsRef.current.filter(
        (candidate) => candidate.model.tabId !== tab.model.tabId,
      );
      return remainingTabs[0]?.model.tabId ?? null;
    });
  }, []);

  const splitPane = useCallback(
    (direction: SplitDirection) => {
      const tab = tabsRef.current.find((candidate) => candidate.model.tabId === activeTabId);
      if (tab === undefined) return;
      // A read-only journal tab cannot be split: there is no process, and a split would create a
      // new live session inside a history view.
      if (tab.readOnly !== undefined) return;
      const target = treeSessions(tab.tree)[0];
      if (target === undefined) return;
      const sessionId = newTermSessionId();
      const tree: PaneTree = structuredClone(tab.tree);
      if (!splitLeaf(tree, target, direction, 0.5, sessionId)) return;
      setTabs((current) =>
        current.map((candidate) =>
          candidate.model.tabId === tab.model.tabId ? { ...candidate, tree } : candidate,
        ),
      );
      setAnnouncement(
        `Split ${direction === "horizontal" ? "right" : "down"}; new session ${sessionId}.`,
      );
    },
    [activeTabId],
  );

  const renameTab = useCallback((tabId: string, label: string) => {
    const cleaned = label
      // eslint-disable-next-line no-control-regex -- control characters are exactly what is stripped
      .replace(/[\u0000-\u001f]/g, "")
      .replace(/\s+/g, " ")
      .trim()
      .slice(0, 48);
    setTabs((current) =>
      current.map((tab) =>
        tab.model.tabId === tabId
          ? {
              ...tab,
              model: { ...tab.model, label: cleaned.length > 0 ? cleaned : tab.model.label },
            }
          : tab,
      ),
    );
  }, []);

  const launchRow = useCallback(
    (row: LauncherRow) => {
      if (row.disabledReason !== undefined) return;
      if (row.id === "custom:argv" || row.id === "custom:shell") {
        const parsed = parseArgvLine(customArgv);
        if (!parsed.ok) {
          setCustomError(parsed.message);
          return;
        }
        if (parsed.values.length === 0) {
          setCustomError("Type the command first.");
          return;
        }
        if (row.id === "custom:shell") {
          // The shell row is the documented platform-shell form: the typed line is a command line,
          // not an argv array, and it is the only launcher action that intentionally uses a shell.
          addTab({
            kind: "shell",
            label: parsed.values[0] ?? "custom",
            command: customArgv.trim(),
          });
          setDialog({ kind: "none" });
          return;
        }
        addTab({
          kind: "shell",
          label: parsed.values[0] ?? "custom",
          argv: parsed.values,
        });
        setDialog({ kind: "none" });
        return;
      }
      addTab({
        kind: row.kind,
        label: row.label,
        ...(row.preset === undefined ? {} : { preset: row.preset }),
        // The launcher runs the row's argv **verbatim** (terminald minor-4 `exec-argv-v1`); no
        // shell-quoted command line is built or sent. An empty argv is a plain platform shell.
        ...(row.argv.length === 0 ? {} : { argv: [...row.argv] }),
      });
      setDialog({ kind: "none" });
    },
    [addTab, customArgv],
  );

  const openLauncher = useCallback(
    async (refresh = false) => {
      setCustomError(null);
      setDialog({ kind: "launcher" });
      setLauncherBusy(true);
      try {
        const presetResponse = await client.agentPresets({
          ...(workspaceId === undefined ? {} : { workspace: workspaceId }),
          ...(refresh ? { refresh: true } : {}),
        });
        setDetectionLine(presetDetectionLine(presetResponse));
        const stored = readStoredLayout();
        const recent = recentLauncherRows(
          (stored?.tabs ?? []).map((tab) => ({
            label: tab.label,
            kind: tab.kind,
            ...(tab.argv === undefined ? {} : { argv: tab.argv }),
            ...(tab.command === undefined ? {} : { command: tab.command }),
          })),
        );
        const presets: PresetLaunchRow[] = presetResponse.presets
          .filter((preset) => preset.id !== "custom")
          .map((preset) => ({
            id: preset.id,
            label: preset.name,
            program: preset.program,
            ...(preset.path === undefined ? {} : { path: preset.path }),
            detected: preset.detected,
            ...(preset.version === undefined ? {} : { version: preset.version }),
            versionTimeout: preset.version_timeout,
            argsDefault: preset.args_default,
            ...(preset.launch_argv.length === 0 ? {} : { launchArgv: preset.launch_argv }),
            mcpWired: preset.mcp_wired,
            ...(preset.mcp_config_file === undefined
              ? {}
              : { mcpConfigFile: preset.mcp_config_file }),
            resumeArgv: preset.resume.argv,
            resumeMode: preset.resume.mode,
          }));
        const rows = presetLauncherRows(presets, recent);
        // The documented resume rows sit beside the launch rows (the engine's own argv only).
        const resumeRows = presets
          .map((preset) => presetResumeRow(preset))
          .filter((row): row is LauncherRow => row !== undefined);
        if (resumeRows.length > 0) {
          const at = rows.findIndex((row) => row.group === "apps");
          rows.splice(at < 0 ? rows.length : at, 0, ...resumeRows);
        }
        setHarnesses(rows);
      } catch (failure) {
        // An engine refusal is a state, not an invented list: say why and keep the shell/custom rows.
        setDetectionLine(
          `detection failed: ${failure instanceof Error ? failure.message : String(failure)}`,
        );
        setHarnesses(launcherRows([]));
      } finally {
        setLauncherBusy(false);
      }
    },
    [client, workspaceId],
  );

  // The Agents panel's launcher request arrives only after this dock has mounted (AppShell flips the
  // dock tab first), so the listener is registered before the event fires.
  useEffect(() => {
    const onOpen = (): void => void openLauncher();
    window.addEventListener("codedon:terminal-open-launcher", onOpen);
    return () => {
      window.removeEventListener("codedon:terminal-open-launcher", onOpen);
    };
  }, [openLauncher]);

  const openInbox = useCallback(() => {
    setDialog({
      kind: "inbox",
      rows: inboxRows(
        tabs.map((tab) => tab.model),
        facts,
      ),
    });
  }, [facts, tabs]);

  // Phase B8.8: the receipt bridge over an exited agent tab. It sends the tab's command/cwd/exit
  // code and the captured mirror; the engine hashes the bounded output and returns a **draft**.
  const collectDraft = useCallback(() => {
    if (activeTab === null || workspaceId === undefined) return;
    const stuck = activeTab.model.status === "exited" || activeTab.model.status === "done";
    if (!stuck) return;
    const fact = facts.find((row) => row.sessionId === activeTab.model.sessionId);
    const output = treeSessions(activeTab.tree)
      .map((session) => mirrors.current.get(session) ?? "")
      .join("");
    void (async () => {
      try {
        const response = await client.agentReceiptDraft({
          workspace: workspaceId,
          command: activeTab.command ?? activeTab.model.label,
          ...(activeTab.model.cwd === undefined ? {} : { cwd: activeTab.model.cwd }),
          exit_code: fact?.exitCode ?? 0,
          output,
        });
        setDialog({ kind: "draft", draft: response.draft });
      } catch (failure) {
        setAnnouncement(
          failure instanceof Error ? failure.message : "the receipt draft was refused",
        );
      }
    })();
  }, [activeTab, client, facts, workspaceId]);

  const focusOrReattach = useCallback(
    async (row: InboxRow) => {
      if (row.tabId !== undefined) {
        setActiveTabId(row.tabId);
        setDialog({ kind: "none" });
        return;
      }
      const fact = facts.find((candidate) => candidate.sessionId === row.sessionId);
      if (fact !== undefined && fact.isAlive) {
        addTab({
          kind: row.kind,
          label: row.label,
          sessionId: row.sessionId,
          ...(fact.cwd === undefined ? {} : { cwd: fact.cwd }),
        });
        setDialog({ kind: "none" });
        return;
      }
      // Exited: open its last output from the daemon's bounded recording.
      try {
        const transcript = await terminalTranscript(row.sessionId);
        addTab({
          kind: row.kind,
          label: row.label,
          sessionId: row.sessionId,
          seedText: transcript.text,
        });
      } catch {
        addTab({ kind: row.kind, label: row.label, sessionId: row.sessionId });
      }
      setDialog({ kind: "none" });
    },
    [addTab, facts],
  );

  const applyRestore = useCallback(
    (rows: readonly RestoreRow[]) => {
      for (const row of rows) {
        if (row.action === "skip") continue;
        if (row.action === "reattach" || row.action === "reopen") {
          addTab({
            kind: row.kind,
            label: row.label,
            sessionId: row.sessionId,
            ...(row.action === "reopen" && row.tail.length > 0 ? { seedText: row.tail } : {}),
          });
          continue;
        }
        // Resume/relaunch start a fresh PTY. The persisted verbatim argv is restored when the
        // record carries one (a launcher row's exact argv); otherwise the same kind/label reopens
        // and the user picks the agent from the launcher. No flag is invented here.
        addTab({
          kind: row.kind,
          label: row.label,
          ...(row.kind === "agent" ? { preset: agentPresetFromLabel(row.label) } : {}),
          ...(row.argv === undefined || row.action === "resume" ? {} : { argv: [...row.argv] }),
        });
      }
      setDialog({ kind: "none" });
      setAnnouncement(restoreSummary(rows));
    },
    [addTab],
  );

  const applySkipAll = useCallback((rows: readonly RestoreRow[]) => {
    setDialog({ kind: "none" });
    setAnnouncement(restoreSummary(rows.map((row) => ({ ...row, action: "skip" as const }))));
  }, []);

  // ── paste guard ────────────────────────────────────────────────────────────────────────────
  const requestPaste = useCallback((raw: PendingPaste) => {
    // The judge is the real rule, with the bracketed-paste mode the pane read when the paste
    // arrived; nothing about a guard refusal is guessed from the renderer.
    const decision = judge(raw.text, raw.bracketedPaste);
    if (decision.kind === "send") {
      void terminalWrite(raw.sessionId, decision.text).catch(() => undefined);
      return;
    }
    const tab = tabsRef.current.find((candidate) =>
      treeSessions(candidate.tree).includes(raw.sessionId),
    );
    setDialog({
      kind: "paste",
      pending: raw,
      reason: decision.reason,
      // Without bracketed paste the paste's final line break is stripped so the last line waits;
      // with bracketed paste the program framed the break itself, so the paste stays exact.
      sendText: raw.bracketedPaste ? decision.text : withoutLastBreak(decision.text).text,
      tabLabel: tab?.model.label ?? "terminal",
    });
  }, []);

  const sendPaste = useCallback((sessionId: string, sendText: string) => {
    void terminalWrite(sessionId, sendText).catch(() => undefined);
    setDialog({ kind: "none" });
    const lines = sendText.split("\n").length;
    setAnnouncement(`Sent ${lines} pasted line${lines === 1 ? "" : "s"}.`);
  }, []);

  // ── transcript ─────────────────────────────────────────────────────────────────────────────
  const saveTranscript = useCallback(async () => {
    if (focusedSession === null) return;
    try {
      const transcript: TerminalTranscript = await terminalTranscript(focusedSession);
      setDialog({
        kind: "transcript",
        fileName: transcript.fileName,
        text: transcript.text,
        truncated: transcript.truncated,
        altScreenSeen: transcript.altScreenSeen,
      });
    } catch (error) {
      setDialog({ kind: "save-error", message: errorMessage(error) });
    }
  }, [focusedSession]);

  const downloadTranscript = useCallback((fileName: string, text: string) => {
    const blob = new Blob([text], { type: "text/plain;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement("a");
    anchor.href = url;
    anchor.download = fileName;
    anchor.rel = "noopener";
    anchor.click();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
    setAnnouncement(`Saved ${fileName}.`);
    setDialog({ kind: "none" });
  }, []);

  // ── search ─────────────────────────────────────────────────────────────────────────────────
  const runSearch = useCallback(
    (query: string, direction: 1 | -1) => {
      const next = searchText(focusedMirror, query);
      const current =
        next.length === 0 ? 1 : ((search.current - 1 + direction + next.length) % next.length) + 1;
      setSearch({ open: true, query, current });
      if (focusedSession !== null) {
        const handle = searchHandles.current.get(focusedSession);
        if (direction === 1) handle?.findNext(query);
        else handle?.findPrevious(query);
      }
    },
    [focusedMirror, focusedSession, search.current],
  );

  // ── keyboard (panel-level; the grid owns the shell's own keys) ─────────────────────────────
  const onShortcut = useCallback(
    (event: KeyboardEvent) => {
      if (event.isComposing) return;
      if (dialogRef.current.kind !== "none") return;
      const target = event.target;
      if (
        target instanceof HTMLElement &&
        (target.tagName === "INPUT" || target.tagName === "TEXTAREA") &&
        !target.classList.contains("xterm-helper-textarea")
      ) {
        return;
      }
      const mod = event.ctrlKey || event.metaKey;
      if (mod && event.shiftKey && event.key.toLowerCase() === "t") {
        event.preventDefault();
        void openLauncher();
        return;
      }
      if (mod && event.shiftKey && event.key.toLowerCase() === "e") {
        event.preventDefault();
        splitPane("horizontal");
        return;
      }
      if (mod && event.shiftKey && event.key.toLowerCase() === "o") {
        event.preventDefault();
        splitPane("vertical");
        return;
      }
      if (mod && event.shiftKey && event.key.toLowerCase() === "w") {
        event.preventDefault();
        if (focusedSession !== null) closePane(focusedSession);
        return;
      }
      if (mod && event.shiftKey && event.key.toLowerCase() === "f") {
        event.preventDefault();
        setSearch({ open: true, query: search.query, current: 1 });
        window.setTimeout(() => searchInput.current?.focus(), 0);
        return;
      }
      if (mod && event.shiftKey && event.key.toLowerCase() === "s") {
        event.preventDefault();
        void saveTranscript();
        return;
      }
      if (event.altKey && event.key.toLowerCase() === "n") {
        event.preventDefault();
        const next = inbox.find((row) => row.bucket === "blocked" || row.bucket === "needs-you");
        if (next !== undefined) void focusOrReattach(next);
        return;
      }
      if (event.key === "F2") {
        event.preventDefault();
        if (activeTab !== null) {
          setDialog({ kind: "rename", tabId: activeTab.model.tabId, value: activeTab.model.label });
        }
        return;
      }
      // Side-list navigation: Alt+Shift+↑/↓ steps the vertical side list (wrapping), one row at a
      // time, and moves DOM focus to the selected row. It is a distinct chord from Alt+1…9, which
      // keep selecting by position; when the list is horizontal the key is left to the terminal.
      if (
        event.altKey &&
        event.shiftKey &&
        layoutRef.current === "vertical" &&
        (event.key === "ArrowUp" || event.key === "ArrowDown")
      ) {
        const currentTabs = tabsRef.current.map((tab) => tab.model);
        const target = sideListTarget(
          currentTabs,
          activeTabIdRef.current,
          event.key === "ArrowUp" ? "up" : "down",
        );
        if (target !== null) {
          event.preventDefault();
          setActiveTabId(target);
          const label = currentTabs.find((tab) => tab.tabId === target)?.label ?? target;
          setAnnouncement(`Side list: ${label}`);
          sideFocusSeq.current += 1;
          setSideFocusRequest({ target, seq: sideFocusSeq.current });
        }
        return;
      }
      if (event.altKey && !event.shiftKey) {
        const tabId = tabForKey(
          tabs.map((tab) => tab.model),
          event.key,
        );
        if (tabId !== null) {
          event.preventDefault();
          setActiveTabId(tabId);
        }
      }
    },
    [
      activeTab,
      activeTabId,
      closePane,
      dialog.kind,
      focusedSession,
      focusOrReattach,
      inbox,
      layout,
      openLauncher,
      saveTranscript,
      search.query,
      splitPane,
      tabs,
    ],
  );

  useEffect(() => {
    // The shortcuts are global while the panel is mounted: the terminal grid owns most keys, so a
    // `section`-scoped handler would miss every chord pressed in the grid (and after a dialog closes,
    // focus is the document body). The owned keys are listed in `onShortcut`; everything else reaches
    // the shell exactly as a real terminal receives it.
    const listener = (event: KeyboardEvent): void => onShortcut(event);
    // Capture phase: the terminal grid (xterm) handles Alt+chords for the shell, and the panel's
    // tab chords must win first, exactly like the old panel's fixed chord namespace.
    window.addEventListener("keydown", listener, true);
    return () => window.removeEventListener("keydown", listener, true);
  }, [onShortcut]);

  // ── render ─────────────────────────────────────────────────────────────────────────────────
  const renderNode = (node: PaneNode): React.JSX.Element => {
    if (node.kind === "leaf") {
      return (
        <TerminalPane
          key={`${node.session}-${paneEpoch}`}
          sessionId={node.session}
          cwd={activeTab?.cwd}
          command={activeTab?.command}
          argv={activeTab?.argv}
          env={activeTab?.env}
          workspace={workspaceId}
          active={node.session === focusedSession}
          {...(node.session === focusedSession && activeTab?.seedText !== undefined
            ? { seedText: activeTab.seedText }
            : {})}
          onStatus={(status) =>
            setStatuses((current) => ({ ...current, [status.sessionId]: status }))
          }
          onMirror={(sessionId, text) => {
            mirrors.current.set(sessionId, text);
            mirrorsVersion.current += 1;
          }}
          onPasteRequest={requestPaste}
          onSearchHandle={(sessionId, handle) => {
            if (handle === null) searchHandles.current.delete(sessionId);
            else searchHandles.current.set(sessionId, handle);
          }}
        />
      );
    }
    return (
      <div
        key={`${node.direction}-${node.ratio}`}
        className={`cd-terminal-split cd-terminal-split-${node.direction}`}
      >
        <div className="cd-terminal-split-cell" style={{ flexGrow: node.ratio }}>
          {renderNode(node.first)}
        </div>
        <div className="cd-terminal-split-cell" style={{ flexGrow: 1 - node.ratio }}>
          {renderNode(node.second)}
        </div>
      </div>
    );
  };

  return (
    <section className="cd-terminal" aria-label="Terminal">
      <header className="cd-terminal-toolbar">
        <div
          className={`cd-terminal-tabstrip cd-terminal-tabstrip-${layout}`}
          role="group"
          aria-label="Terminal tabs"
        >
          {layout === "vertical"
            ? sideTabRows(
                tabs.map((tab) => tab.model),
                activeTabId,
              ).map((row) => (
                <ToggleButton
                  key={row.tabId}
                  className="cd-terminal-tab cd-terminal-side-tab"
                  isSelected={row.active}
                  onPress={() => setActiveTabId(row.tabId)}
                  aria-label={sideTabAccessibleName(row)}
                  ref={(element: HTMLButtonElement | null) => {
                    sideRowRefs.current.set(row.tabId, element);
                  }}
                >
                  <span aria-hidden="true">{row.dot}</span> {row.label}
                  <span className="cd-terminal-tab-status">
                    {statusWordWithSource(row.status, row.statusSource)}
                  </span>
                </ToggleButton>
              ))
            : tabs.map((tab) => (
                <ToggleButton
                  key={tab.model.tabId}
                  className="cd-terminal-tab"
                  isSelected={tab.model.tabId === activeTabId}
                  onPress={() => setActiveTabId(tab.model.tabId)}
                  onDoubleClick={() =>
                    setDialog({ kind: "rename", tabId: tab.model.tabId, value: tab.model.label })
                  }
                  aria-label={`${tab.model.label} (${tab.model.kind}) — ${statusWordWithSource(tab.model.status, tab.model.statusSource)}`}
                  aria-description={tab.model.kind === "shell" ? undefined : CONTROL_ENV_TAB_HINT}
                >
                  <span aria-hidden="true">{statusDot(tab.model.status)}</span> {tab.model.label}
                  <span className="cd-terminal-tab-status">
                    {statusWordWithSource(tab.model.status, tab.model.statusSource)}
                  </span>
                </ToggleButton>
              ))}
        </div>
        {agentTabs.length === 0 ? null : (
          <section className="cd-agents-strip" aria-label="Agent tabs">
            <span className="cd-agents-strip-label">AGENTS</span>
            {agentTabs.map((tab) => (
              <button
                key={tab.model.tabId}
                type="button"
                className="cd-agents-strip-row"
                aria-pressed={tab.model.tabId === activeTabId}
                onClick={() => setActiveTabId(tab.model.tabId)}
                title={CONTROL_ENV_TAB_HINT}
              >
                <span aria-hidden="true">{statusDot(tab.model.status)}</span> {tab.model.label}
                <span className="cd-terminal-tab-status">
                  {statusWordWithSource(tab.model.status, tab.model.statusSource)}
                </span>
              </button>
            ))}
            <button
              type="button"
              className="cd-button"
              aria-label={
                badge === null
                  ? "Sessions that need you"
                  : `Sessions that need you (${inbox.length})`
              }
              onClick={openInbox}
            >
              {badge ?? "Needs you"}
            </button>
          </section>
        )}
        <div className="cd-terminal-actions">
          <Button
            className="cd-button"
            onPress={() => void openLauncher()}
            aria-label="New terminal"
          >
            + New
          </Button>
          <Button
            className="cd-button"
            onPress={() => splitPane("horizontal")}
            aria-label="Split right"
          >
            Split →
          </Button>
          <Button
            className="cd-button"
            onPress={() => splitPane("vertical")}
            aria-label="Split down"
          >
            Split ↓
          </Button>
          <Button
            className="cd-button"
            onPress={() => {
              if (activeTab !== null) {
                setDialog({
                  kind: "rename",
                  tabId: activeTab.model.tabId,
                  value: activeTab.model.label,
                });
              }
            }}
            aria-label="Rename terminal tab"
          >
            Rename
          </Button>
          <Button
            className="cd-button"
            onPress={collectDraft}
            isDisabled={
              activeTab === null ||
              activeTab.model.kind !== "agent" ||
              !(activeTab.model.status === "exited" || activeTab.model.status === "done")
            }
            aria-label="Collect a receipt draft from the exited agent tab (a draft never claims verification)"
          >
            Collect receipt…
          </Button>
          <Button
            className="cd-button"
            onPress={() => {
              setSearch({ open: !search.open, query: search.query, current: 1 });
              window.setTimeout(() => searchInput.current?.focus(), 0);
            }}
            aria-label="Find in terminal output"
          >
            Find
          </Button>
          <Button
            className="cd-button"
            onPress={() => void saveTranscript()}
            aria-label="Save transcript"
          >
            Save transcript…
          </Button>
          <Button
            className="cd-button"
            onPress={openInbox}
            aria-label={
              badge === null ? "Sessions that need you" : `Sessions that need you (${inbox.length})`
            }
          >
            {badge ?? "Needs you"}
          </Button>
          {restoreOffered ? (
            <Button
              className="cd-button"
              onPress={() => {
                const stored = readStoredLayout();
                if (stored !== null) {
                  const rows = restorePlan(
                    stored,
                    facts.map((fact) => ({
                      sessionId: fact.sessionId,
                      isAlive: fact.isAlive,
                      ...(fact.exitCode === undefined ? {} : { exitCode: fact.exitCode }),
                      ...(fact.cwd === undefined ? {} : { cwd: fact.cwd }),
                      commandLine: fact.commandLine,
                    })),
                  );
                  setDialog({ kind: "restore", rows });
                }
              }}
              aria-label="Restore terminals"
            >
              Restore…
            </Button>
          ) : null}
          {restorableJournals(fallback).length > 0 ? (
            <Button
              className="cd-button"
              onPress={openFallbackHistory}
              aria-label={`Fallback journal history (${restorableJournals(fallback).length} read-only)`}
            >
              Fallback history ({restorableJournals(fallback).length})
            </Button>
          ) : null}
        </div>
      </header>

      {notices.length === 0 ? null : (
        <p className="cd-terminal-notice" role="status" aria-live="polite">
          {notices.join(" · ")}
        </p>
      )}

      {backend?.backend === "in-process" ? (
        <div className="cd-terminal-daemon-error" role="status">
          <p>
            <strong>In-process terminal fallback.</strong> {backend.line}
          </p>
          <p className="cd-muted">
            The daemon could not be used, so each new terminal is a real PTY owned by this app
            process. These sessions are <strong>not durable</strong>: closing the app ends them and
            a saved layout cannot reattach them. Their output is <strong>journaled</strong> under
            <code> {journalPolicyLine(fallback)}</code>, so after a restart the scrollback can be
            restored <strong>read-only</strong> and Reopen starts a fresh session — never a fake
            reattach. Live daemon sessions are unchanged. Starting the daemon makes new terminals
            durable; Relaunch in the daemon moves a fallback session over.
          </p>
          {liveFallbackSessions(fallback).length === 0 ? null : (
            <ul className="cd-terminal-fallback-sessions" aria-label="Live fallback sessions">
              {liveFallbackSessions(fallback).map((session) => {
                const label = defaultLabel(session.commandLine, session.cwd ?? undefined);
                const attention = session.attention ?? null;
                return (
                  <li key={session.sessionId}>
                    <span className="cd-terminal-inbox-label">{label}</span>
                    <span className="cd-muted">
                      {" "}
                      · journaled {session.journalBytes} B
                      {session.journalTruncated ? " (head dropped)" : ""}
                      {attention === null ? "" : ` · ${attentionLine(attention)}`}
                    </span>
                  </li>
                );
              })}
            </ul>
          )}
          <Button
            className="cd-button"
            onPress={() => void startDaemon()}
            isDisabled={daemonStarting}
            aria-label="Start the codedon terminal daemon"
          >
            {daemonStarting ? "Starting…" : "Start terminal daemon"}
          </Button>
        </div>
      ) : null}

      {backend?.backend === "daemon" && liveFallbackSessions(fallback).length > 0 ? (
        <div className="cd-terminal-daemon-error" role="status">
          <p>
            <strong>In-process fallback session(s) still running.</strong> {backend.line}
          </p>
          <p className="cd-muted">
            The daemon is available now. <strong>Relaunch in the daemon</strong> creates a new
            durable session with the same argv, cwd and environment, and ends the fallback PTY only
            after the daemon confirms the new session. The fallback session is not reattached.
          </p>
          <ul
            className="cd-terminal-fallback-sessions"
            aria-label="Fallback sessions that can be relaunched in the daemon"
          >
            {liveFallbackSessions(fallback).map((session) => {
              const label = defaultLabel(session.commandLine, session.cwd ?? undefined);
              return (
                <li key={session.sessionId}>
                  <span className="cd-terminal-inbox-label">{label}</span>
                  <Button
                    className="cd-button"
                    onPress={() => void relaunchInDaemon(session.sessionId)}
                    isDisabled={relaunching !== null}
                    aria-label={`Relaunch ${label} in the daemon`}
                  >
                    {relaunching === session.sessionId ? "Relaunching…" : "Relaunch in daemon"}
                  </Button>
                  {session.attention === null || session.attention === undefined ? null : (
                    <span className="cd-muted"> {attentionLine(session.attention)}</span>
                  )}
                </li>
              );
            })}
          </ul>
          {fallbackError === null ? null : (
            <p className="cd-terminal-warning" role="alert">
              fallback state unavailable: {fallbackError}
            </p>
          )}
        </div>
      ) : null}

      {backend?.backend === "unavailable" || (backend === null && backendError !== null) ? (
        <div className="cd-terminal-daemon-error" role="alert">
          <p>
            <strong>Terminal backend unavailable.</strong>{" "}
            {backend?.unavailableReason ?? backend?.line ?? backendError}
          </p>
          <p className="cd-muted">
            Even the in-process PTY fallback could not be started, so a shell cannot be created and
            nothing here pretends one exists. Starting the daemon runs the same bounded
            resolver/staged-binary spawn the app uses at boot.
          </p>
          <Button
            className="cd-button"
            onPress={() => void startDaemon()}
            isDisabled={daemonStarting}
            aria-label="Start the codedon terminal daemon"
          >
            {daemonStarting ? "Starting…" : "Start terminal daemon"}
          </Button>
        </div>
      ) : null}

      {search.open ? (
        <div className="cd-terminal-search">
          <TextField
            aria-label="Search captured output"
            value={search.query}
            onChange={(query) => setSearch({ open: true, query, current: 1 })}
          >
            <Label className="cd-visually-hidden">Search captured output</Label>
            <Input
              ref={searchInput}
              className="cd-input"
              placeholder="Search the captured output"
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  event.preventDefault();
                  runSearch(search.query, event.shiftKey ? -1 : 1);
                }
                if (event.key === "Escape") {
                  setSearch({ open: false, query: "", current: 1 });
                }
              }}
            />
          </TextField>
          <span className="cd-terminal-search-count" role="status" aria-live="polite">
            {searchSummary(hits, search.current)}
          </span>
          <Button
            className="cd-button"
            onPress={() => runSearch(search.query, -1)}
            aria-label="Previous match"
          >
            ↑
          </Button>
          <Button
            className="cd-button"
            onPress={() => runSearch(search.query, 1)}
            aria-label="Next match"
          >
            ↓
          </Button>
          <Button
            className="cd-button"
            onPress={() => {
              setSearch({ open: false, query: "", current: 1 });
              searchHandles.current.get(focusedSession ?? "")?.clear();
            }}
            aria-label="Close search"
          >
            Close
          </Button>
        </div>
      ) : null}

      {requestedFocus === null ? null : (
        <div className="cd-terminal-focus-request" role="status">
          <span>The engine recorded a focus request for this terminal.</span>
          <Button
            className="cd-button"
            onPress={() => {
              const open = tabs.find(
                (tab) => tab.model.sessionId === requestedFocus.sessionId,
              );
              void focusOrReattach({
                sessionId: requestedFocus.sessionId,
                ...(open === undefined ? {} : { tabId: open.model.tabId }),
                label: requestedFocus.commandLine || requestedFocus.sessionId,
                kind: "shell",
                bucket: "needs-you",
                status: "attention",
                statusSource: "derived",
                unopened: open === undefined,
              });
            }}
          >
            Focus {requestedFocus.commandLine || requestedFocus.sessionId}
          </Button>
        </div>
      )}

      <div className="cd-terminal-body">
        {tabs.length === 0 ? (
          <div className="cd-terminal-empty">
            <p>No terminal is open.</p>
            <Button className="cd-button" onPress={() => void openLauncher()}>
              New terminal
            </Button>
          </div>
        ) : (
          tabs.map((tab) => {
            const journal = tab.readOnly;
            return (
              <div
                key={tab.model.tabId}
                className="cd-terminal-tabpanel"
                role="tabpanel"
                aria-label={tab.model.label}
                hidden={tab.model.tabId !== activeTabId}
              >
                {tab.model.tabId !== activeTabId ? null : journal !== undefined ? (
                  <FallbackScrollback
                    journal={journal.journal}
                    text={journal.text}
                    note={journal.note}
                    truncated={journal.truncated}
                    label={tab.model.label}
                    onReopen={() => reopenFromJournal(journal.journal)}
                  />
                ) : (
                  renderNode(tab.tree.root)
                )}
              </div>
            );
          })
        )}
      </div>

      <footer className="cd-terminal-status" aria-live="polite">
        <span>
          {backend !== null
            ? backend.line
            : backendError !== null
              ? `terminal backend: unavailable (${backendError})`
              : "terminal backend: connecting…"}
        </span>
        <span aria-hidden="true"> · </span>
        <span>
          {activeTab?.readOnly !== undefined
            ? "read-only journal (the process is gone)"
            : focusedSession === null
              ? "no session"
              : paneStatusLine(focusedStatus)}
        </span>
        <span aria-hidden="true"> · </span>
        <span>{controlEnvStatus(backend?.backend)}</span>
        {badge !== null ? (
          <>
            <span aria-hidden="true"> · </span>
            <span>{badge}</span>
          </>
        ) : null}
      </footer>

      {dialog.kind === "launcher" ? (
        <TerminalDialog title="New terminal" onClose={() => setDialog({ kind: "none" })}>
          <p className="cd-dialog-detail">
            Agents are detected on PATH; a missing CLI stays listed with its reason. A TUI app runs
            from the catalogue. The launcher never invents flags: the argv shown per agent is the
            engine&apos;s exact launch argv (Claude Code adds the documented
            <code> --mcp-config &lt;abs&gt;</code> only when the project .mcp.json is wired).
          </p>
          <p className="cd-dialog-detail">{CONTROL_ENV_HELP}</p>
          <p className="cd-dialog-detail">{CONTROL_ENV_FALLBACK_HELP}</p>
          <div className="cd-terminal-launcher-head">
            <span className="cd-muted" role="status" aria-live="polite">
              {launcherBusy ? "detecting agent CLIs…" : (detectionLine ?? "detection not run yet")}
            </span>
            <Button
              className="cd-button"
              onPress={() => void openLauncher(true)}
              isDisabled={launcherBusy}
              aria-label="Refresh agent detection (bypass the cache)"
            >
              Refresh
            </Button>
          </div>
          {(["shell", "agents", "apps", "recent", "custom"] as const).map((group) => {
            const rows = harnesses.filter((row) => row.group === group);
            if (rows.length === 0) return null;
            return (
              <section
                key={group}
                className="cd-terminal-launcher-group"
                aria-label={`Launcher ${group}`}
              >
                <h3 className="cd-terminal-launcher-heading">
                  {group === "shell"
                    ? "Shell"
                    : group === "agents"
                      ? "Agents"
                      : group === "apps"
                        ? "TUI apps"
                        : group === "recent"
                          ? "Recent sessions"
                          : "Custom"}
                </h3>
                <ul className="cd-terminal-launcher-list">
                  {rows.map((row) => (
                    <li key={row.id}>
                      <Button
                        className="cd-button"
                        onPress={() => launchRow(row)}
                        isDisabled={row.disabledReason !== undefined}
                        aria-label={row.label}
                      >
                        {row.label}
                      </Button>
                      {row.detail !== undefined ? (
                        <span className="cd-muted"> {row.detail}</span>
                      ) : null}
                      {row.group === "agents" && row.argv.length > 0 ? (
                        <code
                          className="cd-terminal-launcher-argv"
                          // The displayed line is the engine's exact argv; the title is the raw
                          // array so it is unambiguous that no shell quoting changed a value.
                          title={JSON.stringify(row.argv)}
                          aria-label={`argv ${JSON.stringify(row.argv)}`}
                        >
                          {argvLine(row.argv)}
                        </code>
                      ) : null}
                      {row.disabledReason !== undefined ? (
                        <span className="cd-muted"> {row.disabledReason}</span>
                      ) : null}
                    </li>
                  ))}
                </ul>
                {group === "custom" ? (
                  <div className="cd-terminal-custom">
                    <TextField aria-label="Custom argv" value={customArgv} onChange={setCustomArgv}>
                      <Label>Custom argv (quoted; no shell)</Label>
                      <Input className="cd-input" placeholder="pwsh -NoLogo" />
                    </TextField>
                    {customError !== null ? (
                      <p className="cd-error" role="alert">
                        {customError}
                      </p>
                    ) : null}
                    <Button
                      className="cd-button"
                      onPress={() => {
                        const row = harnesses.find((candidate) => candidate.id === "custom:argv");
                        if (row !== undefined) launchRow(row);
                      }}
                    >
                      Launch custom argv
                    </Button>
                  </div>
                ) : null}
              </section>
            );
          })}
        </TerminalDialog>
      ) : null}

      {dialog.kind === "inbox" ? (
        <TerminalDialog title="Sessions that need you" onClose={() => setDialog({ kind: "none" })}>
          <p className="cd-dialog-detail">
            Blocked sessions first, then needs-you, exits and completions. A status word marked
            `declared` came from the session (OSC 7501); `derived` is the host's own rule.
          </p>
          {dialog.rows.length === 0 ? (
            <p>No session needs you.</p>
          ) : (
            <ul className="cd-terminal-inbox-list">
              {dialog.rows.map((row) => (
                <li key={row.sessionId}>
                  <span className="cd-terminal-inbox-label">{row.label}</span>
                  <span className="cd-muted">
                    {" "}
                    {statusWord(row.status)} · {row.statusSource}
                  </span>
                  <Button
                    className="cd-button"
                    onPress={() => void focusOrReattach(row)}
                    aria-label={`${row.unopened ? "Reattach" : "Focus"} ${row.label}`}
                  >
                    {row.unopened ? "Reattach" : "Focus"}
                  </Button>
                  {row.unopened && row.bucket === "exited" ? (
                    <Button
                      className="cd-button"
                      onPress={() => void focusOrReattach(row)}
                      aria-label={`Open last output ${row.label}`}
                    >
                      Open last output
                    </Button>
                  ) : null}
                </li>
              ))}
            </ul>
          )}
        </TerminalDialog>
      ) : null}

      {dialog.kind === "draft" ? (
        <TerminalDialog title="Receipt draft" onClose={() => setDialog({ kind: "none" })}>
          <p className="cd-dialog-detail">
            A terminal session's command, cwd, exit code and captured-output SHA-256 are facts. This
            is a <strong>draft</strong>: nothing here verifies it.
          </p>
          <dl className="cd-agent-facts">
            <dt>Status</dt>
            <dd>
              {dialog.draft.status} · verified {String(dialog.draft.verified)}
            </dd>
            <dt>Command</dt>
            <dd>
              <code>{dialog.draft.command}</code>
            </dd>
            <dt>cwd</dt>
            <dd>
              <code>{dialog.draft.cwd}</code>
            </dd>
            <dt>Exit code</dt>
            <dd>{dialog.draft.exit_code}</dd>
            <dt>Captured output</dt>
            <dd>
              {dialog.draft.output_bytes} bytes · SHA-256 <code>{dialog.draft.output_sha256}</code>
              {dialog.draft.output_truncated ? " (cut at the draft cap)" : ""}
            </dd>
          </dl>
          <p className="cd-muted">{dialog.draft.note}</p>
          <div className="cd-dialog-actions">
            <Button className="cd-button" onPress={() => setDialog({ kind: "none" })}>
              Close
            </Button>
          </div>
        </TerminalDialog>
      ) : null}

      {dialog.kind === "restore" ? (
        <TerminalDialog title="Restore terminals?" onClose={() => applySkipAll(dialog.rows)}>
          <p className="cd-dialog-detail">
            Nothing is relaunched automatically. A matched live session is reattached; a matched
            exited one reopens with its last output; an unmatched plain shell reopens with its saved
            tail above a fresh prompt. Agent tabs never keep their transcript.
          </p>
          {dialog.rows.some((row) => !row.daemonKnown) ? (
            <p className="cd-terminal-warning">{PROCESSES_GONE_BANNER}</p>
          ) : null}
          <ul className="cd-terminal-restore-list">
            {dialog.rows.map((row) => (
              <li key={row.tabId}>
                <Button
                  className="cd-button"
                  onPress={() => applyRestore([row])}
                  aria-label={`${actionWord(row.action)} ${row.label}`}
                >
                  {actionWord(row.action)}
                </Button>{" "}
                <span className="cd-terminal-restore-label">{row.label}</span>
                <span className="cd-muted"> {row.reason}</span>
                {row.tailSkip === "agent-tab" ? (
                  <span className="cd-muted"> · {AGENT_SKIP_NOTE}</span>
                ) : null}
                {row.tailSkip === "alt-screen" ? (
                  <span className="cd-muted"> · {ALT_SCREEN_SKIP_NOTE}</span>
                ) : null}
              </li>
            ))}
          </ul>
          <div className="cd-dialog-actions">
            <Button className="cd-button" onPress={() => applyRestore(dialog.rows)}>
              Restore all
            </Button>
            <Button className="cd-button" onPress={() => applySkipAll(dialog.rows)}>
              Not now
            </Button>
          </div>
        </TerminalDialog>
      ) : null}

      {dialog.kind === "fallback-restore" ? (
        <TerminalDialog title="Fallback journals" onClose={() => setDialog({ kind: "none" })}>
          <p className="cd-dialog-detail">
            The in-process fallback is not durable, so these journals are <strong>history</strong>:
            the processes are gone and nothing is reattached. <strong>Scrollback</strong> opens the
            journal read-only (plain text, control sequences stripped); <strong>Reopen</strong>
            starts a fresh session with the recorded argv, cwd and environment.
          </p>
          {dialog.rows.length === 0 ? (
            <p>No fallback journal is available.</p>
          ) : (
            <ul className="cd-terminal-restore-list" aria-label="Fallback journals">
              {dialog.rows.map((row) => (
                <li key={row.sessionId}>
                  <span className="cd-terminal-restore-label">{row.label}</span>
                  <span className="cd-muted"> {row.detail}</span>
                  <Button
                    className="cd-button"
                    onPress={() => {
                      const journal = restorableJournals(fallback).find(
                        (candidate) => candidate.sessionId === row.sessionId,
                      );
                      if (journal !== undefined) void restoreScrollback(journal);
                    }}
                    aria-label={`Open read-only scrollback for ${row.label}`}
                  >
                    Scrollback
                  </Button>
                  <Button
                    className="cd-button"
                    onPress={() => {
                      const journal = restorableJournals(fallback).find(
                        (candidate) => candidate.sessionId === row.sessionId,
                      );
                      if (journal !== undefined) reopenFromJournal(journal);
                    }}
                    aria-label={`Reopen ${row.label} as a fresh session with its recorded argv, cwd and environment`}
                  >
                    Reopen
                  </Button>
                </li>
              ))}
            </ul>
          )}
          <div className="cd-dialog-actions">
            <Button className="cd-button" onPress={() => setDialog({ kind: "none" })}>
              Not now
            </Button>
          </div>
        </TerminalDialog>
      ) : null}

      {dialog.kind === "paste" ? (
        <PasteGuardDialog
          text={dialog.pending.text}
          reason={dialog.reason}
          sessionId={dialog.pending.sessionId}
          tabLabel={dialog.tabLabel}
          bracketedPaste={dialog.pending.bracketedPaste}
          onCancel={() => {
            setDialog({ kind: "none" });
            setAnnouncement("Paste cancelled; nothing was sent.");
          }}
          onSend={() => sendPaste(dialog.pending.sessionId, dialog.sendText)}
        />
      ) : null}

      {dialog.kind === "transcript" ? (
        <TerminalDialog title="Save transcript" onClose={() => setDialog({ kind: "none" })}>
          <p className="cd-dialog-detail">
            The file is the daemon&apos;s bounded raw recording with its facts in the header — raw
            bytes, not a re-rendered screen.
          </p>
          <p>
            <strong>{dialog.fileName}</strong>
          </p>
          {dialog.truncated ? (
            <p className="cd-terminal-warning">
              The recording&apos;s head was dropped at the daemon&apos;s 1 MiB bound.
            </p>
          ) : null}
          {dialog.altScreenSeen ? (
            <p className="cd-terminal-warning">
              This session used the alternate screen: the body is raw bytes, not a faithful frame
              replay.
            </p>
          ) : null}
          <pre className="cd-terminal-transcript-preview" aria-label="Transcript preview">
            {dialog.text.slice(0, 2000)}
          </pre>
          <div className="cd-dialog-actions">
            <Button
              className="cd-button"
              onPress={() => downloadTranscript(dialog.fileName, dialog.text)}
              aria-label="Download transcript"
            >
              Download
            </Button>
            <Button className="cd-button" onPress={() => setDialog({ kind: "none" })}>
              Close
            </Button>
          </div>
        </TerminalDialog>
      ) : null}

      {dialog.kind === "rename" ? (
        <TerminalDialog title="Rename terminal tab" onClose={() => setDialog({ kind: "none" })}>
          <TextField
            aria-label="Terminal tab label"
            value={dialog.value}
            onChange={(value) => setDialog({ kind: "rename", tabId: dialog.tabId, value })}
          >
            <Label>Tab label (empty keeps the command · folder default)</Label>
            <Input className="cd-input" autoFocus />
          </TextField>
          <div className="cd-dialog-actions">
            <Button
              className="cd-button"
              onPress={() => {
                renameTab(dialog.tabId, dialog.value);
                setDialog({ kind: "none" });
              }}
            >
              Save name
            </Button>
            <Button className="cd-button" onPress={() => setDialog({ kind: "none" })}>
              Cancel
            </Button>
          </div>
        </TerminalDialog>
      ) : null}

      {dialog.kind === "save-error" ? (
        <TerminalDialog title="Transcript unavailable" onClose={() => setDialog({ kind: "none" })}>
          <p className="cd-error" role="alert">
            {dialog.message}
          </p>
          <div className="cd-dialog-actions">
            <Button className="cd-button" onPress={() => setDialog({ kind: "none" })}>
              Close
            </Button>
          </div>
        </TerminalDialog>
      ) : null}

      <div className="cd-visually-hidden" role="status" aria-live="polite" aria-atomic="true">
        {announcement}
      </div>
    </section>
  );
}

/** One modal shell for the terminal dialogs (React Aria modal + dialog semantics). */
function TerminalDialog(props: {
  title: string;
  onClose: () => void;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <ModalOverlay
      className="cd-overlay"
      isOpen
      onOpenChange={(open) => (!open ? props.onClose() : undefined)}
      isDismissable
    >
      <Modal className="cd-modal">
        <Dialog className="cd-dialog" aria-label={props.title}>
          {({ close }) => (
            <>
              <Heading slot="title" className="cd-dialog-title">
                {props.title}
              </Heading>
              <Text slot="description" className="cd-visually-hidden">
                {props.title}
              </Text>
              {props.children}
              <div className="cd-dialog-actions">
                <Button
                  className="cd-button"
                  onPress={() => {
                    close();
                    props.onClose();
                  }}
                >
                  Close
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

function errorMessage(error: unknown): string {
  if (typeof error === "object" && error !== null && "message" in error) {
    return String((error as { message: unknown }).message);
  }
  return String(error);
}

/** The preset id implied by a launcher label (the restore record keeps the label, not the id). */
function agentPresetFromLabel(label: string): string {
  const lower = label.toLowerCase();
  if (lower.includes("claude")) return "claude";
  if (lower.includes("codex")) return "codex";
  if (lower.includes("opencode")) return "opencode";
  return "custom";
}
