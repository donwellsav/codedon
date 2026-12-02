#!/usr/bin/env node
/**
 * The bindings export / drift gate (research E46 / §10.3; step-6 gate G6-3).
 *
 *   pnpm bindings:export   regenerate the checked-in TypeScript from the Rust contract
 *   pnpm bindings:check    regenerate into the tree and fail if `git diff` is non-empty
 *
 * Sources of the generated files:
 *   - `codedon-api` (`--features ts-export`): the `/v1` wire projections, from `crates/api/src/bindings.rs`;
 *   - the shell crate (`--lib`): the shell-local command payloads (`EngineStatus`, `ShellError`, …);
 *   - the shell's `tests/bindings.rs`: `commands.json`, derived from `tauri::command_metadata!`.
 *
 * `TS_RS_EXPORT_DIR` makes the destination explicit (ts-rs writes one file per type).
 */
import { execFileSync } from "node:child_process";
import { mkdirSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const appRoot = resolve(here, "..");
const repoRoot = resolve(appRoot, "..", "..");
const generated = join(appRoot, "src", "lib", "api", "generated");

// `CARGO` may be a command with arguments (this repository's local shims are
// `rustup run 1.99.0 cargo`); CI leaves it unset and uses plain `cargo`.
const cargo = (process.env.CODEDON_CARGO ?? "cargo").split(/\s+/).filter(Boolean);
const env = { ...process.env, TS_RS_EXPORT_DIR: generated };

function run(args, cwd) {
  execFileSync(cargo[0], [...cargo.slice(1), ...args], { cwd, env, stdio: "inherit" });
}

function exportBindings() {
  mkdirSync(generated, { recursive: true });
  // The wire contract's projections (`crates/api/src/bindings.rs`, feature-gated).
  run(
    [
      "test",
      "-p",
      "codedon-api",
      "--features",
      "ts-export",
      "--locked",
      "--lib",
      "--",
      "--nocapture",
      "export_bindings",
    ],
    repoRoot,
  );
  // The shell-local payloads (ts-rs writes one `export_bindings_*` test per type).
  run(
    [
      "test",
      "--manifest-path",
      join("src-tauri", "Cargo.toml"),
      "--lib",
      "--features",
      "custom-protocol",
      "--",
      "--nocapture",
      "export_bindings",
    ],
    appRoot,
  );
  // The command registry (also asserts allowlist/capability agreement).
  run(
    [
      "test",
      "--manifest-path",
      join("src-tauri", "Cargo.toml"),
      "--test",
      "bindings",
      "--features",
      "custom-protocol",
      "export_commands_registry",
    ],
    appRoot,
  );
}

exportBindings();

if (process.argv.includes("--check") || process.argv[2] === "check") {
  // `git status --porcelain` covers modified *and* untracked generated files.
  const output = execFileSync(
    "git",
    ["status", "--porcelain", "--", "apps/codedon/src/lib/api/generated"],
    {
      cwd: repoRoot,
      encoding: "utf8",
    },
  );
  if (output.trim().length > 0) {
    console.error(
      "bindings:check failed — the generated bindings are stale:\n" +
        output +
        "\nRun `pnpm bindings:export` and commit the result.",
    );
    process.exit(1);
  }
  console.log("bindings:check passed — the checked-in bindings match the Rust contract.");
}

// The script never deletes the directory: an empty export means ts-rs found nothing, which the
// `git status` check above reports as a mass deletion rather than silently removing the types.
void rmSync;
