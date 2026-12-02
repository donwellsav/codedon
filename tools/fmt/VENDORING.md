# Vendoring: where `tools/fmtmcp/vendor` comes from

The server is built from **scraps**, not from crates.io copies with unknown provenance. Every
directory under `vendor/` was produced by the library's own copy command:

```console
$ python tools/scraplib.py copy <scrap-id> tools/fmtmcp/vendor --as <short-name>
```

which copies the verbatim payload and writes `SCRAP-<scrap-id>.md` with source repository, pinned
commit, original paths and licence. Those records are kept in `vendor/` alongside the sources.

## Crate map

| Scrap id | `vendor/` dir | Why it is here |
| --- | --- | --- |
| `craft-mcp-server` | `mcp-server` | MCP/JSON-RPC machinery: `Tools`, `Server`, schemas, text results. |
| `craft-sniff` | `sniff` | Dependency-free signature table: what a file is from its first bytes. |
| `craft-image-codecs` | `image-codecs` | Raster detect/decode/encode/inspect; the `Format` capability matrix. |
| `craft-dds` | `dds` | image-codecs closure (DDS codec). |
| `craft-heif` | `heif` | image-codecs closure (optional HEIF decoder; feature off). |
| `craft-jpeg` | `jpeg` | image-codecs closure (shared JPEG decode). |
| `craft-jxl` | `jxl` | image-codecs closure (optional JPEG XL; feature off). |
| `craft-media` | `media` | craft-video closure. |
| `craft-metadata` | `metadata` | image-codecs closure (EXIF/XMP/ICC). |
| `craft-tiff` | `tiff` | image-codecs closure (TIFF codec). |
| `craft-video` | `video` | image-codecs closure (optional AVIF decoder; feature off). |
| `craft-docx` | `docx` | DOCX read/write on the word model. |
| `craft-cfb` | `cfb` | offcrypto closure. |
| `craft-drawingml` | `drawingml` | docx/xlsx closure. |
| `craft-math` | `math` | wordmodel/docx/html closure (OMML). |
| `craft-offcrypto` | `offcrypto` | docx closure (protected packages). |
| `craft-opc` | `opc` | docx/xlsx closure (OPC packages). |
| `craft-wordmodel` | `wordmodel` | the shared `Document` model; text, counts, core properties. |
| `craft-xml` | `xml` | docx/xlsx/math/html closure. |
| `craft-zip` | `zip` | docx/xlsx closure, and the `fmt_inspect` ZIP listing. |
| `craft-markdown` | `markdown` | Markdown import/export on the word model. |
| `craft-codepage` | `codepage` | html/mime closure. |
| `craft-flow` | `flow` | markdown/html closure (flow model). |
| `craft-html` | `html` | HTML import/export (with the `flow` document feature). |
| `craft-mime` | `mime` | html closure (charset decoding). |
| `craft-xlsx` | `xlsx` | Excel workbooks: sheets, rows, dimensions. |
| `craft-sheet` | `sheet` | xlsx closure (cell/range model). |
| `craft-psd` | `psd` | PSD/PSB reader: canvas, layers, image data. |
| `craft-pdf` | `pdf` | PDF reader: page tree, version, encryption, metadata. |
| *(patched dependency)* | `hayro-syntax` | The PDF syntax reader craft-pdf's `read` feature uses, copied from the pinned `../repos/craft-libs/vendor/hayro-syntax` tree (it carries `SOURCE.json`). Wired with `[patch.crates-io]`, matching upstream's patch section. |

Licence: `MIT OR Apache-2.0` unless a `SCRAP-*.md` says otherwise (the README/NOTICE files in each
vendored tree are kept).

## Workspace wiring

The copies keep their upstream manifests, which inherit workspace fields (`version.workspace =
true`, `[lints] workspace = true`). `tools/fmtmcp/Cargo.toml` is therefore a workspace root:

- `[workspace.package]` and `[workspace.dependencies]` mirror the pinned `craft-libs` workspace
  (same versions for `chrono`, `serde`, `thiserror`, `rayon`, `jxl-oxide`, `jixel`, `miniz_oxide`)
  so the copies resolve against the versions they were checked with (`catalog/compat.md`).
- The vendored directories are workspace members; `default-members = ["."]` keeps `cargo build`
  from compiling members nothing pulls in (HEIF/JPEG XL/video stay uncompiled because the codec
  features are off).
- `[patch.crates-io] hayro-syntax = { path = "vendor/hayro-syntax" }` supplies the patched reader;
  no other patch entries are needed because no render/write feature is built.

## Deliberate trims (both recorded here so a refresh re-applies them)

1. **`[dev-dependencies]`, `[[test]]`, `[[example]]`, `[[bench]]` were stripped** from every
   vendored manifest, as `scraplib vend` does. The library's own tests and examples are not part of
   this server and their extra crates (proptest, test fixtures, `craft-media-testkit`, …) are not
   vendored.
2. **`vendor/pdf/Cargo.toml` is reduced to the `read` feature.** Upstream `craft-pdf` also carries
   `interpret`, `raster`, `write`, `cos`, … features whose dependencies are the patched
   krilla/vello/hayro trees (`vendor/krilla`, `vendor/hayro`, `vendor/vello_*`), which are not part
   of this workspace. The libm source is untouched; the manifest keeps `read = ["dep:hayro-syntax",
   "dep:thiserror"]` and its local `[lints.rust] unexpected_cfgs = "allow"`, because the removed
   features make the source's `#[cfg(feature = ...)]` gates unknown to this build. This is the one
   place the trim changes advertised capability: PDF text extraction and PDF writing are not built
   (see `fmt_capabilities` and `docs/mcp-server.md`).
3. **`[workspace.lints.cargo]` was dropped** from the root manifest: stable Cargo warns
   "unused manifest key" for it in every inherited manifest (`docs/frictions.md` records the same
   papercut for `examples/imgconv`). The Rust and Clippy lint tables are kept.

## Local protocol delta: dual-era MCP (2026-07-28 modern + legacy)

`vendor/mcp-server` is **not** byte-identical to upstream `craft-mcp-server` any more. The copy gained
the dual-era protocol layer so `fmtmcp` can serve the stateless **2026-07-28** revision and the legacy
`initialize` handshake from one process, matching the Python `scaffold_mcp` implementation
(`docs/mcp-parity.md`). The delta is recorded here because a refresh re-copies the scrap and would
otherwise drop it.

**Changed files (only these):** `vendor/mcp-server/src/server.rs`, `vendor/mcp-server/src/lib.rs`
(re-exports), `vendor/mcp-server/src/tests.rs` (new unit tests). No manifest, `schema.rs`,
`content.rs`, framing (`read_message`/`handle_line`), lifecycle or `Tools`/`Options` API changed; the
public names that existed before keep their meaning (`PROTOCOL_VERSION` is still the newest **legacy**
revision, offered by `initialize`).

What the delta adds:

- **Per-request era selection** (`request_era`): a request whose `params._meta` carries
  `io.modelcontextprotocol/protocolVersion = "2026-07-28"` **and**
  `io.modelcontextprotocol/clientCapabilities` is served as modern; a request declaring one of the
  legacy revisions (or carrying no version metadata at all) is served as legacy. A non-object
  `params`, a missing/`null` `_meta`, or a missing/`null` version keeps the legacy path, so a
  2025-era client sees no difference.
- **`server/discover`** (modern only): `supportedVersions` (`2026-07-28` + the legacy revisions),
  `capabilities` (the same object `initialize` advertises), `instructions`, `resultType`,
  `ttlMs: 300000`/`cacheScope: "public"`, and `_meta["io.modelcontextprotocol/serverInfo"]`
  (`name`, `title`, `version`). Without modern metadata it is `-32602`, never a fabricated legacy
  answer.
