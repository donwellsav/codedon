# gaps-adapter-install — digest-pinned DAP adapter installation

*2026-12-03. Scope: the one remaining item of
[`docs/research/remaining-alternatives.md`](research/remaining-alternatives.md) §6 that was still a
recommendation, and the follow-up the B4 records explicitly left open
([`docs/gaps-dap.md`](gaps-dap.md) §4 item 5, "No adapter is bundled"). Read §6 first: it fixes the
adapter facts (versions, licences, artifact sizes, digests) and the "detected, never bundled" rule
this record implements.*

**The one-line result.** The Debug dock's adapters are now installable **in the shell, opt-in and
digest-pinned**: a committed manifest names each artifact with its version, URL, byte length and
SHA-256; the shell downloads with the existing `reqwest`, verifies the digest **before** extracting,
guards the archive against traversal/symlinks/expansion bombs, installs atomically under
`<data>/dap/adapters/<id>/<version>` and rolls back on any failure. The engine's registry detects a
managed install exactly like a user-configured one and reports its path, version and verified digest
on the existing `GET /v1/dap/adapters` (`DapAdapterInfo.digest`, contract revision **24**).
`lldb-dap` remains **detect-only** with a typed `no_standalone_artifact` reason and its exact manual
instruction. Nothing is bundled, no administrator is involved, and there is no elevation code path.
The install is a job (`dap_adapter_install` → `dap_adapter_job`, `dap:adapter-install` events), and
the UI shows the consent line, progress, bounded log, version/digest and an actionable error.

---

## 1. What ships

| layer | file | what it is |
| --- | --- | --- |
| manifest (committed data) | `apps/codedon/src-tauri/dap-adapters.json` | five rows: four installable artifacts per platform + the detect-only `lldb-dap`; every `sha256`/`bytes`/`url` is the reviewed pin |
| manifest reader/validator | `apps/codedon/src-tauri/src/dap_adapters/manifest.rs` | `include_str!`s the JSON, refuses a bad schema/digest/URL/kind/detect-only-with-artifact |
| installer | `apps/codedon/src-tauri/src/dap_adapters/install.rs` | bounded download → SHA-256 → traversal-guarded zip/tar.gz extraction → atomic swap + rollback; `pip --target` for debugpy |
| job/status | `apps/codedon/src-tauri/src/dap_adapters/mod.rs` | rows (pinned facts, installed record, blocked reason), jobs, consent/eligibility checks, remove |
| commands | `apps/codedon/src-tauri/src/commands/dap_adapters.rs` | `dap_adapter_list`, `dap_adapter_install`, `dap_adapter_job`, `dap_adapter_cancel`, `dap_adapter_remove` (allowlisted + capability-granted) |
| registry reader | `crates/dap/src/install.rs` | the managed-install **record** contract (`install.json`) and the newest-valid-version scan |
| registry integration | `crates/dap/src/detect.rs` | managed-install probe step (`source: "managed_install"`), `InstallSupport::DetectOnly`, `digest`, `env` |
| engine integration | `crates/engine/src/dap.rs` | probes `<data>/dap/adapters`; reports `digest`; merges install env into the spawn; invalidates the 60 s cache when the install root changes |
| wire | `crates/api/src/dap.rs` | additive `DapAdapterInfo.digest` (optional; absent for a system install) |
| UI | `apps/codedon/src/components/settings/DapAdaptersSection.tsx` + `src/lib/model/dapAdapters.ts` | Settings → **Adapters**: rows, consent line, Install/Update/Reinstall, Uninstall, progress + log, digest/version display, actionable errors |
| Debug dock | `apps/codedon/src/components/dap/DebugView.tsx` | the missing-adapter state points at Settings → Adapters; `lldb-dap` shows its exact manual instruction |
| tests | `src-tauri/src/dap_adapters/install.rs` (unit), `src-tauri/tests/dap_install_http.rs` (hermetic HTTP), `src-tauri/tests/dap_install_network.rs` (`#[ignore]`, real network), `crates/dap/src/*` (registry), `crates/engine/tests/dap.rs` (wire), `e2e/gaps.dap-adapters.spec.ts` (Playwright) | see §6 |

**No release work.** No bundler, updater, installer or CI job was touched; the manifest is read by
the running app, and the adapters are ordinary downloads into the user's data directory.

---

## 2. The committed manifest (schema 1)

The manifest is the **only** place a version or digest is pinned; a change is a source change in the
same diff as the code that verifies it. `docs/research/remaining-alternatives.md` §6 recorded the
adapter facts on 2026-12-03; this record re-verified the actual bytes with the opt-in network test
(`tests/dap_install_network.rs`, §6) instead of trusting the earlier table. Window-x86_64 pins:

| adapter | version | licence | artifact | bytes | SHA-256 |
| --- | --- | --- | --- | --- | --- |
| CodeLLDB | 1.12.3 | MIT (bundled LLDB: Apache-2.0 WITH LLVM-exception) | `codelldb-win32-x64.vsix` | 50,943,475 | `a916e509…e8f51a` |
| dlv | 1.27.2 | MIT | `dlv_1.27.2_windows_amd64.zip` | 12,410,128 | `630b5b9b…5dbd6` |
| netcoredbg | 3.2.0-1092 | MIT | `netcoredbg-win64.zip` | 3,524,161 | `3c410a45…6b9274a` |
| debugpy | 1.8.22 | MIT | `debugpy-1.8.22-py2.py3-none-any.whl` | 5,374,857 | `a9e9d355…bd913947` |
| LLDB DAP | LLVM 23.1.7 | Apache-2.0 WITH LLVM-exception | **none** — `detect_only`, reason `no_standalone_artifact` | — | — |

macOS arm64/x86_64 and Linux x86_64/aarch64 artifacts are pinned in the same file (each with its own
SHA-256 and byte length); netcoredbg publishes no darwin-x86_64 archive, and the row answers
`platform_unsupported` there instead of substituting something else.

**Why the digest is the trust anchor.** All five adapters are permissive (the LLVM exception permits
redistribution with notices), but this is not a licence-limited download: the VSIX/zip/tar are
vendor-built binaries, so the installer never trusts a URL, a checksum *file*, or TLS alone — it
compares the bytes it received with the pin it was built with. dlv publishes `checksums.txt` **and** a
cosign signature; the manifest pins the same SHA-256, so the download is still verified when the
signature file is not fetched (see §7 for the honest limit).

**Distribution rules.** The installer never carries an adapter (the Tauri bundle has no adapter file
and `dap-adapters.json` is data about a download), never asks for an administrator, and has no
elevation call anywhere. Downloads come from the pinned `browser_download_url`/PyPI URL, never a
runtime API query (no rate-limit dependency).

---

## 3. On-disk contract

```text
<data>/dap/adapters/<id>/
  <version>/                    # immutable install root (replaced atomically on update)
    install.json                # the record (schema 1)
    …                           # archive members with their original paths
  .staging-<millis>-<pid>-<n>/  # incomplete; never detected
  .old-<millis>-<pid>-<n>/      # the previous tree during the swap; never detected
```

`install.json` (written by the shell **inside** the staging tree, before the rename):

```json
{
  "schema": 1, "id": "codelldb", "version": "1.12.3", "licence": "MIT",
  "source_url": "https://github.com/vadimcn/codelldb/releases/tag/v1.12.3",
  "artifact": { "file": "codelldb-win32-x64.vsix", "url": "https://…", "sha256": "a916…", "bytes": 50943475, "archive": "zip", "members": ["extension/adapter/", "extension/lldb/", "extension/lang_support/"], "program": "extension/adapter/codelldb.exe" },
  "program": "extension/adapter/codelldb.exe", "args": [], "env": {},
  "installed_at": "2026-12-03T11:45:00.000Z"
}
```

- `program` is relative to the install root for the three archives, and **absolute** for debugpy
  (the interpreter), whose `env` carries `PYTHONPATH=<install>/site` and whose `args` are
  `["-m","debugpy.adapter"]`; `crates/dap/src/install.rs` refuses an escaping relative program.
- The record is the only source of truth: a directory without a valid record (a crashed staging
  tree, a hand-made one) is never detected. `dap.install_record_invalid` is logged and skipped.
- `read_installed` picks the highest version by numeric component comparison, so an update and the
  older version can coexist during the swap and the newest valid record wins.

---

## 4. Security bounds (measured, not aspirational)

| control | value | where |
| --- | --- | --- |
| artifact size cap | 96 MiB, and exactly the manifest's `bytes` (a mismatch is `dap_adapter_size_mismatch`) | `install.rs` |
| download time | 20 s connect, 10 min total (reqwest timeout) | `HttpDownloader` |
| digest | SHA-256 compared **before** any extraction; a mismatch extracts nothing and replaces nothing | `install_archive` |
| archive members | `..`, absolute paths, drive prefixes (`C:`), backslash traversal and empty names refused; only regular files/directories written; zip symlinks and tar symlinks/hardlinks/devices refused | `validate_member`, `extract_zip`, `extract_tar_gz` |
| expansion | extracted total capped at 2 GiB (a bomb is a refusal) | `copy_bounded` |
| pip | pinned wheel URL + `--require-hashes --only-binary :all: --no-deps --target`; `PIP_*` index overrides removed; 10 min bound | `ProcessPipRunner` |
| base64/HTTP edges | only `https://` URLs pass manifest validation; the fixture test uses loopback HTTP | `Manifest::validate` |
| atomicity | stage → record → rename previous aside → rename new in → delete previous; any error removes staging and restores the previous version | `commit` |
| stale trees | `.staging-*`/`.old-*` older than one hour are swept on the next install | `sweep_stale` |
| admin/elevation | none: every path is inside the per-user data directory; no `unsafe`, no elevation, no system directory | whole module |
| bundling | no adapter in the bundle; the installer does not modify `tauri.conf.json` or the NSIS payload | whole module |

