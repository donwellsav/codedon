/**
 * Theme tokens and the WCAG contrast gate (phase B6, research §7).
 *
 * Two shipped themes (`dark`, `light`) share one token contract; `system` picks one from
 * `prefers-color-scheme`. The values here mirror `src/styles/tokens.css` — the Vitest gate parses
 * the CSS and fails if they drift, then evaluates every pair in `CONTRAST_PAIRS` (text ≥ 4.5,
 * non-text control boundaries ≥ 3). A token without a pair is a test failure, so the table cannot
 * rot. CM6/xterm derive from the same values at runtime, so "no `dark: true` hard-code" is a
 * structural consequence.
 */

export type ThemeName = "dark" | "light";

export interface ThemeTokens {
  "surface-0": string;
  "surface-1": string;
  "surface-2": string;
  "surface-3": string;
  "surface-hover": string;
  "surface-active": string;
  "border-subtle": string;
  "border-strong": string;
  "control-border": string;
  "focus-ring": string;
  "text-primary": string;
  "text-secondary": string;
  "text-muted": string;
  "text-on-accent": string;
  accent: string;
  "accent-strong": string;
  success: string;
  warning: string;
  danger: string;
  info: string;
  "chip-ignored-bg": string;
  "chip-sensitive-bg": string;
}

/** The dark token set (the shipped default). */
export const DARK_TOKENS: ThemeTokens = {
  "surface-0": "#0b0e14",
  "surface-1": "#11151c",
  "surface-2": "#161b23",
  "surface-3": "#1c222c",
  "surface-hover": "#232b37",
  "surface-active": "#2b3442",
  "border-subtle": "#1f2731",
  "border-strong": "#2f3a48",
  "control-border": "#606d80",
  "focus-ring": "#6aa6ff",
  "text-primary": "#e6edf3",
  "text-secondary": "#a9b6c3",
  "text-muted": "#8b98a6",
  "text-on-accent": "#06101f",
  accent: "#6aa6ff",
  "accent-strong": "#8dbcff",
  success: "#4ac48a",
  warning: "#e3b341",
  danger: "#f06a6a",
  info: "#7cc7e8",
  "chip-ignored-bg": "#1d232c",
  "chip-sensitive-bg": "#3a2a17",
};

/** The light token set (new in B6). */
export const LIGHT_TOKENS: ThemeTokens = {
  "surface-0": "#f6f7f9",
  "surface-1": "#ffffff",
  "surface-2": "#f0f2f5",
  "surface-3": "#e7eaef",
  "surface-hover": "#e9edf3",
  "surface-active": "#dfe5ee",
  "border-subtle": "#e2e6ec",
  "border-strong": "#c8cfd9",
  "control-border": "#6b7684",
  "focus-ring": "#1f5fbf",
  "text-primary": "#12161d",
  "text-secondary": "#3c4552",
  "text-muted": "#4f5763",
  "text-on-accent": "#ffffff",
  accent: "#1f5fbf",
  "accent-strong": "#174a96",
  success: "#1b6e3c",
  warning: "#7a4f00",
  danger: "#b3261e",
  info: "#0f5c78",
  "chip-ignored-bg": "#eceff3",
  "chip-sensitive-bg": "#fff1d6",
};

/** The two shipped token sets. */
export const THEMES: Record<ThemeName, ThemeTokens> = {
  dark: DARK_TOKENS,
  light: LIGHT_TOKENS,
};

export interface ContrastPair {
  label: string;
  fg: keyof ThemeTokens;
  bg: keyof ThemeTokens;
  threshold: number;
}

/**
 * Every pair the UI actually composes. Text pairs use WCAG 1.4.3 (4.5:1); control boundaries and the
 * focus ring use 1.4.11 (3:1). Decorative separators (`border-strong`) are deliberately absent.
 */
