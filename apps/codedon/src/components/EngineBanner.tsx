import type { JSX } from "react";
/**
 * Engine banner + failure dialog.
 *
 * A non-blocking banner while the engine is connecting/restarting (architecture §2.4), and — when
 * the supervisor gives up — one dialog with the diagnostics facts and a **Copy diagnostics** button.
 * The UI never shows a spinner that hides a stop, and never restarts silently.
 */
import {
  Button,
  Dialog,
  DialogTrigger,
  Heading,
  Modal,
  ModalOverlay,
  Text,
} from "react-aria-components";

import { connectionView, diagnosticsText, failureSummary } from "../lib/model/engineModel";
import { useCommandClient, useShellController, useShellState } from "./useShell";

export function EngineBanner(): JSX.Element | null {
  const state = useShellState();
  const controller = useShellController();
  const client = useCommandClient();
  const view = connectionView(state.engine.status);
  const summary = failureSummary(state.engine.status);

  if (!view.banner) {
    return null;
  }

  return (
    <div
      className="cd-banner"
      data-tone={view.tone}
      role={view.tone === "error" ? "alert" : "status"}
      aria-live={view.tone === "error" ? "assertive" : "polite"}
    >
      <div className="cd-banner-text">
        <span className="cd-banner-title">{view.label}</span>
        <span className="cd-banner-detail">{view.detail}</span>
        {state.engine.pollError !== null ? (
          <span className="cd-banner-detail cd-muted">
            The shell could not read the engine status: {state.engine.pollError}
          </span>
        ) : null}
      </div>
      <div className="cd-banner-actions">
        {state.engine.status?.state === "restarting" &&
        state.engine.status.restartDeferredReason !== null ? (
          <span className="cd-muted">Restart deferred until work finishes</span>
        ) : null}
        <Button
          className="cd-button"
          onPress={() => {
            controller.dispatchUiAction({ kind: "restartEngine" });
          }}
        >
          Restart engine
        </Button>
        {summary !== null ? (
          <DialogTrigger>
            <Button className="cd-button">Diagnostics…</Button>
            <ModalOverlay className="cd-overlay">
              <Modal className="cd-modal">
                <Dialog className="cd-dialog" aria-label="Engine diagnostics">
                  {({ close }) => (
                    <>
                      <Heading slot="title" className="cd-dialog-title">
                        The engine could not be started
                      </Heading>
                      <Text className="cd-dialog-detail">
                        {summary.code}: {summary.message}
                      </Text>
                      <dl className="cd-diagnostics">
                        <dt>Data directory</dt>
                        <dd>{summary.dataDir ?? "(unknown)"}</dd>
                        <dt>Record</dt>
                        <dd>{summary.recordPath ?? "(unknown)"}</dd>
                        <dt>Log</dt>
                        <dd>{summary.logPath ?? "(the engine never wrote one)"}</dd>
                        <dt>Engine binary</dt>
                        <dd>{summary.engineBinary ?? "(not resolved)"}</dd>
                        <dt>Failures</dt>
                        <dd>{summary.failures}</dd>
                      </dl>
                      {summary.stderrTail.length > 0 ? (
                        <>
                          <Heading slot="title" className="cd-dialog-subtitle">
                            Last stderr lines
                          </Heading>
                          <pre className="cd-diagnostics-log">{summary.stderrTail.join("\n")}</pre>
                        </>
                      ) : null}
                      <div className="cd-dialog-actions">
                        <Button
                          className="cd-button"
                          onPress={() => {
                            void client.clipboardWriteText(diagnosticsText(summary)).catch(() => {
                              /* Copying is best-effort; the text is on screen regardless. */
                            });
                          }}
                        >
                          Copy diagnostics
                        </Button>
                        <Button className="cd-button" onPress={close}>
                          Close
                        </Button>
                      </div>
                    </>
                  )}
                </Dialog>
              </Modal>
            </ModalOverlay>
          </DialogTrigger>
        ) : null}
      </div>
    </div>
  );
}
