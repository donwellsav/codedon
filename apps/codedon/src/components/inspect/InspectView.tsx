/**
 * The Inspect activity: observe and drive real desktop applications (schema revision 22).
 *
 * Layout: a window/app picker rail · the window screenshot with element-bound overlays · a
 * virtualized accessibility tree with the selected element's semantic actions · the tier-T2 raw
 * input panel behind an explicit consent gate · the append-only action log. Everything the view
 * shows comes from the engine: the window list, the tree, the PNG digest and the audit rows. When
 * the engine reports an unavailable driver (macOS until the Accessibility identity lands, or
 * `CODEDON_COMPUTER_DRIVER=off`) the view renders that typed state and disables every observation
 * and action — it never fabricates a desktop.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Button, Checkbox, Input, SearchField } from "react-aria-components";
import { useVirtualizer } from "@tanstack/react-virtual";

import type {
  ComputerActionKind,
  ComputerAuditResponse,
  ComputerKeyResponse,
  ComputerReceiptView,
  ComputerSafetyView,
  ComputerScreenshotResponse,
  ComputerScrollAmount,
  ComputerStatusResponse,
  ComputerTreeResponse,
  ComputerTypeResponse,
  ComputerWaitResponse,
  ComputerWindowView,
  FlatNodeRow,
} from "../../lib/model/computer";
import {
  auditSummary,
  availableActions,
  canSendRawInput,
  filterWindows,
  flattenTree,
  isUnavailable,
  overlayRect,
  parseKeyChord,
  targetRefusal,
  windowLabel,
} from "../../lib/model/computer";
import { toCommandFailure } from "../../lib/api/transport";
import { useCommandClient } from "../useShell";

const TIER_LABELS: Readonly<Record<string, string>> = {
  t0: "T0 read-only",
  t1: "T1 semantic actions",
  t2: "T2 raw input",
};

function describeFailure(error: unknown): string {
  const failure = toCommandFailure(error);
  return `${failure.code}: ${failure.message}`;
}

/** The policy legend: three tiers, the password-manager list and the blocked shortcuts. */
function SafetyLegend({ safety }: { safety: ComputerSafetyView }): JSX.Element {
  return (
    <section className="cd-inspect-safety" aria-label="Safety policy">
      <h3>Safety tiers</h3>
      <ul className="cd-inspect-tiers">
        {safety.tiers.map((tier) => (
          <li key={tier.tier}>
            <strong>{TIER_LABELS[tier.tier] ?? tier.label}</strong>
            <span className="cd-muted">
              {" "}
              {tier.actions.join(", ")}
              {tier.requires_consent ? " · requires consent" : ""}
            </span>
          </li>
        ))}
      </ul>
      <p className="cd-muted">
        Refused targets: password managers ({safety.password_managers.slice(0, 4).join(", ")}
        {safety.password_managers.length > 4 ? ", …" : ""}), elevated processes, inaccessible
        processes. Refused shortcuts: {safety.blocked_shortcuts.join(", ")}.
      </p>
    </section>
  );
}

/** One row of the window picker: the label plus the safety flags that gate it. */
function WindowRow({
  window,
  selected,
  onSelect,
}: {
  window: ComputerWindowView;
  selected: boolean;
  onSelect: () => void;
}): JSX.Element {
  const refusal = targetRefusal(window);
  return (
    <li>
      <Button
        className={`cd-inspect-window ${selected ? "is-selected" : ""}`}
        aria-pressed={selected}
        isDisabled={refusal !== null}
        onPress={onSelect}
      >
        <span className="cd-inspect-window-title">{windowLabel(window)}</span>
        <span className="cd-muted">
          pid {window.pid} · {window.bounds.width}×{window.bounds.height}
          {refusal === null ? "" : ` · refused: ${refusal}`}
        </span>
      </Button>
    </li>
  );
}

