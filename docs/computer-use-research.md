# Computer use: what to take, from GitHub and arXiv

*2026-12-02. Question: codedon wants an agent that can inspect and control desktop apps — to test the app it built, QA a
build, drive a third-party app, or verify a change end to end. Orca's drivers were the first candidate; this is the
broader survey. Sources are linked; no claim here is from a vendor benchmark alone.*

## The layers people conflate

"Computer use" is three separable things, and choosing one decides the architecture:

| layer | what it does | examples |
| --- | --- | --- |
| **Driver** | observe a desktop (accessibility tree, screenshot, window list) and inject actions (AX patterns, PostMessage, raw input); gives receipts | Orca helpers, **dsh-cua**, **Cua Driver**, Trope CUA, OpenDesk |
| **Agent** | plan a task, choose actions, recover from failure, decide when to ask the human | UFO², Agent S3, UI-TARS Desktop, OpenCUA, codedon's own ACP agents |
| **Model** | ground a screenshot/instruction to a point or element; predict the next action | UI-TARS, UI-TARS-2, Fara-7B, GroundNext, OmniParser |

codedon already has the agent (ACP/DSH/terminal agents). What it lacks is the **driver** and the **verification loop**.
That means the review should choose a driver, and use the agent/model work only as architecture and fallback guidance.

## Licence rule (corrected 2026-12-02)

codedon ships **permissive-only**: MIT, Apache-2.0, BSD, ISC. **AGPL-3.0-only, GPL, and FSL are excluded** from the
shipped tree and installer. An optional component can be left out only when it is not linked, bundled, installed by the
installer, or fetched at runtime; a dependency audit (`cargo-deny` / `pip-licenses`) must prove the remaining tree.

Concretely:

- **Cua Driver core is MIT**, but the `cua-perception` extension bundles an **AGPL-3.0-only** OmniParser detector and must
  never be installed or redistributed. **Cua Spaces is FSL-1.1-MIT** and is not used. Cua Driver is therefore a
  *candidate*, not a selected base, until the dependency audit proves its tree permissive.
- **dsh-cua is MIT** (dependencies still need audit).
- **Orca helpers are MIT code**, but the Linux runtime imports **LGPL** PyGObject/GDK — acceptable only if LGPL is allowed,
  and not acceptable under a strict MIT/Apache-only rule without a separate review.
- **UI-TARS Desktop is Apache-2.0**; **UFO² is MIT**; **OmniParser** is layered and its AGPL dependency history means it is
  not shippable without a licence review.

If the audit fails, the fallback is a **native Rust driver** built on permissive crates (`windows`, `objc2`/Accessibility,
`atspi`/zbus) with system frameworks — more work, full control, no copyleft, and the same tool contract.

## GitHub: the driver landscape

