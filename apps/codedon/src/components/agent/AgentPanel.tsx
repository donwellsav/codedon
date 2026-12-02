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
import type { CommandClient } from "../../lib/api/commands";
import {
  applyEvents,
  emptyProjection,
  mcpCard,
  newSessionModel,
  permissionCard,
  policyBanner,
  probeRows,
  queueStrip,
  receiptRows,
  sessionRail,
  tierRows,
  composerModel,
} from "../../lib/agent/panelModel";
import type { TranscriptProjection } from "../../lib/agent/panelModel";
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
  McpStatusResponse,
  McpVerifyResponse,
  ReceiptExportResponse,
  ReceiptListResponse,
  ReceiptVerifyResponse,
} from "../../lib/agent/wire";

/** The poll interval the research specifies for the cursor route. */
export const POLL_MS = 1200;

export interface AgentPanelProps {
  /** The command layer, injected by tests; the product uses the Tauri transport. */
  client?: CommandClient;
}

export function AgentPanel({ client = commandClient }: AgentPanelProps): JSX.Element {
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
  const [editing, setEditing] = useState<{ item: string; text: string } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [startHarness, setStartHarness] = useState("claude-code");
  const [startPolicy, setStartPolicy] = useState<AgentPolicy>("workspace-write");
  const [startStaged, setStartStaged] = useState(true);
  const composerRef = useRef<HTMLTextAreaElement | null>(null);

  const active = useMemo(
    () => sessions.find((session) => session.id === activeId) ?? null,
    [sessions, activeId],
  );
  const rail = useMemo(() => sessionRail(sessions, activeId), [sessions, activeId]);
  const strip = useMemo(() => (queue === null ? null : queueStrip(queue)), [queue]);
  const newSession = useMemo(() => newSessionModel(harnesses), [harnesses]);
  const mcp = useMemo(() => mcpCard(mcpStatus), [mcpStatus]);
  const composer = useMemo(() => composerModel(text, active, limits), [text, active, limits]);
  const firstCard = permissions[0];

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
    run(async () => {
      await client.agentPrompt(activeId, { text, queue: composer.willQueue });
      setText("");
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

      <Tabs className="cd-agent-tabs">
        <TabList className="cd-agent-tablist" aria-label="Agent surfaces">
          <Tab id="session">Session</Tab>
          <Tab id="receipts">Receipts</Tab>
          <Tab id="mcp">MCP</Tab>
        </TabList>

        <TabPanel id="session" className="cd-agent-tabpanel">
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
                      setStartHarness(event.target.value);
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
                      <span className="cd-muted">
                        {active.harness} · {active.policy} · {active.tier}
                      </span>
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

        <TabPanel id="receipts" className="cd-agent-tabpanel">
          <section aria-label="Receipts">
            <h2 className="cd-agent-title">Receipts</h2>
            <p className="cd-muted">
              A receipt is derived from a settled turn's T4 evidence; the engine never upgrades a
              claim on its own. Independent checks are what move a receipt to <code>verified</code>.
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
                    const response = await client.receiptCreate({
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
                    setReceipts((previous) => ({
                      receipts: [
                        {
                          id: String(response.receipt["id"] ?? ""),
                          verdict:
                            (response.derived[
                              "state"
                            ] as ReceiptListResponse["receipts"][number]["verdict"]) ??
                            "unverified",
                          intent: "agent turn",
                          claim: "agent turn",
                          created_at: new Date().toISOString(),
                          signing: "unsigned",
                        },
                        ...(previous?.receipts ?? []),
                      ],
                    }));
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
                {receiptRows(receipts.receipts).map((row) => (
                  <li key={row.id} className="cd-agent-receipt">
                    <span className="cd-agent-chip">{row.verdict}</span>
                    <code>{row.id}</code>
                    <span className="cd-muted">{row.detail}</span>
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
                {receiptExport.vsa === undefined ? " (no VSA: not verified)" : " + VSA"}
              </p>
            )}
          </section>
        </TabPanel>

        <TabPanel id="mcp" className="cd-agent-tabpanel">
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
        </TabPanel>
      </Tabs>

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
            {card.insideCwd ? "inside the session folder" : "outside the session folder"}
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
