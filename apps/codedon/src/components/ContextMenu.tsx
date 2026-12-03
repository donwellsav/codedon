/**
 * A small, controlled context menu used by the Explorer and the tab strip.
 *
 * React Aria's `MenuTrigger` positions its popover from a trigger's press event; this shell opens
 * menus from a raw `contextmenu` event at the pointer (and from a row's `⋯` button), so the menu is
 * rendered directly at a fixed point. The semantics are still the ARIA menu pattern: `role="menu"`,
 * `role="menuitem"` children, first item focused on open, `Escape` closes, arrow keys move focus, and
 * an outside pointer press dismisses it.
 */
import type { JSX } from "react";
import { useEffect, useRef } from "react";

/** One item: `danger` paints the destructive verb. */
export interface ContextMenuItem {
  id: string;
  label: string;
  danger?: boolean;
}

export function ContextMenu({
  x,
  y,
  label,
  items,
  onAction,
  onClose,
}: {
  x: number;
  y: number;
  label: string;
  items: readonly ContextMenuItem[];
  onAction: (id: string) => void;
  onClose: () => void;
}): JSX.Element {
  const ref = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const container = ref.current;
    container?.querySelector<HTMLButtonElement>('[role="menuitem"]')?.focus();
    const dismiss = (event: Event): void => {
      if (event instanceof PointerEvent && container?.contains(event.target as Node) === true) {
        return;
      }
      onClose();
    };
    document.addEventListener("pointerdown", dismiss, true);
    return () => {
      document.removeEventListener("pointerdown", dismiss, true);
    };
  }, [onClose]);

  const move = (delta: number): void => {
    const container = ref.current;
    if (container === null) {
      return;
    }
    const buttons = [...container.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')];
    const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
    const next = buttons[(index + delta + buttons.length) % buttons.length];
    next?.focus();
  };

  return (
    <div
      ref={ref}
      role="menu"
      aria-label={label}
      className="cd-context-menu"
      style={{ left: x, top: y }}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          onClose();
          return;
        }
        if (event.key === "ArrowDown") {
          event.preventDefault();
          move(1);
          return;
        }
        if (event.key === "ArrowUp") {
          event.preventDefault();
          move(-1);
          return;
        }
        if (event.key === "Tab") {
          onClose();
        }
      }}
    >
      {items.map((item) => (
        <button
          key={item.id}
          type="button"
          role="menuitem"
          tabIndex={-1}
          className={item.danger === true ? "cd-context-item cd-menu-danger" : "cd-context-item"}
          onClick={() => {
            onAction(item.id);
            onClose();
          }}
        >
          {item.label}
        </button>
      ))}
    </div>
  );
}
