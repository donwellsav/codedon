/**
 * The Settings surface (phase B6): a searchable, schema-driven, scope-aware page whose rows are
 * painted from the authored catalog. Every shipped row writes and re-reads; facts render real data;
 * actions run registered commands; deferred rows are never rendered (the no-dead-controls rule).
 *
 * Surfaces: Appearance, Editor, Keys (the keybinding editor + recorder), Workspace, Agents & tools
 * (including the B5 consent revoke), Help & diagnostics (doctor), About (facts, licences, updates).
 */
import {
  Button,
  Dialog,
  Header,
  Input,
  Label,
  Modal,
  ModalOverlay,
  NumberField,
  Radio,
  RadioGroup,
  SearchField,
  Switch,
  Tabs,
  TabList,
  Tab,
  TabPanel,
} from "react-aria-components";
import type { JSX } from "react";
import type { KeyboardEvent as ReactKeyboardEvent } from "react";
import { useEffect, useMemo, useRef, useState } from "react";

import type { AppInfo } from "../../lib/api/generated/AppInfo";
import type { CrashStatus } from "../../lib/api/generated/CrashStatus";
import type { ToolView } from "../../lib/api/generated/ToolView";
import {
  chordFromEvent,
  contextLabel,
  displayChord,
  KEYMAP_CONTEXTS,
  type KeymapContext,
  type KeyboardEventLike,
} from "../../lib/model/keymap";
import {
  filterKeymapRows,
  inspectionSummary,
  keymapCountLine,
  keymapEditorModel,
  type KeymapCommandRow,
  type KeymapInspection,
} from "../../lib/model/keymapEditor";
import { contextStack, type KeymapImportResult } from "../../lib/model/commandsRuntime";
import { commandLabel } from "../../lib/model/commands";
import type { CatalogRow, SettingsSnapshot } from "../../lib/model/settings";
import {
  catalogSections,
  fileState,
  isModified,
  sectionLabel,
  settingSource,
  settingValue,
  visibleRows,
} from "../../lib/model/settings";
import { searchCatalog } from "../../lib/model/settingsSearch";
import { useCommandClient, useShellController, useShellState } from "../useShell";
import { DapAdaptersSection } from "./DapAdaptersSection";
import { EgressSection } from "./EgressSection";
import { LspSection } from "./LspSection";
import { updateStatusView, type UpdateActionKind } from "../../lib/model/updateStatus";

/** The licences text bundled at build time (the Vitest gate hashes the repo file). */
import thirdPartyText from "../../../../../THIRD_PARTY.md?raw";
import thirdPartyWebText from "../../../../../docs/THIRD_PARTY-WEB.md?raw";

const SECTIONS = [
  "appearance",
  "editor",
  "keys",
  "lsp",
  "adapters",
  "workspace",
  "agents",
  "network",
  "help",
  "about",
];

