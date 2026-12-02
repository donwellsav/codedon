//! Path algebra.
//!
//! # The model
//!
//! Two path types, because the API has exactly two kinds of path and conflating them is how
//! traversal bugs get written:
//!
//! - [`AbsolutePath`] — a path that identifies a location on this machine. Stored in a
//!   canonical, forward-slash form (`C:/Users/dev/project`, `//server/share/x`, `/home/dev`)
//!   and displayed in native form (`C:\Users\dev\project`, `\\server\share\x`, `/home/dev`).
//! - [`RootRelativePath`] — a path relative to a workspace root; never absolute, never
//!   contains `..`. This is the only path shape a files request may carry, which is what
//!   makes "stay inside the root" a property of the type rather than a check handlers must
//!   remember.
//!
//! [`FileUri`] is the third wire form (for links and drag-and-drop) and round-trips through
//! [`AbsolutePath`].
//!
//! # Rules (each one has a test in `crates/model/tests/path_algebra.rs`)
//!
//! | rule | behaviour |
//! | --- | --- |
//! | absolute syntax | POSIX: leading `/`. Windows: drive `X:/` or UNC `//server/share`. Everything else is [`PathError::NotAbsolute`]. |
//! | drive case | drive letters are normalised to uppercase; Windows paths compare ASCII-case-insensitively (whole path, including the UNC share). |
//! | `.` / `..` | `.` is dropped, `..` is resolved. A `..` that would climb above the root is [`PathError::EscapesRoot`]; a `..` anywhere in a *relative* path is refused ([`PathError::Traversal`]) even when it would stay inside. |
//! | Windows reserved names | `CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9` (and the `CONIN$`/`CONOUT$` aliases) are refused as any component, with or without an extension. |
//! | trailing dot/space | refused on Windows components (`CON.`, `name `) because Win32 silently strips them, which would make two different requests name one file. |
//! | Windows invalid characters | `< > : " | ? *` and control characters are refused in components. |
//! | NUL | refused everywhere. |
//! | symlink-aware containment | [`confine_read`] / [`confine_write`] take a [`PathResolver`]; the crate itself never touches the filesystem (§3.2 rule 5). A resolved target outside the resolved root is [`PathError::EscapesRoot`]; a symlink at a mutation leaf is [`PathError::SymlinkRefused`]. |
//! | file URI | `file:///C:/x`, `file://server/share/x`, `file:///home/x`; percent-decoding is per segment, and an encoded separator (`%2F`, `%5C`) is refused. |
//!
//! # Why the canonical form is forward-slash
//!
//! The wire is shared by Windows and macOS and by generated TypeScript bindings. One canonical
//! spelling per path means a golden file, a log line and a database row look the same on both
//! platforms; the native spelling (backslashes) exists only at the UI edge, via `Display`.
//!
//! # Deliberate non-goals
//!
//! Case-insensitive comparison is ASCII-only (Windows filenames are UTF-16 case-insensitive,
//! but only ASCII folding is deterministic across locales; a case-differing Unicode name is a
//! different path here, and the engine's filesystem call is the arbiter). Verbatim `\\?\`
//! prefixes are normalised away; volume-GUID paths (`\\?\Volume{…}\`) are refused rather than
//! half-supported.

mod absolute;
mod error;
mod relative;
mod resolver;
mod rules;
mod style;
mod uri;

pub use absolute::AbsolutePath;
pub use error::PathError;
pub use relative::RootRelativePath;
pub use resolver::{PathResolver, confine_read, confine_write};
pub use rules::MAX_PATH_TEXT;
pub use style::{PathStyle, host_style};
pub use uri::FileUri;
