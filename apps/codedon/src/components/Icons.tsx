/**
 * The shell's inline icon set (2026 chrome pass).
 *
 * Why hand-authored SVGs instead of the Unicode glyphs the activity bar used before: on the Windows
 * WebView2 and the WebKit proxy several of those codepoints (`⧖`, `⛓`, `⑂`) are missing from the
 * fallback fonts and rendered as tofu boxes, and the ones that did render (⌂, ▤, ✳) had three
 * different optical sizes. One 24-unit grid, one stroke width and `currentColor` makes the chrome
 * legible at 16–18 px on both platforms, and nothing here is an external asset (the icons are drawn
 * for this file, not copied from a product's icon font).
 */
import type { JSX, SVGProps } from "react";

export type IconName =
  | "home"
  | "files"
  | "search"
  | "source-control"
  | "agents"
  | "library"
  | "projects"
  | "receipts"
  | "jobs"
  | "problems"
  | "workflows"
  | "changes"
  | "tools"
  | "inspect"
  | "help"
  | "debug"
  | "settings"
  | "info"
  | "attention"
  | "work"
  | "plus"
  | "new-folder"
  | "bulk-rename"
  | "refresh"
  | "close"
  | "chevron-right"
  | "command"
  | "panel-bottom"
  | "panel-right"
  | "more"
  | "save"
  | "split-right"
  | "split-down";

