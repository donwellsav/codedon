# AGENTS.md — {{project_name}}

This project was assembled by codedon's scaffolder on {{generated_at}}. It is a Cargo workspace
whose `crates/` were vendored from the scrap library; `app/` is the runnable binary that links
them.

## Layout

```
Cargo.toml        workspace: members, [workspace.package] (version, edition, licence)
app/              the binary crate; src/main.rs is the entry point
crates/           one vendored crate per pick (each has SCRAP-<id>.md provenance)
scraps/           parts/docs copied verbatim
LICENSES/         licence texts (when the records carry them)
```

## Rules

- Every vendored crate keeps its `SCRAP-<id>.md`; do not delete provenance.
- Manifests are standalone: no `workspace = true` remains in `crates/*/Cargo.toml`, and
  dev-dependencies were stripped by the vend.
- Build with `cargo check` / `cargo build`; the generated CI workflow ({{ci}}) runs the same.
- A licence with `NOASSERTION` is never vendored; if you add one by hand, record it.

## Picks

{{picks}}
