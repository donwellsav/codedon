/**
 * The convert sheet (phase B5): a document's bytes → md/txt/html through the fmtmcp sidecar.
 *
 * The sheet is honest about its own state: the target list is the **sidecar's** capability
 * document (not a hard-coded table), the 5 MiB decoded cap and the filename rule are validated
 * before the upload, and when no sidecar is staged the sheet says so and keeps the button
 * disabled with that reason. The dropped-content report is rendered as the engine sent it.
 */
import type { JSX } from "react";
import { useEffect, useState } from "react";
import { Button, Input, Label, TextField } from "react-aria-components";

import type { ConvertCapabilitiesResponse } from "../../lib/api/generated/ConvertCapabilitiesResponse";
import type { ConvertResponse } from "../../lib/api/generated/ConvertResponse";
import {
  convertFacts,
  decodedBase64Bytes,
  droppedRows,
  MAX_CONVERT_BYTES,
  validateConvert,
} from "../../lib/model/b5";
import { useCommandClient, useShellDispatch } from "../useShell";
import { useRootId } from "../b3/common";
import "./b5.css";

/** Read one picked file as base64 (the browser holds the bytes; the engine decodes for real). */
async function fileToBase64(file: File): Promise<string> {
  const bytes = new Uint8Array(await file.arrayBuffer());
  let binary = "";
  const step = 0x8000;
  for (let index = 0; index < bytes.length; index += step) {
    binary += String.fromCharCode(...bytes.subarray(index, index + step));
  }
  return btoa(binary);
}

export function ConvertPanel(): JSX.Element {
  const client = useCommandClient();
  const root = useRootId();
  const dispatch = useShellDispatch();
  const [capabilities, setCapabilities] = useState<ConvertCapabilitiesResponse | null>(null);
  const [capabilitiesError, setCapabilitiesError] = useState<string | null>(null);
  const [filename, setFilename] = useState("");
  const [content, setContent] = useState("");
  const [target, setTarget] = useState("md");
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<ConvertResponse | null>(null);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let cancelled = false;
    client
      .convertCapabilities()
      .then((value) => {
        if (!cancelled) {
          setCapabilities(value);
          const first = value.targets[0];
          if (first !== undefined) {
            setTarget(first.id);
          }
        }
      })
      .catch((failure: unknown) => {
        if (!cancelled) {
          setCapabilitiesError(failure instanceof Error ? failure.message : String(failure));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [client]);

  const available = capabilities?.available === true;
  const decodedBytes = decodedBase64Bytes(content);
  const validation = validateConvert(root ?? "", filename, target, content, capabilities);

  async function chooseFile(file: File): Promise<void> {
    setError(null);
    setResult(null);
    try {
      const base64 = await fileToBase64(file);
      setFilename(file.name);
      setContent(base64);
      if (decodedBase64Bytes(base64) > MAX_CONVERT_BYTES) {
        setError("that file is larger than the 5 MiB decoded cap; pick a smaller document");
      }
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    }
  }

  async function convert(): Promise<void> {
    if (validation.request === null) {
      setError(validation.error);
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const response = await client.convert(validation.request);
      setResult(response);
      dispatch({
        type: "announce",
        text: `Converted ${response.filename} (${response.bytes} bytes, ${response.dropped.length} dropped).`,
      });
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }

  const blockedReason = !available
    ? (capabilities?.unavailable_reason ??
      capabilitiesError ??
      "the fmtmcp sidecar is not available in this build")
    : null;

  return (
    <section className="cd-b5" aria-label="Convert">
      <div className="cd-b5-head">
        <h1 className="cd-b5-title">Convert</h1>
        <span className="cd-b5-muted">
          docx/md/html → {capabilities?.targets.map((entry) => entry.id).join(", ") ?? "…"} through
          the fmtmcp sidecar; the 5 MiB decoded cap and the bare-filename rule are enforced
          engine-side.
        </span>
      </div>
      <div className="cd-b5-panel">
        <div className="cd-b5-form">
          <label className="cd-b5-field">
            <span>Document (docx, md, html or htm; at most 5 MiB)</span>
            <input
              type="file"
              aria-label="Document"
              accept=".docx,.md,.html,.htm"
              onChange={(event) => {
                const file = event.target.files?.[0];
                if (file !== undefined) {
                  void chooseFile(file);
                }
              }}
            />
          </label>
          <TextField
            className="cd-b5-field"
            value={filename}
            onChange={(value) => {
              setFilename(value);
              setResult(null);
            }}
            isDisabled={!available}
          >
            <Label>Filename</Label>
            <Input placeholder="report.docx" />
          </TextField>
          <p className="cd-b5-muted">
            {filename === ""
              ? "no document picked"
              : `${filename} · ${decodedBytes} decoded byte(s)`}
          </p>
          <label className="cd-b5-field">
            <span>Target format</span>
            <select
              value={target}
              aria-label="Target format"
              disabled={!available}
              onChange={(event) => {
                setTarget(event.target.value);
                setResult(null);
              }}
            >
              {(
                capabilities?.targets ?? [
                  { id: "md", label: "Markdown", from: [] },
                  { id: "txt", label: "Plain text", from: [] },
                  { id: "html", label: "HTML", from: [] },
                ]
              ).map((entry) => (
                <option key={entry.id} value={entry.id}>
                  {entry.label} (.{entry.id})
                </option>
              ))}
            </select>
          </label>
          <div className="cd-b5-actions">
            <Button
              isDisabled={busy || !available || validation.request === null}
              onPress={() => {
                void convert();
              }}
            >
              Convert
            </Button>
            {blockedReason === null ? null : (
              <span className="cd-b5-muted" role="note">
                {blockedReason}
              </span>
            )}
            {validation.error === null || blockedReason !== null ? null : (
              <span className="cd-b5-muted" role="note">
                {validation.error}
              </span>
            )}
          </div>
          {error === null ? null : <p className="cd-b5-error">{error}</p>}
          {result === null ? null : (
            <section aria-label="Conversion result">
              <h2 className="cd-b5-title">Converted</h2>
              <dl className="cd-b5-facts">
                {convertFacts(result).map((fact) => (
                  <div key={fact.label} style={{ display: "contents" }}>
                    <dt>{fact.label}</dt>
                    <dd>{fact.value}</dd>
                  </div>
                ))}
              </dl>
              <h3 className="cd-b5-group-title">Dropped content</h3>
              <p className="cd-b5-muted">{droppedRows(result).sentence}</p>
              {result.dropped.length === 0 ? null : (
                <table className="cd-b5-table" aria-label="Dropped content">
                  <thead>
                    <tr>
                      <th scope="col">Kind</th>
                      <th scope="col">Reason</th>
                    </tr>
                  </thead>
                  <tbody>
                    {result.dropped.map((dropped, index) => (
                      <tr key={`${dropped.kind}-${String(index)}`}>
                        <td>{dropped.kind}</td>
                        <td>{dropped.reason}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
              <h3 className="cd-b5-group-title">Content</h3>
              <pre className="cd-b5-pre" aria-label="Converted content">
                {result.content}
              </pre>
            </section>
          )}
        </div>
      </div>
    </section>
  );
}