const PATHS: Record<IconName, JSX.Element> = {
  home: <path d="M4 11.5 12 4l8 7.5V20h-5.5v-5.5h-5V20H4z" />,
  files: (
    <>
      <path d="M7 3h6.5L18 7.5V21H7z" />
      <path d="M13.5 3v4.5H18" />
      <path d="M10 12h5M10 15.5h5" />
    </>
  ),
  search: (
    <>
      <circle cx="10.5" cy="10.5" r="6" />
      <path d="m15 15 4.5 4.5" />
    </>
  ),
  "source-control": (
    <>
      <circle cx="6.5" cy="5" r="2" />
      <circle cx="6.5" cy="19" r="2" />
      <circle cx="17.5" cy="5" r="2" />
      <path d="M6.5 7v10M6.5 10h5.5a5.5 5.5 0 0 0 5.5-5" />
    </>
  ),
  agents: (
    <>
      <path d="M11 3.5 12.6 9l5.4 1.6-5.4 1.6L11 17.5l-1.6-5.3L4 10.6 9.4 9z" />
      <path d="m18 15 .8 2.2 2.2.8-2.2.8L18 21l-.8-2.2L15 18l2.2-.8z" />
    </>
  ),
  library: (
    <>
      <rect x="4" y="4" width="6.5" height="6.5" rx="1" />
      <rect x="13.5" y="4" width="6.5" height="6.5" rx="1" />
      <rect x="4" y="13.5" width="6.5" height="6.5" rx="1" />
      <rect x="13.5" y="13.5" width="6.5" height="6.5" rx="1" />
    </>
  ),
  projects: (
    <path d="M3 7.5A1.5 1.5 0 0 1 4.5 6h4l2 2.5h9A1.5 1.5 0 0 1 21 10v9a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 19z" />
  ),
  receipts: (
    <>
      <path d="M6 3h8.5L18 6.5V21H6z" />
      <path d="M14.5 3v3.5H18" />
      <path d="m9 13 2 2 4-4.5" />
    </>
  ),
  jobs: (
    <>
      <circle cx="12" cy="12" r="8" />
      <path d="M12 7.5V12l3 2" />
    </>
  ),
  problems: (
    <>
      <path d="M12 4 21 20H3z" />
      <path d="M12 10v4.5M12 17.5h.01" />
    </>
  ),
  workflows: (
    <>
      <path d="m9.5 14.5 5-5" />
      <path d="M8.5 17 7 18.5a3.5 3.5 0 0 1-5-5L3.5 12" />
      <path d="M15.5 7 17 5.5a3.5 3.5 0 0 1 5 5L20.5 12" />
    </>
  ),
  changes: (
    <>
      <path d="M8 5v8M4 9h8" />
      <path d="M13 17h7" />
    </>
  ),
  tools: (
    <>
      <path d="M14.5 4a4.5 4.5 0 0 0-4.1 6.3L4 16.7V20h3.3l6.4-6.4A4.5 4.5 0 1 0 14.5 4z" />
      <path d="m12.5 8.5 3 3" />
    </>
  ),
  inspect: (
    <>
      <rect x="3" y="4.5" width="18" height="15" rx="1.5" />
      <path d="M3 9h18" />
      <path d="M6.5 6.8h.01M9.3 6.8h.01" />
    </>
  ),
  help: (
    <>
      <circle cx="12" cy="12" r="8" />
      <path d="M9.5 9.3a2.5 2.5 0 1 1 3.5 2.3c-.7.4-1 .9-1 1.6v.3" />
      <path d="M12 16.6h.01" />
    </>
  ),
  debug: (
    <>
      <rect x="8" y="8" width="8" height="9" rx="4" />
      <path d="M9.5 5 11 7M14.5 5 13 7M4 11h4M16 11h4M4 16h4M16 16h4M12 17v3" />
    </>
  ),
  settings: (
    <>
      <path d="M4 7h9M17 7h3M4 12h3M11 12h9M4 17h11M19 17h1" />
      <circle cx="15" cy="7" r="2" />
      <circle cx="9" cy="12" r="2" />
      <circle cx="17" cy="17" r="2" />
    </>
  ),
  work: (
    <>
      <rect x="3.5" y="7" width="17" height="12" rx="1.5" />
      <path d="M9 7V5.5A1.5 1.5 0 0 1 10.5 4h3A1.5 1.5 0 0 1 15 5.5V7M3.5 12h17" />
    </>
  ),
  attention: (
    <>
      <path d="M12 3a5 5 0 0 0-5 5v3l-1.5 2.5h13L17 11V8a5 5 0 0 0-5-5z" />
      <path d="M10 19a2 2 0 0 0 4 0" />
    </>
  ),
  info: (
    <>
      <circle cx="12" cy="12" r="8" />
      <path d="M12 11v5.5M12 7.6h.01" />
    </>
  ),
  plus: <path d="M12 5v14M5 12h14" />,
  "new-folder": (
    <>
      <path d="M3 7.5A1.5 1.5 0 0 1 4.5 6h4l2 2.5h9A1.5 1.5 0 0 1 21 10v9a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 19z" />
      <path d="M12 11v5M9.5 13.5h5" />
    </>
  ),
  "bulk-rename": (
    <>
      <path d="M4 8h13M14 5l3 3-3 3" />
      <path d="M20 16H7M10 13l-3 3 3 3" />
    </>
  ),
  refresh: (
    <>
      <path d="M20 11a8 8 0 1 0-2.4 6.4" />
      <path d="M20 4.5V11h-6.5" />
    </>
  ),
  close: <path d="m6 6 12 12M18 6 6 18" />,
  "chevron-right": <path d="m9.5 6 6 6-6 6" />,
  command: (
    <>
      <path d="M8 4v16M16 4v16M4 8h16M4 16h16" />
    </>
  ),
  "panel-bottom": (
    <>
      <rect x="3" y="4" width="18" height="16" rx="1.5" />
      <path d="M3 14h18" />
    </>
  ),
  "panel-right": (
    <>
      <rect x="3" y="4" width="18" height="16" rx="1.5" />
      <path d="M15 4v16" />
    </>
  ),
  more: (
    <>
      <circle cx="6" cy="12" r="1" />
      <circle cx="12" cy="12" r="1" />
      <circle cx="18" cy="12" r="1" />
    </>
  ),
  save: (
    <>
      <path d="M5 4h10l4 4v12H5z" />
      <path d="M8 4v5h7V4M8 20v-6h8v6" />
    </>
  ),
  "split-right": (
    <>
      <rect x="3" y="4" width="18" height="16" rx="1.5" />
      <path d="M12 4v16" />
    </>
  ),
  "split-down": (
    <>
      <rect x="3" y="4" width="18" height="16" rx="1.5" />
      <path d="M3 12h18" />
    </>
  ),
};

export interface IconProps extends Omit<SVGProps<SVGSVGElement>, "name"> {
  name: IconName;
  /** Square size in CSS pixels; the shell uses 16 for controls and 18 for the activity bar. */
  size?: number;
}

/** One inline, decorative icon (the accessible name belongs to the surrounding control). */
export function Icon({ name, size = 16, ...rest }: IconProps): JSX.Element {
  return (
    <svg
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="none"
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
      {...rest}
    >
      {PATHS[name]}
    </svg>
  );
}
