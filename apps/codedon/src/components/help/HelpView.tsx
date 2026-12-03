/**
 * The Help activity (schema revision 25): a searchable, offline topic catalog served by the engine.
 *
 * The catalog and the search both come from `GET /v1/help` (through the typed `help_index` command);
 * the body comes from `GET /v1/help/{topic}` (`help_topic`). Nothing is bundled into the webview, so
 * the Help activity cannot disagree with the engine about the topics, and no network is involved.
 *
 * Accessibility: a React Aria `SearchField` + `ListBox` (roving focus, real option semantics) and a
 * labelled article for the reader. The Markdown body is rendered as React text blocks — never as an
 * HTML string — by `parseHelpMarkdown`.
 */
import type { JSX, ReactNode } from "react";
import { useEffect, useRef, useState } from "react";
import { Input, ListBox, ListBoxItem, SearchField, Text } from "react-aria-components";

import { useCommandClient } from "../useShell";
import {
  helpCountLabel,
  parseHelpMarkdown,
  topicTagsLabel,
  type HelpBlock,
  type HelpTopicBody,
  type HelpTopicRow,
} from "../../lib/model/help";
import "./help.css";

/** Render inline `code` and **bold** spans as React nodes (no HTML injection). */
function inline(text: string): ReactNode[] {
  return text.split(/(`[^`]*`|\*\*[^*]+\*\*)/g).map((part, index) => {
    if (part.startsWith("`") && part.endsWith("`") && part.length >= 2) {
      return <code key={index}>{part.slice(1, -1)}</code>;
    }
    if (part.startsWith("**") && part.endsWith("**") && part.length >= 4) {
      return <strong key={index}>{part.slice(2, -2)}</strong>;
    }
    return <span key={index}>{part}</span>;
  });
}

function Block({ block }: { block: HelpBlock }): JSX.Element {
  switch (block.kind) {
    case "heading": {
      const Tag = block.level === 3 ? "h3" : "h4";
      return <Tag className="cd-help-heading">{block.text}</Tag>;
    }
    case "paragraph":
      return <p className="cd-help-paragraph">{inline(block.text)}</p>;
    case "bullets":
      return (
        <ul className="cd-help-list">
          {block.items.map((item, index) => (
            <li key={index}>{inline(item)}</li>
          ))}
        </ul>
      );
    case "table":
      return (
        <div className="cd-help-tablewrap">
          <table className="cd-help-table">
            <thead>
              <tr>
                {block.header.map((cell, index) => (
                  <th key={index} scope="col">
                    {inline(cell)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {block.rows.map((row, rowIndex) => (
                <tr key={rowIndex}>
                  {row.map((cell, cellIndex) => (
                    <td key={cellIndex}>{inline(cell)}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
    case "code":
      return (
        <pre className="cd-help-code">
          <code>{block.text}</code>
        </pre>
      );
  }
}

/** The body renderer for one topic. */
function HelpBody({ body }: { body: string }): JSX.Element {
  const blocks = parseHelpMarkdown(body);
  return (
    <div className="cd-help-body">
      {blocks.map((block, index) => (
        <Block key={index} block={block} />
      ))}
    </div>
  );
}

export function HelpView(): JSX.Element {
  const client = useCommandClient();
  const [query, setQuery] = useState("");
  const [topics, setTopics] = useState<HelpTopicRow[] | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [topic, setTopic] = useState<HelpTopicBody | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const searchSequence = useRef(0);

  // Catalog + server-side filter (the engine's old offline search: terms, every term, no ranking).
  useEffect(() => {
    const sequence = ++searchSequence.current;
    let cancelled = false;
    const timer = window.setTimeout(
      () => {
        setLoading(true);
        void client
          .helpIndex(query.trim() === "" ? undefined : query.trim())
          .then((response) => {
            if (cancelled || sequence !== searchSequence.current) {
              return;
            }
            setTopics(response.topics);
            setError(null);
            setSelected((current) => {
              if (current !== null && response.topics.some((row) => row.id === current)) {
                return current;
              }
              return response.topics[0]?.id ?? null;
            });
          })
          .catch((cause: unknown) => {
            if (cancelled || sequence !== searchSequence.current) {
              return;
            }
            setTopics([]);
            setSelected(null);
            setTopic(null);
            setError(cause instanceof Error ? cause.message : String(cause));
          })
          .finally(() => {
            if (!cancelled && sequence === searchSequence.current) {
              setLoading(false);
            }
          });
      },
      query.trim() === "" ? 0 : 150,
    );
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [client, query]);

  // Reader: one topic body at a time, cancelled when the selection changes.
  useEffect(() => {
    if (selected === null) {
      setTopic(null);
      return;
    }
    let cancelled = false;
    // Never show the previous topic's body under a new selection while the request is in flight.
    setTopic(null);
    void client
      .helpTopic(selected)
      .then((response) => {
        if (!cancelled) {
          setTopic(response);
          setError(null);
        }
      })
      .catch((cause: unknown) => {
        if (!cancelled) {
          setTopic(null);
          setError(cause instanceof Error ? cause.message : String(cause));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [client, selected]);

  return (
    <section className="cd-help" aria-label="Help">
      <header className="cd-help-header">
        <div>
          <h1 className="cd-help-title">Help</h1>
          <p className="cd-help-lead">
            Offline topics compiled into the engine. Search the catalog, then read a topic; nothing
            leaves this machine.
          </p>
        </div>
        <span className="cd-help-count" data-testid="help-count">
          {topics === null ? "Loading…" : helpCountLabel(topics.length)}
        </span>
      </header>

      {error !== null ? (
        <p className="cd-error" role="alert">
          {error}
        </p>
      ) : null}

      <SearchField
        className="cd-help-search"
        aria-label="Search help"
        value={query}
        onChange={setQuery}
      >
        <Input placeholder="Search help topics" />
      </SearchField>

      <div className="cd-help-layout">
        <nav className="cd-help-nav" aria-label="Help topics">
          {topics === null ? (
            <p className="cd-muted">Loading topics…</p>
          ) : topics.length === 0 ? (
            <p className="cd-muted" role="status">
              No topics match “{query.trim()}”. Clear the search to see the catalog.
            </p>
          ) : (
            <ListBox
              aria-label="Help topics"
              selectionMode="single"
              selectedKeys={selected === null ? [] : [selected]}
              onSelectionChange={(keys) => {
                const next = Array.from(keys)[0];
                if (typeof next === "string") {
                  setSelected(next);
                }
              }}
            >
              {topics.map((row) => (
                <ListBoxItem
                  key={row.id}
                  id={row.id}
                  textValue={`${row.title} ${row.summary}`}
                  className="cd-help-row"
                >
                  <span className="cd-help-row-title">{row.title}</span>
                  <Text slot="description" className="cd-help-row-summary">
                    {row.summary}
                  </Text>
                </ListBoxItem>
              ))}
            </ListBox>
          )}
        </nav>

        <article className="cd-help-reader" aria-label={topic?.topic.title ?? "Help topic"}>
          {loading && topics === null ? (
            <p className="cd-muted">Loading…</p>
          ) : topic === null ? (
            <p className="cd-muted" role="status">
              Select a topic to read it.
            </p>
          ) : (
            <>
              <header className="cd-help-reader-header">
                <h2 className="cd-help-reader-title">{topic.topic.title}</h2>
                <p className="cd-help-reader-summary">{topic.topic.summary}</p>
                <dl className="cd-help-facts">
                  <dt>Topic</dt>
                  <dd>
                    <code>{topic.topic.id}</code>
                  </dd>
                  <dt>Tags</dt>
                  <dd>{topicTagsLabel(topic.topic)}</dd>
                  <dt>Source</dt>
                  <dd>
                    <code>{topic.source}</code>
                  </dd>
                  <dt>Size</dt>
                  <dd>{topic.topic.body_bytes.toLocaleString()} bytes</dd>
                </dl>
              </header>
              <HelpBody body={topic.body} />
            </>
          )}
        </article>
      </div>
    </section>
  );
}
