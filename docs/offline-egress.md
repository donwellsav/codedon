# Engine-mediated offline mode and the egress ledger (schema revision 51)

Offline mode makes codedon deterministic about its **own** outbound network verbs. It is not an OS
firewall, and every status read says so.

## Mode

- `GET /v1/egress` returns `mode`, the newest decisions and the limitations.
- `PUT /v1/egress {offline}` toggles the mode, persists it to `<data>/egress-mode.json`, and appends
  a `mode.set` decision.
- In offline mode these are refused **before** work starts, as `offline_mode` (409):
  - `git fetch` / `git pull` / `git push`;
  - adapter installs (`POST /v1/agents/adapters/install`);
  - recipe runs that request network (`allow_network: true`).
- Allowed and refused decisions are appended to `<data>/egress-ledger.jsonl`; `GET
  /v1/egress/ledger?limit=` pages the retained ledger.

## What it does not cover

- Adapter and CLI child processes are not socket-intercepted. An agent can still reach the network;
  offline mode only controls engine-mediated verbs.
- Inbound loopback routes (the shell, MCP mount, terminal daemon) are unaffected.
- There is no DNS or firewall interception, no packet inspection and no hidden allow-list.

## UI

Settings → Network shows the mode switch, the limitations, and the ledger table. The switch is a
real React Aria control and is keyboard-operable. The engine test covers the refusal and ledger;
the Playwright suite covers the settings surface.
