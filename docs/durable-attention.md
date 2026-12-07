# Durable attention

*Schema revision 37.*

The Attention Center is now backed by `GET /v1/attention`, owned by the engine:

- **Jobs** — persisted failed/interrupted rows, not a client-side page.
- **Checks** — persisted `fail`/`error` records.
- **Terminals** — sessions whose program declared `OSC 7501; blocked` (the daemon's declared
  needs-you state). The client-side blocked-prompt heuristic stays labelled `heuristic` and is not
  promoted to engine truth.
- **Agents** — live pending permission requests (an approval is never dismissible; it must be
  answered or the turn cancelled).
- **Dismissals** — `POST /v1/attention/dismiss` persists job/check acknowledgements in
  `<data>/attention-dismissed.json`; a restart keeps them dismissed. Agent ids are refused.
- **Do Not Disturb** remains a client preference and only mutes toasts.

The engine merges the sources, sorts needs-you before failures before warnings, and caps the list.
The UI still merges local LSP diagnostics because those are editor state, not engine rows.

Terminal and agent needs-you rows are not dismissible; they are live state. Job/check failures are
dismissible and the dismissal survives restart.
