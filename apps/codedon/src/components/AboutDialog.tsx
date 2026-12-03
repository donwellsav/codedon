/**
 * About / diagnostics: versions, the contract pair, where the data lives, and the engine's health
 * facts. Everything shown comes from `app_info`/`engine_status`; nothing is hard-coded except the
 * product name.
 */
import { Button, Dialog, Heading, Modal, ModalOverlay, Text } from "react-aria-components";
import type { JSX } from "react";
import { useEffect, useState } from "react";

import type { AppInfo } from "../lib/api/generated/AppInfo";
import type { EngineDetailResponse } from "../lib/api/generated/EngineDetailResponse";
import { connectionView, contractPair } from "../lib/model/engineModel";
import { useCommandClient, useShellDispatch, useShellState } from "./useShell";

export function AboutDialog(): JSX.Element | null {
  const state = useShellState();
  const client = useCommandClient();
  const dispatch = useShellDispatch();
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [engine, setEngine] = useState<EngineDetailResponse | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!state.aboutOpen) {
      return;
    }
    let cancelled = false;
    void client
      .appInfo()
      .then((value) => {
        if (!cancelled) {
          setInfo(value);
          setError(null);
        }
      })
      .catch((cause: unknown) => {
        if (!cancelled) {
          setError(cause instanceof Error ? cause.message : String(cause));
        }
      });
    // Schema revision 25: the About/doctor surface reads the engine's own build/process/limits
    // facts (`GET /v1/engine`) instead of hard-coding them.
    void client
      .engineInfo()
      .then((value) => {
        if (!cancelled) {
          setEngine(value);
        }
      })
      .catch(() => {
        // The health block below still renders the engine state; a not-ready engine is not an
        // About-dialog failure.
        if (!cancelled) {
          setEngine(null);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [client, state.aboutOpen]);

  if (!state.aboutOpen) {
    return null;
  }

  const view = connectionView(state.engine.status);
  const health = state.engine.status?.health ?? null;

  return (
    <ModalOverlay
      className="cd-overlay"
      isOpen
      onOpenChange={(open) => {
        if (!open) {
          dispatch({ type: "about/close" });
        }
      }}
      isDismissable
    >
      <Modal className="cd-modal">
        <Dialog className="cd-dialog" aria-label="About codedon">
          {({ close }) => (
            <>
              <Heading slot="title" className="cd-dialog-title">
                About codedon
              </Heading>
              <Text className="cd-dialog-detail">
                An IDE for agentic work. The window is a webview; the engine daemon (
                <code>codedond</code>) owns your files and state.
              </Text>
              {error !== null ? (
                <p className="cd-error" role="alert">
                  {error}
                </p>
              ) : null}
              <dl className="cd-diagnostics">
                <dt>Shell version</dt>
                <dd>{info?.version ?? "…"}</dd>
                <dt>Contract</dt>
                <dd>
                  {info === null
                    ? "…"
                    : `${info.contractVersion} (schema revision ${info.schemaRevision})`}
                </dd>
                <dt>Contract pair</dt>
                <dd>{contractPair(state.engine.status)}</dd>
                <dt>Engine state</dt>
                <dd>
                  {view.label} — {view.detail}
                </dd>
                <dt>Engine version</dt>
                <dd>{health?.engineVersion ?? "(not running)"}</dd>
                <dt>Platform</dt>
                <dd>{info === null ? "…" : `${info.platform} ${info.arch}`}</dd>
                <dt>Data directory</dt>
                <dd>{info?.dataDir ?? "…"}</dd>
                <dt>Discovery record</dt>
                <dd>{info?.recordPath ?? "…"}</dd>
                <dt>Engine binary</dt>
                <dd>{info?.engineBinary ?? "(not resolved yet)"}</dd>
                <dt>Data directory source</dt>
                <dd>shell-resolved; passed to the engine as --data-dir</dd>
              </dl>
              {health !== null ? (
                <>
                  <Heading slot="title" className="cd-dialog-subtitle">
                    Engine health
                  </Heading>
                  <dl className="cd-diagnostics">
                    <dt>Engine state</dt>
                    <dd>{health.engineState}</dd>
                    <dt>PID / uptime</dt>
                    <dd>
                      {health.pid} / {Math.round(health.uptimeMs / 1000)} s
                    </dd>
                    <dt>Workspaces</dt>
                    <dd>
                      {health.registeredWorkspaces ?? "?"} registered ·{" "}
                      {health.openWorkspaces ?? "?"} open
                    </dd>
                    <dt>Watcher roots</dt>
                    <dd>{health.watcherRoots ?? "?"}</dd>
                    <dt>Event ring</dt>
                    <dd>{health.ringEntries ?? "?"} retained frames</dd>
                  </dl>
                </>
              ) : null}
              {engine !== null ? (
                <>
                  <Heading slot="title" className="cd-dialog-subtitle">
                    Engine build and limits
                  </Heading>
                  <dl className="cd-diagnostics">
                    <dt>Engine version</dt>
                    <dd>{engine.version}</dd>
                    <dt>Build</dt>
                    <dd>
                      {engine.build.profile} · {engine.build.target_os}/{engine.build.target_arch}
                    </dd>
                    <dt>Commit</dt>
                    <dd>{engine.build.commit ?? "not stamped in this build"}</dd>
                    <dt>Data directory (engine)</dt>
                    <dd>{engine.data_dir}</dd>
                    <dt>Uptime</dt>
                    <dd>{Math.round(engine.uptime_ms / 1000)} s</dd>
                    <dt>Request cap</dt>
                    <dd>{engine.limits.request.body_bytes.toLocaleString()} bytes</dd>
                    <dt>Workspace cap</dt>
                    <dd>
                      {engine.limits.workspace.max_registered} registered ·{" "}
                      {engine.limits.workspace.max_open} open
                    </dd>
                    <dt>Event ring</dt>
                    <dd>
                      {engine.limits.events.ring_entries.toLocaleString()} frames ·{" "}
                      {engine.limits.events.max_subscribers} subscribers
                    </dd>
                  </dl>
                </>
              ) : null}
              <div className="cd-dialog-actions">
                <Button className="cd-button" onPress={close}>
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
