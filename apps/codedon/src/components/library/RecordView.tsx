/**
 * The record view (phase B1, the old `ide-record` capture's surface).
 *
 * Title/summary/tags, the identity table, actions, provenance and the three inspector tabs
 * (Details / Evidence / Context). The tabs read the same `/v1/library/entries/{id}` record and the
 * context pack route; no field is invented and the build status is labelled *recorded*, never
 * "verified by codedon".
 */
import type { JSX } from "react";
import { useEffect, useState } from "react";
import { Button, Tab, TabList, TabPanel, Tabs } from "react-aria-components";

import type {
  LibraryContextResponse,
  LibraryFileResponse,
  LibraryRecordResponse,
} from "../../lib/model/library";
import {
  buildHonestyLabel,
  evidenceRows,
  formatBytes,
  identityRows,
  provenanceRows,
} from "../../lib/model/library";
import { useCommandClient } from "../useShell";

interface RecordViewProps {
  id: string;
  onBack: () => void;
}

function Rows({ rows }: { rows: { label: string; value: string }[] }): JSX.Element {
  return (
    <dl className="cd-lib-dl">
      {rows.map((row) => (
        <div className="cd-lib-dl-row" key={`${row.label}:${row.value}`}>
          <dt>{row.label}</dt>
          <dd>{row.value}</dd>
        </div>
      ))}
    </dl>
  );
}