/** The Settings activity. */
export function SettingsView(): JSX.Element {
  const state = useShellState();
  const controller = useShellController();
  const client = useCommandClient();
  const [query, setQuery] = useState("");
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [tools, setTools] = useState<ToolView[]>([]);
  const [section, setSection] = useState<string>(state.settingsSection ?? "appearance");
  const [showLicences, setShowLicences] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [crash, setCrash] = useState<CrashStatus | null>(null);

  useEffect(() => {
    if (state.settingsSection !== null) {
      setSection(state.settingsSection);
    }
  }, [state.settingsSection]);

  useEffect(() => {
    if (state.settingsSchema === null || state.settings === null) {
      void controller.runtime.loadSettings();
    }
    void client
      .appInfo()
      .then(setInfo)
      .catch(() => undefined);
    void client
      .toolsList({})
      .then((response) => setTools(response.tools))
      .catch(() => undefined);
    void client
      .crashStatus()
      .then(setCrash)
      .catch(() => undefined);
  }, [client, controller.runtime, state.settings, state.settingsSchema]);

  const catalog = state.settingsSchema?.catalog ?? [];
  const search = useMemo(
    () => searchCatalog(catalog, query, state.settings),
    [catalog, query, state.settings],
  );

  const setSetting = (id: string, value: unknown, scope: "user" | "workspace" = "user"): void => {
    void controller.runtime.setSetting(id, value, scope);
  };

  const runAction = (command: string): void => {
    if (command === "about.licences") {
      setShowLicences(true);
      return;
    }
    controller.runCommand(command, "palette");
  };

  /**
   * Run one update action and refresh the row from the real status. An install deferred by the idle
   * gate names what would be interrupted and offers the explicit force as a second confirmation —
   * the only path that detaches live terminal sessions.
   */
  const runUpdateAction = async (action: UpdateActionKind, force = false): Promise<void> => {
    try {
      if (action === "check") {
        await client.updateCheck({ manual: true });
      } else if (action === "download") {
        await client.updateDownload();
      } else if (action === "cancel") {
        await client.updateCancel();
      } else {
        try {
          await client.updateInstall({ force });
        } catch (error) {
          const message = error instanceof Error ? error.message : String(error);
          if (
            !force &&
            window.confirm(
              `${message}\n\nRestart anyway? Live terminal sessions are detached (not killed) and an agent turn in flight is interrupted.`,
            )
          ) {
            await client.updateInstall({ force: true });
          } else {
            throw error;
          }
        }
      }
      await controller.runtime.refreshUpdate();
    } catch (error) {
      setNotice(`Update: ${error instanceof Error ? error.message : String(error)}`);
      await controller.runtime.refreshUpdate();
    }
  };

  const revokeConsent = async (tool: string): Promise<void> => {
    try {
      await client.toolConsent({ tool, action: "revoke" });
      setTools((previous) =>
        previous.map((candidate) =>
          candidate.id === tool ? { ...candidate, consent_granted: false } : candidate,
        ),
      );
      setNotice(`Consent revoked for ${tool}.`);
    } catch (error) {
      setNotice(
        `Could not revoke ${tool}: ${error instanceof Error ? error.message : String(error)}`,
      );
    }
  };

  if (state.settings === null || state.settingsSchema === null) {
    return (
      <section className="cd-settings" aria-label="Settings">
        <p className="cd-muted">Loading settings…</p>
      </section>
    );
  }
  const snapshot: SettingsSnapshot = state.settings;

  return (
    <section className="cd-settings" aria-label="Settings">
      <header className="cd-settings-header">
        <h2 className="cd-settings-title">Settings</h2>
        <SearchField
          className="cd-settings-search"
          aria-label="Search settings"
          value={query}
          onChange={setQuery}
        >
          <Input placeholder="Search settings (@modified, @scope:user, @section:keys)…" />
        </SearchField>
        <Button
          className="cd-button"
          onPress={() => {
            setQuery("");
          }}
        >
          Clear
        </Button>
      </header>

      {notice !== null ? (
        <p className="cd-settings-notice" role="status">
          {notice}
        </p>
      ) : null}

      {snapshot.errors.length > 0 ? (
        <div className="cd-settings-banner" role="alert">
          <p>
            {snapshot.errors.length} problem{snapshot.errors.length === 1 ? "" : "s"} in
            settings.json — the defaults are in effect for these keys.
          </p>
          <ul>
            {snapshot.errors.map((issue) => (
              <li key={`${issue.pointer}:${issue.code}`}>
                <code>{issue.pointer || "/"}</code> {issue.message}
                {issue.line !== undefined ? ` (line ${issue.line}:${issue.column ?? 1})` : ""}
              </li>
            ))}
          </ul>
          <div className="cd-settings-actions">
            <Button className="cd-button" onPress={() => runAction("settings.openFile")}>
              Open settings.json
            </Button>
            <Button className="cd-button" onPress={() => void controller.runtime.loadSettings()}>
              Reload
            </Button>
          </div>
        </div>
      ) : null}

      {snapshot.warnings.length > 0 ? (
        <details className="cd-settings-warnings">
          <summary>
            {snapshot.warnings.length} warning{snapshot.warnings.length === 1 ? "" : "s"}
          </summary>
          <ul>
            {snapshot.warnings.map((issue) => (
              <li key={`${issue.pointer}:${issue.code}`}>
                <code>{issue.pointer || "/"}</code> {issue.message}
              </li>
            ))}
          </ul>
        </details>
      ) : null}

      <p className="cd-settings-count" role="status" aria-live="polite">
        {search.countLine}
      </p>

      {search.mode === "search" ? (
        <SearchResults
          rows={search.rows.map((hit) => hit.row)}
          sections={search.sections}
          snapshot={snapshot}
          info={info}
          onOpenSection={(next) => {
            setSection(next);
            setQuery("");
          }}
          onAction={runAction}
          onSet={setSetting}
        />
      ) : (
        <Tabs
          className="cd-settings-tabs"
          orientation="vertical"
          selectedKey={section}
          onSelectionChange={(key) => {
            if (typeof key === "string") {
              setSection(key);
            }
          }}
        >
          <TabList className="cd-settings-rail" aria-label="Settings sections">
            {SECTIONS.filter(
              (candidate) =>
                catalogSections(catalog).includes(candidate) ||
                candidate === "keys" ||
                candidate === "lsp" ||
                candidate === "adapters" ||
                candidate === "network",
            ).map((candidate) => (
              <Tab key={candidate} id={candidate} className="cd-settings-rail-item">
                {sectionLabel(candidate)}
              </Tab>
            ))}
          </TabList>
          {SECTIONS.map((candidate) => (
            <TabPanel key={candidate} id={candidate} className="cd-settings-body">
              {candidate === "keys" ? (
                <KeymapSection />
              ) : candidate === "lsp" ? (
                <LspSection />
              ) : candidate === "adapters" ? (
                <DapAdaptersSection />
              ) : candidate === "help" ? (
                <HelpSection
                  snapshot={snapshot}
                  onRunDoctor={() => void controller.runtime.runDoctor()}
                  onAction={runAction}
                />
              ) : candidate === "about" ? (
                <AboutSection
                  info={info}
                  snapshot={snapshot}
                  crash={crash}
                  onLicences={() => setShowLicences(true)}
                  onRunDoctor={() => void controller.runtime.runDoctor()}
                  onUpdateAction={(action) => void runUpdateAction(action)}
                />
              ) : candidate === "network" ? (
                <EgressSection />
              ) : candidate === "agents" ? (
                <AgentsSection
                  rows={visibleRows(catalog, "agents")}
                  tools={tools}
                  onRevoke={revokeConsent}
                  onAction={runAction}
                />
              ) : (
                <div className="cd-settings-rows">
                  {visibleRows(catalog, candidate).map((row) => (
                    <SettingRow
                      key={row.id}
                      row={row}
                      snapshot={snapshot}
                      onSet={setSetting}
                      onRemove={() => void controller.runtime.removeSetting(row.id)}
                      onAction={runAction}
                    />
                  ))}
                </div>
              )}
            </TabPanel>
          ))}
        </Tabs>
      )}

      {showLicences ? <LicencesDialog onClose={() => setShowLicences(false)} /> : null}
    </section>
  );
}