| project | licence | platform | approach | MCP | notable |
| --- | --- | --- | --- | --- | --- |
| [**dsh-cua**](https://github.com/Hutusion/dsh-cua) | MIT | Windows | UIA-first; compact diffable text tree (`skyshot`), element actions via UIA patterns, targeted PostMessage typing, raw input only for coordinate/hotkeys | **yes**, 19 `tool_*` tools | receipts (`action_sent` / `effect_verified` / `foreground_changed`), cross-agent mutex, yields to recent human input (`user-active`), 19-tool MCP server, v0.5.0 (PyPI 2025-11-21) |
| [Orca computer-use](https://github.com/stablyai/orca) | MIT | Windows / macOS / Linux | UIA (PowerShell), AX + ScreenCaptureKit (Swift), AT-SPI + X11/Wayland (Python); snapshot + tree diff + wait + screenshots | no (CLI) | background delivery, system-shortcut blocks, `delivery` reported; the current codedon adoption baseline; no human-yield arbiter, no effect receipts |
| [**Cua Driver**](https://github.com/trycua/cua) | MIT Driver; **AGPL-3.0-only perception extension**; Spaces FSL | Windows / macOS / Linux | cross-platform driver, background delivery when the platform allows, CLI + MCP + typed SDKs | yes | Rust core, installers, 59 tools according to dsh-cua's comparison; heavier product. Ship the MIT Driver only, never the perception extension or Spaces; gate on a dependency audit. |
| [Trope CUA](https://github.com/tropeai/trope-cua) | source preview | Windows / macOS | background driver: target-window screenshots, AX trees, action receipts, cursor-safe routes; MCP/daemon/CLI | yes | v0.1.0, very new; closest in spirit to dsh-cua + Orca background model |
| [OpenDesk](https://pypi.org/project/opendesk/) | check | macOS / Windows / Linux | API-driven desktop automation: mouse, keyboard, apps, OCR, files; SDK + MCP | yes | cross-platform, less accessibility-first; verify licence and maintenance before taking |
| [UFO²](https://github.com/microsoft/UFO) | MIT | Windows | **agent**, not driver: UIA + vision hybrid, native API actions, speculative multi-action, PiP isolated desktop | via MCP | the best architecture reference for hybrid action + non-interference |
| [UI-TARS Desktop](https://github.com/bytedance/UI-TARS-desktop) | Apache-2.0 | Windows / macOS / browser | **agent/model**: screenshot-only GUI agent, local/remote operators; ~28k stars at review | via MCP | model-driven; needs a VLM; not a programmatic driver |
| [OmniParser](https://github.com/microsoft/OmniParser) | layered (see repo; weights separate, AGPL dependency history) | any screenshot | **vision parser**: screenshot → elements/boxes | no | useful fallback when the AX tree is empty (canvas, games); licence needs care |
| [Agent S](https://github.com/simular-ai/Agent-S) | Apache-2.0 | cross-platform | agent framework with grounding tools; S3 reports 72.6% OSWorld with Behavior Best-of-N | via SDK | research-grade; not a local driver |

### The shortlist for codedon

**dsh-cua is the best fit for Windows and the MCP surface.** It is built around exactly the properties this product needs:
semantic UIA actions first (no focus steal), a compact text tree that is cheap for a model, diffs between observations,
receipts instead of "success: true", a cross-agent arbiter, and refusal when the human is active. It is MIT, published on
PyPI, and its README is unusually honest about what it does not do (no grounding, no sandbox, Windows only, no
record/replay). Its dependency is Python, which is the main integration cost.

**Cua Driver is the best cross-platform base if Windows-only is not acceptable.** MIT Driver, Rust core, macOS/Windows/
Linux, background delivery, CLI + MCP + SDK. The repo also carries FSL-licensed Spaces code, so scope the licence
carefully; the Driver is the MIT part. It is heavier than dsh-cua and more product-shaped, but it is the mature route to
macOS/Linux.

**Trope CUA is worth watching, not adopting yet.** The feature list (background, receipts, cursor-safe, MCP/daemon/CLI)
matches the problem, but it is a v0.1.0 source preview. It is the closest competitor to dsh-cua and a good source of
design checks.

**Orca's helpers remain useful**, especially for macOS AX and Linux AT-SPI where codedon has no other implementation and
dsh-cua does not run. They are weaker on receipts/arbitration, and the Windows helper is PowerShell; use them as the
cross-platform fallback, not the primary Windows path.

**UFO² is the architecture to copy, not the code.** Its hybrid UIA + vision control detection, GUI + native API action
layer, speculative multi-action planning (51% fewer LLM calls), and Picture-in-Picture isolated desktop are the right
lessons. It is an agent and requires LLM configuration; codedon already has agents.

## arXiv: what the research says matters

| paper | finding that changes the design |
| --- | --- |
| [OSWorld (2404.07972)](https://arxiv.org/abs/2404.07972) | 369 real desktop tasks across Ubuntu/Windows/macOS; humans 72.36%, best model 12.24% at publication. The bottleneck is **GUI grounding and operational knowledge**, not raw clicking. |
| [OSWorld 2.0 (2606.29537)](https://arxiv.org/abs/2606.29537) | 108 long-horizon workflows, median ~1.6 human hours, **318 tool calls** on average; best 20.6% at 500 steps. Agents fail by losing constraints, missing mid-task information, guessing instead of asking, and **skipping verification**. This is an argument for receipts, checkpoints and ask-the-user, not just better clicking. |
| [UFO² (2504.14603)](https://arxiv.org/abs/2504.14603) | deep OS integration: UIA + vision hybrid, native APIs, speculative multi-action, PiP for concurrent human/agent use; evaluated on 20+ Windows apps. Design reference. |
| [UI-TARS (2501.12326)](https://arxiv.org/abs/2501.12326) | screenshot-only native agent model; 24.6 OSWorld with 50 steps at publication; perception + unified actions + System-2 reasoning. A vision fallback can be a model, not a parser. |
| [UI-TARS-2 (2509.02544)](https://arxiv.org/abs/2509.02544) | multi-turn RL, hybrid GUI environment with files/terminals; 47.5 OSWorld, 50.6 WindowsAgentArena. Still far from reliable. |
| [Agent S3 / Behavior Judge (2510.02250)](https://arxiv.org/abs/2510.02250) | **72.6% OSWorld** by scaling *rollouts* and judging behavior narratives — reliability comes from trying, observing, and selecting, not one-shot action prediction. This maps directly to codedon's receipt/verification thesis. |
| [OpenCUA (2508.09123)](https://arxiv.org/abs/2508.09123) | open data + models; OpenCUA-72B 45% OSWorld-Verified. Open foundations exist, but still need a driver. |
| [GroundCUA (2511.07332)](https://arxiv.org/abs/2511.07332) | desktop grounding dataset: 87 apps, 56K screenshots, **3.56M human-verified annotations**; grounding is a bottleneck and synthetic data at scale helps. |
| [Windows Agent Arena (2409.08264)](https://arxiv.org/abs/2409.08264) | 150+ Windows tasks, parallel evaluation; Navi 19.5% vs human 74.5%. A benchmark codedon can reuse for evidence. |
| [Fara-7B (2511.19663)](https://arxiv.org/abs/2511.19663) | small screenshot-only model competitive with larger models; local vision is feasible. |

The research converges on four rules:

1. **Accessibility first, vision second.** The AX tree is cheaper and more precise for native controls; vision is the
   fallback for canvas, games, Chromium internals and apps that expose nothing. The literature is split — trees can be
   noisy or incomplete, screenshots can miss semantics — so a hybrid is the robust choice.
2. **Verify every action.** Read back the state, diff the tree, and return a receipt; "the call returned" is not "the
   effect happened". This is exactly codedon's receipt model.
3. **Long horizon is where agents fail.** Constraints, mid-task information, and verification matter more than the click
   primitive. Persist a task checklist, ask when uncertain, and checkpoint.
4. **Coexist with the human.** Background delivery (UIA patterns, PostMessage) avoids stealing focus; raw input should
   yield when the user is active and refuse rather than fight for the cursor. This is dsh-cua's strongest design choice.

## Recommendation for codedon

**Cross-platform candidate: Cua Driver**, gated on a licence audit. codedon will ship on macOS, so a Windows-only base
is the wrong foundation. Cua Driver is MIT (Driver), Rust, and documented on Windows, macOS and Linux: UIA on Windows,
AppKit/Accessibility + ScreenCaptureKit on macOS, X11/AT-SPI/Wayland on Linux, background delivery where the platform
allows, MCP over stdio, CLI and SDK. It carries the permission model, TCC identity guidance, platform refusals and action
receipts codedon needs. But the repository also ships an **AGPL-3.0-only** perception extension and **FSL** Spaces code:
the audit must prove the Driver tree and installer are free of both before we select it. If the audit fails, build the
native Rust driver instead.

**Windows-specific alternative: dsh-cua.** It is still the better Windows *human-coexistence* driver (cross-agent
mutex, `user-active` yield, `effect_verified` receipts), and a useful reference. Keep it as an optional Windows backend
behind the same tool contract only if Cua Driver's Windows delivery proves insufficient; do not make it the primary.

**Fallback: Orca helpers** remain the reference for a lightweight macOS AX / Linux AT-SPI implementation if Cua Driver
cannot be embedded for permissions. They are weaker on receipts/arbitration, so they are a fallback, not the base.

**Vision fallback:** screenshots are always attached; when the tree is empty or the target is canvas, allow a
vision-grounding path. UI-TARS/OmniParser are options, but check the licence layer (OmniParser's repo/weights/dependency
terms differ, and the Ultralytics AGPL history is a trap for redistribution). A vision-capable agent can ground without a
local model; a local model is only needed for offline use.

**Do not build a driver from scratch *unless the permissive path forces it*.** If Cua Driver's tree or packaging fails
the licence audit, a native Rust driver on permissive crates is the correct fallback; otherwise reuse the audited
implementation. The product value is the verification loop and the integration, not another accessibility binding.

**Add the receipt bridge on day one.** Every observation/action result maps to a codedon receipt:
`{driver, app, window, action, snapshot_sha256, screenshot_sha256, tree_diff, action_sent, effect_verified,
foreground_changed, user_active, before/after}`. That makes computer use auditable and turns "the agent clicked" into "the
app changed, here is the evidence".

**Safety tiering** (from dsh-cua and Orca, made explicit):
- read-only: list windows, tree, screenshots, waits — always allowed;
- semantic actions (UIA patterns, set-value): allowed, serialized across agents;
- text/keyboard/coordinate/raw input: allowed only with an explicit opt-in and a visible action log; refuse if the user is
  active; block quit/lock/shutdown shortcuts;
- no secrets in prompts or logs; screenshots may contain sensitive data and are retained with a TTL.

## What "better" means in practice

- **Better than Orca for Windows:** dsh-cua — receipts, human-yield, MCP-native, tree diffs.
- **Better than Orca for cross-platform:** Cua Driver — one driver on three OSes, background delivery, SDK/MCP.
- **Better agent:** UFO²'s hybrid action model and PiP; Agent S3's multi-rollout verification; codedon can borrow the
  patterns without adopting the agents.
- **Better model:** UI-TARS-2 / GroundNext for grounding, Fara-7B for local; use only if the tree cannot express the
  target.
- **Better evaluation:** OSWorld 2.0 / WindowsAgentArena — use them to produce evidence, not to claim broad reliability.

## Concrete integration plan (after the current Orca baseline lands)

1. Replace the primary runtime with Cua Driver over MCP on Windows and macOS (same tool contract); keep dsh-cua as a
   Windows-specific option and the Orca helpers as a reference/fallback.
2. Expose codedon tools: `computer_status`, `computer_list_apps`, `computer_list_windows`, `computer_observe`,
   `computer_find`, `computer_wait`, `computer_act`, `computer_type`, `computer_key`, `computer_launch`, and a
   `computer_receipt` that returns the evidence bundle.
3. Write the receipt bridge and an action log (append-only, per session).
4. Add a "verify the app" loop to the agent panel: observe → act → observe → diff → receipt; ask the user when the tree
   is ambiguous.
5. Add the safety tiering and a per-app allowlist; default to read-only until the user enables actions.
6. macOS packaging: embed Cua Driver under codedon's app identity (or use CuaDriver.app) so Accessibility and Screen
   Recording grants (TCC) attach correctly; sign and notarize the app, and test off-Space windows, minimized windows and
   background delivery. Do not spawn a bare unsigned daemon and expect grants to stick.
7. Evaluate on a small, honest task set (10–20 app tasks) derived from OSWorld 2.0's failure modes; report pass rate and
   the receipts, not a benchmark claim.

## Sources

GitHub: [dsh-cua](https://github.com/Hutusion/dsh-cua) · [Cua](https://github.com/trycua/cua) · [Trope CUA](https://github.com/tropeai/trope-cua) · [UFO²](https://github.com/microsoft/UFO) · [UI-TARS Desktop](https://github.com/bytedance/UI-TARS-desktop) · [OmniParser](https://github.com/microsoft/OmniParser) · [Agent S](https://github.com/simular-ai/Agent-S) · [OSWorld](https://github.com/xlang-ai/OSWorld) · [WindowsAgentArena](https://github.com/microsoft/WindowsAgentArena) · [Awesome-CUA](https://github.com/reacher-z/Awesome-CUA)

arXiv: [2404.07972](https://arxiv.org/abs/2404.07972) · [2606.29537](https://arxiv.org/abs/2606.29537) · [2504.14603](https://arxiv.org/abs/2504.14603) · [2501.12326](https://arxiv.org/abs/2501.12326) · [2509.02544](https://arxiv.org/abs/2509.02544) · [2510.02250](https://arxiv.org/abs/2510.02250) · [2508.09123](https://arxiv.org/abs/2508.09123) · [2511.07332](https://arxiv.org/abs/2511.07332) · [2409.08264](https://arxiv.org/abs/2409.08264) · [2511.19663](https://arxiv.org/abs/2511.19663)

*Update 2026-12-02: the app will ship on macOS, so the recommendation moved from dsh-cua (Windows-only) to Cua Driver as the cross-platform base; dsh-cua stays a Windows-specific alternative and Orca helpers a fallback. Cua Driver's macOS support is documented as supported (AppKit, Accessibility, Quartz/HID, ScreenCaptureKit), with TCC identity, off-Space and background-input limits called out.*
