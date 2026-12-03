/**
 * The Tools panel (phase B5): one card per detected integration — status, source, version, path,
 * licence, docs, actions, the consent grant/revoke, and the last run from the engine's own record.
 *
 * The card is data: the action set comes from `/v1/tools`, each action declares its consent tier,
 * and a mutating action is sent with the engine's explicit `confirm:"call"` token only after the
 * grant exists. A control that cannot run says why (never a dead button), and "version" is
 * "unverified" when detection could not prove one.
 */
import type { JSX } from "react";
import { useState } from "react";
import { Button } from "react-aria-components";

import type { ToolActionView } from "../../lib/api/generated/ToolActionView";
import type { ToolView } from "../../lib/api/generated/ToolView";
import {
  consentSentence,
  isPrimaryToolAction,
  lastRunRows,
  toolActionState,
  toolRunBody,
  toolStatusLabel,
  toolStatusTone,
} from "../../lib/model/b5";
import { useCommandClient, useShellDispatch } from "../useShell";
import { Badge, usePolled } from "../b3/common";
import "./b5.css";

const TOOLS_POLL_MS = 30_000;

function ToolDocLinks(props: { tool: ToolView }): JSX.Element {
  return (
    <p className="cd-b5-muted" aria-label="Documentation">
      Docs:{" "}
      {props.tool.docs.map((doc) => (
        <a key={doc.url} href={doc.url} target="_blank" rel="noreferrer">
          {doc.title}
        </a>
      ))}
    </p>
  );
}

function ToolActions(props: {
  tool: ToolView;
  onRun: (action: ToolActionView) => void;
  busy: boolean;
}): JSX.Element | null {
  const primary = props.tool.actions.filter(isPrimaryToolAction);
  const secondary = props.tool.actions.filter((action) => !isPrimaryToolAction(action));
  const ordered = [...primary, ...secondary];
  if (ordered.length === 0) {
    return null;
  }
  return (
    <div className="cd-b5-actions" role="group" aria-label={`${props.tool.name} actions`}>
      {ordered.map((action) => {
        const state = toolActionState(props.tool, action);
        return (
          <span key={action.id}>
            <Button
              isDisabled={!state.enabled || props.busy}
              onPress={() => {
                props.onRun(action);
              }}
              aria-label={`${action.label}${action.needs_consent ? " (needs consent)" : ""}`}
            >
              {action.label}
            </Button>
            {state.reason === null ? null : (
              <span className="cd-b5-muted" role="note">
                {" "}
                {action.label}: {state.reason}
              </span>
            )}
          </span>
        );
      })}
    </div>
  );
}