/** One rendered row with its control, description and provenance. */
function SettingRow({
  row,
  snapshot,
  onSet,
  onRemove,
  onAction,
}: {
  row: CatalogRow;
  snapshot: SettingsSnapshot;
  onSet: (id: string, value: unknown) => void;
  onRemove: () => void;
  onAction: (command: string) => void;
}): JSX.Element {
  const value = settingValue(snapshot.effective, row.id);
  const source = settingSource(snapshot, row.id);
  const modified = isModified(snapshot, row.id);
  const descriptionId = `setting-${row.id.replace(/\./g, "-")}-description`;
  return (
    <div
      className="cd-setting-row"
      data-setting-id={row.id}
      data-control={row.control}
      data-status={row.status.kind}
    >
      <div className="cd-setting-text">
        <span className="cd-setting-label" id={`setting-${row.id.replace(/\./g, "-")}-label`}>
          {row.label}
        </span>
        <span className="cd-setting-description" id={descriptionId}>
          {row.description}
        </span>
        {source !== "default" ? (
          <span className="cd-chip" data-testid={`provenance-${row.id}`}>
            {source === "workspace" ? "Workspace setting" : "User setting"}
          </span>
        ) : null}
      </div>
      <div className="cd-setting-control">
        {row.control === "switch" && row.status.kind === "shipped" ? (
          <Switch
            aria-labelledby={`setting-${row.id.replace(/\./g, "-")}-label`}
            aria-describedby={descriptionId}
            isSelected={Boolean(value)}
            onChange={(selected) => onSet(row.id, selected)}
          >
            <span className="cd-switch-track" aria-hidden="true" />
          </Switch>
        ) : null}
        {row.control === "segmented" && row.status.kind === "shipped" ? (
          <RadioGroup
            aria-labelledby={`setting-${row.id.replace(/\./g, "-")}-label`}
            aria-describedby={descriptionId}
            orientation="horizontal"
            value={String(value)}
            onChange={(next) => onSet(row.id, row.id === "editor.tabSize" ? Number(next) : next)}
            className="cd-segmented"
          >
            <Label className="cd-visually-hidden">{row.label}</Label>
            {row.values.map(([option, label]) => (
              <Radio key={option} value={option} className="cd-segmented-option">
                {label}
              </Radio>
            ))}
          </RadioGroup>
        ) : null}
        {row.control === "number" ? (
          <NumberField
            aria-labelledby={`setting-${row.id.replace(/\./g, "-")}-label`}
            value={typeof value === "number" ? value : 2}
            minValue={2}
            maxValue={8}
            onChange={(next) => onSet(row.id, next)}
          >
            <Label className="cd-visually-hidden">{row.label}</Label>
            <Input />
          </NumberField>
        ) : null}
        {row.control === "action" && row.source !== undefined ? (
          <Button
            className="cd-button"
            aria-describedby={descriptionId}
            onPress={() => {
              const command = row.source!.replace("command:", "");
              if (
                command === "settings.reset" ||
                command === "keymap.reset" ||
                command === "help.resetOnboarding"
              ) {
                if (snapshot.effective.workspace.confirmDestructive) {
                  const message =
                    command === "settings.reset"
                      ? "Reset every setting to its default?"
                      : command === "keymap.reset"
                        ? "Remove every user key binding?"
                        : "Show the start checklist again?";
                  if (!window.confirm(message)) {
                    return;
                  }
                }
              }
              onAction(command);
            }}
          >
            {row.label}
          </Button>
        ) : null}
        {row.control === "fact" ? (
          <span className="cd-setting-fact" data-testid={`fact-${row.id}`}>
            {factValue(row, snapshot)}
          </span>
        ) : null}
        {row.control === "keymap" ? (
          <Button className="cd-button" onPress={() => onAction("keymap.open")}>
            {row.label}
          </Button>
        ) : null}
        {modified ? (
          <Button className="cd-row-reset" onPress={onRemove} aria-label={`Reset ${row.label}`}>
            Reset
          </Button>
        ) : null}
      </div>
    </div>
  );
}

