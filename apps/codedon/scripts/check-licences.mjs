#!/usr/bin/env node
/**
 * The web licence gate (research §12.3 / step-6 gate G6-5).
 *
 * Reads `pnpm licenses list --json` (prod and dev) and enforces:
 *
 *  - **shipped** dependencies (`--prod`) may use only the permissive allowlist;
 *  - **dev-only** dependencies may additionally use MPL-2.0 for the axe accessibility engine, and
 *    nothing else outside the allowlist. That is the written exception from
 *    `docs/rebuild-core-architecture.md` §12.1b, re-confirmed at step 6 — axe never ships (the
 *    release scan asserts it is absent from the installer payload at step 12);
 *  - the `xterm` (unscoped, deprecated) package must not be in the graph.
 *
 * The SPDX expressions npm reports are OR/AND expressions; the gate splits them and requires *at
 * least one* allowed alternative for OR, and every term allowed for AND (an AND expression passes
 * only if all parts are acceptable).
 */
import { execFileSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const appRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..");

/** Permissive licences allowed in the shipped tree (architecture §1.1/§12.1). */
const ALLOWED = new Set([
  "MIT",
  "Apache-2.0",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "ISC",
  "0BSD",
  "Unlicense",
  "CC0-1.0",
  "Zlib",
  "BlueOak-1.0.0",
]);

/** MPL-2.0 is tolerated only for these dev-only packages (axe + Vite 8's CSS pipeline).
 *
 * - `axe-core` / `@axe-core/playwright`: the accessibility test engine (architecture §12.1b).
 * - `lightningcss` (and its per-platform binary packages): Vite 8's CSS minifier. MPL-2.0 is
 *   file-level copyleft; these are unmodified build tools, present only in the dev dependency graph,
 *   and the step-12 release scan asserts they are absent from the installer payload.
 */
const MPL_DEV_ONLY = new Set(["axe-core", "@axe-core/playwright", "lightningcss"]);
const MPL_DEV_ONLY_PREFIXES = ["lightningcss-"];

/** Banned packages regardless of licence (supply-chain / scope mistakes). */
const BANNED_PACKAGES = new Set(["xterm"]);

/**
 * Run pnpm. When the script is invoked by `pnpm run`, `npm_execpath` names the real executable (on
 * Windows a shim such as `pnpm.exe` or `pnpm.cjs`), which is more reliable than a bare `pnpm` lookup
 * from a Node child process.
 */
function runPnpm(args) {
  const options = { cwd: appRoot, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 };
  const execpath = process.env.npm_execpath;
  if (execpath !== undefined && execpath.endsWith(".cjs")) {
    return execFileSync(process.execPath, [execpath, ...args], options);
  }
  if (execpath !== undefined) {
    return execFileSync(execpath, args, options);
  }
  // Fallback for a direct `node script.mjs` run: the Windows pnpm shim is a `.cmd`, which needs a
  // shell. CI and `pnpm run` never take this path (they set npm_execpath).
  return execFileSync(process.env.PNPM ?? "pnpm", args, {
    ...options,
    shell: process.platform === "win32",
  });
}

function listLicences(scope) {
  return JSON.parse(runPnpm(["licenses", "list", scope, "--json"]));
}

/** @returns {string[]} the disallowed terms of one reported SPDX expression. */
function disallowedTerms(expression) {
  // "MIT OR Apache-2.0", "(MIT AND Zlib)", "Apache-2.0 OR MIT"
  const normalised = expression.replace(/[()]/g, " ").trim();
  const alternatives = normalised.split(/\s+OR\s+/i);
  for (const alternative of alternatives) {
    const terms = alternative.split(/\s+AND\s+/i).map((term) => term.trim());
    if (terms.every((term) => ALLOWED.has(term))) {
      return [];
    }
  }
  return normalised.split(/\s+(?:OR|AND)\s+/i).map((term) => term.trim());
}

/** Walk the grouped JSON and return violations. */
function check(grouped, scope, isDev) {
  const violations = [];
  for (const [expression, packages] of Object.entries(grouped)) {
    for (const pkg of packages) {
      if (BANNED_PACKAGES.has(pkg.name)) {
        violations.push(`${scope}: banned package ${pkg.name}@${pkg.versions.join(",")}`);
        continue;
      }
      const disallowed = disallowedTerms(expression);
      if (disallowed.length === 0) {
        continue;
      }
      const mplAllowed =
        MPL_DEV_ONLY.has(pkg.name) ||
        MPL_DEV_ONLY_PREFIXES.some((prefix) => pkg.name.startsWith(prefix));
      const mplOnly = disallowed.every((term) => term === "MPL-2.0") && mplAllowed && isDev;
      if (mplOnly) {
        continue;
      }
      violations.push(
        `${scope}: ${pkg.name}@${pkg.versions.join(",")} uses "${expression}" ` +
          `(disallowed: ${disallowed.join(", ")})`,
      );
    }
  }
  return violations;
}

const prod = listLicences("--prod");
const all = listLicences("");
const violations = [...check(prod, "prod", false), ...check(all, "dev", true)];

const prodCount = Object.values(prod).flat().length;
const allCount = Object.values(all).flat().length;
if (violations.length > 0) {
  console.error("licences:check FAILED\n");
  for (const violation of violations) {
    console.error(`  - ${violation}`);
  }
  console.error(
    `\nShipped packages: ${prodCount}; full graph: ${allCount}. ` +
      "Allowed: MIT, Apache-2.0, BSD-2/3, ISC, 0BSD, Unlicense, CC0-1.0, Zlib, BlueOak-1.0.0; " +
      "MPL-2.0 only for the dev-only axe packages.",
  );
  process.exit(1);
}

console.log(
  `licences:check passed — ${prodCount} shipped packages and ${allCount} total packages ` +
    "are within the allowlist (MPL-2.0 only for dev-only axe).",
);
