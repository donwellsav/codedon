//! Path algebra suite (scaffold step 2 gate).
//!
//! This is the integration-level proof required by §14 step 2: "unit tests for path algebra
//! including Windows drive/case/UNC cases and POSIX symlinks". It uses only the public API of
//! `codedon-model`, so it also proves the API is sufficient for `codedon-core` (step 5) to
//! build the confined filesystem boundary on.
//!
//! Sections: Windows drive/case, UNC, reserved names and trailing dot/space, `..` traversal
//! and escape, POSIX absolute/relative, symlink-aware containment (leaf and parent), and
//! file-URI round-trips.

use codedon_model::path::{PathResolver, confine_read, confine_write};
use codedon_model::{AbsolutePath, FileUri, PathError, PathStyle, RootRelativePath, WorkspaceRoot};

// ------------------------------------------------------------------------------------------
// Windows drive letters and case rules
// ------------------------------------------------------------------------------------------

#[test]
fn windows_drive_letters_are_normalised_to_uppercase() {
    for input in [
        r"c:\Users\Dev",
        r"C:\Users\Dev",
        "c:/Users/Dev",
        "C:/Users/Dev",
    ] {
        let path = AbsolutePath::parse(input).expect(input);
        assert_eq!(path.as_str(), "C:/Users/Dev", "{input}");
        assert_eq!(path.style(), PathStyle::Windows);
    }
}

#[test]
fn windows_path_comparison_is_ascii_case_insensitive_across_the_whole_path() {
    let upper = AbsolutePath::parse(r"C:\Users\DEV\Project").expect("path");
    let lower = AbsolutePath::parse("c:/users/dev/project").expect("path");
    assert_eq!(upper, lower);
    assert_eq!(upper.comparison_key(), lower.comparison_key());
    assert!(upper.is_same_path(&lower));
    assert_eq!(upper.strip_prefix(&lower), Some(RootRelativePath::root()));
    assert!(upper.contains(&lower));
    assert!(lower.contains(&upper));

    // ...but a differently cased name is still displayed as it was written.
    assert_eq!(upper.to_string(), r"C:\Users\DEV\Project");
}

#[test]
fn posix_comparison_stays_case_sensitive() {
    let upper = AbsolutePath::parse("/home/Dev").expect("path");
    let lower = AbsolutePath::parse("/home/dev").expect("path");
    assert_ne!(upper, lower);
    assert!(!upper.contains(&lower));
}

#[test]
fn drive_relative_paths_are_not_absolute() {
    for input in ["C:", "C:foo", r"C:foo\bar"] {
        assert!(
            AbsolutePath::parse(input).is_err(),
            "{input} must be refused"
        );
    }
}

