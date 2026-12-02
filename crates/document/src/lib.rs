//! `codedon-document` — the Rust side of the editor seam.
//!
//! # What this crate is (and is not)
//!
//! CodeMirror 6 owns the text model, layout, IME, bidi and highlighting in the webview
//! (architecture §4.1 E1). What crosses the process boundary is this crate's whole subject:
//!
//! | module | contents |
//! | --- | --- |
//! | [`position`] | [`Position`] (line + UTF-16 column), [`ByteOffset`], [`CharIndex`] |
//! | [`line_index`] | [`LineIndex`]: byte *and* UTF-16 line starts, `memchr` line scanning, O(log n) crossings |
//! | [`eol`] | [`Eol`], [`EolKind`], [`EolMap`]: the RLE mixed-line-ending run map |
//! | [`encoding`] | BOM/UTF-8/legacy detection (`encoding_rs` + `chardetng`), decode with lossy tracking, encode with an unmappable check and a re-decode verification |
//! | [`document`] | [`DocumentText`] + [`Meta`]: the decoded, normalized text with its index, EOL map and encoding decision |
//! | [`save`] | the `ok` / `conflict_external` / `conflict_base` / deleted decision, as a pure function |
//! | [`merge`] | three-way merge regions over `similar::merge`, with the wall-clock/coarse fallback |
//! | [`tier`] | T1/T2/T3 constants and classification |
//!
//! It depends on `codedon-model` only — no filesystem, no socket, no LSP, no webview — which is
//! what makes every rule in it testable without one (and is why it is a crate rather than free
//! functions in `codedon-core`; docs/research/step-7-editor-stack.md §3.1).
//!
//! # The four facts that decide the model
//!
//! 1. **CodeMirror's offsets are UTF-16 code units, and a line break always counts as one** (even a
//!    CRLF pair). So the crate stores the text with every terminator normalized to `\n` — that
//!    normalized string's UTF-16 length *is* the CM6 document length — and keeps the original
//!    terminators in an [`EolMap`] so a save re-emits the exact bytes (research E57).
//! 2. **`encoding_rs` replaces in both directions**: malformed bytes decode to U+FFFD and
//!    unmappable characters encode to `&#…;`. A buffer opened lossily is therefore read-only, and
//!    every save re-decodes and compares before it is accepted (research E58).
//! 3. **There is no UTF-16 encoder in `encoding_rs`**, so UTF-16 save is hand-written with
//!    `encode_utf16` plus the original BOM (research E59).
//! 4. **A surrogate split is refused, never clamped**: CM6 documents are UTF-16 sequences that can
//!    contain a lone surrogate, and Rust strings cannot. Every conversion either succeeds exactly
//!    or returns the offending offset (research §3.2).
//!
//! # Purity rules this crate is held to
//!
//! - No `std::fs`, no `std::net`, no clock: a [`FileStamp`](save::FileStamp) is a value the caller
//!   supplies. The engine route layer (not this crate) performs IO and owns the session registry.
//! - `unsafe_code = "forbid"` from `[workspace.lints]`, and no `todo!`/`unimplemented!` (also
//!   workspace lints).

#![forbid(missing_docs)]

pub mod document;
pub mod encoding;
pub mod eol;
pub mod error;
pub mod line_index;
pub mod merge;
pub mod position;
pub mod save;
pub mod tier;

pub use document::{DocumentText, Meta};
pub use encoding::{Bom, Detected, EncodingKind};
pub use eol::{Eol, EolKind, EolMap};
pub use error::DocumentError;
pub use line_index::LineIndex;
pub use merge::{
    LineRange, MERGE_BUDGET_MS, MERGE_MAX_LINES, MergeConfig, MergeOutcome, MergeRegionView,
    Resolution, merge3, merge3_with_config,
};
pub use position::{ByteOffset, CharIndex, Position};
pub use save::{Conflict, ConflictKind, FileStamp, SaveDecision, SaveRequest, SessionBase, decide};
pub use tier::{
    DegradeReason, MAX_DOCUMENT_BYTES, MAX_EOL_RUNS, T1_MAX_BYTES, T1_MAX_LINES, T2_MAX_BYTES,
    T3_WINDOW_BYTES, Tier, ensure_save_size, ensure_writable_size,
};