export const CONTRAST_PAIRS: ContrastPair[] = [
  { label: "text-primary / surface-0", fg: "text-primary", bg: "surface-0", threshold: 4.5 },
  { label: "text-primary / surface-1", fg: "text-primary", bg: "surface-1", threshold: 4.5 },
  { label: "text-primary / surface-2", fg: "text-primary", bg: "surface-2", threshold: 4.5 },
  { label: "text-primary / surface-3", fg: "text-primary", bg: "surface-3", threshold: 4.5 },
  {
    label: "text-primary / surface-hover",
    fg: "text-primary",
    bg: "surface-hover",
    threshold: 4.5,
  },
  { label: "text-secondary / surface-1", fg: "text-secondary", bg: "surface-1", threshold: 4.5 },
  { label: "text-muted / surface-1", fg: "text-muted", bg: "surface-1", threshold: 4.5 },
  { label: "text-muted / surface-2", fg: "text-muted", bg: "surface-2", threshold: 4.5 },
  { label: "text-muted / surface-3", fg: "text-muted", bg: "surface-3", threshold: 4.5 },
  { label: "accent / surface-1", fg: "accent", bg: "surface-1", threshold: 4.5 },
  { label: "accent-strong / surface-1", fg: "accent-strong", bg: "surface-1", threshold: 4.5 },
  { label: "success / surface-1", fg: "success", bg: "surface-1", threshold: 4.5 },
  { label: "warning / surface-1", fg: "warning", bg: "surface-1", threshold: 4.5 },
  { label: "danger / surface-1", fg: "danger", bg: "surface-1", threshold: 4.5 },
  { label: "info / surface-1", fg: "info", bg: "surface-1", threshold: 4.5 },
  { label: "text-on-accent / accent", fg: "text-on-accent", bg: "accent", threshold: 4.5 },
  { label: "focus-ring / surface-0", fg: "focus-ring", bg: "surface-0", threshold: 3 },
  { label: "focus-ring / surface-1", fg: "focus-ring", bg: "surface-1", threshold: 3 },
  { label: "control-border / surface-1", fg: "control-border", bg: "surface-1", threshold: 3 },
  { label: "control-border / surface-2", fg: "control-border", bg: "surface-2", threshold: 3 },
  { label: "control-border / surface-3", fg: "control-border", bg: "surface-3", threshold: 3 },
];

/** Parse `#rrggbb` into RGB channels (0..1). */
export function parseHex(hex: string): [number, number, number] {
  const match = /^#([0-9a-f]{6})$/i.exec(hex.trim());
  if (match === null) {
    throw new Error(`\`${hex}\` is not a six-digit hex colour`);
  }
  const value = match[1]!;
  return [
    Number.parseInt(value.slice(0, 2), 16) / 255,
    Number.parseInt(value.slice(2, 4), 16) / 255,
    Number.parseInt(value.slice(4, 6), 16) / 255,
  ];
}

/** WCAG 2.x relative luminance. */
export function relativeLuminance(hex: string): number {
  const channel = (value: number): number =>
    value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  const [red, green, blue] = parseHex(hex).map(channel) as [number, number, number];
  return 0.2126 * red + 0.7152 * green + 0.0722 * blue;
}

/** WCAG contrast ratio, not rounded (4.49 fails 4.5). */
export function contrastRatio(foreground: string, background: string): number {
  const lighter = Math.max(relativeLuminance(foreground), relativeLuminance(background));
  const darker = Math.min(relativeLuminance(foreground), relativeLuminance(background));
  return (lighter + 0.05) / (darker + 0.05);
}

export interface ContrastRow extends ContrastPair {
  ratio: number;
  pass: boolean;
}

/** Evaluate every pair for one theme. */
export function evaluateContrast(theme: ThemeName): ContrastRow[] {
  const tokens = THEMES[theme];
  return CONTRAST_PAIRS.map((pair) => {
    const ratio = contrastRatio(tokens[pair.fg], tokens[pair.bg]);
    return { ...pair, ratio, pass: ratio >= pair.threshold };
  });
}

/** The failing pairs for one theme (empty means the theme passes the gate). */
export function contrastFailures(theme: ThemeName): ContrastRow[] {
  return evaluateContrast(theme).filter((row) => !row.pass);
}

/** A `color-mix`-free style object for inline previews (the real UI uses CSS custom properties). */
export function cssVariables(theme: ThemeName): Record<string, string> {
  const tokens = THEMES[theme];
  const out: Record<string, string> = {};
  for (const [name, value] of Object.entries(tokens)) {
    out[`--${name}`] = value;
  }
  return out;
}
