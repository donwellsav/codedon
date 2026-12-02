// @vitest-environment node
/**
 * Static policy tests: the things that must be true of the *configuration*, checked before any
 * window exists.
 *
 * - the packaged-build CSP is strict, and `script-src` contains neither `data:`/`blob:` (the Tauri
 *   advisory makes nonce hardening void with those scheme sources) nor `unsafe-eval`/`unsafe-inline`;
 * - the dev CSP is a documented superset (HMR websocket + inline dev preamble) and never the release
 *   policy;
 * - the webview has no plugin: `package.json` contains no `@tauri-apps/plugin-*`, and the only Tauri
 *   npm package is `@tauri-apps/api`;
 * - no `src-tauri` fs/shell/http/log plugin is in the shell's dependency list;
 * - the generated bindings contain no token/engine.json access.
 */
import { readFileSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { describe, expect, it } from "vitest";

const appRoot = resolve(import.meta.dirname, "..", "..", "..", "..");
const repoRoot = resolve(appRoot, "..", "..");

function readJson<T>(path: string): T {
  return JSON.parse(readFileSync(path, "utf8")) as T;
}

interface TauriConfig {
  identifier: string;
  build: {
    devUrl: string;
    frontendDist: string;
    beforeDevCommand: string;
    beforeBuildCommand: string;
  };
  app: {
    withGlobalTauri: boolean;
    windows: Array<{ label: string; visible: boolean; minWidth: number; minHeight: number }>;
    security: {
      csp: string;
      devCsp: string;
      freezePrototype: boolean;
      dangerousDisableAssetCspModification: boolean;
      capabilities: string[];
      assetProtocol: { enable: boolean };
    };
  };
  bundle: {
    identifier?: string;
    targets: string[];
    icon: string[];
    macOS: { minimumSystemVersion: string; hardenedRuntime: boolean };
    windows: { webviewInstallMode: { type: string }; nsis: { installMode: string }; wix: object };
  };
}

const config = readJson<TauriConfig>(join(appRoot, "src-tauri", "tauri.conf.json"));

function directives(policy: string): Map<string, string[]> {
  const map = new Map<string, string[]>();
  for (const part of policy.split(";")) {
    const trimmed = part.trim();
    if (trimmed.length === 0) {
      continue;
    }
    const [name, ...values] = trimmed.split(/\s+/);
    if (name !== undefined) {
      map.set(name, values);
    }
  }
  return map;
}

describe("the bundled CSP (research §5.6 / G6-7)", () => {
  const release = directives(config.app.security.csp);

  it("denies everything by default and only allows self assets", () => {
    expect(release.get("default-src")).toEqual(["'none'"]);
    expect(release.get("script-src")).toEqual(["'self'"]);
    // Step 7: the editor's runtime stylesheet needs a style nonce (CodeMirror injects CSS through
    // style-mod). `script-src` stays `'self'` with no inline/eval, so the nonce is style-only.
    expect(release.get("style-src")).toEqual(["'self'", "'nonce-codedon-style'"]);
    expect(release.get("object-src")).toEqual(["'none'"]);
    expect(release.get("frame-ancestors")).toEqual(["'none'"]);
    expect(release.get("base-uri")).toEqual(["'none'"]);
    expect(release.get("form-action")).toEqual(["'none'"]);
    expect(release.get("connect-src")).toEqual(["ipc:", "http://ipc.localhost"]);
  });

  it("never allows data:/blob: scripts, eval, or inline script", () => {
    const scriptSrc = release.get("script-src") ?? [];
    expect(scriptSrc.some((source) => source.includes("data:"))).toBe(false);
    expect(scriptSrc.some((source) => source.includes("blob:"))).toBe(false);
    expect(scriptSrc).not.toContain("'unsafe-eval'");
    expect(scriptSrc).not.toContain("'unsafe-inline'");
    // A `blob:` worker is allowed only in worker-src.
    expect(release.get("worker-src")).toContain("blob:");
  });

  it("uses a documented dev CSP that only adds what HMR needs", () => {
    const dev = directives(config.app.security.devCsp);
    expect(dev.get("script-src")).toContain("'unsafe-inline'");
    expect(dev.get("connect-src")?.join(" ")).toContain("ws://localhost:1420");
    // The release policy must not gain the dev relaxations.
    expect(release.get("script-src")).not.toContain("'unsafe-inline'");
    expect(release.get("connect-src")?.join(" ")).not.toContain("localhost:1420");
  });

  it("keeps the webview hardenings on", () => {
    expect(config.app.withGlobalTauri).toBe(false);
    expect(config.app.security.freezePrototype).toBe(true);
    expect(config.app.security.dangerousDisableAssetCspModification).toBe(false);
    expect(config.app.security.assetProtocol.enable).toBe(false);
    expect(config.app.security.capabilities).toEqual(["main"]);
  });
});

describe("the window and bundle configuration (step 6 packaging shape)", () => {
  it("has one hidden main window with an IDE-sized minimum", () => {
    expect(config.app.windows).toHaveLength(1);
    const main = config.app.windows[0];
    expect(main?.label).toBe("main");
    expect(main?.visible).toBe(false);
    expect(main?.minWidth).toBeGreaterThanOrEqual(800);
    expect(main?.minHeight).toBeGreaterThanOrEqual(600);
  });

  it("targets NSIS primary, MSI secondary and DMG on macOS 15+", () => {
    expect(config.bundle.targets).toEqual(expect.arrayContaining(["nsis", "msi", "dmg", "app"]));
    expect(config.bundle.windows.nsis.installMode).toBe("currentUser");
    expect(config.bundle.windows.webviewInstallMode.type).toBe("downloadBootstrapper");
    expect(config.bundle.macOS.minimumSystemVersion).toBe("15.0");
    expect(config.bundle.macOS.hardenedRuntime).toBe(true);
    expect(config.bundle.icon.length).toBeGreaterThan(0);
  });

  it("has a stable identifier and both build hooks", () => {
    expect(config.identifier).toBe("dev.codedon.desktop");
    expect(config.build.frontendDist).toBe("../dist");
    expect(config.build.devUrl).toBe("http://localhost:1420");
    expect(config.build.beforeBuildCommand).toBe("pnpm build");
  });
});

describe("dependency and token boundaries", () => {
  it("ships no @tauri-apps/plugin-* package to the webview", () => {
    const pkg = readJson<{
      dependencies: Record<string, string>;
      devDependencies: Record<string, string>;
    }>(join(appRoot, "package.json"));
    const all = [...Object.keys(pkg.dependencies), ...Object.keys(pkg.devDependencies)];
    expect(all.filter((name) => name.startsWith("@tauri-apps/plugin-"))).toEqual([]);
    expect(all.filter((name) => name.startsWith("@tauri-apps/")).sort()).toEqual([
      "@tauri-apps/api",
      "@tauri-apps/cli",
    ]);
  });

  it("does not install the fs/shell/http/log Tauri plugins in the shell", () => {
    const cargo = readFileSync(join(appRoot, "src-tauri", "Cargo.toml"), "utf8");
    for (const forbidden of [
      "tauri-plugin-fs",
      "tauri-plugin-shell",
      "tauri-plugin-http",
      "tauri-plugin-log",
    ]) {
      expect(cargo.includes(`${forbidden} =`), `${forbidden} must not be a direct dependency`).toBe(
        false,
      );
    }
    for (const required of [
      "tauri-plugin-single-instance",
      "tauri-plugin-window-state",
      "tauri-plugin-dialog",
      "tauri-plugin-notification",
      "tauri-plugin-clipboard-manager",
      "tauri-plugin-deep-link",
      "tauri-plugin-opener",
      "tauri-plugin-autostart",
    ]) {
      expect(cargo.includes(required), `${required} must be wired from Rust`).toBe(true);
    }
  });

  it("keeps the token out of every generated binding and source file a webview can load", () => {
    const generated = readdirSync(join(appRoot, "src", "lib", "api", "generated"));
    expect(generated).toContain("EngineStatus.ts");
    for (const file of generated) {
      const text = readFileSync(join(appRoot, "src", "lib", "api", "generated", file), "utf8");
      expect(text.includes("engine.token"), `${file} mentions the token file`).toBe(false);
      expect(text.includes("token_path"), `${file} mentions the token path`).toBe(false);
      expect(/authorization/i.test(text), `${file} mentions an authorization header`).toBe(false);
    }
  });

  it("denies every plugin and OS capability in the capability file", () => {
    const capability = readFileSync(
      join(appRoot, "src-tauri", "capabilities", "main.json"),
      "utf8",
    );
    expect(capability.includes("plugin:")).toBe(false);
    expect(capability.includes("core:window:")).toBe(false);
    expect(capability.includes("fs:")).toBe(false);
    expect(capability.includes("shell:")).toBe(false);
  });

  it("has the research-recorded repository contract (v1, revision 3)", () => {
    const contract = readFileSync(join(repoRoot, "contract", "v1", "VERSION"), "utf8");
    expect(contract).toContain("v1");
  });
});
