/**
 * Settings → Language servers (phase B8.5 follow-up).
 *
 * The engine owns detection, the effective configuration and the persisted user layer; this
 * component is a thin editor over the three config routes:
 *  - `lsp_config` reads the per-server rows + observed states;
 *  - `lsp_config_set` applies one row's enable switch or its `initializationOptions` JSON;
 *  - `lsp_config_import` imports an old configuration document and reports every refused entry;
 *  - `lsp_config_detect` forgets the 60 s probe cache and re-probes.
 *
 * The JSON editor only validates the *envelope* (it must parse); the server's `initializationOptions`
 * schema is the server's, so it is passed through verbatim — the honest boundary.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useState } from "react";
import { Button, Switch, TextArea, Label } from "react-aria-components";

import type { LspConfigResponse } from "../../lib/api/generated/LspConfigResponse";
import type { LspConfigServerView } from "../../lib/api/generated/LspConfigServerView";
import type { LspServerConfigChange } from "../../lib/api/generated/LspServerConfigChange";
import {
  configServerJson,
  configSourceLabel,
  parseConfigJson,
  workspaceConfigStatus,
  type LspConfigScope,
} from "../../lib/lsp/model";
import { useCommandClient, useShellState } from "../useShell";

export function LspSection(): JSX.Element {
  const client = useCommandClient();
  const state = useShellState();
  const workspace = state.activeWorkspace ?? state.workspaces.items[0]?.id ?? null;
  const [config, setConfig] = useState<LspConfigResponse | null>(null);
  const [scope, setScope] = useState<LspConfigScope>("user");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [json, setJson] = useState("");
  const [importOpen, setImportOpen] = useState(false);
  const [importText, setImportText] = useState("");
  const [importSkipped, setImportSkipped] = useState<Array<{ id: string; reason: string }>>([]);

  const load = useCallback(async (): Promise<void> => {
    if (workspace === null) {
      return;
    }
    setBusy(true);
    setError(null);
    try {
      setConfig(await client.lspConfig({ workspace }));
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }, [client, workspace]);

  useEffect(() => {
    void load();
  }, [load]);

  const change = async (
    server: LspConfigServerView,
    change: Partial<Omit<LspServerConfigChange, "id">>,
  ): Promise<void> => {
    if (workspace === null) {
      return;
    }
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const next = await client.lspConfigSet({
        workspace,
        servers: [{ id: server.id, ...change }],
        scope,
      });
      setConfig(next);
      setNotice(`Saved ${server.id}.`);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  };

  const saveJson = async (server: LspConfigServerView): Promise<void> => {
    const parsed = parseConfigJson(json);
    if (!parsed.ok) {
      setError(`The JSON is not valid: ${parsed.error}`);
      return;
    }
    await change(server, { initialization_options: parsed.value });
    setEditing(null);
  };

  const detect = async (): Promise<void> => {
    if (workspace === null) {
      return;
    }
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      await client.lspConfigDetect({ workspace });
      await load();
      setNotice("Detection cache cleared and every known server re-probed.");
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  };

  const importConfig = async (): Promise<void> => {
    if (workspace === null) {
      return;
    }
    const parsed = parseConfigJson(importText);
    if (!parsed.ok) {
      setError(`The import document is not valid JSON: ${parsed.error}`);
      return;
    }
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const response = await client.lspConfigImport({ workspace, config: parsed.value, scope });
      setConfig(response.config);
      setImportSkipped(response.skipped);
      setNotice(
        `Imported ${response.imported.length} server(s)${response.skipped.length === 0 ? "" : `; ${response.skipped.length} refused`}.`,
      );
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  };

  if (workspace === null) {
    return (
      <div className="cd-settings-rows">
        <p className="cd-muted">
          No workspace is open. Language-server detection and per-server states are
          workspace-scoped: open a folder first.
        </p>
      </div>
    );
  }

  return (
    <section className="cd-lsp-settings" aria-label="Language servers">
      <header className="cd-lsp-settings-header">
        <h3>Language servers</h3>
        <div className="cd-dialog-actions">
          <Button className="cd-button" isDisabled={busy} onPress={() => void detect()}>
            Detect servers
          </Button>
          <Button
            className="cd-button"
            isDisabled={busy}
            onPress={() => {
              setImportOpen(!importOpen);
            }}
          >
            Import old configuration…
          </Button>
          <Button className="cd-button" isDisabled={busy} onPress={() => void load()}>
            Reload
          </Button>
        </div>
      </header>
      <p className="cd-muted">
        Servers are detected from PATH and the known tool directories, never bundled. A disabled
        server is never started; a server's JSON options are passed through verbatim.
      </p>
      <div className="cd-lsp-scope" role="group" aria-label="Configuration layer">
        <span className="cd-muted">Write to:</span>
        <Button
          className="cd-button"
          aria-pressed={scope === "user"}
          isDisabled={busy}
          onPress={() => setScope("user")}
        >
          User settings
        </Button>
        <Button
          className="cd-button"
          aria-pressed={scope === "workspace"}
          isDisabled={busy}
          onPress={() => setScope("workspace")}
        >
          This workspace
        </Button>
        <span className="cd-muted" data-testid="lsp-workspace-layer">
          {workspaceConfigStatus(config?.workspace)}
        </span>
      </div>
      <p className="cd-muted">
        {scope === "workspace"
          ? "Changes are written to the workspace layer and restart that server, so it takes effect immediately."
          : "Changes are written to the user layer (data directory); a running server is restarted so it takes effect immediately."}
      </p>
      {notice !== null ? (
        <p className="cd-settings-notice" role="status">
          {notice}
        </p>
      ) : null}
      {error !== null ? (
        <p className="cd-error" role="alert">
          {error}
        </p>
      ) : null}
      {config === null ? (
        <p className="cd-muted">Loading the language-server configuration…</p>
      ) : (
        <table className="cd-lsp-table">
          <caption className="cd-visually-hidden">Language server configuration</caption>
          <thead>
            <tr>
              <th scope="col">Server</th>
              <th scope="col">Languages</th>
              <th scope="col">State</th>
              <th scope="col">Enabled</th>
              <th scope="col">Options</th>
            </tr>
          </thead>
          <tbody>
            {config.servers.map((server) => (
              <tr key={server.id} data-server={server.id} data-state={server.state}>
                <th scope="row">
                  <span className="cd-lsp-server-id">{server.id}</span>
                  {server.source === "registry" ? null : (
                    <span className="cd-chip" data-testid={`lsp-source-${server.id}`}>
                      {configSourceLabel(server.source)}
                    </span>
                  )}
                </th>
                <td>{server.languages.join(", ")}</td>
                <td>
                  <span className={`cd-chip cd-lsp-state cd-lsp-state-${server.state}`}>
                    {server.state}
                  </span>
                  {server.version === undefined ? null : (
                    <span className="cd-lsp-version">{server.version}</span>
                  )}
                  {server.install_hint !== undefined && server.state === "not_installed" ? (
                    <span className="cd-lsp-hint">{server.install_hint}</span>
                  ) : null}
                </td>
                <td>
                  <Switch
                    aria-label={`Enable ${server.id}`}
                    isSelected={server.enabled}
                    isDisabled={busy}
                    onChange={(selected) => void change(server, { enabled: selected })}
                  >
                    <span className="cd-switch-track" aria-hidden="true" />
                  </Switch>
                </td>
                <td>
                  <Button
                    className="cd-button"
                    isDisabled={busy}
                    onPress={() => {
                      setEditing(editing === server.id ? null : server.id);
                      setJson(configServerJson(server));
                      setError(null);
                    }}
                  >
                    {editing === server.id ? "Hide JSON" : "Edit JSON…"}
                  </Button>
                  {server.env_keys.length === 0 ? null : (
                    <div className="cd-lsp-env">env: {server.env_keys.join(", ")}</div>
                  )}
                  {editing === server.id ? (
                    <div className="cd-lsp-json">
                      <TextArea
                        className="cd-json-editor"
                        aria-label={`initializationOptions for ${server.id}`}
                        value={json}
                        onChange={(event) => setJson(event.target.value)}
                        rows={8}
                        spellCheck={false}
                      />
                      <Label className="cd-field-label">
                        initializationOptions (JSON; empty clears)
                      </Label>
                      <div className="cd-dialog-actions">
                        <Button
                          className="cd-button"
                          isDisabled={busy}
                          onPress={() => void saveJson(server)}
                        >
                          Save options
                        </Button>
                        <Button className="cd-button" onPress={() => setEditing(null)}>
                          Cancel
                        </Button>
                      </div>
                    </div>
                  ) : null}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      {importOpen ? (
        <div className="cd-lsp-import">
          <TextArea
            className="cd-json-editor"
            aria-label="Old LSP configuration JSON"
            value={importText}
            onChange={(event) => setImportText(event.target.value)}
            rows={8}
            spellCheck={false}
            placeholder={'{"lsp": {"servers": {"rust-analyzer": {"path": "…"}}}}'}
          />
          <div className="cd-dialog-actions">
            <Button
              className="cd-button"
              isDisabled={busy || importText.trim().length === 0}
              onPress={() => void importConfig()}
            >
              Import configuration
            </Button>
            <Button className="cd-button" onPress={() => setImportOpen(false)}>
              Cancel
            </Button>
          </div>
          {importSkipped.length === 0 ? null : (
            <div className="cd-lsp-import-skipped" role="status">
              <p>Refused entries (nothing was applied for them):</p>
              <ul>
                {importSkipped.map((entry) => (
                  <li key={`${entry.id}:${entry.reason}`}>
                    <code>{entry.id}</code> — {entry.reason}
                  </li>
                ))}
              </ul>
            </div>
          )}
        </div>
      ) : null}
    </section>
  );
}
