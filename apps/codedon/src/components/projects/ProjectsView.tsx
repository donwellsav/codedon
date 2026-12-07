/**
 * Phase B8.7 — the Projects activity (the old `ide-projects` capture's function).
 *
 * Three orchestration families in one main-area destination, mirroring the engine's families:
 *
 * - **Projects**: the library → project loop. A project row carries the stored definition, the
 *   durable build job, the recorded artifact SHA-256 and the licence bundle. Rebuild, delete and
 *   the licence bundle are explicit actions; a build is a job, so the row refreshes on demand.
 *   **Test** starts the existing B3 check family with `kind: "test"` and the project's directory as
 *   the cwd (`POST /v1/checks`), then links to Jobs and the Problems dock; the detail's test status
 *   is the newest `kind: "test"` record the engine stored for this project's cwd — never a local
 *   guess, and a project with no Cargo.toml answers the engine's typed `check_not_cargo` refusal.
 * - **Clones**: real `git clone` rows under the engine's data directory, with pull and delete.
 * - **Scrapbooks**: the native catalogue of one registered workspace directory, with a filterable
 *   entry table, the generated report/bundle sizes, and real downloads of the report as Markdown
 *   or the in-process PDF (the shell returns the engine's bytes and its SHA-256).
 *
 * Nothing here resolves a path: a root is a registered workspace id, and the engine re-validates
 * every write. The surface reports what the engine returned; it never invents a status.
 */
import type { JSX } from "react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { Button, Tab, TabList, TabPanel, Tabs } from "react-aria-components";

import type { CheckResultView } from "../../lib/api/generated/CheckResultView";
import { latestProjectTest, projectTestLine } from "../../lib/model/checks";
import type { Clone, Project, Scrapbook, ScrapbookEntry } from "../../lib/model/projects";
import {
  artifactRows,
  buildStatusLabel,
  filterClones,
  filterScrapbookEntries,
  formatBytes,
  hasArtifact,
  parsePicks,
  picksError,
  projectCounts,
  projectNameError,
  projectStatusLabel,
  scrapbookLicence,
  shortRevision,
} from "../../lib/model/projects";
import { useCommandClient, useShellDispatch, useShellState } from "../useShell";
import "./projects.css";

type TabId = "projects" | "clones" | "scrapbooks";

function rows(values: { label: string; value: string }[]): JSX.Element {
  return (
    <dl className="cd-lib-dl">
      {values.map((row) => (
        <div className="cd-lib-dl-row" key={`${row.label}:${row.value}`}>
          <dt>{row.label}</dt>
          <dd>{row.value}</dd>
        </div>
      ))}
    </dl>
  );
}