---

## 5. Engine and registry integration

The engine has no HTTP client and never downloads anything. It only **reads** the record the shell
writes, so the trust boundary stays where the pin is.

- **Probe chain**: explicit setting → `CODEDON_DAP_ADAPTER_<ID>` → **managed install** → codelldb
  VSIX directories → `PATH` → known directories. A managed install outranks a generic PATH hit: the
  user asked codedon to fetch that exact artifact.
- **Reported facts**: `DapAdapterInfo` carries `path` (the program the engine spawns), `version`
  (the probe's line, falling back to the record's pinned version) and the new optional `digest`
  (only for `source: "managed_install"`). That is the path/version/digest triple the settings
  surface shows.
- **Spawning**: for debugpy the record's `PYTHONPATH` is merged into the adapter's environment
  (launch-config `env` wins on conflict), so the pip `--target` install actually runs.
- **Staleness**: the adapters route invalidates the 60 s detection cache when the install root's
  mtime changes, so a finished install appears without waiting for the TTL; a session create builds
  a fresh detector anyway, so "DAP config adapters resolve the installed binary" is immediate.
- **Wire change**: contract revision **24** (schema_digest=fnv1a128:2f18d510c97ea35fac3ff83bb1a44d17) — one additive optional field
  (`DapAdapterInfo.digest`); no route added, because install/uninstall/status are shell-local
  commands. `contract/v1/CHANGELOG.md` records it; the golden set was re-blessed.
- **`lldb-dap`**: `InstallSupport::DetectOnly { reason: "no_standalone_artifact" }` plus the exact
  manual instruction (`xcode-select --install`, `winget install LLVM.LLVM`, distro package) in the
  registry row and the shell row. The install command refuses it with `dap_adapter_detect_only`
  before any download; the UI has no Install button for it.

---

## 6. Tests (measured on this host, 2026-12-03)

| layer | command | result |
| --- | --- | --- |
| registry/managed install | `cargo test -p codedon-dap --lib` | **47 passed** — incl. record scan/version order/escape refusal, managed-install detection (Unix script + Windows absolute program), invalid-record fall-through naming the searched root, detect-only row |
| contract | `cargo test -p codedon-api --test contract` | **8 passed** at revision **24** (546 golden cases; `DapAdapterInfo`/`DapAdaptersResponse` changed, `ContractInfo`/`Health*` carry the revision) |
| engine wire | `cargo test -p codedond --test dap` | **8 passed + 1 ignored** — the new `a_managed_install_is_detected_reported_and_resolved_for_a_session` proves detection, `source`, `digest`, the program path and that a session resolves it without the test hook; the ignored daemon case is unchanged |
| shell unit (installer + jobs) | `cargo test --lib --features custom-protocol` | **163 passed** (run single-threaded; 31 of them are the new `dap_adapters` tests) — digest-before-extract refusal, traversal member refusal, failed-update rollback keeping the previous tree, zip/tar install + record, size mismatch, pip seam + missing Python, record reader, version ordering, status rows + detect-only reason, remove, install eligibility |
| shell hermetic HTTP | `cargo test --test dap_install_http --features custom-protocol` | **3 passed** — real `reqwest` against a local HTTP fixture: install/digest/record, wrong-digest refusal before extraction, traversal zip installs nothing |
| shell real network (opt-in) | `cargo test --test dap_install_network --features custom-protocol -- --ignored --nocapture` | **PASS**: debugpy wheel, CodeLLDB VSIX, dlv zip, netcoredbg zip all match their committed digest and byte length (lldb-dap `SKIP` detect-only) |
| UI view model | `pnpm test` | **484 passed (43 files)**; the new `dapAdapters.test.ts` covers state words, action gating, the consent line, byte/digest formatting and every actionable error |
| UI e2e | `pnpm exec playwright test e2e/gaps.dap-adapters.spec.ts` | **3/3 in Chromium and WebKit**: consent-before-install refusal, job progress + bounded log, installed version/path/digest, Reinstall/Uninstall, digest-mismatch refusal (no installed row), detection-only LLDB manual instruction, axe 0 (`wcag2a/aa`) |
| UI e2e regressions | `… e2e/{debug,b6,gaps.keymap,gaps.dap-adapters}.spec.ts --workers=2` | **52/52 in Chromium and WebKit** — the Debug dock, Settings (incl. the new Adapters tab), and the Keys editor are unaffected; the full suite (361 tests) also ran green in the concurrent phase run on this tree |
| gates | `cargo fmt --check`/`clippy -D warnings` (both workspaces), `cargo deny` (root + shell), DAG gate + self-test, THIRD_PARTY drift, licence gate, version sync, UI fmt/lint/typecheck/vitest/build, bindings regeneration | **green**: root `cargo test --workspace` **101 test binaries, 0 failed**; shell lib **163 passed single-threaded**; shell integration targets (bindings drift, event_view, supervisor, notifications, crash, hermetic install) all passed; `--ignored` real-network test passed; `bindings:export` is idempotent on the tree |

