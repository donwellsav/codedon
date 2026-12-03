/** The Help view-model tests (schema revision 25): the small Markdown block parser. */
import { describe, expect, it } from "vitest";

import { helpCountLabel, parseHelpMarkdown, topicTagsLabel, type HelpTopicRow } from "../help";

const body = [
  "# Terminal",
  "",
  "The terminal is **durable**; see `docs/help/terminal.md`.",
  "",
  "## The dock",
  "",
  "- **New terminal** — a shell session",
  "- **Agents** — the detected CLIs",
  "",
  "| chord | action |",
  "| --- | --- |",
  "| `Alt+1…9` | select a tab |",
  "",
  "```text",
  "codedond serve",
  "```",
].join("\n");

describe("parseHelpMarkdown", () => {
  it("drops the H1 (the reader shows the title) and parses the block subset", () => {
    const blocks = parseHelpMarkdown(body);
    expect(blocks).toEqual([
      { kind: "paragraph", text: "The terminal is **durable**; see `docs/help/terminal.md`." },
      { kind: "heading", level: 3, text: "The dock" },
      {
        kind: "bullets",
        items: ["**New terminal** — a shell session", "**Agents** — the detected CLIs"],
      },
      {
        kind: "table",
        header: ["chord", "action"],
        rows: [["`Alt+1…9`", "select a tab"]],
      },
      { kind: "code", text: "codedond serve" },
    ]);
  });

  it("handles CRLF, blank input and a second H1", () => {
    expect(parseHelpMarkdown("")).toEqual([]);
    expect(parseHelpMarkdown("\r\n\r\n")).toEqual([]);
    const blocks = parseHelpMarkdown("# One\n\n# Two\n");
    expect(blocks).toEqual([{ kind: "heading", level: 2, text: "Two" }]);
  });

  it("wraps consecutive prose lines into one paragraph", () => {
    const blocks = parseHelpMarkdown("# Topic\n\nline one\nline two\n\nnext\n");
    expect(blocks).toEqual([
      { kind: "paragraph", text: "line one line two" },
      { kind: "paragraph", text: "next" },
    ]);
  });
});

describe("the help labels", () => {
  it("pluralises the count", () => {
    expect(helpCountLabel(0)).toBe("0 topics");
    expect(helpCountLabel(1)).toBe("1 topic");
    expect(helpCountLabel(9)).toBe("9 topics");
  });

  it("renders the tag list", () => {
    const row: HelpTopicRow = {
      id: "keyboard",
      title: "Keyboard",
      summary: "The command model.",
      tags: ["keys", "palette"],
      body_bytes: 10,
    };
    expect(topicTagsLabel(row)).toBe("keys, palette");
  });
});