- **Modern result metadata** (`modern_result`/`wrap`): every modern result carries
  `resultType: "complete"` and `_meta.serverInfo`; the cacheable operations (`server/discover`,
  `tools/list`, `prompts/list`, `resources/list`, `resources/templates/list`, `resources/read`) also
  carry `ttlMs`/`cacheScope`. Legacy results are byte-for-byte the old shape (no new keys).
  The modern fields are added **beside** the payload, so a tool's content block is identical in
  both eras.
- **Version errors**: an unknown or newer declared version is `-32022`
  (`UnsupportedProtocolVersionError`) with `data.supported`/`data.requested`; a modern request
  missing `clientCapabilities`, or a `_meta` field of the wrong type, is `-32602`; malformed `_meta`
  is a JSON-RPC error, never a panic. An `initialize` request always selects legacy semantics and
  negotiates only the legacy revisions, even if it asks for `2026-07-28`.
- **Explicit refusals**: modern `ping` and `logging/setLevel` are `-32601` with a reason (the legacy
  `ping` still answers); `tasks/get|update|cancel|list|result`, `subscriptions/listen` and
  `resources/subscribe|unsubscribe` are `-32601` with a reason in **both** eras (nothing is faked).
- **Missing resource code**: a modern `resources/read` of an unknown URI is `-32602` (the 2026-07-28
  code); the legacy path keeps `-32002`. `fmtmcp` serves no resources, so this only shows in tests
  and in app-level use of the crate.
- `_meta.serverInfo` mirrors the legacy `initialize.serverInfo` (`name`, `title`, `version`); the
  Python server sends `name`/`version` only. This is the one deliberate shape difference between the
  two dual-era servers, recorded in `docs/mcp-parity.md`.

Evidence for the delta: `cargo test -p craft-mcp-server` (27 unit tests, 6 of them dual-era) and
`python tools/test_fmtmcp_protocol.py` (90 dual-era checks over the release binary). The pre-existing
suites (`tools/test_fmtmcp.py`, `tools/test_fmtmcp_negative.py`) pass unchanged.

## What was *not* vendored, and why

- **`craft-file-formats`.** Its non-optional closure is `craft-eps` + `craft-idml` + `craft-svg`
  (+ the vectorcraft/resvg/usvg graph), a large tree whose only role here would be the
  extension→format table and the broad `Format` registry. `craft-sniff` (signatures, zero
  dependencies), `craft-image-codecs::detect` (raster signatures) and a small explicit extension
  table in `src/detect.rs` give the same answer for the families this server acts on, and the
  extension table never claims a format the server cannot handle. The trade is recorded honestly:
  a `.tar`/`.7z`/`.epub` is named by craft-sniff's signature but not by a full registry.
- **HEIF / JPEG XL / AVIF codecs.** Their manifests are vendored (the closure requires the paths)
  but their features stay off, so the formats are detected and reported as not decodable.
- **The patched krilla/vello/hayro render trees.** Only the PDF reader's patched syntax crate is
  needed.

## Refreshing

After re-mining the library, re-run the `scraplib copy` commands for the ids above, re-strip the
dev/test sections, re-apply the `vendor/pdf` manifest trim and the `vendor/mcp-server` dual-era
protocol delta above (the copy replaces `server.rs`, `lib.rs` and `tests.rs`), then re-run:

```console
$ cd tools/fmtmcp && cargo build --release --locked && cargo test -p craft-mcp-server && cd ../..
$ python tools/test_fmtmcp.py
$ python tools/test_fmtmcp_negative.py
$ python tools/test_fmtmcp_protocol.py
$ python tools/test_scaffold_mcp.py
```

`scraplib verify` checks the library payloads, not this copy; the copy's own evidence is the release
build and the end-to-end test.
