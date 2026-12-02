# codedon (rebuild)

A fresh foundation for codedon: an agentic coding IDE for **Windows and macOS**.

This repository is intentionally new. The previous implementation lives untouched in
`../scraplibrary` as the reference, the library, and the fallback; nothing here is copied
from it yet.

## Non-negotiables

- **Best for the product, not fastest to ship.** Foundations are chosen on product fit;
  schedule is a consequence.
- **Permissive licences only**: MIT, Apache-2.0, BSD, ISC. No AGPL, GPL, or FSL in the
  shipped tree or installer. Optional components count only if proven absent from the tree.
- **Windows and macOS first-class**, including accessibility, IME, signing/notarization and
  the platform permission models.
- **Evidence over claims**: model-level tests, headless snapshots, contract tests, and
  receipts for user-visible actions.

## Status

Foundation decisions in progress:

- UI platform: `docs/rebuild-ui-foundation.md` (research pending)
- Core architecture: `docs/rebuild-core-architecture.md` (research pending)
- Computer use: `docs/computer-use-research.md` (in `../scraplibrary/docs`, permissive-only
  driver; Orca PowerShell helper rejected as a shippable base after an AMSI/Defender finding)

No application code is written until those decisions are recorded.

## Layout (provisional)

```
crates/        Rust workspace, once the core decision lands
docs/          decisions and research
tools/         build, packaging, verification
```

## Relationship to the old repo

`../scraplibrary` remains the source of the scrap library, the proven engine and the
terminal daemon. Components may be reused as dependencies or ported only after a licence
audit and an explicit decision record; this repo does not fork that history.
