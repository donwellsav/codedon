/**
 * The CSP nonce the editor gives CodeMirror (research §4.8 rule 6 / G7-11).
 *
 * CodeMirror injects its stylesheet at runtime through `style-mod`. The packaged release CSP is
 * `style-src 'self'` (`tauri.conf.json`), which would block that `<style>` element and leave the
 * editor unstyled. Two things are true together:
 *
 * 1. the CSP carries a **stable nonce** on `style-src` (`'nonce-codedon-style'`), added by this
 *    step; `script-src` stays `'self'` with no `unsafe-inline`, so markup injection still cannot
 *    execute anything and this value is not a secret;
 * 2. `EditorView.cspNonce` puts that nonce on every style element CodeMirror creates.
 *
 * A per-load random nonce would be stronger, but reading one into JS from a packaged Tauri build is
 * exactly the "add a command that returns a secret to the webview" boundary this codebase avoids for
 * the engine token; the style-only, script-free CSP is the trade recorded in the step-7 evidence.
 * `tests/smoke.rs` (step 6) already asserts `cspViolations: 0`; the step-7 Playwright CSP probe
 * mounts the editor and asserts the same.
 */

/** Must equal the `style-src` nonce in `tauri.conf.json`'s release CSP. */
export const EDITOR_CSP_NONCE = "codedon-style";
