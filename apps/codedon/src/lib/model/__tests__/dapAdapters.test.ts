/**
 * Debug-adapter install view-model tests (`docs/gaps-adapter-install.md`).
 *
 * The gates that matter here: the state is always a word, the consent line names the URL, size,
 * digest and licence (there is no install without it), and every typed install error becomes an
 * actionable sentence rather than a raw dump.
 */
import { describe, expect, it } from "vitest";

import type { DapAdapterRowView } from "../../api/generated/DapAdapterRowView";
import type { DapInstallJobView } from "../../api/generated/DapInstallJobView";
import {
  actionableError,
  adapterAction,
  adapterActionLabel,
  adapterState,
  adapterStateLabel,
  consentLine,
  formatBytes,
  installedLine,
  jobBusy,
  jobLogLines,
  jobProgressLabel,
  licenceNote,
  pinnedLine,
  shortDigest,
} from "../dapAdapters";

const DIGEST = "a916e509308dac817732f63ca604a8b93ed29cd16f38a2fa9f0b64ed58e8f51a";

const INSTALLED = {
  path: "C:/data/dap/adapters/codelldb/1.12.3",
  program: "C:/data/dap/adapters/codelldb/1.12.3/extension/adapter/codelldb.exe",
  version: "1.12.3",
  digest: DIGEST,
  installedAt: "2026-12-03T00:00:00.000Z",
  artifactFile: "codelldb-win32-x64.vsix",
};

function row(overrides: Partial<DapAdapterRowView> = {}): DapAdapterRowView {
  return {
    id: "codelldb",
    label: "CodeLLDB",
    languages: ["rust"],
    version: "1.12.3",
    licence: "MIT",
    licenceNote: "The adapter is MIT; its bundled LLDB is Apache-2.0 WITH LLVM-exception.",
    source: "https://github.com/vadimcn/codelldb/releases/tag/v1.12.3",
    kind: "archive",
    platform: "windows-x86_64",
    artifact: {
      file: "codelldb-win32-x64.vsix",
      url: "https://github.com/vadimcn/codelldb/releases/download/v1.12.3/codelldb-win32-x64.vsix",
      sha256: DIGEST,
      bytes: 50_943_475,
      archive: "zip",
    },
    blockedReason: null,
    manual: "install the extension or set the path",
    installable: true,
    installed: null,
    updateAvailable: false,
    python: null,
    job: null,
    ...overrides,
  };
}

function job(overrides: Partial<DapInstallJobView> = {}): DapInstallJobView {
  return {
    id: "dapinst-1",
    adapter: "codelldb",
    version: "1.12.3",
    phase: "running",
    progress: 60,
    message: "extracting zip members",
    log: ["[downloading] downloading …", "[verifying] verifying sha256 …"],
    error: null,
    installed: null,
    startedAt: "2026-12-03T00:00:00.000Z",
    finishedAt: null,
    ...overrides,
  };
}

describe("the adapter row state", () => {
  it("is a word for every row shape and never colour", () => {
    expect(adapterState(row())).toBe("not_installed");
    expect(adapterStateLabel(row())).toBe("Not installed");
    expect(adapterState(row({ installed: INSTALLED }))).toBe("installed");
    expect(adapterState(row({ kind: "detect_only", installable: false }))).toBe("detect_only");
    expect(adapterStateLabel(row({ kind: "detect_only" }))).toBe("Detected, never downloaded");
    expect(adapterState(row({ blockedReason: "python_missing: no python" }))).toBe(
      "python_missing",
    );
    expect(adapterState(row({ blockedReason: "platform_unsupported: no artifact" }))).toBe(
      "unsupported",
    );
    expect(adapterState(row({ job: "dapinst-1" }))).toBe("installing");
    expect(adapterState(row({ installed: INSTALLED, updateAvailable: true }))).toBe(
      "update_available",
    );
    expect(adapterStateLabel(row({ installed: INSTALLED, updateAvailable: true }))).toBe(
      "Update available",
    );
  });

  it("offers exactly one action for an installable row and none for a detect-only one", () => {
    expect(adapterAction(row())).toBe("install");
    expect(adapterActionLabel(row())).toBe("Install");
    expect(adapterAction(row({ installed: INSTALLED }))).toBe("reinstall");
    expect(adapterActionLabel(row({ installed: INSTALLED }))).toBe("Reinstall");
    expect(adapterActionLabel(row({ installed: INSTALLED, updateAvailable: true }))).toBe("Update");
    expect(adapterAction(row({ installed: INSTALLED, updateAvailable: true }))).toBe("update");
    expect(adapterAction(row({ kind: "detect_only", installable: false }))).toBeNull();
    expect(adapterAction(row({ blockedReason: "python_missing" }))).toBeNull();
    expect(adapterAction(row({ job: "dapinst-1" }))).toBeNull();
  });
});