function factValue(row: CatalogRow, snapshot: SettingsSnapshot): string {
  switch (row.id) {
    case "workspace.trust": {
      const record = snapshot.files.find((file) => file.scope === "workspace");
      return record?.ignored === true ? "untrusted (workspace settings ignored)" : "trusted";
    }
    case "agents.limits":
      return "see /v1/agents/limits";
    case "agents.harnesses":
      return "detected by the engine";
    case "agents.mcp":
      return "mounted at /v1/mcp";
    default:
      return "—";
  }
}

/** The search result list (a flat list of rows with an "Open section" per section). */
function SearchResults({
  rows,
  sections,
  snapshot,
  info,
  onOpenSection,
  onAction,
  onSet,
}: {
  rows: CatalogRow[];
  sections: string[];
  snapshot: SettingsSnapshot;
  info: AppInfo | null;
  onOpenSection: (section: string) => void;
  onAction: (command: string) => void;
  onSet: (id: string, value: unknown) => void;
}): JSX.Element {
  return (
    <div className="cd-settings-search-results">
      {sections.map((section) => (
        <div key={section} className="cd-settings-search-group">
          <Button className="cd-settings-open-section" onPress={() => onOpenSection(section)}>
            Open {sectionLabel(section)}
          </Button>
        </div>
      ))}
      <div className="cd-settings-rows">
        {rows.map((row) => (
          <SettingRow
            key={row.id}
            row={row}
            snapshot={snapshot}
            onSet={onSet}
            onRemove={() => onAction("settings.reset")}
            onAction={onAction}
          />
        ))}
      </div>
      {rows.length === 0 && info === null ? (
        <p className="cd-muted">No rows; the schema is still loading.</p>
      ) : null}
    </div>
  );
}

/** The keybinding editor: every command grouped by category, its live chords and `when` scope, the
 * recorder, the unbound commands, the conflict inspector and import/export. */
