import type { JSX } from "react";
import {
  Button,
  Checkbox,
  Dialog,
  Heading,
  Modal,
  ModalOverlay,
} from "react-aria-components";

import { useShellController, useShellDispatch, useShellState } from "./useShell";

/**
 * One ranked place for things that block or need a human: agent approvals first, then failed jobs,
 * then diagnostics. DND silences toasts but never hides an approval here.
 */
export function AttentionCenter(): JSX.Element | null {
  const state = useShellState();
  const controller = useShellController();
  const dispatch = useShellDispatch();
  if (!state.attentionOpen) {
    return null;
  }
  const groups: Array<{ label: string; items: typeof state.attention }> = [
    { label: "Needs you", items: state.attention.filter((item) => item.severity === "needs-you") },
    { label: "Failures", items: state.attention.filter((item) => item.severity === "failure") },
    { label: "Warnings", items: state.attention.filter((item) => item.severity === "warning") },
  ].filter((group) => group.items.length > 0);
  return (
    <ModalOverlay
      className="cd-dialog-backdrop"
      isOpen
      isDismissable
      onOpenChange={() => dispatch({ type: "attention/close" })}
    >
      <Modal className="cd-modal cd-attention-modal">
        <Dialog className="cd-dialog" aria-label="Attention">
          <Heading slot="title" className="cd-dialog-title">
            Attention
          </Heading>
          <div className="cd-checkbox-row">
            <Checkbox
              isSelected={state.attentionMuted}
              onChange={(muted) => controller.setAttentionMuted(muted)}
            >
              Do Not Disturb (toasts only; approvals still appear here)
            </Checkbox>
          </div>
          {groups.length === 0 ? (
            <p className="cd-muted">Nothing needs you right now.</p>
          ) : (
            groups.map((group) => (
              <section key={group.label} className="cd-attention-group" aria-label={group.label}>
                <h3 className="cd-attention-heading">{group.label}</h3>
                <ul className="cd-attention-list">
                  {group.items.map((item) => (
                    <li key={item.id} className="cd-attention-row" data-source={item.source}>
                      <div className="cd-attention-copy">
                        <strong>{item.title}</strong>
                        <span className="cd-muted">{item.detail}</span>
                      </div>
                      <div className="cd-attention-actions">
                        <Button
                          className="cd-button"
                          onPress={() => {
                            dispatch({ type: "attention/close" });
                            controller.runCommand(item.command);
                          }}
                        >
                          {item.action}
                        </Button>
                        {item.source === "agent" || item.source === "terminal" ? null : (
                          <Button
                            className="cd-button"
                            onPress={() => {
                              void controller.dismissAttention(item.id);
                            }}
                          >
                            Dismiss
                          </Button>
                        )}
                      </div>
                    </li>
                  ))}
                </ul>
              </section>
            ))
          )}
          <div className="cd-dialog-actions">
            <Button className="cd-button" onPress={() => dispatch({ type: "attention/close" })}>
              Close
            </Button>
          </div>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
