/**
 * Debug-adapter install view-model (`docs/gaps-adapter-install.md`).
 *
 * The shell owns the download, the digest pin and the atomic install; this module is the pure
 * projection the Settings panel renders: which action a row offers, the consent line that names the
 * URL/size/digest/licence, the state word (never colour alone), and the actionable sentence for each
 * typed install error. Keeping it framework-free is what lets the Vitest gate cover it and keeps the
 * React component a thin renderer.
 */
import type { DapAdapterRowView } from "../api/generated/DapAdapterRowView";
import type { DapInstallJobView } from "../api/generated/DapInstallJobView";
import type { DapInstalledView } from "../api/generated/DapInstalledView";

/** The one-word state the row shows. */
export type DapAdapterState =
  | "installed"
  | "update_available"
  | "not_installed"
  | "detect_only"
  | "unsupported"
  | "python_missing"
  | "installing";

/** The state of one row (the row's own facts decide; nothing is inferred from colour). */
export function adapterState(row: DapAdapterRowView): DapAdapterState {
  if (row.job !== null && row.job !== undefined) {
    return "installing";
  }
  if (row.kind === "detect_only") {
    return "detect_only";
  }
  if (row.blockedReason?.startsWith("python_missing") === true) {
    return "python_missing";
  }
  if (row.installed !== null && row.installed !== undefined) {
    return row.updateAvailable ? "update_available" : "installed";
  }
  if (row.blockedReason !== null && row.blockedReason !== undefined) {
    return "unsupported";
  }
  return "not_installed";
}

/** The state word shown beside the row (a word, not a colour). */
export function adapterStateLabel(row: DapAdapterRowView): string {
  switch (adapterState(row)) {
    case "installed":
      return "Installed";
    case "update_available":
      return "Update available";
    case "not_installed":
      return "Not installed";
    case "detect_only":
      return "Detected, never downloaded";
    case "unsupported":
      return "Not available for this host";
    case "python_missing":
      return "Needs Python 3.10 or newer";
    case "installing":
      return "Installing";
  }
}

/** The action a row offers: `install`, `update`, `reinstall`, or none. */
export type AdapterActionKind = "install" | "update" | "reinstall";

export function adapterAction(row: DapAdapterRowView): AdapterActionKind | null {
  if (!row.installable || (row.job !== null && row.job !== undefined)) {
    return null;
  }
  switch (adapterState(row)) {
    case "installed":
      return "reinstall";
    case "update_available":
      return "update";
    case "not_installed":
      return "install";
    default:
      return null;
  }
}

/** The button label for [`adapterAction`]. */
export function adapterActionLabel(row: DapAdapterRowView): string {
  switch (adapterAction(row)) {
    case "install":
      return "Install";
    case "update":
      return "Update";
    case "reinstall":
      return "Reinstall";
    default:
      return "Install";
  }
}

/** The pinned version line ("1.12.3 · MIT"). */
export function pinnedLine(row: DapAdapterRowView): string {
  return `${row.version} · ${row.licence}`;
}

/** The installed record line: path, version, digest (the facts the row must show). */
export function installedLine(installed: DapInstalledView): string {
  return `${installed.version} at ${installed.path} (sha256 ${installed.digest})`;
}

/** `1.5 MB`-shaped byte label (base 1000, one decimal below 10). */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) {
    return "unknown size";
  }
  if (bytes < 1000) {
    return `${bytes} B`;
  }
  const units = ["kB", "MB", "GB"];
  let value = bytes;
  let unit = "";
  for (const candidate of units) {
    value /= 1000;
    unit = candidate;
    if (value < 1000) {
      break;
    }
  }
  return `${value.toFixed(1)} ${unit}`;
}

/**
 * The consent line: **everything** the user is agreeing to, in one sentence — the exact artifact,
 * its size, its pinned SHA-256, its licence and where it will be written. There is no install
 * without this line being shown first (and the command refuses without `consent: true`).
 */