export function ToolsPanel(): JSX.Element {
  const client = useCommandClient();
  const dispatch = useShellDispatch();
  const tools = usePolled(() => client.toolsList({}), TOOLS_POLL_MS, []);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const cards = tools.data?.tools ?? [];

  async function run(tool: ToolView, action: ToolActionView): Promise<void> {
    const body = toolRunBody(action, tool.consent_granted);
    if (body.error !== null) {
      setError(body.error);
      return;
    }
    setBusyId(tool.id);
    setError(null);
    try {
      const response = await client.toolRun(tool.id, {
        action: action.id,
        ...(body.confirm === undefined ? {} : { confirm: body.confirm }),
        allow_network: false,
        wait: false,
      });
      tools.reload();
      dispatch({
        type: "announce",
        text: `${tool.name}: ${action.label} started as job ${response.job.id}.`,
      });
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusyId(null);
    }
  }

  async function setConsent(tool: ToolView, granted: boolean): Promise<void> {
    setBusyId(tool.id);
    setError(null);
    try {
      const response = await client.toolConsent({
        tool: tool.id,
        action: granted ? "grant" : "revoke",
      });
      tools.reload();
      dispatch({
        type: "announce",
        text: `${tool.name}: consent ${response.granted ? "granted" : "revoked"} for the ${response.tier} tier.`,
      });
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusyId(null);
    }
  }

  return (
    <section className="cd-b5" aria-label="Tools">
      <div className="cd-b5-head">
        <h1 className="cd-b5-title">Tools</h1>
        <span className="cd-b5-muted">
          {tools.data === null
            ? "detecting…"
            : `${cards.length} integration(s) · detected ${tools.data.generated_at}${tools.data.cached ? " · cached" : ""}`}
        </span>
      </div>
      <div className="cd-b5-toolbar">
        <Button onPress={() => tools.reload()}>Detect again</Button>
        <span className="cd-b5-muted">
          Detection reads the environment and `--version` only; nothing is bundled or installed.
        </span>
        {tools.error === null ? null : <span className="cd-b5-error">{tools.error}</span>}
      </div>
      {error === null ? null : <p className="cd-b5-error">{error}</p>}
      <div className="cd-b5-panel">
        {cards.length === 0 && !tools.loading ? (
          <p className="cd-b5-muted">
            No tool integration was detected. Floorplan, Rust Anything, REA and the fmtmcp sidecar
            are detected from the environment, a configured directory or PATH.
          </p>
        ) : (
          <ul className="cd-b5-cards" aria-label="Tool cards">
            {cards.map((tool) => (
              <li key={tool.id} className="cd-b5-card">
                <div className="cd-b5-card-head">
                  <h2 className="cd-b5-card-title">{tool.name}</h2>
                  <Badge
                    tone={toolStatusTone(tool.status)}
                    label={`${toolStatusLabel(tool.status)} (${tool.source})`}
                  />
                </div>
                <p>{tool.purpose}</p>
                <dl className="cd-b5-facts">
                  <dt>Id</dt>
                  <dd>
                    <code>{tool.id}</code>
                  </dd>
                  <dt>Licence</dt>
                  <dd>{tool.licence}</dd>
                  <dt>Version</dt>
                  <dd>{tool.version ?? "unverified"}</dd>
                  {tool.source_detail === undefined || tool.source_detail === null ? null : (
                    <>
                      <dt>Source</dt>
                      <dd>{tool.source_detail}</dd>
                    </>
                  )}
                  {tool.path === undefined || tool.path === null ? null : (
                    <>
                      <dt>Path</dt>
                      <dd>
                        <code>{tool.path}</code>
                      </dd>
                    </>
                  )}
                </dl>
                {Object.keys(tool.detection).length === 0 ? null : (
                  <p className="cd-b5-muted" aria-label="Detection facts">
                    Detected:{" "}
                    {Object.entries(tool.detection)
                      .map(([key, value]) => `${key}=${value}`)
                      .join(" · ")}
                  </p>
                )}
                {tool.notes.length === 0 ? null : (
                  <ul className="cd-b5-notes" aria-label="Notes">
                    {tool.notes.map((note) => (
                      <li key={note}>{note}</li>
                    ))}
                  </ul>
                )}
                <ToolActions
                  tool={tool}
                  busy={busyId === tool.id}
                  onRun={(action) => {
                    void run(tool, action);
                  }}
                />
                <div className="cd-b5-actions" role="group" aria-label="Consent">
                  <Badge
                    tone={tool.consent_granted ? "ok" : "warn"}
                    label={tool.consent_granted ? "Consent granted" : "Consent not granted"}
                  />
                  <Button
                    isDisabled={busyId === tool.id}
                    onPress={() => {
                      void setConsent(tool, !tool.consent_granted);
                    }}
                  >
                    {tool.consent_granted ? "Revoke consent" : "Grant consent"}
                  </Button>
                </div>
                <p className="cd-b5-muted">{consentSentence(tool)}</p>
                {lastRunRows(tool).length === 0 ? (
                  <p className="cd-b5-muted">No run recorded for this tool yet.</p>
                ) : (
                  <dl className="cd-b5-facts" aria-label="Last run">
                    {lastRunRows(tool).map((row) => (
                      <div key={row.label} style={{ display: "contents" }}>
                        <dt>{row.label}</dt>
                        <dd>{row.value}</dd>
                      </div>
                    ))}
                  </dl>
                )}
                {tool.docs.length === 0 ? null : <ToolDocLinks tool={tool} />}
                <p className="cd-b5-muted">{tool.prompt}</p>
              </li>
            ))}
          </ul>
        )}
      </div>
    </section>
  );
}