/** The virtualized tree rows plus the screenshot overlay for the visible ones. */
function TreePanel({
  rows,
  selected,
  onSelect,
  onToggle,
}: {
  rows: FlatNodeRow[];
  selected: string | null;
  onSelect: (row: FlatNodeRow) => void;
  onToggle: (row: FlatNodeRow) => void;
}): JSX.Element {
  const parentRef = useRef<HTMLDivElement>(null);
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => parentRef.current,
    estimateSize: () => 26,
    overscan: 12,
  });
  return (
    <div className="cd-inspect-tree" role="tree" aria-label="Accessibility tree" ref={parentRef}>
      <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
        {virtualizer.getVirtualItems().map((item) => {
          const row = rows[item.index];
          if (row === undefined) {
            return null;
          }
          const { node } = row;
          const isSelected = node.id === selected;
          return (
            <div
              key={node.id}
              role="treeitem"
              aria-level={row.depth + 1}
              aria-selected={isSelected}
              aria-expanded={row.expandable ? row.expanded : undefined}
              tabIndex={0}
              className={`cd-inspect-tree-row ${isSelected ? "is-selected" : ""}`}
              style={{
                position: "absolute",
                top: 0,
                left: 0,
                width: "100%",
                height: item.size,
                transform: `translateY(${item.start}px)`,
                paddingLeft: 8 + row.depth * 16,
              }}
              onFocus={() => onSelect(row)}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  onSelect(row);
                } else if (
                  (event.key === "ArrowRight" || event.key === "ArrowLeft") &&
                  row.expandable
                ) {
                  event.preventDefault();
                  onToggle(row);
                }
              }}
              onClick={() => onSelect(row)}
            >
              {row.expandable ? (
                <button
                  type="button"
                  className="cd-inspect-twisty"
                  aria-label={row.expanded ? `Collapse ${node.name}` : `Expand ${node.name}`}
                  onClick={(event) => {
                    event.stopPropagation();
                    onToggle(row);
                  }}
                >
                  {row.expanded ? "▾" : "▸"}
                </button>
              ) : (
                <span className="cd-inspect-twisty-spacer" aria-hidden="true" />
              )}
              <span className="cd-inspect-role">{node.role}</span>
              <span className="cd-inspect-name">{node.name || "(unnamed)"}</span>
              {node.value === undefined ? null : (
                <span className="cd-inspect-value"> = {node.value}</span>
              )}
              {node.enabled ? null : <span className="cd-inspect-disabled"> disabled</span>}
            </div>
          );
        })}
      </div>
    </div>
  );
}

/** The element overlay boxes drawn on top of the screenshot (server-provided bounds). */
function Overlay({
  rows,
  window,
  selected,
  onSelect,
}: {
  rows: FlatNodeRow[];
  window: ComputerWindowView;
  selected: string | null;
  onSelect: (row: FlatNodeRow) => void;
}): JSX.Element {
  return (
    <div className="cd-inspect-overlay" aria-hidden="true">
      {rows.slice(0, 120).map((row) => {
        const rect = overlayRect(row.node.bounds, window.bounds);
        if (rect === null) {
          return null;
        }
        return (
          <span
            key={row.node.id}
            title={`${row.node.role}: ${row.node.name}`}
            className={`cd-inspect-box ${row.node.id === selected ? "is-selected" : ""}`}
            style={{
              left: `${rect.left}%`,
              top: `${rect.top}%`,
              width: `${rect.width}%`,
              height: `${rect.height}%`,
            }}
            onClick={() => onSelect(row)}
          />
        );
      })}
    </div>
  );
}