export function RecordView({ id, onBack }: RecordViewProps): JSX.Element {
  const client = useCommandClient();
  const [record, setRecord] = useState<LibraryRecordResponse | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState("details");
  const [context, setContext] = useState<LibraryContextResponse | null>(null);
  const [contextError, setContextError] = useState<string | null>(null);
  const [file, setFile] = useState<LibraryFileResponse | null>(null);
  const [fileError, setFileError] = useState<string | null>(null);
  const [starred, setStarred] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setRecord(null);
    setError(null);
    setContext(null);
    setFile(null);
    void client
      .libraryRecord(id)
      .then((next) => {
        if (!cancelled) {
          setRecord(next);
        }
      })
      .catch((loadError: unknown) => {
        if (!cancelled) {
          setError(String(loadError));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [client, id]);

  useEffect(() => {
    if (tab !== "context" || context !== null || contextError !== null) {
      return;
    }
    let cancelled = false;
    void client
      .libraryContext(id, {})
      .then((pack) => {
        if (!cancelled) {
          setContext(pack);
        }
      })
      .catch((loadError: unknown) => {
        if (!cancelled) {
          setContextError(String(loadError));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [client, id, tab, context, contextError]);

  const copyToClipboard = (text: string, what: string): void => {
    void client
      .clipboardWriteText(text)
      .then(() => {
        setNotice(`${what} copied to the clipboard.`);
      })
      .catch((copyError: unknown) => {
        setNotice(`Copy failed: ${String(copyError)}`);
      });
  };

  const openExample = (): void => {
    if (record === null) {
      return;
    }
    const candidate = record.payload.example_file ?? record.entry.entry_file;
    if (candidate === undefined) {
      setFileError("This record has no example or entry file recorded.");
      return;
    }
    setFileError(null);
    void client
      .libraryFile(id, { path: candidate })
      .then(setFile)
      .catch((readError: unknown) => {
        setFileError(String(readError));
      });
  };

  const copyContext = (): void => {
    if (context !== null) {
      copyToClipboard(context.markdown, "Context pack");
      return;
    }
    void client
      .libraryContext(id, {})
      .then((pack) => {
        setContext(pack);
        copyToClipboard(pack.markdown, "Context pack");
      })
      .catch((loadError: unknown) => {
        setNotice(`Context pack failed: ${String(loadError)}`);
      });
  };

  if (error !== null) {
    return (
      <section className="cd-editor cd-library" aria-label="Record">
        <div className="cd-lib-empty">
          <h1 className="cd-placeholder-title">Record</h1>
          <p className="cd-lib-error">{error}</p>
          <Button className="cd-lib-back" onPress={onBack}>
            Back to the library
          </Button>
        </div>
      </section>
    );
  }

  if (record === null) {
    return (
      <section className="cd-editor cd-library" aria-label="Record">
        <p className="cd-muted">Loading record {id}…</p>
      </section>
    );
  }

  const entry = record.entry;
  return (
    <section className="cd-editor cd-library" aria-label="Record">
      <header className="cd-lib-record-head">
        <Button className="cd-lib-back" onPress={onBack} aria-label="Back to the library">
          ‹ Library
        </Button>
        <div className="cd-lib-record-title-block">
          <h1 className="cd-lib-record-title">{entry.title}</h1>
          <p className="cd-lib-record-summary">{entry.summary}</p>
          <p className="cd-lib-record-tags">
            {entry.tags.map((tag) => (
              <span className="cd-lib-tag" key={tag}>
                {tag}
              </span>
            ))}
          </p>
        </div>
        <div className="cd-lib-record-actions">
          <Button
            className="cd-lib-action"
            onPress={openExample}
            aria-label="Open example"
          >
            Open example
          </Button>
          <Button className="cd-lib-action" onPress={copyContext}>
            Copy context pack
          </Button>
          <Button
            className="cd-lib-action"
            onPress={() => {
              setTab("evidence");
            }}
          >
            Evidence inspector
          </Button>
          <Button
            className="cd-lib-action"
            aria-pressed={starred}
            onPress={() => {
              setStarred((value) => !value);
            }}
          >
            {starred ? "★ Starred" : "☆ Star"}
          </Button>
          <Button
            className="cd-lib-action"
            isDisabled
            aria-label="Use in project (phase B1b owns the scaffold job)"
          >
            Use in project
          </Button>
          <p className="cd-lib-disabled-reason">
            Use-in-project needs the scaffold/vend job runner (phase B1b/B5); until then the old app
            remains the product for that flow.
          </p>
        </div>
      </header>

      {notice !== null ? (
        <p className="cd-lib-notice" role="status">
          {notice}
        </p>
      ) : null}

      <div className="cd-lib-record-body">
        <section className="cd-lib-record-left" aria-label="Record identity">
          <h2 className="cd-lib-heading">Identity</h2>
          <Rows rows={identityRows(record)} />
          <h2 className="cd-lib-heading">Usage</h2>
          <pre className="cd-lib-code">{`# Cargo.toml
${entry.package ?? entry.id} = { path = "vendor/${entry.id}" }`}</pre>
          <p className="cd-lib-muted">
            Start at <code>{entry.entry_file ?? "the payload README"}</code>; upstream source{" "}
            <code>{record.source.repo}</code>.
          </p>
          {record.closure.length > 0 ? (
            <>
              <h2 className="cd-lib-heading">Closure</h2>
              <ul className="cd-lib-list">
                {record.closure.map((member) => (
                  <li key={member.package}>
                    {member.package}{" "}
                    <span className="cd-lib-muted">
                      {member.resolved
                        ? `→ ${member.id ?? "?"} (${member.build ?? "?"})`
                        : "unresolved"}
                    </span>
                  </li>
                ))}
              </ul>
            </>
          ) : null}
          <h2 className="cd-lib-heading">Provenance</h2>
          <Rows rows={provenanceRows(record)} />
        </section>

        <section className="cd-lib-record-right" aria-label="Record inspector">
          <Tabs
            className="cd-lib-tabs"
            selectedKey={tab}
            onSelectionChange={(key) => {
              if (typeof key === "string") {
                setTab(key);
              }
            }}
          >
            <TabList className="cd-lib-tab-list" aria-label="Record inspector">
              <Tab id="details" className="cd-lib-tab">
                Details
              </Tab>
              <Tab id="evidence" className="cd-lib-tab">
                Evidence
              </Tab>
              <Tab id="context" className="cd-lib-tab">
                Context
              </Tab>
            </TabList>
            <TabPanel id="details" className="cd-lib-tab-panel">
              <p>
                <strong>Build:</strong> {buildHonestyLabel(record.build.status)}
              </p>
              {record.license_note !== undefined ? (
                <p className="cd-lib-note">
                  <strong>Licence note:</strong> {record.license_note}
                </p>
              ) : null}
              <p>
                <strong>Notes:</strong> {entry.notes || "none recorded"}
              </p>
              <p>
                <strong>Dependencies:</strong>{" "}
                {entry.deps.length > 0 ? entry.deps.join(", ") : "none recorded"}
              </p>
              <p>
                <strong>Payload:</strong> {record.payload.files} files ·{" "}
                {formatBytes(record.payload.bytes)}
              </p>
              {record.scrap_md_available ? (
                <>
                  <h3 className="cd-lib-heading">Record</h3>
                  {record.scrap_md_truncated ? (
                    <p className="cd-lib-note">
                      The record is larger than 400,000 bytes and is truncated.
                    </p>
                  ) : null}
                  <pre className="cd-lib-code cd-lib-scrap">{record.scrap_md ?? ""}</pre>
                </>
              ) : (
                <p className="cd-lib-note">The record Markdown (SCRAP.md) is missing.</p>
              )}
            </TabPanel>
            <TabPanel id="evidence" className="cd-lib-tab-panel">
              <p className="cd-lib-note">
                Evidence, not a verdict. The risk band and limitations were recorded by the
                library's generator; running Verify re-hashes the payload and licence evidence and
                reports problems — it never repairs or re-runs the build.
              </p>
              <Rows rows={evidenceRows(record)} />
              {record.license_evidence !== undefined ? (
                <>
                  <h3 className="cd-lib-heading">Licence evidence</h3>
                  <Rows
                    rows={[
                      { label: "Scope", value: record.license_evidence.scope },
                      ...record.license_evidence.files.map((file) => ({
                        label: file.spdx || "(notice)",
                        value: `${file.path} · sha256 ${file.sha256}`,
                      })),
                    ]}
                  />
                </>
              ) : null}
              {record.payload.hash !== undefined ? (
                <p className="cd-lib-mono">Payload manifest SHA-256: {record.payload.hash}</p>
              ) : null}
            </TabPanel>
            <TabPanel id="context" className="cd-lib-tab-panel">
              {contextError !== null ? <p className="cd-lib-error">{contextError}</p> : null}
              {context === null ? (
                <p className="cd-muted">Loading the context pack…</p>
              ) : (
                <>
                  <p className="cd-lib-note">
                    {context.bytes} bytes · budget {context.max_bytes}
                    {context.truncated ? " · truncated" : ""}
                    {context.trimmed.length > 0
                      ? ` · trimmed: ${context.trimmed.join(", ")}`
                      : ""}
                  </p>
                  <pre className="cd-lib-code cd-lib-context">{context.markdown}</pre>
                  <Button
                    className="cd-lib-action"
                    onPress={() => {
                      copyToClipboard(context.markdown, "Context pack");
                    }}
                  >
                    Copy context pack
                  </Button>
                </>
              )}
            </TabPanel>
          </Tabs>
        </section>
      </div>

      {file !== null || fileError !== null ? (
        <section className="cd-lib-file-preview" aria-label="Example file">
          <header className="cd-lib-compare-header">
            <h2>{file?.path ?? "Example"}</h2>
            <Button
              className="cd-lib-compare-clear"
              onPress={() => {
                setFile(null);
                setFileError(null);
              }}
            >
              Close
            </Button>
          </header>
          {fileError !== null ? <p className="cd-lib-error">{fileError}</p> : null}
          {file !== null ? (
            <>
              <p className="cd-lib-muted">
                {file.language} · {file.line_count} lines · sha256 {file.sha256}
              </p>
              <pre className="cd-lib-code">{file.content}</pre>
            </>
          ) : null}
        </section>
      ) : null}
    </section>
  );
}
