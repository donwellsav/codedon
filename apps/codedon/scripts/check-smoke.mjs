#!/usr/bin/env node
/**
 * Asserts the launch-smoke report (the app writes it with `--smoke --smoke-report <path>`).
 *
 * This is the step-6 "the app really launches" evidence in CI: a real Tauri window, a real WebView2
 * (Windows), a real `codedond` child process and a real `app_ready` report from the React root.
 * The exit code is 0 only when every gate fact is true; the numbers are printed for the job summary.
 */
import { readFileSync } from "node:fs";

const path = process.argv[2];
if (path === undefined) {
  console.error("usage: node scripts/check-smoke.mjs <report.json>");
  process.exit(2);
}

let report;
try {
  report = JSON.parse(readFileSync(path, "utf8"));
} catch (error) {
  console.error(`launch smoke: cannot read ${path}: ${error}`);
  process.exit(1);
}

const failures = [];
if (report.ok !== true)
  failures.push(`ok is ${JSON.stringify(report.ok)}: ${report.failure ?? "no reason"}`);
if (report.engineState !== "ready")
  failures.push(`engineState is ${JSON.stringify(report.engineState)}`);
if (report.health === null || report.health === undefined)
  failures.push("no engine health snapshot");
else {
  if (report.health.contractVersion !== report.contractVersion) {
    failures.push(
      `contract mismatch: shell ${report.contractVersion} vs engine ${report.health.contractVersion}`,
    );
  }
  if (report.health.schemaRevision < 3)
    failures.push(`schema revision ${report.health.schemaRevision} < 3`);
  if (typeof report.health.engineVersion !== "string" || report.health.engineVersion.length === 0) {
    failures.push("the engine reported no version");
  }
}
if (report.webview === null || report.webview === undefined)
  failures.push("the webview never reported app_ready");
else {
  if (report.webview.rendered !== true) failures.push("the webview did not report a rendered root");
  if (report.webview.cspViolations !== 0) {
    failures.push(`CSP violations observed: ${report.webview.cspViolations}`);
  }
  if (typeof report.webview.userAgent !== "string" || report.webview.userAgent.length === 0) {
    failures.push("the webview reported no user agent");
  }
}
if (typeof report.elapsedMs !== "number" || report.elapsedMs > 60_000) {
  failures.push(`implausible elapsedMs: ${report.elapsedMs}`);
}

console.log("launch smoke report:");
console.log(
  JSON.stringify(
    {
      ok: report.ok,
      engineState: report.engineState,
      engineVersion: report.health?.engineVersion,
      contract: `${report.health?.contractVersion} rev ${report.health?.schemaRevision}`,
      dbUserVersion: report.health?.dbUserVersion,
      webviewRendered: report.webview?.rendered,
      cspViolations: report.webview?.cspViolations,
      renderMs: report.webview?.renderMs,
      elapsedMs: report.elapsedMs,
      userAgent: report.webview?.userAgent,
    },
    null,
    2,
  ),
);

if (failures.length > 0) {
  console.error("\nlaunch smoke FAILED:");
  for (const failure of failures) {
    console.error(`  - ${failure}`);
  }
  process.exit(1);
}
console.log("\nlaunch smoke passed: real window + real engine + zero CSP violations.");
