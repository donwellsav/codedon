# Scrap provenance: craft-pdf — Shared PDF reading, rendering and optional writing for Craft apps

Copied from storytold/craft-libs @ 2c81ed850319ef3504ce56d82379b346522af18e
Original paths: crates/pdf
License: MIT OR Apache-2.0

Shared PDF reading, rendering and optional writing for Craft apps

Upstream pins patched krilla/hayro from the workspace `vendor/` tree; a standalone build needs those copies and the `[patch.crates-io]` section. The parser/interpreter side is independently optional from the writer. Needs 12 sibling crate(s): craft-dds, craft-heif, craft-image-codecs, craft-jpeg, craft-jxl, craft-media, craft-metadata, craft-stream-codecs, craft-svg, craft-tiff, craft-video, craft-xml. Use `scraplib vend` to materialise a standalone workspace.