describe("the consent line", () => {
  it("names the artifact, size, URL, SHA-256, licence and the no-admin property", () => {
    const line = consentLine(row());
    expect(line).toContain("codelldb-win32-x64.vsix");
    expect(line).toContain("50.9 MB");
    expect(line).toContain("https://github.com/vadimcn/codelldb/releases/download/v1.12.3/");
    expect(line).toContain(`SHA-256 ${DIGEST}`);
    expect(line).toContain("MIT");
    expect(line).toContain("no administrator");
    expect(consentLine(row({ artifact: null }))).toBeNull();
  });

  it("formats byte sizes for the size display", () => {
    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(999)).toBe("999 B");
    expect(formatBytes(1000)).toBe("1.0 kB");
    expect(formatBytes(50_943_475)).toBe("50.9 MB");
    expect(formatBytes(-1)).toBe("unknown size");
  });

  it("keeps the pinned and installed facts visible", () => {
    expect(pinnedLine(row())).toBe("1.12.3 · MIT");
    expect(licenceNote(row())).toContain("Apache-2.0 WITH LLVM-exception");
    expect(installedLine(INSTALLED)).toBe(
      `1.12.3 at C:/data/dap/adapters/codelldb/1.12.3 (sha256 ${DIGEST})`,
    );
    expect(shortDigest(DIGEST)).toBe("a916e509308d…f51a");
    expect(shortDigest(null)).toBe("");
  });
});

describe("the install job", () => {
  it("reports busy phases and a progress sentence from the job's own words", () => {
    expect(jobBusy("queued")).toBe(true);
    expect(jobBusy("running")).toBe(true);
    expect(jobBusy("succeeded")).toBe(false);
    expect(jobBusy("failed")).toBe(false);
    expect(jobProgressLabel(job())).toBe("Installing codelldb 1.12.3: extracting zip members");
    expect(jobProgressLabel(job({ phase: "succeeded", progress: 100 }))).toBe(
      "Installed codelldb 1.12.3",
    );
    expect(jobLogLines(job({ log: ["a", "b", "c"] }))).toEqual(["a", "b", "c"]);
  });

  it("turns every typed install error into an actionable sentence", () => {
    expect(actionableError("dap_adapter_digest_mismatch", "expected a actual b")).toContain(
      "SHA-256 did not match the committed pin",
    );
    expect(actionableError("dap_adapter_digest_mismatch", "x")).toContain("not a retry");
    expect(actionableError("dap_adapter_member_refused", "escape")).toContain(
      "escapes the install root",
    );
    expect(actionableError("dap_adapter_python_missing", "python is not on PATH")).toContain(
      "Install Python 3.10+",
    );
    expect(actionableError("dap_adapter_consent_required", "")).toContain("consent line");
    expect(actionableError("dap_adapter_platform_unsupported", "")).toContain("manual instruction");
    expect(actionableError("some_new_code", "plain message")).toBe("plain message");
  });
});
