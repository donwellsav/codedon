# Durable attention

*Schema revision 37.*

The Attention Center is now backed by `GET /v1/attention`, owned by the engine:

- **Jobs** — persisted failed/interrupted rows, not a client-side page.
- **Checks** — persisted `fail`/`error` records.
- **Agents** — live pending permission requests (an approval is never dismissible; it must be
  answered or the turn cancelled).
- **Dismissals** — `POST /v1/attention/dismiss` persists job/check acknowledgements in
  `<data>/attention-dismissed.json`; a restart keeps them dismissed. Agent ids are refused.
- **Do Not Disturb** remains a client preference and only mutes toasts.

The engine merges the sources, sorts needs-you before failures before warnings, and caps the list.
The UI still merges local LSP diagnostics because those are editor state, not engine rows.

Named limit: terminal-output attention is not yet in this list; that is the remaining piece of the
durable-attention bet.
