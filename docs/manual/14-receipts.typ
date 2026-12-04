#import "lib.typ": *

#heading[Receipts and evidence]

A receipt records what was done, on what inputs, with which evidence, and what verdict follows from
that evidence. It is stored as a receipt/2 document, can be exported as DSSE/in-toto, signed with
minisign, attached to Git notes and verified later. It is not a screenshot of a chat.

#shot("../evidence/parity/ide-receipts.png", [Receipts list: verdicts and the actions available for each receipt.])

#heading(level: 2)[What a receipt contains]

- *subject*: the object/claim the receipt is about (workspace, path, artifact digest, command);
- *evidence*: imported observations with source, tier, producer, timestamps and digests;
- *checks*: declared checks and their outcomes (not_run/unverified/verified/failed);
- *claims/limitations*: what is asserted and what is explicitly not covered;
- *verdict*: derived from evidence/checks by the verdict engine (stored, but never trusted as an
  input when re-verifying);
- *signatures*: optional minisign signature over the DSSE envelope; key trust is local TOFU;
- *attachments*: Git notes (`refs/notes/receipts`) or exported JSON/DSSE.

#heading(level: 2)[The verdict model]

The verdict is re-derived from the receipt's own evidence/inputs. The stored value is compared as a
whole, including both digests. This means editing the stored verdict cannot make a receipt verify.
The three-fact model is:

1. the recorded seal (the document's integrity/signature);
2. the re-derived verdict (does the evidence imply the verdict?);
3. a current re-check of the world (where applicable; `verified` only with a current re-check).

A receipt can be `verified`, `unverified`, `failed`/`contradicted`, or partial. A stale or incomplete
re-check is reported as such; it is not upgraded to verified.

#heading(level: 2)[Evidence tiers]

| Tier | Producer | Meaning |
| --- | --- | --- |
| T1 | imported CI/attestation | external record supplied by the user/CI |
| T2 | engine-spawned argv | codedon ran the process, captured exit/log/artifacts |
| T3 | product-mediated | terminal/computer-use/route/document actions; less independent |
| T4 | agent turn | session/turn evidence; not a process witness |

A workflow can auto-collect its own executed steps:

- `command`/`tool`/`check` steps are T2: redacted argv, exit status, log/result SHA-256, artifact
  digests; the engine itself spawned the process.
- `route`/`notify` steps are T3: product-mediated actions with a stated limitation.
- `gate` is an approval row, not citable evidence.
- Skipped/failed steps, missing logs/artifacts and secret-like argv refuse the seal.

#shot("../evidence/parity/ide-receipt-detail.png", [Receipt detail: evidence, checks, claims, verdict and signature state.])

#shot("../evidence/parity/ide-receipt-fail.png", [A failing/contradicted receipt. The UI shows the reason and does not soften the verdict.])

#heading(level: 2)[Signing and keys]

- Keys are local; generate/import via Receipts → Keys.
- Trust is TOFU in the local store; an untrusted key is refused with a reason.
- Signing uses minisign; the DSSE envelope is written as `receipt.dsse.json` (run/workflow artifact).
- Verification checks the signature, the envelope digest and the derived verdict; a missing key is a
  typed refusal, not a pass.
- No network key server or VSA is used. The receipt is self-contained with its evidence.

#heading(level: 2)[Workflow receipts]

A successful workflow run writes `workflow-receipt/1` and can execute `receipt.seal`:

- the run owns a receipt context with a pre-minted id written before the store write;
- a crash/resume reuses the same id, so a run cannot accidentally produce two receipts;
- explicit evidence merges after auto-collected workflow evidence;
- a second seal is idempotent;
- a skipped/failed citable step or missing artifact refuses;
- the signed DSSE envelope lives in the run directory; the receipt store holds the receipt/2 document.

#heading(level: 2)[Verification procedure]

1. Open Receipts → the receipt.
2. Read the verdict and the not-verified panel (if any).
3. Verify: the app checks the stored seal/signature and re-derives the verdict.
4. Re-check: run the available current-world check; a current check is required for `verified`.
5. Export/attach: export JSON/DSSE or attach the receipt to Git notes.
6. To verify elsewhere, import the receipt + evidence and a trusted key; the same derivation applies.

#heading(level: 2)[Receipt troubleshooting]

#table(
  columns: (1.3fr, 2.8fr),
  stroke: 0.5pt + luma(205),
  inset: 5pt,
  table.header([Symptom], [Action]),
  [Receipt is unverified], [Read the not-verified panel; a missing current re-check, incomplete evidence or an untrusted key is a reason.],
  [Signature refused], [Trust/import the correct key; a changed envelope/subject is a real failure, not a UI bug.],
  [Seal refuses], [A skipped/failed step, missing log/artifact, untrusted key or secret-like argv; the code names the cause.],
  [Resume duplicates], [A pre-minted receipt context is reused; if you see duplicates, report the run id and context file.],
  [Git note missing], [The repository may not support notes or the attach failed; export the receipt instead.],
  [Receipt differs from memory], [Inspect the subject/evidence digests and run id; the stored verdict is not an input to re-derivation.],
)