export function consentLine(row: DapAdapterRowView): string | null {
  const artifact = row.artifact;
  if (artifact === null || artifact === undefined) {
    return null;
  }
  return (
    `Downloads ${artifact.file} (${formatBytes(artifact.bytes)}) from ${artifact.url} — ` +
    `SHA-256 ${artifact.sha256} — ${row.licence}. ` +
    `Extracted into codedon's data directory; no administrator and no system-wide install.`
  );
}

/** The license note (what is redistributed: the adapter's own licence boundary). */
export function licenceNote(row: DapAdapterRowView): string {
  return row.licenceNote.trim() === "" ? `Licence: ${row.licence}` : row.licenceNote;
}

/** Whether a job phase is still running. */
export function jobBusy(phase: string): boolean {
  return phase === "queued" || phase === "running";
}

/** The progress sentence the `<progress>` element's label uses. */
export function jobProgressLabel(job: DapInstallJobView): string {
  switch (job.phase) {
    case "queued":
      return `Queued ${job.adapter} ${job.version}`;
    case "running":
      return `Installing ${job.adapter} ${job.version}: ${job.message}`;
    case "succeeded":
      return `Installed ${job.adapter} ${job.version}`;
    case "failed":
      return `Installing ${job.adapter} ${job.version} failed`;
    case "cancelled":
      return `Cancelled ${job.adapter} ${job.version}`;
    default:
      return `${job.adapter} ${job.version}: ${job.phase}`;
  }
}

/** The job log as display lines (bounded by the shell; the component adds nothing). */
export function jobLogLines(job: DapInstallJobView): string[] {
  return job.log.slice(-32);
}

/**
 * The actionable sentence for one typed install error. The shell's codes are stable; this is the
 * "what do I do next" half the UI owes the user, never a raw error dump.
 */
export function actionableError(code: string, message: string): string {
  switch (code) {
    case "dap_adapter_consent_required":
      return "Tick the consent line first: it names the artifact, its size, its SHA-256 and its licence.";
    case "dap_adapter_download_failed":
      return `The download failed (${message}). Check the network or proxy, then retry — nothing was extracted.`;
    case "dap_adapter_size_mismatch":
      return `The download was not the pinned size (${message}). Nothing was extracted; retry, or install manually from the release page.`;
    case "dap_adapter_digest_mismatch":
      return `The download's SHA-256 did not match the committed pin (${message}). Nothing was extracted. This is a refusal, not a retry: do not use that artifact.`;
    case "dap_adapter_member_refused":
      return `The archive was refused because a member escapes the install root (${message}). Nothing was installed.`;
    case "dap_adapter_archive_invalid":
      return `The artifact is not a valid archive (${message}). Nothing was installed.`;
    case "dap_adapter_extract_limit":
      return `The archive expands past the install limit (${message}). Refused; nothing was installed.`;
    case "dap_adapter_disk_failed":
      return `The data directory could not be written (${message}). Check free space and permissions on the codedon data directory.`;
    case "dap_adapter_python_missing":
      return `debugpy is installed with a Python interpreter and none was found. Install Python 3.10+ (winget install Python.Python.3.12, or your platform's package) and reopen Settings.`;
    case "dap_adapter_pip_failed":
      return `pip refused the pinned wheel (${message}). Check network access to files.pythonhosted.org; the previous install, if any, is unchanged.`;
    case "dap_adapter_verify_failed":
      return `The installed adapter did not answer its probe (${message}). The install was rolled back; try again or use the manual instruction.`;
    case "dap_adapter_install_busy":
      return `Another install for this adapter is running (${message}). Wait for it, then retry.`;
    case "dap_adapter_detect_only":
      return message;
    case "dap_adapter_platform_unsupported":
      return `No digest-pinned artifact exists for this host's platform. Use the manual instruction.`;
    default:
      return message;
  }
}

/** A short digest label for a row (the full digest is in the consent line and the installed line). */
export function shortDigest(digest: string | null | undefined): string {
  if (digest === null || digest === undefined || digest.length < 16) {
    return digest ?? "";
  }
  return `${digest.slice(0, 12)}…${digest.slice(-4)}`;
}