function KeymapSection(): JSX.Element {
  const state = useShellState();
  const controller = useShellController();
  const snapshot = state.keymap;
  const [filter, setFilter] = useState("");
  const [recording, setRecording] = useState<{
    command: string;
    context: KeymapContext;
    mode: "binding" | "inspect";
  } | null>(null);
  const [preview, setPreview] = useState<string | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [rowContexts, setRowContexts] = useState<Record<string, KeymapContext>>({});
  const [importReport, setImportReport] = useState<KeymapImportResult | null>(null);
  const fileInput = useRef<HTMLInputElement | null>(null);
  const cellRef = useRef<HTMLButtonElement | null>(null);

  if (snapshot === null) {
    return <p className="cd-muted">Loading the keymap…</p>;
  }

  const model = keymapEditorModel(snapshot);
  const visible = filterKeymapRows(model.rows, filter);
  const groups = model.groups
    .map((group) => ({
      category: group.category,
      rows: group.rows.filter((row) => visible.includes(row)),
    }))
    .filter((group) => group.rows.length > 0);
  const inspection = state.keymapInspection as KeymapInspection | null;

  const rowContext = (row: KeymapCommandRow): KeymapContext =>
    rowContexts[row.command] ?? row.bindings[0]?.context ?? "global";

  const startRecording = (
    command: string,
    context: KeymapContext,
    mode: "binding" | "inspect" = "binding",
  ): void => {
    setRecording({ command, context, mode });
    setPreview(null);
    setMessage(null);
  };

  const cancelRecording = (): void => {
    setRecording(null);
    setPreview(null);
  };

  const commit = (command: string, chord: string, context: KeymapContext): void => {
    if (recording?.mode === "inspect") {
      void controller.runtime.inspectKeymap(chord, contextStack(state));
      setRecording(null);
      setPreview(null);
      return;
    }
    void controller.runtime.setBinding(command, chord, context).then((ok) => {
      setMessage(
        ok
          ? `Saved ${displayChord(chord, snapshot.platform)} in the ${context} context.`
          : "The binding was refused (see the notice).",
      );
      setRecording(null);
      setPreview(null);
    });
  };

  /** The recorder: capture the chord, Enter commits, Escape cancels, Backspace resets. */
  const onRecorderKeyDown = (
    event: ReactKeyboardEvent<HTMLButtonElement>,
    command: string,
    context: KeymapContext,
  ): void => {
    if (recording === null || recording.command !== command) {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (event.key === "Escape") {
      cancelRecording();
      return;
    }
    if (event.key === "Backspace") {
      if (recording.mode === "binding") {
        void controller.runtime.removeBinding(command);
        setMessage(`${command} reset to its default binding.`);
      }
      cancelRecording();
      return;
    }
    if (event.key === "Enter" && preview !== null) {
      commit(command, preview, context);
      return;
    }
    const chord = chordFromEvent(event.nativeEvent as unknown as KeyboardEventLike);
    if (chord !== null) {
      setPreview(chord);
    }
  };

  const readImport = async (file: File): Promise<void> => {
    const text = await file.text();
    const report = await controller.runtime.importKeymapDocument(text);
    setImportReport(report);
  };

  return (
    <div className="cd-keymap">
      <header className="cd-keymap-header">
        <h3>Keys</h3>
        <SearchField
          className="cd-keymap-filter"
          aria-label="Filter key bindings"
          value={filter}
          onChange={setFilter}
        >
          <Input placeholder="Filter by command, category, chord or context…" />
        </SearchField>
      </header>
      <div className="cd-keymap-actions">
        <Button className="cd-button" onPress={() => void controller.runtime.exportKeymap()}>
          Export keymap
        </Button>
        <Button className="cd-button" onPress={() => fileInput.current?.click()}>
          Import keymap file…
        </Button>
        <input
          ref={fileInput}
          type="file"
          accept=".json,application/json"
          className="cd-keymap-file"
          aria-label="Import a keymap JSON file"
          onChange={(event) => {
            const file = event.target.files?.[0];
            if (file !== undefined) {
              void readImport(file);
            }
            event.target.value = "";
          }}
        />
        <Button className="cd-button" onPress={() => controller.runCommand("keymap.importOld")}>
          Import old keymap
        </Button>
        <Button className="cd-button" onPress={() => controller.runCommand("keymap.reset")}>
          Reset all bindings
        </Button>
        <Button className="cd-button" onPress={() => controller.runCommand("keymap.openFile")}>
          Open keymap.json
        </Button>
      </div>

      <section className="cd-keymap-inspector" aria-label="Conflict inspector">
        <h4>Conflict inspector</h4>
        <p className="cd-muted">
          {keymapCountLine(model)}. Record a chord to see every binding it has, the context it
          applies in, and which command wins.
        </p>
        <div className="cd-keymap-inspect-row">
          <button
            type="button"
            className="cd-button cd-keymap-inspect-start"
            aria-label="Record a chord to inspect"
            onClick={(event) => {
              // WebKit/Safari does not focus a button on click; the recorder needs the focus so the
              // chord keydown is captured here instead of bubbling to the global dispatcher.
              event.currentTarget.focus();
              startRecording("*", "global", "inspect");
            }}
            onKeyDown={(event) => onRecorderKeyDown(event, "*", "global")}
          >
            {recording?.mode === "inspect"
              ? preview === null
                ? "Press a key combination…"
                : displayChord(preview, snapshot.platform)
              : "Inspect a chord…"}
          </button>
          {inspection !== null ? (
            <p className="cd-keymap-inspect-result" role="status">
              {inspectionSummary(inspection)}
            </p>
          ) : null}
        </div>
        {inspection !== null && inspection.matches.length > 0 ? (
          <table className="cd-keymap-inspect-table">
            <caption className="cd-visually-hidden">Every binding of {inspection.sequence}</caption>
            <thead>
              <tr>
                <th scope="col">Command</th>
                <th scope="col">When</th>
                <th scope="col">Source</th>
                <th scope="col">Active</th>
              </tr>
            </thead>
            <tbody>
              {inspection.matches.map((match) => (
                <tr key={`${match.group}:${match.command}:${match.context}`}>
                  <th scope="row">{commandLabel(match.command)}</th>
                  <td>{contextLabel(match.context)}</td>
                  <td>{match.source}</td>
                  <td>{match.active ? "yes" : "no"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ) : null}
        {model.conflictCount > 0 ? (
          <ul className="cd-keymap-conflicts" aria-label="Keybinding conflicts">
            {snapshot.conflicts.map((conflict) => (
              <li key={`${conflict.context}:${conflict.sequence}`}>
                <strong>{conflict.sequence}</strong> in the {contextLabel(conflict.context)}{" "}
                context: {conflict.commands.map((command) => commandLabel(command)).join(", ")} —{" "}
                {commandLabel(conflict.winner)} wins. Bind the chord to one command to resolve it.
              </li>
            ))}
          </ul>
        ) : (
          <p className="cd-muted" role="status">
            No conflicts.
          </p>
        )}
        {snapshot.problems.length > 0 ? (
          <ul className="cd-keymap-problems" role="status">
            {snapshot.problems.map((problem) => (
              <li key={`${problem.code}:${problem.binding ?? ""}`} data-severity={problem.severity}>
                {problem.message}
              </li>
            ))}
          </ul>
        ) : null}
        {snapshot.reserved.length > 0 ? (
          <details className="cd-keymap-reserved">
            <summary>{snapshot.reserved.length} reserved chords on this platform</summary>
            <ul>
              {snapshot.reserved.map((reserved) => (
                <li key={reserved.sequence}>
                  <code>{reserved.sequence}</code> — {reserved.reason}
                  {reserved.platform === undefined ? "" : ` (${reserved.platform} only)`}
                </li>
              ))}
            </ul>
          </details>
        ) : null}
      </section>

      {importReport !== null ? (
        <section className="cd-keymap-import" aria-label="Keymap import report">
          <p role="status">
            Imported {importReport.applied} binding{importReport.applied === 1 ? "" : "s"}
            {importReport.refused > 0 ? `; ${importReport.refused} refused` : ""}.
          </p>
          {importReport.problems.length > 0 ? (
            <ul>
              {importReport.problems.map((problem) => (
                <li key={problem}>{problem}</li>
              ))}
            </ul>
          ) : null}
        </section>
      ) : null}

      {message !== null ? (
        <p className="cd-settings-notice" role="status">
          {message}
        </p>
      ) : null}

      {model.unbound.length > 0 ? (
        <section className="cd-keymap-unbound-list" aria-label="Unbound commands">
          <h4>Unbound commands ({model.unbound.length})</h4>
          <ul>
            {model.unbound.map((row) => (
              <li key={row.command}>{row.label}</li>
            ))}
          </ul>
        </section>
      ) : null}

      <table className="cd-keymap-table">
        <caption className="cd-visually-hidden">Command key bindings</caption>
        <thead>
          <tr>
            <th scope="col">Command</th>
            <th scope="col">When</th>
            <th scope="col">Keys</th>
            <th scope="col">Source</th>
          </tr>
        </thead>
        {groups.map((group) => (
          <tbody key={group.category} className="cd-keymap-group" data-category={group.category}>
            <tr className="cd-keymap-group-row">
              <th scope="colgroup" colSpan={4}>
                {group.category}
              </th>
            </tr>
            {group.rows.map((row) => {
              const sources = [...new Set(row.bindings.map((binding) => binding.source))];
              const context = rowContext(row);
              return (
                <tr key={row.command} data-command={row.command}>
                  <th scope="row">
                    <span className="cd-keymap-command-label">{row.label}</span>
                    <span className="cd-keymap-command-id" aria-hidden="true">
                      {row.command}
                    </span>
                    {row.problem === undefined ? null : (
                      <span
                        className="cd-keymap-row-problem"
                        aria-hidden="true"
                        title={row.problem}
                      >
                        !
                      </span>
                    )}
                  </th>
                  <td>
                    <select
                      className="cd-keymap-context"
                      aria-label={`When does ${row.label} apply`}
                      value={context}
                      onChange={(event) =>
                        setRowContexts((previous) => ({
                          ...previous,
                          [row.command]: event.target.value as KeymapContext,
                        }))
                      }
                    >
                      {KEYMAP_CONTEXTS.map((candidate) => (
                        <option key={candidate} value={candidate}>
                          {contextLabel(candidate)}
                        </option>
                      ))}
                    </select>
                  </td>
                  <td>
                    <span className="cd-keymap-chords">
                      {row.bindings.length === 0 ? (
                        <span className="cd-keymap-unbound">Unbound</span>
                      ) : (
                        row.bindings.map((binding) => {
                          const isRecording =
                            recording?.mode === "binding" &&
                            recording.command === row.command &&
                            recording.context === binding.context;
                          return (
                            <button
                              key={`${binding.context}:${binding.sequence}`}
                              ref={isRecording ? cellRef : undefined}
                              type="button"
                              className="cd-keymap-chord"
                              aria-label={`${row.label}: ${displayChord(
                                binding.sequence,
                                snapshot.platform,
                              )} when ${contextLabel(binding.context)}. Activate to rebind.`}
                              aria-keyshortcuts={binding.sequence}
                              onClick={(event) => {
                                // WebKit does not focus a button on click (see the inspector).
                                event.currentTarget.focus();
                                startRecording(row.command, binding.context);
                              }}
                              onKeyDown={(event) =>
                                onRecorderKeyDown(event, row.command, binding.context)
                              }
                            >
                              <span className="cd-keymap-chord-keys">
                                {isRecording
                                  ? preview === null
                                    ? "Press a key combination…"
                                    : displayChord(preview, snapshot.platform)
                                  : displayChord(binding.sequence, snapshot.platform)}
                              </span>
                              <span className="cd-keymap-when">
                                {contextLabel(binding.context)}
                              </span>
                            </button>
                          );
                        })
                      )}
                    </span>
                    <button
                      type="button"
                      className="cd-keymap-record"
                      aria-label={`Record a new binding for ${row.label} in the ${context} context`}
                      onClick={(event) => {
                        event.currentTarget.focus();
                        startRecording(row.command, context);
                      }}
                      onKeyDown={(event) => onRecorderKeyDown(event, row.command, context)}
                    >
                      Record…
                    </button>
                    {sources.includes("user") ? (
                      <button
                        type="button"
                        className="cd-keymap-reset-row"
                        aria-label={`Reset ${row.label} to its compiled default`}
                        onClick={() => {
                          void controller.runtime.removeBinding(row.command);
                          setMessage(`${row.label} reset to its compiled default.`);
                        }}
                      >
                        Reset
                      </button>
                    ) : null}
                  </td>
                  <td>{sources.length === 0 ? "—" : sources.join(", ")}</td>
                </tr>
              );
            })}
          </tbody>
        ))}
      </table>
      <p className="cd-muted" aria-live="polite">
        {recording === null
          ? `${visible.length} of ${model.rows.length} commands shown · click a chord to rebind, or Record… to add one in the selected context. Enter commits, Escape cancels, Backspace resets.`
          : recording.mode === "inspect"
            ? preview === null
              ? "Press the chord to inspect."
              : `${displayChord(preview, snapshot.platform)} recorded; release to inspect.`
            : `${recording.command} · ${contextLabel(recording.context)}${
                preview === null
                  ? " — press a chord."
                  : ` — ${displayChord(preview, snapshot.platform)}; Enter commits, Escape cancels.`
              }`}
      </p>
    </div>
  );
}

/** Help & diagnostics: the doctor entry point and the reset actions. */
function HelpSection({
  snapshot,
  onRunDoctor,
  onAction,
}: {
  snapshot: SettingsSnapshot;
  onRunDoctor: () => void;
  onAction: (command: string) => void;
}): JSX.Element {
  const state = useShellState();
  const report = state.doctor;
  return (
    <div className="cd-settings-rows">
      <div className="cd-setting-row">
        <div className="cd-setting-text">
          <span className="cd-setting-label">Check my setup</span>
          <span className="cd-setting-description">
            {report === null ? "Run the shell-composed doctor checks." : report.countsLine}
          </span>
        </div>
        <div className="cd-setting-control">
          <Button className="cd-button" onPress={onRunDoctor}>
            Run doctor
          </Button>
        </div>
      </div>
      {report !== null ? (
        <div className="cd-doctor" aria-label="Doctor checks">
          <p className="cd-doctor-counts" role="status">
            {report.countsLine}
          </p>
          <ul className="cd-doctor-list">
            {report.checks.map((check) => (
              <li key={check.id} data-status={check.status} className="cd-doctor-row">
                <span className="cd-doctor-status">{check.status}</span>
                <span className="cd-doctor-label">{check.label}</span>
                <span className="cd-doctor-detail">{check.detail}</span>
                {check.action !== undefined ? (
                  <Button className="cd-button" onPress={() => onAction(check.action!.command)}>
                    {check.action.label}
                  </Button>
                ) : null}
              </li>
            ))}
          </ul>
          {report.continueDetail !== null ? (
            <p className="cd-muted">{report.continueDetail}</p>
          ) : null}
        </div>
      ) : null}
      <div className="cd-setting-row">
        <div className="cd-setting-text">
          <span className="cd-setting-label">Start checklist</span>
          <span className="cd-setting-description">
            {snapshot.effective.onboarding.skipped
              ? "Skipped; reset shows it again."
              : `${snapshot.effective.onboarding.completed.length}/5 steps done.`}
          </span>
        </div>
        <div className="cd-setting-control">
          <Button className="cd-button" onPress={() => onAction("help.resetOnboarding")}>
            Reset onboarding
          </Button>
        </div>
      </div>
      <div className="cd-setting-row">
        <div className="cd-setting-text">
          <span className="cd-setting-label">Settings file</span>
          <span className="cd-setting-description">
            {snapshot.summary} · {fileState(snapshot, "user")?.path ?? "settings.json"}
          </span>
        </div>
        <div className="cd-setting-control">
          <Button className="cd-button" onPress={() => onAction("settings.openFile")}>
            Open settings.json
          </Button>
        </div>
      </div>
    </div>
  );
}

/** About: the one About surface (the modal dialog renders the same facts). */
export function AboutSection({
  info,
  snapshot,
  crash,
  onLicences,
  onRunDoctor,
  onUpdateAction,
}: {
  info: AppInfo | null;
  snapshot: SettingsSnapshot | null;
  crash: CrashStatus | null;
  onLicences: () => void;
  onRunDoctor: () => void;
  onUpdateAction: (action: UpdateActionKind) => void;
}): JSX.Element {
  const state = useShellState();
  const report = state.doctor;
  const update = updateStatusView(state.update);
  return (
    <div className="cd-about">
      <h3>About codedon</h3>
      <dl className="cd-diagnostics">
        <dt>Shell version</dt>
        <dd>{info?.version ?? "…"}</dd>
        <dt>Build commit</dt>
        <dd>{info?.commit ?? "unknown"}</dd>
        <dt>Contract</dt>
        <dd>
          {info === null ? "…" : `${info.contractVersion} (schema revision ${info.schemaRevision})`}
        </dd>
        <dt>Engine</dt>
        <dd>
          {state.engine.status?.state ?? "unknown"} ·{" "}
          {state.engine.status?.health?.engineVersion ?? "not running"}
        </dd>
        <dt>Platform</dt>
        <dd>{info === null ? "…" : `${info.platform} ${info.arch}`}</dd>
        <dt>Data directory</dt>
        <dd>{info?.dataDir ?? "…"}</dd>
        <dt>Settings</dt>
        <dd>{snapshot?.summary ?? "…"}</dd>
        <dt>Updates</dt>
        <dd data-testid="about-updates">
          <span className={`cd-update cd-update-${update.state}`}>{update.detail}</span>
          {update.action !== null ? (
            <Button
              className="cd-button cd-update-action"
              onPress={() => onUpdateAction(update.action!.action)}
            >
              {update.action.label}
            </Button>
          ) : null}
        </dd>
        <dt>Crash records</dt>
        <dd data-testid="about-crashes">
          {crash === null || crash === undefined
            ? "unavailable"
            : crash.monitor === "running"
              ? `${crash.records.length} local record${crash.records.length === 1 ? "" : "s"} (monitor running, nothing uploaded)`
              : (crash.unavailableReason ?? "crash monitor unavailable")}
        </dd>
        <dt>Doctor</dt>
        <dd>{report === null ? "not run yet" : report.countsLine}</dd>
      </dl>
      <div className="cd-settings-actions">
        <Button className="cd-button" onPress={onLicences}>
          Third-party licences
        </Button>
        <Button className="cd-button" onPress={onRunDoctor}>
          Run doctor
        </Button>
      </div>
    </div>
  );
}

/** Agents & tools: the B5 consent rows with revoke, plus the engine's facts. */
function AgentsSection({
  rows,
  tools,
  onRevoke,
  onAction,
}: {
  rows: CatalogRow[];
  tools: ToolView[];
  onRevoke: (tool: string) => Promise<void>;
  onAction: (command: string) => void;
}): JSX.Element {
  return (
    <div className="cd-settings-rows">
      {rows.map((row) => (
        <div key={row.id} className="cd-setting-row" data-setting-id={row.id}>
          <div className="cd-setting-text">
            <span className="cd-setting-label">{row.label}</span>
            <span className="cd-setting-description">{row.description}</span>
          </div>
          <div className="cd-setting-control">
            {row.status.kind === "action" && row.source !== undefined ? (
              <Button
                className="cd-button"
                onPress={() => onAction(row.source!.replace("command:", ""))}
              >
                {row.label}
              </Button>
            ) : (
              <span className="cd-setting-fact">
                {row.id === "agents.mcp" ? "mounted at /v1/mcp" : "engine fact"}
              </span>
            )}
          </div>
        </div>
      ))}
      <h4 className="cd-settings-subtitle">Tool consent</h4>
      <p className="cd-muted">
        A mutating tool action needs a grant; revoking it here takes effect immediately (the row is
        a Tier-0 database row from phase B5).
      </p>
      <ul className="cd-consent-list">
        {tools.length === 0 ? (
          <li className="cd-muted">No tool cards (the engine is not reachable).</li>
        ) : null}
        {tools.map((tool) => (
          <li key={tool.id} className="cd-consent-row" data-tool={tool.id}>
            <span className="cd-consent-name">
              {tool.name ?? tool.id} <span className="cd-chip">{tool.status}</span>
            </span>
            <span className="cd-consent-state">
              {tool.consent_granted ? "consent granted" : "no consent"}
            </span>
            {tool.consent_granted ? (
              <Button className="cd-button" onPress={() => void onRevoke(tool.id)}>
                Revoke consent
              </Button>
            ) : null}
          </li>
        ))}
      </ul>
    </div>
  );
}

/** The licences dialog: the bundled THIRD_PARTY documents, rendered as text. */
function LicencesDialog({ onClose }: { onClose: () => void }): JSX.Element {
  return (
    <ModalOverlay
      className="cd-overlay"
      isOpen
      onOpenChange={(open) => (open ? undefined : onClose())}
      isDismissable
    >
      <Modal className="cd-modal cd-licences-modal">
        <Dialog className="cd-dialog" aria-label="Third-party licences">
          {({ close }) => (
            <>
              <Header className="cd-dialog-title">Third-party licences</Header>
              <Tabs className="cd-licences-tabs">
                <TabList aria-label="Licence documents">
                  <Tab id="rust">Rust workspace</Tab>
                  <Tab id="web">Web bundle</Tab>
                </TabList>
                <TabPanel id="rust">
                  <pre
                    className="cd-licence-text"
                    tabIndex={0}
                    role="region"
                    aria-label="Rust workspace licence texts"
                  >
                    {thirdPartyText}
                  </pre>
                </TabPanel>
                <TabPanel id="web">
                  <pre
                    className="cd-licence-text"
                    tabIndex={0}
                    role="region"
                    aria-label="Web bundle licence texts"
                  >
                    {thirdPartyWebText}
                  </pre>
                </TabPanel>
              </Tabs>
              <div className="cd-dialog-actions">
                <Button className="cd-button" onPress={close}>
                  Close
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** The bundled licence text, exported so the Vitest hash gate reads the same bytes. */
export const LICENCE_TEXTS = { rust: thirdPartyText, web: thirdPartyWebText };
