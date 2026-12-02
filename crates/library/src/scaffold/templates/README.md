# {{project_name}}

A Cargo workspace assembled by [codedon](https://github.com/codedon/codedon)'s scaffolder on
{{generated_at}} from the scrap library.

```text
cargo check
cargo run -p app
```

## What is in it

{{picks}}

## Provenance

Each vendored crate carries `SCRAP-<id>.md` and the workspace carries `SCRAP-VENDORED.md`. The
original upstream repositories, commits and SPDX licences are recorded there; keep them with the
code. `LICENSES/` holds the licence texts the records point at.

The vend is a build-checked assembly, not a review: the network was {{offline}} and the `cargo
check` result for `app` was **{{check}}**.
