/**
 * Language resolution for the editor (research §5.1/E73).
 *
 * Three tiers, in this order:
 *
 * 1. **statistically imported Lezer grammars** for the languages this step ships hot (JS/TS/JSX/TSX,
 *    JSON, Markdown, Python, Rust, HTML, CSS) — imported at module load, so the first parse after
 *    opening such a file needs no network or chunk load;
 * 2. **`@codemirror/language-data`** (143 `LanguageDescription`s) for everything else — `load()` is a
 *    dynamic import, so a `.go`/`.yaml`/`.sql` file pulls its grammar chunk on first use and a
 *    never-opened language costs nothing;
 * 3. **plain text** — the fallback for an unknown extension and for the T2 degraded tier. Plain text
 *    still gets line numbers, search and history.
 *
 * `@codemirror/legacy-modes` is installed but **never imported as a barrel**: language-data imports
 * the per-mode modules itself, and research §4.8/G7-12 treats the 102-module barrel as the failure
 * mode to avoid.
 */

import { LanguageDescription, type LanguageSupport } from "@codemirror/language";
import { languages as languageData } from "@codemirror/language-data";

import { css } from "@codemirror/lang-css";
import { html } from "@codemirror/lang-html";
import { javascript } from "@codemirror/lang-javascript";
import { json } from "@codemirror/lang-json";
import { markdown } from "@codemirror/lang-markdown";
import { python } from "@codemirror/lang-python";
import { rust } from "@codemirror/lang-rust";

/** One statically-imported language entry: file extensions (without the dot) → factory. */
interface StaticLanguage {
  name: string;
  extensions: readonly string[];
  create: () => LanguageSupport;
}

const STATIC_LANGUAGES: readonly StaticLanguage[] = [
  {
    name: "javascript",
    extensions: ["js", "mjs", "cjs", "jsx", "ts", "mts", "cts", "tsx"],
    create: () => javascript({ jsx: true, typescript: true }),
  },
  { name: "json", extensions: ["json", "jsonc", "json5", "map"], create: json },
  { name: "markdown", extensions: ["md", "markdown", "mdx"], create: () => markdown() },
  { name: "python", extensions: ["py", "pyi", "pyw"], create: python },
  { name: "rust", extensions: ["rs"], create: rust },
  { name: "html", extensions: ["html", "htm", "xhtml", "vue", "svelte"], create: () => html() },
  { name: "css", extensions: ["css", "scss", "less"], create: () => css() },
];

/** The lower-case extension of a path (`main.rs` → `rs`; no extension → `""`). */
export function extensionOf(path: string): string {
  const name = path.split("/").at(-1) ?? path;
  const dot = name.lastIndexOf(".");
  if (dot <= 0 || dot === name.length - 1) {
    return "";
  }
  return name.slice(dot + 1).toLowerCase();
}

/** The lower-case file name (`src/Main.RS` → `main.rs`). */
export function fileNameOf(path: string): string {
  return (path.split("/").at(-1) ?? path).toLowerCase();
}

/** The statically-imported language for a path, if one matches. */
export function staticLanguageFor(path: string): LanguageSupport | null {
  const extension = extensionOf(path);
  const entry = STATIC_LANGUAGES.find((candidate) =>
    candidate.extensions.some((candidateExtension) => candidateExtension === extension),
  );
  return entry === undefined ? null : entry.create();
}

/** The statically-imported language's name, for the status bar/tests (null = plain text). */
export function staticLanguageNameFor(path: string): string | null {
  const extension = extensionOf(path);
  return (
    STATIC_LANGUAGES.find((candidate) =>
      candidate.extensions.some((candidateExtension) => candidateExtension === extension),
    )?.name ?? null
  );
}

/** The `LanguageDescription` from `language-data` for a path, if one matches. */
export function languageDescriptionFor(path: string): LanguageDescription | null {
  return LanguageDescription.matchFilename(languageData, fileNameOf(path));
}

/**
 * Load the language for a path.
 *
 * Resolves to `null` for plain text (no language known, or a T2 document where language support is
 * deliberately off). A dynamic-import failure is also `null`: the file still opens, plain.
 */
export async function loadLanguageFor(path: string): Promise<LanguageSupport | null> {
  const staticLanguage = staticLanguageFor(path);
  if (staticLanguage !== null) {
    return staticLanguage;
  }
  const description = languageDescriptionFor(path);
  if (description === null) {
    return null;
  }
  try {
    return await description.load();
  } catch {
    return null;
  }
}
