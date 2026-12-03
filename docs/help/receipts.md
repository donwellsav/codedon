# Receipts

A receipt is the record of a **claim** and the **evidence** the engine collected for it. codedon
stores receipt/2 documents and still reads receipt/1; the verdict is computed by the engine, never
typed in by an agent.

## What a receipt contains

| section | what it says |
| --- | --- |
| Claim | what was promised (the caller's statement, not the agent's) |
| Evidence | command results, turn evidence, file digests, attachments and their verification state |
| Provenance | the workspace, commit, dirty bits, suite pin and lifecycle lines |
| Baseline | the pinned baseline the result is compared against |
| Verdict | one of the five values below |

## Verdicts

- **verified** — every claimed check has fresh passing evidence.
- **partial** — some evidence is present and passing, some is missing.
- **unverified** — the receipt has no evidence yet (a draft).
- **contradicted** — evidence disagrees with the claim; this is a failure, not a note.
- **unassessable** — the engine cannot decide (missing baseline, unsupported subject).

A contradicted receipt is never painted as accepted. The detail view shows both sides and what
would verify it.

## Collecting and verifying

- **Collect** runs the receipt's check plan as durable jobs and records results. It is an explicit
  action with an argv preview, because it executes commands.
- **Re-check** re-runs the evidence against the current workspace and reports drift.
- **Verify** recomputes the verdict from the stored evidence and signatures.
- **Export** writes an in-toto/DSSE envelope. Signing uses the receipt key store (minisign); the OS
  keychain is not wired, so the private key is a file the user controls and the UI says so.

## Attachments and notes

Evidence can carry bounded attachments (logs, screenshots) with an SHA-256 each; a drifted
attachment fails verification. Notes can be fetched/pushed when a notes service is configured;
otherwise the route reports `receipt_notes_unavailable` rather than pretending.

## Where receipts come from

- the Receipts activity's **New receipt** flow (workspace subject + claim);
- a settled agent turn ("Collect receipt…" on an exited agent tab);
- workflow gates (workflow/2 receipts are the gate's record).

Use the list's chips to filter by verdict; the counts are computed by the engine from the store, not
by the browser.
