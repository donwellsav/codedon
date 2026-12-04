/**
 * The terminal-control environment contract shown by the terminal dock and its help text.
 *
 * The shell, the engine's `/v1/terminal/sessions` routes and the daemon all inject the same
 * documented variables into a created session (see `crates/terminal/src/control_env.rs` and
 * `docs/gaps-terminal-cli.md`): an agent inside the session can drive **its own** session with the
 * `codedond terminal` command group.
 *
 * The token is a secret: it is never returned by a command, never painted by the UI and never
 * written to a log or a journal. These strings are deliberately token-free — this module is the
 * single place the note is phrased, and its test asserts that no value can look like a token.
 */

/** The control variables a daemon-backed session receives. */
export const CONTROL_ENV_NAMES = [
  "CODEDON_TERMINAL_SESSION",
  "CODEDON_TERMINAL_SOCKET",
  "CODEDON_TERMINAL_TOKEN",
  "CODEDON_WORKSPACE",
  "CODEDON_TERMINAL_CLI",
] as const;

/** The dock's short status word for the control environment. */
export const CONTROL_ENV_STATUS_DAEMON = "control env: available (token hidden)";
/** The fallback's honest status word: the session variables exist, the daemon ones cannot. */
export const CONTROL_ENV_STATUS_FALLBACK = "control env: session only (no daemon control channel)";

/** The full sentence the launcher/help surfaces show. Never includes the token value. */
export const CONTROL_ENV_HELP =
  "Every terminal session receives CODEDON_TERMINAL_SESSION, CODEDON_TERMINAL_SOCKET, " +
  "CODEDON_TERMINAL_TOKEN, CODEDON_WORKSPACE and CODEDON_TERMINAL_CLI so an agent inside can " +
  "drive its own session with `$CODEDON_TERMINAL_CLI terminal --help` (create/split/read/send/" +
  "wait/close/transcript and the rest). The token is scoped to the CLI's session pinning and is " +
  "never displayed.";

/** The launcher's fallback sentence: what the in-process PTY can and cannot provide. */
export const CONTROL_ENV_FALLBACK_HELP =
  "In-process fallback sessions receive CODEDON_TERMINAL_SESSION, CODEDON_WORKSPACE and " +
  "CODEDON_TERMINAL_CLI but no daemon socket or token: this backend has no control channel, and " +
  "the CLI reports that honestly instead of pretending.";

/**
 * The tab/strip tooltip for an agent terminal: it names the control env and never a token.
 *
 * The dock uses the same sentence for every agent tab, because whether the session is daemon-backed
 * is a backend fact the strip does not carry per row; the footer states the backend-wide truth.
 */
export const CONTROL_ENV_TAB_HINT =
  "Agent terminal: terminal-control env available (CODEDON_TERMINAL_*; the token is never shown)";

/**
 * The footer status word for the current backend.
 *
 * `backend` is the terminal backend's status word (`daemon`, `in-process`, `unavailable` or `null`
 * while connecting). Only the daemon backend can offer the socket/token pair.
 */
export function controlEnvStatus(backend: string | null | undefined): string {
  if (backend === "daemon") return CONTROL_ENV_STATUS_DAEMON;
  if (backend === "in-process") return CONTROL_ENV_STATUS_FALLBACK;
  return "control env: unavailable";
}
