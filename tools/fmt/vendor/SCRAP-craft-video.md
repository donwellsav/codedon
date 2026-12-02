# Scrap provenance: craft-video — Clean-room pure-Rust video codecs, one feature per codec

Copied from storytold/craft-libs @ 2c81ed850319ef3504ce56d82379b346522af18e
Original paths: crates/video
License: MIT OR Apache-2.0

Clean-room pure-Rust video codecs, one feature per codec: DNxHD/DNxHR, VP8, ProRes, H.264, HEVC, VP9, AV1, MPEG-4 Part 2, Sierra VMD.

Pure-Rust H.264/HEVC/VP9/AV1/ProRes/DNx decoders plus an MPEG-4 Part 2 encoder. The largest crate in the workspace (121k Rust lines, 717 tests); build-check is skipped here because it pulls codec/system dependencies. Needs 2 sibling crate(s): craft-jpeg, craft-media. Use `scraplib vend` to materialise a standalone workspace.
