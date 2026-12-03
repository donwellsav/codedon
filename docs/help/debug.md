# Debug

The debugger is a Debug Adapter Protocol (DAP) client in the engine. It launches or attaches to a
program through an adapter process it supervises; the webview only sees typed `/v1/dap` routes and
`dap.*` events.

## Adapters

`GET /v1/dap/adapters` lists detected adapters (debugpy, dlv, netcoredbg, lldb-dap, CodeLLDB and the
rest of the registry) with the exact launch argv. Detection is bounded and never spawns the target.
An adapter can be pinned and installed by the shell's digest-pinned installer; the status row then
reports `source: managed_install` and the verified artifact SHA-256.

The adapter's launch configuration is a JSON file under the engine data directory
(`GET/PUT /v1/dap/config`), and an existing editor config (`launch.json`, `.vscode`) can be imported
with a report of what was skipped. Adapter installs are durable jobs with a log, cancel and retry.

## Starting a session

- **Launch** — the engine spawns the adapter and the target as argv-only children under the job
  guard; no shell line is built.
- **Attach** — by pid or by port, with the adapter's documented `processId` vs `pid` spelling. The
  process browser is a bounded, unprivileged pid/name/arch listing; attaching is refused when the
  workspace is untrusted.

A second session beyond the adapter's limit is a typed refusal; the live session count is on the
status row.

## While stopped

Breakpoints (line, conditional, function and exception filters), the thread list, the call stack,
scopes and variables are all routes. Variable values can be paged; an edit is a **set-variable**
request that the adapter may refuse. Evaluate is an explicit request with a frame and a context.
Source is fetched by source reference, so generated or in-memory sources appear instead of a dead
jump.

## Console and stepping

The Debug view's console is the adapter's output plus the engine's launched process stdout/stderr.
Continue, step over, step in, step out, pause, restart and disconnect map one-to-one to DAP requests;
the `dap.stopped` event names the reason and thread so the UI never guesses.

## Honest limits

Reverse requests the adapter sends that the engine does not implement are refused with a typed
error and shown in the console. A `runInTerminal` request is served through the terminal daemon so an
adapter that needs a TTY still works.
