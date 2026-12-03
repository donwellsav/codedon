/**
 * The Help activity's view model (schema revision 25).
 *
 * The engine owns the catalog and the search; this module only owns the presentation rules the
 * webview needs: the block parser for the embedded Markdown bodies and the small helpers the UI
 * uses to render a row. It is pure (no DOM, no commands) so it runs in Vitest and the browser.
 *
 * The renderer is deliberately a **small, safe subset** of Markdown: headings, paragraphs,
 * bullet lists, pipe tables and fenced code. The bodies are compiled into the engine from
 * `docs/help/*.md` (trusted static assets), and every block renders as React text nodes — no HTML
 * string is ever injected.
 */

/** One catalog row (`/v1/help` / `/v1/help/{topic}` share the shape). */
export interface HelpTopicRow {
  id: string;
  title: string;
  summary: string;
  tags: string[];
  body_bytes: number;
}

/** The topic response body. */
export interface HelpTopicBody {
  ok: boolean;
  topic: HelpTopicRow;
  body: string;
  source: string;
}

/** One parsed Markdown block. */
export type HelpBlock =
  | { kind: "heading"; level: 2 | 3 | 4; text: string }
  | { kind: "paragraph"; text: string }
  | { kind: "bullets"; items: string[] }
  | { kind: "table"; header: string[]; rows: string[][] }
  | { kind: "code"; text: string };

/** Split one pipe-table line into cells, trimming the outer pipes. */
function tableCells(line: string): string[] {
  let text = line.trim();
  if (text.startsWith("|")) {
    text = text.slice(1);
  }
  if (text.endsWith("|")) {
    text = text.slice(0, -1);
  }
  return text.split("|").map((cell) => cell.trim());
}

/** True when a table line is the `| --- | --- |` separator row. */
function isTableSeparator(line: string): boolean {
  const cells = tableCells(line);
  return cells.length > 0 && cells.every((cell) => /^:?-{2,}:?$/.test(cell.replace(/\s+/g, "")));
}

/**
 * Parse a help body into blocks. The first H1 is dropped: the reader already shows the topic
 * title, so repeating it would duplicate the heading in the accessibility tree.
 */
export function parseHelpMarkdown(body: string): HelpBlock[] {
  const lines = body.replace(/\r\n?/g, "\n").split("\n");
  const blocks: HelpBlock[] = [];
  let index = 0;
  let titleDropped = false;

  while (index < lines.length) {
    const line = lines[index] ?? "";
    const trimmed = line.trim();

    if (trimmed === "") {
      index += 1;
      continue;
    }

    if (trimmed.startsWith("```")) {
      const code: string[] = [];
      index += 1;
      while (index < lines.length && !(lines[index] ?? "").trim().startsWith("```")) {
        code.push(lines[index] ?? "");
        index += 1;
      }
      index += 1; // closing fence (or end)
      blocks.push({ kind: "code", text: code.join("\n") });
      continue;
    }

    if (trimmed.startsWith("# ")) {
      if (!titleDropped) {
        titleDropped = true;
      } else {
        blocks.push({ kind: "heading", level: 2, text: trimmed.slice(2).trim() });
      }
      index += 1;
      continue;
    }
    if (trimmed.startsWith("## ")) {
      blocks.push({ kind: "heading", level: 3, text: trimmed.slice(3).trim() });
      index += 1;
      continue;
    }
    if (trimmed.startsWith("### ")) {
      blocks.push({ kind: "heading", level: 4, text: trimmed.slice(4).trim() });
      index += 1;
      continue;
    }

    if (trimmed.startsWith("|")) {
      const tableLines: string[] = [];
      while (index < lines.length && (lines[index] ?? "").trim().startsWith("|")) {
        tableLines.push(lines[index] ?? "");
        index += 1;
      }
      const header = tableCells(tableLines[0] ?? "");
      const rows = tableLines
        .slice(1)
        .filter((row) => !isTableSeparator(row))
        .map(tableCells);
      if (header.length > 0) {
        blocks.push({ kind: "table", header, rows });
      }
      continue;
    }

    if (trimmed.startsWith("- ")) {
      const items: string[] = [];
      while (index < lines.length && (lines[index] ?? "").trim().startsWith("- ")) {
        items.push((lines[index] ?? "").trim().slice(2).trim());
        index += 1;
      }
      blocks.push({ kind: "bullets", items });
      continue;
    }

    const paragraph: string[] = [trimmed];
    index += 1;
    while (index < lines.length) {
      const next = (lines[index] ?? "").trim();
      if (
        next === "" ||
        next.startsWith("#") ||
        next.startsWith("|") ||
        next.startsWith("- ") ||
        next.startsWith("```")
      ) {
        break;
      }
      paragraph.push(next);
      index += 1;
    }
    blocks.push({ kind: "paragraph", text: paragraph.join(" ") });
  }

  return blocks;
}

/** A short "3 topics" / "1 topic" label. */
export function helpCountLabel(count: number): string {
  return `${count} ${count === 1 ? "topic" : "topics"}`;
}

/** The reading-order label used by the search empty state. */
export function topicTagsLabel(topic: HelpTopicRow): string {
  return topic.tags.join(", ");
}