The hermetic HTTP test is the "fake download fixture": a real socket, real reqwest, real zip bytes,
real hashing — only the *server* is local. The ignored network test is the manual proof that the
committed pins still describe the vendor bytes; re-running it after a vendor re-upload is the
review ritual for a pin bump.

**Unrelated flakes observed while gating (recorded, not this change).** Two pre-existing timing races
were seen and are *not* caused by this work: (1) `codedond --test lifecycle
exactly_one_of_three_racing_engines_wins` reads `engine.json` the instant the two losers exit and
sometimes wins the race before the winner has published the record — reproduced at **HEAD
`7704482` in a clean worktree** with the same panic; it passed on the final full run. (2) the shell
lib suite's in-process PTY pump test (`terminal::tests::the_manager_streams_…`) fails only when the
whole suite runs many PTY tests in parallel; it passes alone and in the full suite with
`--test-threads=1` (163 passed), and its code is unchanged. Neither touches the installer.
---

## 7. Honest limits and what remains

1. **debugpy is installed with `python -m pip install --target …`** (as §6 specifies), into
   `<install>/site`. It is therefore tied to the interpreter that installed it: the record names the
   absolute interpreter path, and if that interpreter is uninstalled the adapter reports
   `not_installed` (record program missing) rather than failing obscurely. The pinned wheel is the
   universal `py2.py3-none-any` wheel; one exact artifact, one digest, works on every supported
   platform.
2. **The cosign signature on dlv's `checksums.txt` is not re-verified.** The manifest pins the same
   SHA-256 the cosign signature covers, so the artifact bytes are verified against a reviewed pin,
   but sigstore/cosign verification would add a crypto stack the shell does not have and §6's
   smallest implementation does not call for. Recorded here rather than implied.
3. **No proxy/pac support beyond reqwest's environment handling.** A network that requires an
   authenticated proxy makes the download fail with `dap_adapter_download_failed` (retryable) and the
   manual instruction remains available; the error names the failure.
4. **Gatekeeper / debugging entitlement is not granted by installing.** Installing codelldb is not
   the same as being allowed to *attach* on macOS (`com.apple.security.cs.debugger` /
   `get-task-allow`); that remains the documented limitation of `gaps-dap.md` §5.4 and R-B4-5/
   R-B4-13, and an attach failure stays a typed, actionable adapter error.
5. **A running install cannot be interrupted mid-swap.** `dap_adapter_cancel` cancels a `queued` job
   and refuses a running one with `dap_adapter_install_running` (`dap_adapter_job` shows its phase);
   the atomic swap is the failure boundary, so a "cancel" that could leave a half tree is not
   offered.
6. **Windows AV/SmartScreen noise is the vendor artifact's property.** The installer verifies the
   bytes and reports them; it does not sign or scan the vendor binary, and it does not suppress
   SmartScreen.
7. **No adapter update check runs automatically.** `update_available` compares the installed record
   with the committed manifest the app was built with; a newer upstream release requires a reviewed
   manifest change (that is the digest-pin policy, not a failure).

## Update 2026-12-03 (real-adapter round)

[`docs/gaps-real-dap.md`](gaps-real-dap.md) installed the four adapters **through this installer**
and drove them with the real engine. It found and fixed two installer defects that only a real run
exposes: the pip requirements file put `--hash` on its own line (pip's `--require-hashes` mode
refused the wheel with *"Hashes are required…"*), and the debugpy record's `PYTHONPATH` named the
pre-commit `.staging-*` directory that the atomic rename removes (so a managed debugpy only worked
when a system copy existed). The CodeLLDB artifact's pinned members now also extract
`extension/lang_support/` (the adapter's Rust pretty-printer import), and the record's site path is
`<install>/site` after the commit. Artifact digests, byte lengths and the manifest trust anchor are
**unchanged**.