export function InspectView(): JSX.Element {
  const client = useCommandClient();
  const [status, setStatus] = useState<ComputerStatusResponse | null>(null);
  const [statusError, setStatusError] = useState<string | null>(null);
  const [windows, setWindows] = useState<ComputerWindowView[]>([]);
  const [windowError, setWindowError] = useState<string | null>(null);
  const [filter, setFilter] = useState("");
  const [selectedWindow, setSelectedWindow] = useState<number | null>(null);
  const [tree, setTree] = useState<ComputerTreeResponse | null>(null);
  const [treeError, setTreeError] = useState<string | null>(null);
  const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set(["0"]));
  const [selected, setSelected] = useState<string | null>(null);
  const [screenshot, setScreenshot] = useState<ComputerScreenshotResponse | null>(null);
  const [screenshotError, setScreenshotError] = useState<string | null>(null);
  const [actionValue, setActionValue] = useState("");
  const [scrollAmount, setScrollAmount] = useState<ComputerScrollAmount>("small_increment");
  const [busy, setBusy] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [audit, setAudit] = useState<ComputerAuditResponse | null>(null);
  const [auditError, setAuditError] = useState<string | null>(null);
  const [consent, setConsent] = useState(false);
  const [typeText, setTypeText] = useState("");
  const [keyChord, setKeyChord] = useState("");
  const [waitKind, setWaitKind] = useState<"text" | "enabled" | "window_title">("window_title");
  const [waitText, setWaitText] = useState("");
  const [lastReceipt, setLastReceipt] = useState<ComputerReceiptView | null>(null);

  const unavailable = isUnavailable(status);
  const capability = status?.capabilities;

  const refreshStatus = useCallback(async (): Promise<void> => {
    try {
      const response = await client.computerStatus();
      setStatus(response);
      setStatusError(null);
    } catch (caught) {
      setStatusError(describeFailure(caught));
    }
  }, [client]);

  const refreshWindows = useCallback(async (): Promise<void> => {
    try {
      const response = await client.computerListWindows();
      setWindows(response.windows);
      setWindowError(null);
    } catch (caught) {
      setWindows([]);
      setWindowError(describeFailure(caught));
    }
  }, [client]);

  const refreshAudit = useCallback(async (): Promise<void> => {
    try {
      const response = await client.computerAudit({ limit: 50 });
      setAudit(response);
      setAuditError(null);
    } catch (caught) {
      setAuditError(describeFailure(caught));
    }
  }, [client]);

  useEffect(() => {
    void refreshStatus();
    void refreshWindows();
    void refreshAudit();
  }, [refreshStatus, refreshWindows, refreshAudit]);

  const loadTree = useCallback(
    async (windowId: number): Promise<void> => {
      setSelectedWindow(windowId);
      setTreeError(null);
      setSelected(null);
      try {
        const response = await client.computerTree({
          window: windowId,
          max_depth: 8,
          max_nodes: 800,
        });
        setTree(response);
        setExpanded(new Set([response.root.id]));
      } catch (caught) {
        setTree(null);
        setTreeError(describeFailure(caught));
      }
    },
    [client],
  );

  const loadScreenshot = useCallback(
    async (windowId: number): Promise<void> => {
      setScreenshotError(null);
      try {
        const response = await client.computerScreenshot({ window: windowId });
        setScreenshot(response);
      } catch (caught) {
        setScreenshot(null);
        setScreenshotError(describeFailure(caught));
      }
    },
    [client],
  );

  const chooseWindow = (windowId: number): void => {
    setLastReceipt(null);
    setNotice(null);
    void loadTree(windowId);
    void loadScreenshot(windowId);
  };

  const rows = useMemo(() => flattenTree(tree?.root ?? null, expanded), [tree, expanded]);
  const selectedNode = useMemo(
    () => rows.find((row) => row.node.id === selected)?.node ?? null,
    [rows, selected],
  );
  const refused = tree === null ? null : targetRefusal(tree.window);
  const visibleWindows = useMemo(() => filterWindows(windows, filter), [windows, filter]);

  const toggle = (row: FlatNodeRow): void => {
    setExpanded((current) => {
      const next = new Set(current);
      if (next.has(row.node.id)) {
        next.delete(row.node.id);
      } else {
        next.add(row.node.id);
      }
      return next;
    });
  };

  const runAction = async (action: ComputerActionKind): Promise<void> => {
    if (tree === null || selectedNode === null) {
      return;
    }
    const request: Parameters<typeof client.computerAction>[0] = {
      window: tree.window.window_id,
      snapshot: tree.snapshot,
      element: selectedNode.id,
      action,
    };
    if (action === "set_value") {
      request.value = actionValue;
    }
    if (action === "scroll") {
      request.horizontal = scrollAmount;
      request.vertical = "no_amount";
    }
    setBusy(true);
    try {
      const response = await client.computerAction(request);
      setLastReceipt(response.receipt);
      setNotice(`${response.receipt.action}: ${response.receipt.detail}`);
      setError(null);
      // The action answers with a fresh snapshot id, but the tree content changed; re-read it so
      // the list and the overlays are not stale.
      await loadTree(tree.window.window_id);
      await refreshAudit();
    } catch (caught) {
      setError(describeFailure(caught));
    } finally {
      setBusy(false);
    }
  };

  const sendType = async (): Promise<void> => {
    if (tree === null) {
      return;
    }
    setBusy(true);
    try {
      const response: ComputerTypeResponse = await client.computerType({
        window: tree.window.window_id,
        text: typeText,
        ...(selectedNode?.patterns.includes("set_value") ? { element: selectedNode.id } : {}),
        submit: false,
        consent,
      });
      setLastReceipt(response.receipt);
      setNotice(`type: ${response.receipt.detail}`);
      setError(null);
      await refreshAudit();
    } catch (caught) {
      setError(describeFailure(caught));
    } finally {
      setBusy(false);
    }
  };

  const sendKeys = async (): Promise<void> => {
    if (tree === null) {
      return;
    }
    const chord = parseKeyChord(keyChord);
    if ("error" in chord) {
      setError(chord.error);
      return;
    }
    setBusy(true);
    try {
      const response: ComputerKeyResponse = await client.computerKey({
        window: tree.window.window_id,
        modifiers: chord.modifiers as Array<"shift" | "control" | "alt">,
        keys: chord.keys,
        consent,
      });
      setLastReceipt(response.receipt);
      setNotice(`key: ${response.receipt.detail}`);
      setError(null);
      await refreshAudit();
    } catch (caught) {
      setError(describeFailure(caught));
    } finally {
      setBusy(false);
    }
  };

  const runWait = async (): Promise<void> => {
    if (tree === null) {
      return;
    }
    setBusy(true);
    try {
      const response: ComputerWaitResponse = await client.computerWait({
        window: tree.window.window_id,
        kind: waitKind,
        text: waitText,
        timeout_ms: 5000,
      });
      setNotice(
        response.matched
          ? `matched after ${response.waited_ms} ms (${response.node_count} nodes)`
          : `timed out after ${response.waited_ms} ms`,
      );
      setError(null);
    } catch (caught) {
      setError(describeFailure(caught));
    } finally {
      setBusy(false);
    }
  };

  const noLiveDriver = unavailable || capability?.driver === "fake";

  return (
    <section className="cd-inspect" aria-label="Inspect">
      <header className="cd-inspect-header">
        <div>
          <h1 className="cd-inspect-title">Inspect</h1>
          <p className="cd-muted">
            Observe and drive desktop applications. Every observation and action is receipted and
            appended to the engine's action log.
          </p>
        </div>
        <div className="cd-inspect-header-actions">
          <Button
            className="cd-inspect-button"
            onPress={() => {
              void refreshStatus();
              void refreshWindows();
              void refreshAudit();
            }}
          >
            Refresh
          </Button>
        </div>
      </header>

      {statusError === null ? null : (
        <p className="cd-inspect-error" role="alert">
          {statusError}
        </p>
      )}

      {status === null ? (
        <p className="cd-muted">Reading the computer-use driver…</p>
      ) : unavailable ? (
        <section className="cd-inspect-unavailable" aria-label="Computer use unavailable">
          <h2>Computer use is unavailable on this platform</h2>
          <p>{status.capabilities.reason ?? "the engine reported no driver"}</p>
          <p className="cd-muted">
            Platform: {status.capabilities.platform} · driver: {status.capabilities.driver}. This is
            a typed state, not a failure: the Inspector does not fake a desktop.
          </p>
        </section>
      ) : (
        <>
          {noLiveDriver ? (
            <p className="cd-inspect-fake" role="status">
              The engine is running the deterministic <strong>fake</strong> driver: these windows
              are fixtures, no real desktop is observed and no real input is sent.
            </p>
          ) : null}
          <div className="cd-inspect-grid">
            <aside className="cd-inspect-rail" aria-label="Windows">
              <SearchField
                className="cd-inspect-filter"
                aria-label="Filter windows"
                value={filter}
                onChange={(value) => setFilter(value)}
              >
                <Input placeholder="Filter by process or title" />
              </SearchField>
              {windowError === null ? null : (
                <p className="cd-inspect-error" role="alert">
                  {windowError}
                </p>
              )}
              <ul className="cd-inspect-windows">
                {visibleWindows.map((window) => (
                  <WindowRow
                    key={window.window_id}
                    window={window}
                    selected={window.window_id === selectedWindow}
                    onSelect={() => chooseWindow(window.window_id)}
                  />
                ))}
              </ul>
              {visibleWindows.length === 0 && windowError === null ? (
                <p className="cd-muted">
                  No top-level window matches. On a headless session this is the honest list.
                </p>
              ) : null}
            </aside>

            <div className="cd-inspect-main">
              {tree === null ? (
                <p className="cd-muted">Choose a window to take an accessibility snapshot.</p>
              ) : (
                <>
                  {treeError === null ? null : (
                    <p className="cd-inspect-error" role="alert">
                      {treeError}
                    </p>
                  )}
                  <section className="cd-inspect-preview" aria-label="Window screenshot">
                    <div className="cd-inspect-preview-meta">
                      <strong>{windowLabel(tree.window)}</strong>
                      <span className="cd-muted">
                        snapshot {tree.snapshot} · {tree.node_count} nodes
                        {tree.truncated ? " · node budget cut the tree" : ""}
                        {tree.depth_truncated ? " · depth budget cut the tree" : ""}
                      </span>
                      <span className="cd-muted">
                        {screenshot === null
                          ? (screenshotError ?? "capturing…")
                          : `${screenshot.width}×${screenshot.height} · sha256 ${screenshot.sha256.slice(0, 16)}…`}
                      </span>
                    </div>
                    <div className="cd-inspect-shot">
                      {screenshot === null ? (
                        <div className="cd-inspect-shot-empty" aria-label="No screenshot">
                          No screenshot captured
                        </div>
                      ) : (
                        <>
                          <img
                            alt={`Screenshot of ${windowLabel(tree.window)}`}
                            src={`data:image/png;base64,${screenshot.png_base64}`}
                            className="cd-inspect-shot-image"
                          />
                          <Overlay
                            rows={rows}
                            window={tree.window}
                            selected={selected}
                            onSelect={(row) => setSelected(row.node.id)}
                          />
                        </>
                      )}
                    </div>
                    {refused === null ? null : (
                      <p className="cd-inspect-error" role="alert">
                        This target is refused: {refused}. The tree and screenshot are withheld.
                      </p>
                    )}
                  </section>

                  <div className="cd-inspect-columns">
                    <section className="cd-inspect-tree-panel" aria-label="Accessibility tree">
                      <div className="cd-inspect-panel-head">
                        <h2>Accessibility tree</h2>
                        <Button
                          className="cd-inspect-button"
                          onPress={() => {
                            void loadTree(tree.window.window_id);
                          }}
                        >
                          Re-snapshot
                        </Button>
                      </div>
                      <TreePanel
                        rows={rows}
                        selected={selected}
                        onSelect={(row) => setSelected(row.node.id)}
                        onToggle={toggle}
                      />
                    </section>

                    <section className="cd-inspect-actions" aria-label="Element actions">
                      <h2>Actions</h2>
                      {selectedNode === null ? (
                        <p className="cd-muted">Select a tree element to see its actions.</p>
                      ) : (
                        <>
                          <p className="cd-inspect-selected">
                            <span className="cd-inspect-role">{selectedNode.role}</span>{" "}
                            {selectedNode.name || "(unnamed)"}
                            <span className="cd-muted"> · element {selectedNode.id}</span>
                          </p>
                          <div className="cd-inspect-action-buttons">
                            {availableActions(selectedNode).map((action) => (
                              <Button
                                key={action}
                                className="cd-inspect-button"
                                isDisabled={busy || !selectedNode.enabled}
                                onPress={() => {
                                  void runAction(action);
                                }}
                              >
                                {action === "set_value" ? "SetValue" : action}
                              </Button>
                            ))}
                            {availableActions(selectedNode).length === 0 ? (
                              <p className="cd-muted">
                                This element advertises no semantic action; it is observation-only.
                              </p>
                            ) : null}
                          </div>
                          {availableActions(selectedNode).includes("set_value") ? (
                            <label className="cd-inspect-field">
                              <span>Value for SetValue</span>
                              <Input
                                aria-label="SetValue value"
                                value={actionValue}
                                onChange={(event) => setActionValue(event.target.value)}
                              />
                            </label>
                          ) : null}
                          {availableActions(selectedNode).includes("scroll") ? (
                            <label className="cd-inspect-field">
                              <span>Scroll amount</span>
                              <select
                                aria-label="Scroll amount"
                                value={scrollAmount}
                                onChange={(event) =>
                                  setScrollAmount(event.target.value as ComputerScrollAmount)
                                }
                              >
                                <option value="small_increment">small increment</option>
                                <option value="large_increment">large increment</option>
                                <option value="small_decrement">small decrement</option>
                                <option value="large_decrement">large decrement</option>
                              </select>
                            </label>
                          ) : null}
                        </>
                      )}

                      <hr className="cd-inspect-rule" />
                      <h2>Tier T2 raw input</h2>
                      <Checkbox
                        className="cd-inspect-consent"
                        isSelected={consent}
                        onChange={setConsent}
                      >
                        I understand this sends real keyboard input to the focused application
                      </Checkbox>
                      <label className="cd-inspect-field">
                        <span>Text to type</span>
                        <Input
                          aria-label="Text to type"
                          value={typeText}
                          onChange={(event) => setTypeText(event.target.value)}
                        />
                      </label>
                      <Button
                        className="cd-inspect-button"
                        isDisabled={busy || !canSendRawInput(consent, typeText)}
                        onPress={() => {
                          void sendType();
                        }}
                      >
                        Type text
                      </Button>
                      <label className="cd-inspect-field">
                        <span>Keys (Ctrl+Shift+Enter)</span>
                        <Input
                          aria-label="Key chord"
                          value={keyChord}
                          onChange={(event) => setKeyChord(event.target.value)}
                        />
                      </label>
                      <Button
                        className="cd-inspect-button"
                        isDisabled={busy || !canSendRawInput(consent, keyChord)}
                        onPress={() => {
                          void sendKeys();
                        }}
                      >
                        Press keys
                      </Button>
                      {consent ? null : (
                        <p className="cd-muted">
                          Raw input is disabled until the consent box is checked. The engine refuses
                          the call too if the body says `consent:false`.
                        </p>
                      )}

                      <hr className="cd-inspect-rule" />
                      <h2>Wait</h2>
                      <label className="cd-inspect-field">
                        <span>Wait for</span>
                        <select
                          aria-label="Wait kind"
                          value={waitKind}
                          onChange={(event) => setWaitKind(event.target.value as typeof waitKind)}
                        >
                          <option value="window_title">window title</option>
                          <option value="text">text</option>
                          <option value="enabled">enabled element</option>
                        </select>
                      </label>
                      <label className="cd-inspect-field">
                        <span>Text</span>
                        <Input
                          aria-label="Wait text"
                          value={waitText}
                          onChange={(event) => setWaitText(event.target.value)}
                        />
                      </label>
                      <Button
                        className="cd-inspect-button"
                        isDisabled={busy || waitText.trim() === ""}
                        onPress={() => {
                          void runWait();
                        }}
                      >
                        Wait (5 s)
                      </Button>
                    </section>
                  </div>

                  <section className="cd-inspect-audit" aria-label="Action log">
                    <div className="cd-inspect-panel-head">
                      <h2>Action log</h2>
                      <Button
                        className="cd-inspect-button"
                        onPress={() => {
                          void refreshAudit();
                        }}
                      >
                        Refresh log
                      </Button>
                    </div>
                    <p className="cd-muted">{auditSummary(audit)}</p>
                    {auditError === null ? null : (
                      <p className="cd-inspect-error" role="alert">
                        {auditError}
                      </p>
                    )}
                    <table className="cd-inspect-audit-table">
                      <caption className="cd-visually-hidden">
                        The append-only computer-use action log, newest first
                      </caption>
                      <thead>
                        <tr>
                          <th scope="col">At</th>
                          <th scope="col">Tier</th>
                          <th scope="col">Action</th>
                          <th scope="col">Window</th>
                          <th scope="col">Sent</th>
                          <th scope="col">Verified</th>
                          <th scope="col">Detail</th>
                        </tr>
                      </thead>
                      <tbody>
                        {(audit?.entries ?? []).map((entry) => (
                          <tr key={entry.audit_id}>
                            <td>{entry.at}</td>
                            <td>{entry.tier}</td>
                            <td>{entry.action}</td>
                            <td>{entry.window}</td>
                            <td>{entry.sent ? "yes" : "no"}</td>
                            <td>{entry.effect_verified ? "yes" : "no"}</td>
                            <td>{entry.detail}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                    {(audit?.entries ?? []).length === 0 ? (
                      <p className="cd-muted">
                        No action yet. The log is written by the engine, not the UI.
                      </p>
                    ) : null}
                  </section>
                </>
              )}

              {notice === null ? null : (
                <p className="cd-inspect-notice" role="status">
                  {notice}
                </p>
              )}
              {error === null ? null : (
                <p className="cd-inspect-error" role="alert">
                  {error}
                </p>
              )}
              {lastReceipt === null ? null : (
                <section className="cd-inspect-receipt" aria-label="Last receipt">
                  <h2>Last receipt</h2>
                  <dl>
                    <dt>Driver</dt>
                    <dd>{lastReceipt.driver}</dd>
                    <dt>Tier</dt>
                    <dd>{lastReceipt.tier}</dd>
                    <dt>Action</dt>
                    <dd>{lastReceipt.action}</dd>
                    <dt>Sent / verified</dt>
                    <dd>
                      {lastReceipt.sent ? "sent" : "not sent"} /{" "}
                      {lastReceipt.effect_verified ? "verified" : "not verified"}
                    </dd>
                    <dt>Detail</dt>
                    <dd>{lastReceipt.detail}</dd>
                    <dt>Audit id</dt>
                    <dd>{lastReceipt.audit_id}</dd>
                  </dl>
                </section>
              )}
            </div>
          </div>
          {status === null ? null : <SafetyLegend safety={status.safety} />}
        </>
      )}
    </section>
  );
}