export function ProjectsView(): JSX.Element {
  const client = useCommandClient();
  const state = useShellState();
  const dispatch = useShellDispatch();
  const [tab, setTab] = useState<TabId>("projects");
  const [projects, setProjects] = useState<Project[]>([]);
  const [clones, setClones] = useState<Clone[]>([]);
  const [scrapbooks, setScrapbooks] = useState<Scrapbook[]>([]);
  const [selectedProject, setSelectedProject] = useState<string | null>(null);
  const [selectedScrapbook, setSelectedScrapbook] = useState<string | null>(null);
  const [entries, setEntries] = useState<ScrapbookEntry[]>([]);
  const [entryFilter, setEntryFilter] = useState("");
  const [checks, setChecks] = useState<CheckResultView[]>([]);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const workspaces = state.workspaces.items.filter((workspace) => workspace.trusted);
  const defaultRoot =
    workspaces.find((workspace) => workspace.id === state.activeWorkspace)?.id ??
    workspaces[0]?.id ??
    "";
  const [projectForm, setProjectForm] = useState({ root: defaultRoot, name: "", picks: "" });
  const [cloneForm, setCloneForm] = useState({ url: "", name: "" });
  const [scrapbookForm, setScrapbookForm] = useState({ name: "", root: defaultRoot, path: "" });

  useEffect(() => {
    if (projectForm.root === "" && defaultRoot !== "") {
      setProjectForm((form) => ({ ...form, root: defaultRoot }));
    }
    if (scrapbookForm.root === "" && defaultRoot !== "") {
      setScrapbookForm((form) => ({ ...form, root: defaultRoot }));
    }
  }, [defaultRoot, projectForm.root, scrapbookForm.root]);

  const report = (failure: unknown): void => {
    setError(failure instanceof Error ? failure.message : String(failure));
  };

  const reloadProjects = useCallback(async (): Promise<void> => {
    const page = await client.projectsList();
    setProjects(page.projects);
  }, [client]);

  const reloadClones = useCallback(async (): Promise<void> => {
    const page = await client.clonesList();
    setClones(page.clones);
  }, [client]);

  const reloadScrapbooks = useCallback(async (): Promise<void> => {
    const page = await client.scrapbooksList();
    setScrapbooks(page.scrapbooks);
  }, [client]);

  /**
   * The finished check records for one project's workspace. The engine already lists them newest
   * first; `projectChecks`/`latestProjectTest` do the project-directory match.
   */
  const reloadChecks = useCallback(
    async (root: string): Promise<void> => {
      if (root === "") {
        setChecks([]);
        return;
      }
      const page = await client.checksList({ root, limit: 50 });
      setChecks(page.checks);
    },
    [client],
  );

  useEffect(() => {
    let cancelled = false;
    void Promise.all([client.projectsList(), client.clonesList(), client.scrapbooksList()])
      .then(([projectPage, clonePage, scrapbookPage]) => {
        if (cancelled) {
          return;
        }
        setProjects(projectPage.projects);
        setClones(clonePage.clones);
        setScrapbooks(scrapbookPage.scrapbooks);
      })
      .catch((loadError: unknown) => {
        if (!cancelled) {
          report(loadError);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [client]);

  const refresh = (): void => {
    setBusy(true);
    setError(null);
    const selected = projects.find((row) => row.id === selectedProject);
    void Promise.all([
      reloadProjects(),
      reloadClones(),
      reloadScrapbooks(),
      selected === undefined ? Promise.resolve() : reloadChecks(selected.root),
    ])
      .catch(report)
      .finally(() => {
        setBusy(false);
      });
  };

  const createProject = (): void => {
    const picks = parsePicks(projectForm.picks);
    const nameProblem = projectNameError(projectForm.name);
    const pickProblem = picksError(picks);
    if (projectForm.root === "") {
      setError("Register and trust a workspace first (Explorer → Open folder).");
      return;
    }
    if (nameProblem !== null) {
      setError(nameProblem);
      return;
    }
    if (pickProblem !== null) {
      setError(pickProblem);
      return;
    }
    setBusy(true);
    setError(null);
    void client
      .projectCreate({
        root: projectForm.root,
        name: projectForm.name,
        picks,
        confirm: "call",
      })
      .then((response) => {
        setNotice(
          `Build job ${response.job.id} started for ${response.project.name} (${buildStatusLabel(
            response.project.build?.status ?? "running",
          )}).`,
        );
        setSelectedProject(response.project.id);
        setProjectForm((form) => ({ ...form, name: "", picks: "" }));
        return reloadProjects();
      })
      .catch(report)
      .finally(() => {
        setBusy(false);
      });
  };

  const rebuild = (project: Project): void => {
    setBusy(true);
    setError(null);
    void client
      .projectRebuild(project.id, { confirm: "call" })
      .then((response) => {
        setNotice(`Build job ${response.job.id} started for ${project.name}.`);
        return reloadProjects();
      })
      .catch(report)
      .finally(() => {
        setBusy(false);
      });
  };

  const deleteProject = (project: Project): void => {
    setBusy(true);
    setError(null);
    void client
      .projectDelete(project.id)
      .then((response) => {
        setNotice(`${project.name} removed (${response.removed.length} paths).`);
        if (selectedProject === project.id) {
          setSelectedProject(null);
        }
        return reloadProjects();
      })
      .catch(report)
      .finally(() => {
        setBusy(false);
      });
  };

  /**
   * The Project **Test** action: the existing B3 check family with `kind: "test"` and the project's
   * directory as the cwd. The engine re-validates the path under the trusted workspace and answers a
   * typed `check_not_cargo` when the project has no test command (never a fake pass).
   */
  const startProjectTest = (project: Project): void => {
    setBusy(true);
    setError(null);
    void client
      .checksStart({
        root: project.root,
        kind: "test",
        path: project.name,
        refresh: false,
      })
      .then((response) => {
        setNotice(`Test job ${response.job} started as check ${response.check}.`);
        return reloadChecks(project.root);
      })
      .catch(async (checkFailure: unknown) => {
        // Cargo checks are the structured path. Other ecosystems use the task detector's own
        // `test` task (package.json/justfile/Python); no command is guessed.
        try {
          const detected = await client.tasksList({ root: project.root });
          const test = detected.tasks.find((task) => task.kind === "test");
          if (test === undefined) {
            report(checkFailure);
            return;
          }
          const started = await client.taskRun({
            root: project.root,
            task_id: test.id,
            args: [],
          });
          setNotice(`Test task ${test.label} started as job ${started.job.id}.`);
        } catch {
          report(checkFailure);
        }
      })
      .finally(() => {
        setBusy(false);
      });
  };

  const licenceBundle = (project: Project): void => {
    setBusy(true);
    setError(null);
    void client
      .projectLicenceBundle(project.id, { confirm: "call" })
      .then((response) => {
        setNotice(
          `Licence bundle written: ${response.ids.length} record(s), ${formatBytes(
            response.bytes,
          )}, sha256 ${response.digest.slice(0, 12)}…`,
        );
        return reloadProjects();
      })
      .catch(report)
      .finally(() => {
        setBusy(false);
      });
  };

  const createClone = (): void => {
    if (cloneForm.url.trim() === "") {
      setError("A repository URL is required.");
      return;
    }
    setBusy(true);
    setError(null);
    void client
      .cloneCreate({
        url: cloneForm.url.trim(),
        ...(cloneForm.name.trim() === "" ? {} : { name: cloneForm.name.trim() }),
        confirm: "call",
      })
      .then((response) => {
        setNotice(`Clone job ${response.job.id} started for ${response.clone.name}.`);
        setCloneForm({ url: "", name: "" });
        return reloadClones();
      })
      .catch(report)
      .finally(() => {
        setBusy(false);
      });
  };

  const pullClone = (clone: Clone): void => {
    setBusy(true);
    setError(null);
    void client
      .clonePull(clone.name, { confirm: "call" })
      .then((response) => {
        setNotice(`Pull job ${response.job.id} started for ${clone.name}.`);
        return reloadClones();
      })
      .catch(report)
      .finally(() => {
        setBusy(false);
      });
  };

  const deleteClone = (clone: Clone): void => {
    setBusy(true);
    setError(null);
    void client
      .cloneDelete(clone.name)
      .then(() => {
        setNotice(`${clone.name} removed.`);
        return reloadClones();
      })
      .catch(report)
      .finally(() => {
        setBusy(false);
      });
  };

  const createScrapbook = (): void => {
    if (scrapbookForm.name.trim() === "") {
      setError("A scrapbook name is required.");
      return;
    }
    if (scrapbookForm.root === "") {
      setError("Register and trust a workspace first (Explorer → Open folder).");
      return;
    }
    setBusy(true);
    setError(null);
    void client
      .scrapbookCreate({
        name: scrapbookForm.name.trim(),
        root: scrapbookForm.root,
        ...(scrapbookForm.path.trim() === "" ? {} : { path: scrapbookForm.path.trim() }),
        confirm: "call",
      })
      .then((response) => {
        setNotice(
          `Scrapbook indexed: ${response.scrapbook.files} files, ${formatBytes(
            response.scrapbook.bytes,
          )}.`,
        );
        setSelectedScrapbook(response.scrapbook.id);
        setEntries(response.entries);
        setScrapbookForm((form) => ({ ...form, name: "", path: "" }));
        return reloadScrapbooks();
      })
      .catch(report)
      .finally(() => {
        setBusy(false);
      });
  };

  const openScrapbook = (scrapbook: Scrapbook): void => {
    setSelectedScrapbook(scrapbook.id);
    setEntryFilter("");
    setError(null);
    void client
      .scrapbookGet(scrapbook.id)
      .then((response) => {
        setEntries(response.entries);
      })
      .catch(report);
  };

  const deleteScrapbook = (scrapbook: Scrapbook): void => {
    setBusy(true);
    setError(null);
    void client
      .scrapbookDelete(scrapbook.id)
      .then(() => {
        setNotice(`${scrapbook.name} removed.`);
        if (selectedScrapbook === scrapbook.id) {
          setSelectedScrapbook(null);
          setEntries([]);
        }
        return reloadScrapbooks();
      })
      .catch(report)
      .finally(() => {
        setBusy(false);
      });
  };

  /**
   * Download one report artifact. The shell fetched the engine's exact bytes (and the engine's
   * SHA-256 from the `ETag`); this builds a Blob from those bytes and saves them under the
   * engine-suggested name — no text re-encoding, no path resolved here.
   */
  const downloadReport = (scrapbook: Scrapbook, format: "pdf" | "md"): void => {
    setBusy(true);
    setError(null);
    void client
      .scrapbookReport(scrapbook.id, format)
      .then((artifact) => {
        const binary = window.atob(artifact.data_base64);
        const bytes = new Uint8Array(binary.length);
        for (let index = 0; index < binary.length; index += 1) {
          bytes[index] = binary.charCodeAt(index);
        }
        const blob = new Blob([bytes], { type: artifact.content_type });
        const url = URL.createObjectURL(blob);
        const anchor = document.createElement("a");
        anchor.href = url;
        anchor.download = artifact.file_name;
        anchor.rel = "noopener";
        anchor.click();
        window.setTimeout(() => URL.revokeObjectURL(url), 1000);
        setNotice(
          `Downloaded ${artifact.file_name} (${formatBytes(artifact.bytes)}, ` +
            `sha256 ${artifact.sha256.slice(0, 12)}…).`,
        );
      })
      .catch(report)
      .finally(() => {
        setBusy(false);
      });
  };

  const project = projects.find((row) => row.id === selectedProject) ?? null;
  const scrapbook = scrapbooks.find((row) => row.id === selectedScrapbook) ?? null;
  const projectTest = latestProjectTest(checks, project?.name ?? "");
  // The detail's test status is the engine's stored record for this project's cwd: fetch the
  // workspace's finished checks when a project is selected (the list route is the existing one).
  useEffect(() => {
    if (project === null) {
      setChecks([]);
      return;
    }
    let cancelled = false;
    void client
      .checksList({ root: project.root, limit: 50 })
      .then((page) => {
        if (!cancelled) {
          setChecks(page.checks);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setChecks([]);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [client, project?.id, project?.root]);
  const visibleEntries = useMemo(
    () => filterScrapbookEntries(entries, entryFilter),
    [entries, entryFilter],
  );

  return (
    <section className="cd-editor cd-projects" aria-label="Projects">
      <header className="cd-projects-head">
        <div>
          <h1 className="cd-placeholder-title">Projects</h1>
          <p className="cd-muted">
            The library → project → artifact loop: a build is a durable job, a clone is a real
            repository under the engine's data directory, and a scrapbook is a native catalogue.
          </p>
        </div>
        <Button className="cd-lib-action" onPress={refresh} isDisabled={busy}>
          Refresh
        </Button>
      </header>

      {notice !== null ? (
        <p className="cd-lib-notice" role="status">
          {notice}
        </p>
      ) : null}
      {error !== null ? (
        <p className="cd-lib-error" role="alert">
          {error}
        </p>
      ) : null}

      <Tabs
        className="cd-projects-tabs"
        selectedKey={tab}
        onSelectionChange={(key) => {
          if (typeof key === "string") {
            setTab(key as TabId);
          }
        }}
      >
        <TabList className="cd-lib-tab-list" aria-label="Orchestration families">
          <Tab id="projects" className="cd-lib-tab">
            Projects ({projects.length})
          </Tab>
          <Tab id="clones" className="cd-lib-tab">
            Clones ({clones.length})
          </Tab>
          <Tab id="scrapbooks" className="cd-lib-tab">
            Scrapbooks ({scrapbooks.length})
          </Tab>
        </TabList>

        <TabPanel id="projects" className="cd-lib-tab-panel">
          <div className="cd-projects-form" role="group" aria-label="New project">
            <label>
              Name
              <input
                aria-label="Project name"
                value={projectForm.name}
                placeholder="my-app"
                onChange={(event) => {
                  setProjectForm((form) => ({ ...form, name: event.target.value }));
                }}
              />
            </label>
            <label>
              Picks (comma separated library ids)
              <input
                aria-label="Project picks"
                value={projectForm.picks}
                placeholder="alpha-crate, beta-part"
                onChange={(event) => {
                  setProjectForm((form) => ({ ...form, picks: event.target.value }));
                }}
              />
            </label>
            <label>
              Workspace
              <select
                aria-label="Project workspace"
                value={projectForm.root}
                onChange={(event) => {
                  setProjectForm((form) => ({ ...form, root: event.target.value }));
                }}
              >
                {workspaces.map((workspace) => (
                  <option key={workspace.id} value={workspace.id}>
                    {workspace.name}
                  </option>
                ))}
              </select>
            </label>
            <Button className="cd-lib-action" onPress={createProject} isDisabled={busy}>
              Build project
            </Button>
          </div>

          <div className="cd-projects-split">
            <div className="cd-projects-list" role="group" aria-label="Project list">
              {projects.length === 0 ? (
                <p className="cd-muted">No projects yet. Build one from library picks above.</p>
              ) : (
                <ul className="cd-projects-rows">
                  {projects.map((row) => (
                    <li key={row.id}>
                      <Button
                        className="cd-projects-row"
                        aria-pressed={row.id === selectedProject}
                        onPress={() => {
                          setSelectedProject(row.id);
                        }}
                      >
                        <span className="cd-projects-row-name">{row.name}</span>
                        <span className={`cd-projects-chip is-${row.status}`}>
                          {projectStatusLabel(row.status)}
                        </span>
                        <span className="cd-lib-muted">
                          {row.spec.picks.length} pick(s)
                          {row.build?.files !== undefined ? ` · ${row.build.files} file(s)` : ""}
                        </span>
                      </Button>
                    </li>
                  ))}
                </ul>
              )}
            </div>

            <div className="cd-projects-detail" role="region" aria-label="Project detail">
              {project === null ? (
                <p className="cd-muted">
                  Select a project to see its status, checks and artifacts.
                </p>
              ) : (
                <>
                  <header className="cd-projects-detail-head">
                    <h2 className="cd-lib-heading">{project.name}</h2>
                    <div className="cd-projects-actions">
                      <Button
                        className="cd-lib-action"
                        onPress={() => {
                          rebuild(project);
                        }}
                        isDisabled={busy}
                      >
                        Rebuild
                      </Button>
                      <Button
                        className="cd-lib-action"
                        aria-label={`Test ${project.name}`}
                        onPress={() => {
                          startProjectTest(project);
                        }}
                        isDisabled={busy}
                      >
                        Test
                      </Button>
                      <Button
                        className="cd-lib-action"
                        onPress={() => {
                          licenceBundle(project);
                        }}
                        isDisabled={busy}
                      >
                        Licence bundle
                      </Button>
                      <Button
                        className="cd-lib-action"
                        onPress={() => {
                          dispatch({ type: "activity/set", activity: "jobs" });
                        }}
                      >
                        Open jobs
                      </Button>
                      <Button
                        className="cd-lib-action"
                        onPress={() => {
                          dispatch({ type: "bottom/set", panel: "problems" });
                        }}
                      >
                        Open problems
                      </Button>
                      <Button
                        className="cd-lib-action"
                        onPress={() => {
                          deleteProject(project);
                        }}
                        isDisabled={busy}
                      >
                        Delete
                      </Button>
                    </div>
                  </header>

                  <h3 className="cd-lib-heading">Status</h3>
                  {rows([
                    { label: "Status", value: projectStatusLabel(project.status) },
                    { label: "Root", value: project.root },
                    { label: "Picks", value: project.spec.picks.join(", ") },
                    { label: "CI workflow", value: project.spec.ci ? "yes" : "no" },
                    { label: "Check", value: project.spec.check },
                    {
                      label: "Build",
                      value:
                        project.build === undefined
                          ? "never built"
                          : `${buildStatusLabel(project.build.status)} · job ${project.build.job}`,
                    },
                    { label: "Test", value: projectTestLine(projectTest) },
                    {
                      label: "Files",
                      value: String(projectCounts(project).files),
                    },
                    {
                      label: "Artifact SHA-256",
                      value: project.build?.artifact_sha256 ?? "not recorded",
                    },
                  ])}
                  {project.build?.error !== undefined ? (
                    <p className="cd-lib-error">Build error: {project.build.error}</p>
                  ) : null}

                  <h3 className="cd-lib-heading">Artifacts</h3>
                  {artifactRows(project).length === 0 ? (
                    <p className="cd-muted">No artifact on disk yet.</p>
                  ) : (
                    <table className="cd-lib-table">
                      <thead>
                        <tr>
                          <th scope="col">Name</th>
                          <th scope="col">Size</th>
                          <th scope="col">SHA-256</th>
                          <th scope="col">Path</th>
                        </tr>
                      </thead>
                      <tbody>
                        {artifactRows(project).map((artifact) => (
                          <tr key={artifact.name}>
                            <td>{artifact.name}</td>
                            <td>{formatBytes(artifact.bytes)}</td>
                            <td className="cd-lib-mono">{artifact.sha256.slice(0, 16)}…</td>
                            <td className="cd-lib-mono">{artifact.path}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  )}
                  <p className="cd-lib-muted">
                    {hasArtifact(project)
                      ? "The download route serves this stored zip; the licence bundle is built from the project picks."
                      : "Rebuild to produce the bundle artifact."}
                  </p>
                </>
              )}
            </div>
          </div>
        </TabPanel>

        <TabPanel id="clones" className="cd-lib-tab-panel">
          <div className="cd-projects-form" role="group" aria-label="New clone">
            <label>
              Repository URL
              <input
                aria-label="Clone URL"
                value={cloneForm.url}
                placeholder="https://example.test/repo.git"
                onChange={(event) => {
                  setCloneForm((form) => ({ ...form, url: event.target.value }));
                }}
              />
            </label>
            <label>
              Name (optional)
              <input
                aria-label="Clone name"
                value={cloneForm.name}
                onChange={(event) => {
                  setCloneForm((form) => ({ ...form, name: event.target.value }));
                }}
              />
            </label>
            <Button className="cd-lib-action" onPress={createClone} isDisabled={busy}>
              Clone
            </Button>
          </div>

          <table className="cd-lib-table" aria-label="Clone list">
            <thead>
              <tr>
                <th scope="col">Name</th>
                <th scope="col">Status</th>
                <th scope="col">Branch</th>
                <th scope="col">Revision</th>
                <th scope="col">Actions</th>
              </tr>
            </thead>
            <tbody>
              {clones.length === 0 ? (
                <tr>
                  <td colSpan={5} className="cd-muted">
                    No clone yet; the engine owns clones under its data directory.
                  </td>
                </tr>
              ) : (
                filterClones(clones, "all").map((clone) => (
                  <tr key={clone.name}>
                    <td>{clone.name}</td>
                    <td>{clone.status}</td>
                    <td>{clone.branch ?? "-"}</td>
                    <td className="cd-lib-mono">{shortRevision(clone.revision)}</td>
                    <td>
                      <Button
                        className="cd-lib-action"
                        aria-label={`Pull ${clone.name}`}
                        onPress={() => {
                          pullClone(clone);
                        }}
                        isDisabled={busy || clone.status !== "ready"}
                      >
                        Pull
                      </Button>{" "}
                      <Button
                        className="cd-lib-action"
                        aria-label={`Delete clone ${clone.name}`}
                        onPress={() => {
                          deleteClone(clone);
                        }}
                        isDisabled={busy}
                      >
                        Delete
                      </Button>
                    </td>
                  </tr>
                ))
              )}
            </tbody>
          </table>
          {clones.some((clone) => clone.last_error !== undefined) ? (
            <p className="cd-lib-error">
              Last clone error: {clones.find((clone) => clone.last_error !== undefined)?.last_error}
            </p>
          ) : null}
        </TabPanel>

        <TabPanel id="scrapbooks" className="cd-lib-tab-panel">
          <div className="cd-projects-form" role="group" aria-label="New scrapbook">
            <label>
              Name
              <input
                aria-label="Scrapbook name"
                value={scrapbookForm.name}
                onChange={(event) => {
                  setScrapbookForm((form) => ({ ...form, name: event.target.value }));
                }}
              />
            </label>
            <label>
              Path (workspace relative)
              <input
                aria-label="Scrapbook path"
                value={scrapbookForm.path}
                placeholder="."
                onChange={(event) => {
                  setScrapbookForm((form) => ({ ...form, path: event.target.value }));
                }}
              />
            </label>
            <label>
              Workspace
              <select
                aria-label="Scrapbook workspace"
                value={scrapbookForm.root}
                onChange={(event) => {
                  setScrapbookForm((form) => ({ ...form, root: event.target.value }));
                }}
              >
                {workspaces.map((workspace) => (
                  <option key={workspace.id} value={workspace.id}>
                    {workspace.name}
                  </option>
                ))}
              </select>
            </label>
            <Button className="cd-lib-action" onPress={createScrapbook} isDisabled={busy}>
              Index scrapbook
            </Button>
          </div>

          <div className="cd-projects-split">
            <ul className="cd-projects-rows" aria-label="Scrapbook list">
              {scrapbooks.length === 0 ? (
                <li className="cd-muted">No scrapbook yet; index a workspace directory above.</li>
              ) : (
                scrapbooks.map((row) => (
                  <li key={row.id}>
                    <Button
                      className="cd-projects-row"
                      aria-pressed={row.id === selectedScrapbook}
                      onPress={() => {
                        openScrapbook(row);
                      }}
                    >
                      <span className="cd-projects-row-name">{row.name}</span>
                      <span className="cd-lib-muted">
                        {row.files} file(s) · {formatBytes(row.bytes)}
                      </span>
                    </Button>
                  </li>
                ))
              )}
            </ul>

            <div className="cd-projects-detail" role="region" aria-label="Scrapbook detail">
              {scrapbook === null ? (
                <p className="cd-muted">Select a scrapbook to see its catalogue.</p>
              ) : (
                <>
                  <header className="cd-projects-detail-head">
                    <h2 className="cd-lib-heading">{scrapbook.name}</h2>
                    <div className="cd-projects-actions">
                      <Button
                        className="cd-lib-action"
                        aria-label={`Download PDF report for ${scrapbook.name}`}
                        onPress={() => {
                          downloadReport(scrapbook, "pdf");
                        }}
                        isDisabled={busy}
                      >
                        Download PDF
                      </Button>
                      <Button
                        className="cd-lib-action"
                        aria-label={`Download Markdown report for ${scrapbook.name}`}
                        onPress={() => {
                          downloadReport(scrapbook, "md");
                        }}
                        isDisabled={busy}
                      >
                        Download Markdown
                      </Button>
                      <Button
                        className="cd-lib-action"
                        onPress={() => {
                          deleteScrapbook(scrapbook);
                        }}
                        isDisabled={busy}
                      >
                        Delete
                      </Button>
                    </div>
                  </header>
                  {rows([
                    { label: "Root", value: scrapbook.root },
                    { label: "Path", value: scrapbook.path },
                    { label: "Files", value: String(scrapbook.files) },
                    { label: "Directories", value: String(scrapbook.directories) },
                    { label: "Bytes", value: formatBytes(scrapbook.bytes) },
                    { label: "Licence", value: scrapbookLicence(entries) ?? "not detected" },
                    {
                      label: "Report",
                      value:
                        scrapbook.report_bytes === undefined
                          ? "not generated"
                          : `${formatBytes(scrapbook.report_bytes)} · report.md (PDF rendered on demand)`,
                    },
                    {
                      label: "Bundle",
                      value:
                        scrapbook.bundle_bytes === undefined
                          ? "not built"
                          : formatBytes(scrapbook.bundle_bytes),
                    },
                  ])}
                  {scrapbook.note !== undefined ? (
                    <p className="cd-lib-note">{scrapbook.note}</p>
                  ) : null}
                  <label className="cd-projects-filter">
                    Filter catalogue
                    <input
                      aria-label="Filter catalogue"
                      type="search"
                      value={entryFilter}
                      onChange={(event) => {
                        setEntryFilter(event.target.value);
                      }}
                    />
                  </label>
                  <table className="cd-lib-table" aria-label="Catalogue">
                    <thead>
                      <tr>
                        <th scope="col">Path</th>
                        <th scope="col">Language</th>
                        <th scope="col">Bytes</th>
                        <th scope="col">SHA-256</th>
                      </tr>
                    </thead>
                    <tbody>
                      {visibleEntries.length === 0 ? (
                        <tr>
                          <td colSpan={4} className="cd-muted">
                            No catalogue entry matches the filter.
                          </td>
                        </tr>
                      ) : (
                        visibleEntries.map((entry) => (
                          <tr key={entry.path}>
                            <td className="cd-lib-mono">{entry.path}</td>
                            <td>{entry.language ?? "-"}</td>
                            <td>{formatBytes(entry.bytes)}</td>
                            <td className="cd-lib-mono">{entry.sha256.slice(0, 16)}…</td>
                          </tr>
                        ))
                      )}
                    </tbody>
                  </table>
                  <p className="cd-lib-muted">
                    The engine generated `report.md` and the deterministic `bundle.zip` for this
                    catalogue; `report.pdf` is the same typed report rendered in-process by the PDF
                    writer, and both downloads carry the engine&apos;s SHA-256.
                  </p>
                </>
              )}
            </div>
          </div>
        </TabPanel>
      </Tabs>
    </section>
  );
}