#[test]
fn a_windows_root_has_no_parent_and_contains_every_path_on_the_volume() {
    let root = AbsolutePath::parse(r"C:\").expect("root");
    assert!(root.is_root());
    assert_eq!(root.parent(), None);
    assert_eq!(root.as_str(), "C:/");
    assert!(root.contains(&AbsolutePath::parse(r"C:\Windows\notepad.exe").expect("path")));
    assert!(!root.contains(&AbsolutePath::parse(r"D:\Windows").expect("path")));
}

// ------------------------------------------------------------------------------------------
// UNC paths
// ------------------------------------------------------------------------------------------

#[test]
fn unc_paths_parse_display_and_compare() {
    let path = AbsolutePath::parse(r"\\server\share\dir\file.txt").expect("unc");
    assert_eq!(path.as_str(), "//server/share/dir/file.txt");
    assert_eq!(path.to_string(), r"\\server\share\dir\file.txt");
    assert_eq!(
        path.segments(),
        vec!["dir", "file.txt"],
        "the server and share are part of the root, not segments"
    );
    assert_eq!(path.root().as_str(), "//server/share");

    // UNC share names compare case-insensitively on Windows.
    let differently_cased = AbsolutePath::parse(r"\\SERVER\Share\DIR\file.txt").expect("unc");
    assert_eq!(path, differently_cased);
}

#[test]
fn unc_requires_both_server_and_share() {
    for input in [r"\\server", r"\\server\", "//server", "//"] {
        assert!(
            matches!(AbsolutePath::parse(input), Err(PathError::UncIncomplete)),
            "{input} must be an incomplete UNC"
        );
    }
}

#[test]
fn unc_cannot_escape_above_the_share() {
    assert!(matches!(
        AbsolutePath::parse(r"\\server\share\..\other"),
        Err(PathError::EscapesRoot)
    ));
}

#[test]
fn unc_paths_round_trip_through_file_uris() {
    let path = AbsolutePath::parse(r"\\server\share\dir\file.txt").expect("unc");
    let uri = path.to_file_uri().to_uri_string();
    assert_eq!(uri, "file://server/share/dir/file.txt");
    assert_eq!(AbsolutePath::from_file_uri(&uri).expect("uri"), path);
}

// ------------------------------------------------------------------------------------------
// Windows reserved names and trailing dot/space
// ------------------------------------------------------------------------------------------

#[test]
fn windows_reserved_device_names_are_refused_with_or_without_extension() {
    for name in [
        "CON",
        "con",
        "NUL",
        "aux",
        "PRN",
        "COM1",
        "com9",
        "LPT1",
        "lpt9",
        "CON.txt",
        "con.tar.gz",
        "CONIN$",
        "CONOUT$",
    ] {
        let absolute = format!(r"C:\work\{name}");
        assert!(
            matches!(
                AbsolutePath::parse(&absolute),
                Err(PathError::ReservedName { .. })
            ),
            "{absolute} must be refused"
        );
        assert!(
            RootRelativePath::parse_with_style(name, PathStyle::Windows).is_err(),
            "{name} must be refused as a relative path"
        );
    }
    // Not reserved: names that merely start with a reserved stem, and COM0/COM10.
    for name in ["console.txt", "COM10", "com0", "lpt10", "null"] {
        assert!(
            AbsolutePath::parse(&format!(r"C:\work\{name}")).is_ok(),
            "{name} must be accepted"
        );
    }
}

#[test]
fn windows_trailing_dot_or_space_is_refused() {
    for name in ["name.", "name ", "dir\\child.", "dir\\child "] {
        let absolute = format!(r"C:\work\{name}");
        assert!(
            matches!(
                AbsolutePath::parse(&absolute),
                Err(PathError::TrailingDotOrSpace { .. })
            ),
            "{absolute} must be refused"
        );
    }
    assert!(AbsolutePath::parse(r"C:\work\name.txt").is_ok());
}

#[test]
fn windows_invalid_characters_are_refused() {
    for name in ["a<b", "a>b", "a:b", "a\"b", "a|b", "a?b", "a*b"] {
        assert!(
            AbsolutePath::parse(&format!(r"C:\work\{name}")).is_err(),
            "{name} must be refused"
        );
    }
}

#[test]
fn posix_reserved_names_are_ordinary_file_names() {
    for name in ["CON", "con.txt", "name.", "name ", "a:b"] {
        let path = format!("/work/{name}");
        let parsed = AbsolutePath::parse(&path);
        assert!(parsed.is_ok(), "{path} must be accepted");
        assert!(
            RootRelativePath::parse_with_style(name, PathStyle::Posix).is_ok(),
            "{name} must be accepted as a POSIX relative path"
        );
    }
}

// ------------------------------------------------------------------------------------------
// `..` traversal and escape
// ------------------------------------------------------------------------------------------

#[test]
fn dot_and_dot_dot_are_normalised_inside_absolute_paths() {
    assert_eq!(
        AbsolutePath::parse("/a/./b/../c").expect("path").as_str(),
        "/a/c"
    );
    assert_eq!(
        AbsolutePath::parse(r"C:\a\b\..\c").expect("path").as_str(),
        "C:/a/c"
    );
}

#[test]
fn dot_dot_that_climbs_above_the_root_is_an_escape() {
    for input in [
        "/../etc/passwd",
        "/a/../../etc",
        r"C:\..\Windows",
        r"C:\a\..\..\b",
    ] {
        assert!(
            matches!(AbsolutePath::parse(input), Err(PathError::EscapesRoot)),
            "{input} must be an escape"
        );
    }
}

#[test]
fn relative_paths_never_contain_dot_dot_even_when_it_stays_inside() {
    for input in ["..", "a/../b", "a/..", "../a", "a/b/../../c"] {
        assert!(
            matches!(
                RootRelativePath::parse_with_style(input, PathStyle::Posix),
                Err(PathError::Traversal)
            ),
            "{input} must be refused"
        );
    }
}

#[test]
fn relative_paths_cannot_be_absolute_or_use_a_drive() {
    for input in ["/etc/passwd", "/", "//server/share", r"\server\share"] {
        assert!(
            RootRelativePath::parse_with_style(input, PathStyle::Windows).is_err(),
            "{input} must be refused as a relative path"
        );
    }
    assert!(RootRelativePath::parse_with_style("C:/x", PathStyle::Windows).is_err());
}

// ------------------------------------------------------------------------------------------
// Root-relative vs absolute
// ------------------------------------------------------------------------------------------

#[test]
fn root_relative_paths_resolve_against_a_root_and_round_trip() {
    let root = AbsolutePath::parse(r"C:\work\project").expect("root");
    let relative = RootRelativePath::parse_with_style(r"src\lib\mod.rs", PathStyle::Windows)
        .expect("relative");
    assert_eq!(relative.as_str(), "src/lib/mod.rs");

    let absolute = relative.to_absolute(&root).expect("absolute");
    assert_eq!(absolute.as_str(), "C:/work/project/src/lib/mod.rs");
    assert_eq!(absolute.strip_prefix(&root), Some(relative.clone()));
    assert!(root.contains(&absolute));
    assert!(WorkspaceRoot::new(root.clone()).path().contains(&absolute));
}

#[test]
fn joining_a_relative_path_revalidates_it_under_the_target_dialect() {
    // A POSIX-legal name that Windows reserves must not be joined to a Windows root.
    let reserved_on_posix =
        RootRelativePath::parse_with_style("CON", PathStyle::Posix).expect("legal on POSIX");
    let windows_root = AbsolutePath::parse(r"C:\work").expect("root");
    assert!(matches!(
        windows_root.join(&reserved_on_posix),
        Err(PathError::ReservedName { .. })
    ));
    let posix_root = AbsolutePath::parse("/work").expect("root");
    assert!(posix_root.join(&reserved_on_posix).is_ok());
}

#[test]
fn the_root_relative_path_is_the_empty_string() {
    let root = RootRelativePath::root();
    assert!(root.is_root());
    assert_eq!(root.as_str(), "");
    assert_eq!(root.to_string(), ".");
    let absolute = AbsolutePath::parse("/srv/project").expect("root");
    assert_eq!(
        root.to_absolute(&absolute).expect("absolute").as_str(),
        "/srv/project"
    );
}

// ------------------------------------------------------------------------------------------
// Symlink-aware containment (POSIX leaf and parent)
// ------------------------------------------------------------------------------------------

/// A fake filesystem: an exact-path symlink map, implementing the model's resolver trait.
struct FakeResolver {
    links: Vec<(&'static str, &'static str)>,
}

impl FakeResolver {
    fn with(links: &[(&'static str, &'static str)]) -> Self {
        Self {
            links: links.to_vec(),
        }
    }
}

impl PathResolver for FakeResolver {
    fn resolve(&self, path: &AbsolutePath) -> Result<AbsolutePath, PathError> {
        let find = |candidate: &AbsolutePath| {
            self.links
                .iter()
                .find(|(from, _)| *from == candidate.as_str())
                .map(|(_, to)| AbsolutePath::parse(to).expect("link target"))
        };
        let mut current = path.clone();
        loop {
            if let Some(target) = find(&current) {
                // A symlink at the leaf resolves to its target.
                return Ok(target);
            }
            let Some(parent) = current.parent() else {
                return Ok(path.clone());
            };
            if let Some(target) = find(&parent) {
                let remainder = path.strip_prefix(&parent).expect("parent is a prefix");
                return target.join(&remainder);
            }
            current = parent;
        }
    }

    fn is_symlink(&self, path: &AbsolutePath) -> Result<bool, PathError> {
        Ok(self.links.iter().any(|(from, _)| *from == path.as_str()))
    }
}

fn root() -> AbsolutePath {
    AbsolutePath::parse("/srv/project").expect("root")
}

fn path(text: &str) -> AbsolutePath {
    AbsolutePath::parse(text).expect("path")
}

#[test]
fn symlink_leaf_inside_the_root_is_followed_and_outside_is_refused() {
    let resolver = FakeResolver::with(&[
        ("/srv/project/link-inside", "/srv/project/real/dir"),
        ("/srv/project/link-outside", "/etc"),
    ]);

    let inside = confine_read(&resolver, &root(), &path("/srv/project/link-inside/a.txt"))
        .expect("inside link");
    assert_eq!(inside.as_str(), "/srv/project/real/dir/a.txt");

    let escaped = confine_read(
        &resolver,
        &root(),
        &path("/srv/project/link-outside/passwd"),
    );
    assert!(matches!(escaped, Err(PathError::EscapesRootAt { .. })));
}

#[test]
fn symlinked_parent_that_escapes_is_refused_for_writes() {
    let resolver = FakeResolver::with(&[("/srv/project/escape", "/etc")]);
    assert!(matches!(
        confine_write(&resolver, &root(), &path("/srv/project/escape/new.conf")),
        Err(PathError::EscapesRootAt { .. })
    ));
}

#[test]
fn a_leaf_symlink_is_refused_as_a_mutation_target_even_inside_the_root() {
    let resolver = FakeResolver::with(&[("/srv/project/link", "/srv/project/real.txt")]);
    assert!(matches!(
        confine_write(&resolver, &root(), &path("/srv/project/link")),
        Err(PathError::SymlinkRefused { .. })
    ));
}

#[test]
fn a_new_file_under_a_symlinked_directory_inside_the_root_is_writable() {
    let resolver = FakeResolver::with(&[("/srv/project/build", "/srv/project/out/build")]);
    let target =
        confine_write(&resolver, &root(), &path("/srv/project/build/new.o")).expect("inside link");
    assert_eq!(target.as_str(), "/srv/project/out/build/new.o");
}

#[test]
fn lexical_containment_is_not_fooled_by_sibling_prefixes() {
    let resolver = FakeResolver::with(&[]);
    assert!(matches!(
        confine_read(&resolver, &root(), &path("/srv/project-backup/x")),
        Err(PathError::EscapesRootAt { .. })
    ));
    // Nor by a style mismatch: a Windows path can never be inside a POSIX root.
    assert!(matches!(
        confine_read(&resolver, &root(), &path(r"C:\srv\project\x")),
        Err(PathError::EscapesRootAt { .. })
    ));
}

#[test]
fn a_symlinked_root_is_resolved_before_containment() {
    let resolver = FakeResolver::with(&[("/srv/link-root", "/srv/project")]);
    let linked_root = path("/srv/link-root");
    let target =
        confine_read(&resolver, &linked_root, &path("/srv/link-root/src/main.rs")).expect("inside");
    assert_eq!(target.as_str(), "/srv/project/src/main.rs");
}

// ------------------------------------------------------------------------------------------
// File URIs
// ------------------------------------------------------------------------------------------

#[test]
fn file_uris_round_trip_all_three_shapes() {
    for canonical in [
        r"C:\Users\Dev\my project\café.txt",
        r"\\server\share\dir\file.txt",
        "/home/dev/my project/café.txt",
    ] {
        let absolute = AbsolutePath::parse(canonical).expect(canonical);
        let uri = absolute.to_file_uri();
        let text = uri.to_uri_string();
        let parsed = FileUri::parse(&text).expect("uri");
        assert_eq!(parsed.path(), &absolute, "{text}");
        assert_eq!(
            AbsolutePath::from_file_uri(&text).expect("uri"),
            absolute,
            "{text}"
        );
    }
}

#[test]
fn file_uri_percent_encoding_refuses_separator_smuggling() {
    for uri in ["file:///home/dev/a%2Fb", "file:///home/dev/a%5Cb"] {
        assert!(FileUri::parse(uri).is_err(), "{uri} must be refused");
    }
    // Percent-decoded `.` / `..` are path segments, and are normalised like any other.
    assert_eq!(
        FileUri::parse("file:///home/dev/%2e%2e/etc/passwd")
            .expect("uri")
            .path()
            .as_str(),
        "/home/etc/passwd"
    );
    assert_eq!(
        FileUri::parse("file:///home/dev/a/../b")
            .expect("uri")
            .path()
            .as_str(),
        "/home/dev/b"
    );
}

#[test]
fn non_file_schemes_are_refused() {
    for uri in [
        "https://example.com/file",
        "smb://server/share",
        "file:relative",
        "not-a-uri",
    ] {
        assert!(FileUri::parse(uri).is_err(), "{uri} must be refused");
    }
}

// ------------------------------------------------------------------------------------------
// Misc wire-shape guarantees the core/API steps rely on
// ------------------------------------------------------------------------------------------

#[test]
fn paths_serialise_as_canonical_strings_and_fail_closed_on_parse() {
    let absolute = AbsolutePath::parse(r"C:\Users\Dev").expect("path");
    assert_eq!(
        serde_json::to_string(&absolute).expect("json"),
        "\"C:/Users/Dev\""
    );
    assert!(serde_json::from_str::<AbsolutePath>("\"relative\"").is_err());

    let relative = RootRelativePath::parse("src/main.rs").expect("path");
    assert_eq!(
        serde_json::to_string(&relative).expect("json"),
        "\"src/main.rs\""
    );
    assert!(serde_json::from_str::<RootRelativePath>("\"../escape\"").is_err());
}

#[test]
fn nul_bytes_are_refused_everywhere() {
    assert!(AbsolutePath::parse("/a\u{0}b").is_err());
    assert!(RootRelativePath::parse("a\u{0}b").is_err());
    assert!(FileUri::parse("file:///a%00b").is_err());
}
