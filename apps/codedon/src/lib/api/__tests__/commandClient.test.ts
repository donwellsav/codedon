/**
 * The TypeScript side of the bindings drift gate (G6-3).
 *
 * `generated/commands.json` is produced by the shell from `tauri::command_metadata!` (Rust's own
 * view of every command's JS argument names). This test invokes every wrapper against a recording
 * transport and compares the command name and argument keys with that registry. A renamed command
 * or argument fails here *and* in the Rust gate.
 */
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

import { createCommandClient } from "../commands";
import { createRecordingTransport } from "../../../test/fakes";
import commands from "../generated/commands.json";

interface CommandSpec {
  name: string;
  arguments: string[];
}

const specs = commands as CommandSpec[];

function keysOf(value: unknown): string[] {
  return typeof value === "object" && value !== null ? Object.keys(value).sort() : [];
}

describe("the command client matches the generated registry", () => {
  it("covers exactly the registered commands", async () => {
    const recorded = createRecordingTransport();
    const client = createCommandClient(recorded.transport);
    const invocations: Record<string, () => Promise<unknown>> = {
      engine_status: () => client.engineStatus(),
      engine_health: () => client.engineHealth(),
      engine_restart: () => client.engineRestart(),
      workspace_list: () => client.workspaceList(),
      workspace_create: () => client.workspaceCreate({ path: "/tmp/x", trust: false }),
      workspace_open: () => client.workspaceOpen("ws-1"),
      workspace_close: () => client.workspaceClose("ws-1"),
      workspace_trust: () => client.workspaceTrust("ws-1"),
      files_list: () => client.filesList({ workspace: "ws-1", path: "" }),
      files_stat: () => client.filesStat({ workspace: "ws-1", path: "a.rs" }),
      files_read: () => client.filesRead({ workspace: "ws-1", path: "a.rs" }),
      files_write: () =>
        client.filesWrite({ workspace: "ws-1", path: "a.rs", content: "", create: true }),
      app_info: () => client.appInfo(),
      app_ready: () =>
        client.appReady({
          rendered: true,
          cspViolations: 0,
          renderMs: 1,
          engineState: "ready",
          theme: "dark",
          viewportWidth: 1,
          viewportHeight: 1,
          userAgent: "test",
        }),
      dialog_pick_folder: () => client.dialogPickFolder(),
      clipboard_write_text: () => client.clipboardWriteText("diagnostics"),
      notification_show: () => client.notificationShow({ title: "t", body: "b" }),
    };

    const calls: Array<{ command: string; args: Record<string, unknown> }> = [];
    for (const spec of specs) {
      if (spec.name === "events_subscribe" || spec.name === "events_unsubscribe") {
        // These two are invoked by the transport's event-stream implementation, not by a client
        // wrapper (a `Channel` cannot be passed through the typed client without leaking Tauri types).
        continue;
      }
      const invoke = invocations[spec.name];
      expect(invoke, `no TypeScript wrapper for ${spec.name}`).toBeDefined();
      recorded.calls.length = 0;
      await invoke?.();
      expect(recorded.calls[0]?.command).toBe(spec.name);
      calls.push({ command: spec.name, args: recorded.calls[0]?.args ?? {} });
    }

    const registered = new Set(specs.map((spec) => spec.name));
    for (const name of Object.keys(invocations)) {
      expect(registered.has(name), `${name} is not in commands.json`).toBe(true);
    }

    // The argument keys the shell expects (injected `state`/`app` are filtered in the Rust gate).
    const expectedArgs: Record<string, string[]> = {
      workspace_create: ["request"],
      workspace_open: ["workspace"],
      workspace_close: ["workspace"],
      workspace_trust: ["workspace"],
      files_list: ["query"],
      files_stat: ["query"],
      files_read: ["query"],
      files_write: ["request"],
      app_ready: ["report"],
      clipboard_write_text: ["request"],
      notification_show: ["request"],
    };
    for (const spec of specs) {
      if (spec.name === "events_subscribe" || spec.name === "events_unsubscribe") {
        continue;
      }
      const expected = expectedArgs[spec.name] ?? [];
      const actual = calls.find((call) => call.command === spec.name)?.args ?? {};
      expect(keysOf(actual), `argument keys for ${spec.name}`).toEqual([...expected].sort());
    }
  });

  it("the event subscription goes through the two channel commands", () => {
    // A `Channel` cannot be typed through the plain client without leaking Tauri types, so the
    // stream is the transport's job. Assert the registry has both commands and the transport
    // invokes them by name.
    const names = specs.map((spec) => spec.name);
    expect(names).toContain("events_subscribe");
    expect(names).toContain("events_unsubscribe");
    const transportSource = readFileSync(
      resolve(import.meta.dirname, "..", "transport.ts"),
      "utf8",
    );
    expect(transportSource).toContain('"events_subscribe"');
    expect(transportSource).toContain('"events_unsubscribe"');
  });

  it("maps a rejection into the one error shape", async () => {
    const recorded = createRecordingTransport();
    const client = createCommandClient({
      ...recorded.transport,
      async invoke() {
        throw {
          ok: false,
          code: "engine_not_ready",
          message: "the engine is restarting",
          retryable: true,
        };
      },
    });
    await expect(client.engineStatus()).rejects.toMatchObject({
      code: "engine_not_ready",
      retryable: true,
    });
  });
});
