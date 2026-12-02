//! The step-5 **security suite**, written first (research §11.7 / architecture §11.1 #12).
//!
//! Every case here is a refusal the product must make, exercised against a real temporary tree
//! through the real `WorkspaceFs`/`Core` code:
//!
//! - traversal / absolute / drive / UNC paths are unrepresentable at the model boundary;
//! - a symlink or **junction** leaf is refused for reads and mutations, and a link on an ancestor
//!   that resolves outside the root is a `path_escapes_root` refusal even though the lexical path
//!   is inside;
//! - VCS internals and codedon's own `.codedon/` are refused for every operation;
//! - credential-shaped filenames are flagged for the user and refused for the agent policy;
//! - binary, non-UTF-8 and oversize content are refused with their typed codes;
//! - Windows case variants of one folder are one registration (volume-sensitive root keys);
//! - a check-to-write race cannot write outside the root (the atomic write replaces, never follows,
//!   a swapped link);
//! - a >260-character Windows path works through the `\\?\` boundary.
//!
//! The suite deliberately uses `std::fs` to create hostile artefacts and the crate's public API to
//! prove the refusal — a fixture must not be produced by the code under test.

use std::path::{Path, PathBuf};

use codedon_core::Core;
use codedon_core::boundary::{FsCaps, WorkspaceFs};
use codedon_core::error::CoreError;
use codedon_core::ignore::IgnoreEngine;
use codedon_core::secret::{SecretPolicy, classify_path};
use codedon_model::{AbsolutePath, RootRelativePath};

fn workspace_relative(text: &str) -> RootRelativePath {
    RootRelativePath::parse(text).expect("relative path")
}

struct Tree {
    _root: tempfile::TempDir,
    root: AbsolutePath,
    native: PathBuf,
}

fn tree() -> Tree {
    let temp = tempfile::TempDir::new().expect("temp dir");
    let native = temp.path().to_path_buf();
    let root = AbsolutePath::parse_host(&native.to_string_lossy()).expect("root");
    std::fs::create_dir_all(native.join("src")).expect("src");
    std::fs::write(native.join("src/main.rs"), b"fn main() {}\n").expect("source");
    Tree {
        _root: temp,
        root,
        native,
    }
}

fn boundary(tree: &Tree) -> WorkspaceFs {
    WorkspaceFs::new(&tree.root, false, FsCaps::default()).expect("boundary")
}

#[test]
fn traversal_absolute_drive_and_unc_inputs_are_unrepresentable() {
    for input in [
        "../escape",
        "../../etc/passwd",
        "/etc/passwd",
        "C:/Windows/System32",
        r"C:\Windows",
        r"\\server\share\x",
        r"\\?\C:\x",
        "src/../../escape",
        "a\0b",
    ] {
        assert!(
            RootRelativePath::parse(input).is_err(),
            "{input:?} must not be representable as a workspace-relative path"
        );
    }
    // `~` is never expanded: it is a literal directory name inside the workspace (not the user's
    // home), so it cannot escape. The old parity suite's "tilde" case is this property.
    let tilde = RootRelativePath::parse("~/.ssh/id_rsa").expect("a literal name");
    assert_eq!(tilde.as_str(), "~/.ssh/id_rsa");
}

#[cfg(unix)]
fn link_escape(link: &Path, target: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn link_escape(link: &Path, target: &Path) -> bool {
    // A junction is creatable without administrator rights and is precisely the measured escape
    // (research §0 finding 4): `is_symlink()` is true, walkers do not descend, but a plain read
    // through it resolves outside the root.
    std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .is_ok_and(|output| output.status.success())
}

#[test]
fn a_link_that_escapes_the_root_is_refused_for_reads_and_writes() {
    let tree = tree();
    let outside = tempfile::TempDir::new().expect("outside");
    std::fs::write(outside.path().join("secret.txt"), b"outside secret").expect("outside file");
    let link = tree.native.join("escape");
    if !link_escape(&link, outside.path()) {
        // A host without link privileges cannot be tested; the code path is still covered by the
        // model resolver tests and the macOS/Linux CI job.
        eprintln!("skipping: cannot create a directory link on this host");
        return;
    }
    let fs = boundary(&tree);
    let error = fs
        .read(
            &workspace_relative("escape/secret.txt"),
            None,
            SecretPolicy::Warn,
        )
        .expect_err("read through an escaping link must be refused");
    assert_eq!(error.code(), "path_escapes_root", "{error}");
    let error = fs
        .write(
            &workspace_relative("escape/new.txt"),
            b"should not land outside",
            None,
            true,
            SecretPolicy::Warn,
        )
        .expect_err("write through an escaping link must be refused");
    assert_eq!(error.code(), "path_escapes_root", "{error}");
    assert!(
        !outside.path().join("new.txt").exists(),
        "the refused write must not create a file outside the root"
    );
    assert_eq!(
        std::fs::read_to_string(outside.path().join("secret.txt")).expect("secret"),
        "outside secret",
        "the refused write must not modify a file outside the root"
    );
}

#[cfg(windows)]
#[test]
fn a_junction_leaf_is_reported_but_never_followed() {
    // A leaf junction is a directory link; `stat` reports it as a symlink (the tree can show it),
    // but `list` and every mutation refuse to follow it.
    let tree = tree();
    let outside = tempfile::TempDir::new().expect("outside");
    let link = tree.native.join("leaf-link");
    if !link_escape(&link, outside.path()) {
        return;
    }
    let fs = boundary(&tree);
    let matcher = IgnoreEngine::new(&tree.root, false).expect("matcher");
    let entry = fs
        .metadata(&workspace_relative("leaf-link"))
        .expect("stat a link");
    assert_eq!(entry.kind, codedon_model::FileKind::Symlink);
    let error = fs
        .list(&workspace_relative("leaf-link"), None, &matcher)
        .expect_err("a link leaf is not a list target");
    assert_eq!(error.code(), "symlink_refused");
    let error = fs
        .write(
            &workspace_relative("leaf-link"),
            b"x",
            None,
            false,
            SecretPolicy::Warn,
        )
        .expect_err("a link leaf is not a mutation target");
    assert_eq!(error.code(), "symlink_refused");
}

#[cfg(unix)]
#[test]
fn a_symlink_leaf_is_refused_for_reads_and_writes() {
    let tree = tree();
    let outside = tempfile::TempDir::new().expect("outside");
    std::fs::write(outside.path().join("target.txt"), b"outside").expect("outside file");
    std::os::unix::fs::symlink(
        outside.path().join("target.txt"),
        tree.native.join("leaf.txt"),
    )
    .expect("symlink");
    let fs = boundary(&tree);
    let error = fs
        .read(&workspace_relative("leaf.txt"), None, SecretPolicy::Warn)
        .expect_err("leaf symlink read refused");
    assert_eq!(error.code(), "symlink_refused");
    let error = fs
        .write(
            &workspace_relative("leaf.txt"),
            b"overwrite",
            None,
            false,
            SecretPolicy::Warn,
        )
        .expect_err("leaf symlink write refused");
    assert_eq!(error.code(), "symlink_refused");
    assert_eq!(
        std::fs::read_to_string(outside.path().join("target.txt")).expect("target"),
        "outside"
    );
}

#[test]
fn vcs_internals_and_codedon_state_are_refused_everywhere() {
    let tree = tree();
    std::fs::create_dir_all(tree.native.join(".git")).expect(".git");
    std::fs::write(tree.native.join(".git/config"), b"[core]\n").expect("config");
    std::fs::create_dir_all(tree.native.join(".codedon")).expect(".codedon");
    std::fs::write(
        tree.native.join(".codedon/workspace.json"),
        b"{\"schema\":1}",
    )
    .expect("marker");
    let fs = boundary(&tree);
    let matcher = IgnoreEngine::new(&tree.root, false).expect("matcher");
    for path in [
        ".git/config",
        ".codedon/workspace.json",
        ".git/objects/pack",
        "src/../.git/config",
    ] {
        let Ok(relative) = RootRelativePath::parse(path) else {
            continue; // `src/../.git/config` is traversal: unrepresentable, which is stronger.
        };
        assert!(
            matches!(
                fs.read(&relative, None, SecretPolicy::Warn),
                Err(CoreError::VcsInternal { .. })
            ),
            "read {path}"
        );
        assert!(matches!(
            fs.metadata(&relative),
            Err(CoreError::VcsInternal { .. })
        ));
        assert!(matches!(
            fs.list(&relative, None, &matcher),
            Err(CoreError::VcsInternal { .. })
        ));
        assert!(matches!(
            fs.write(&relative, b"x", None, false, SecretPolicy::Warn),
            Err(CoreError::VcsInternal { .. })
        ));
    }
    // A listing of the root never shows the internals.
    let listing = fs
        .list(&RootRelativePath::root(), None, &matcher)
        .expect("list");
    assert!(
        !listing
            .entries
            .iter()
            .any(|entry| entry.path.as_str() == ".git" || entry.path.as_str() == ".codedon")
    );
}

#[test]
fn credential_filenames_are_flagged_for_users_and_refused_for_the_agent_policy() {
    let tree = tree();
    std::fs::write(tree.native.join(".env"), b"TOKEN=abc\n").expect("env");
    std::fs::write(
        tree.native.join("server.pem"),
        b"-----BEGIN RSA PRIVATE KEY-----\nAAAA\n-----END RSA PRIVATE KEY-----\n",
    )
    .expect("pem");
    let fs = boundary(&tree);
    assert!(classify_path(&workspace_relative(".env"), true).is_some());
    let user = fs
        .read(&workspace_relative(".env"), None, SecretPolicy::Warn)
        .expect("a user can read their own env file");
    assert!(
        user.entry.meta.sensitive,
        "the entry is flagged, not hidden"
    );
    let error = fs
        .read(&workspace_relative(".env"), None, SecretPolicy::Refuse)
        .expect_err("the agent gate refuses");
    assert_eq!(error.code(), "file_secret_refused");
    let error = fs
        .read(
            &workspace_relative("server.pem"),
            None,
            SecretPolicy::Refuse,
        )
        .expect_err("the agent gate refuses a private key");
    assert_eq!(error.code(), "file_secret_refused");
    // And the user can still save a credential file: never blocked by a heuristic.
    fs.write(
        &workspace_relative(".env"),
        b"TOKEN=rotated\n",
        None,
        false,
        SecretPolicy::Warn,
    )
    .expect("user save");
}

#[test]
fn binary_utf8_and_oversize_content_are_refused_with_typed_codes() {
    let tree = tree();
    std::fs::write(tree.native.join("blob.bin"), b"ab\0cd").expect("binary");
    std::fs::write(tree.native.join("bad.txt"), [0xC3_u8, 0x28]).expect("bad utf8");
    let fs = boundary(&tree);
    assert_eq!(
        fs.read(&workspace_relative("blob.bin"), None, SecretPolicy::Warn)
            .expect_err("binary")
            .code(),
        "file_binary"
    );
    assert_eq!(
        fs.read(&workspace_relative("bad.txt"), None, SecretPolicy::Warn)
            .expect_err("utf8")
            .code(),
        "file_encoding_unsupported"
    );
    let oversize = vec![b'x'; usize::try_from(FsCaps::default().write_bytes).expect("cap") + 1];
    assert_eq!(
        fs.write(
            &workspace_relative("big.txt"),
            &oversize,
            None,
            true,
            SecretPolicy::Warn
        )
        .expect_err("oversize")
        .code(),
        "file_too_large"
    );
    // A read over the cap returns a prefix and no digest, never a partial identity.
    std::fs::write(tree.native.join("long.txt"), "abcdefghij").expect("long");
    let read = fs
        .read(&workspace_relative("long.txt"), Some(4), SecretPolicy::Warn)
        .expect("truncated read");
    assert!(read.truncated);
    assert_eq!(read.content, "abcd");
    assert_eq!(read.entry.meta.digest, None);
}

#[cfg(windows)]
#[test]
fn a_case_variant_of_a_registered_folder_is_one_workspace() {
    use codedon_core::registry::{probe_volume, root_key};
    let tree = tree();
    // Only meaningful on a case-insensitive volume; the probe is the authority (never the OS name).
    let traits = probe_volume(&tree.root);
    if !traits.case_insensitive {
        eprintln!("skipping: this volume is case-sensitive");
        return;
    }
    let upper = AbsolutePath::parse(&tree.root.as_str().to_uppercase()).expect("upper variant");
    assert_eq!(root_key(&tree.root, traits), root_key(&upper, traits));

    let data = tempfile::TempDir::new().expect("data");
    let data_dir = AbsolutePath::parse_host(&data.path().to_string_lossy()).expect("data dir");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime");
    runtime.block_on(async {
        let mut config = codedon_core::CoreConfig::new(
            data_dir,
            codedon_model::Timestamp::parse("2026-12-02T12:00:00.000Z").expect("time"),
        );
        config.home = None;
        let core = Core::start(config).expect("core");
        core.create_workspace(&tree.root, Some("first"), true)
            .expect("register");
        let error = core
            .create_workspace(&upper, Some("second"), false)
            .expect_err("the case variant is the same registration");
        assert_eq!(error.code(), "workspace_exists", "{error}");
        core.shutdown();
    });
    runtime.shutdown_background();
}

#[cfg(target_os = "macos")]
#[test]
fn macos_volume_traits_are_probed_not_assumed() {
    use codedon_core::registry::probe_volume;
    let tree = tree();
    let traits = probe_volume(&tree.root);
    // Self-consistency: the probe's answer must match what the filesystem does.
    std::fs::write(tree.native.join("CaseProbe.txt"), b"x").expect("probe file");
    let actual = std::fs::metadata(tree.native.join("caseprobe.txt")).is_ok();
    assert_eq!(
        traits.case_insensitive, actual,
        "the APFS/HFS+ probe must describe the mounted volume"
    );
}

#[cfg(windows)]
#[test]
fn a_path_longer_than_max_path_works_through_the_boundary() {
    let tree = tree();
    let segment = "a".repeat(100);
    let relative_text = format!("{segment}/{segment}/{segment}/long.txt");
    let relative = workspace_relative(&relative_text);
    // The fixture directories are created through the same `\\?\` rendering the boundary uses, so
    // the test proves the engine can address the path on a host with long-path support *disabled*.
    let parent = tree
        .root
        .join(&workspace_relative(&format!(
            "{segment}/{segment}/{segment}"
        )))
        .expect("parent");
    std::fs::create_dir_all(codedon_core::fs_path::native(&parent)).expect("long dirs");
    assert!(relative_text.len() > 260);
    let fs = boundary(&tree);
    fs.write(
        &relative,
        b"long path content",
        None,
        true,
        SecretPolicy::Warn,
    )
    .expect("write a >260 character path");
    let read = fs
        .read(&relative, None, SecretPolicy::Warn)
        .expect("read back");
    assert_eq!(read.content, "long path content");
}

#[test]
fn the_check_to_write_race_cannot_escape_the_root() {
    // A link swapped in between the containment check and the write must never redirect it: the
    // atomic write creates its temp in the resolved parent and renames over the target, so a link
    // swapped in *after* the check is replaced, and a link that resolves outside the root is
    // refused before the write.
    let tree = tree();
    let outside = tempfile::TempDir::new().expect("outside");
    std::fs::write(outside.path().join("victim.txt"), b"sentinel").expect("sentinel");
    let slot = tree.native.join("slot");
    std::fs::create_dir_all(&slot).expect("slot");
    let outside_path = outside.path().to_path_buf();
    let slot_for_thread = slot.clone();
    let root = tree.root.clone();
    let handle = std::thread::spawn(move || {
        let fs = WorkspaceFs::new(&root, false, FsCaps::default()).expect("boundary");
        for index in 0..40 {
            let relative = workspace_relative("slot/victim.txt");
            let content = format!("write-{index}");
            let _ = fs.write(
                &relative,
                content.as_bytes(),
                None,
                false,
                SecretPolicy::Warn,
            );
        }
    });
    // Race the writer with link swaps: sometimes `slot` is a real directory, sometimes a junction
    // to the outside directory (which makes `slot/victim.txt` the outside file).
    for _ in 0..40 {
        let _ = std::fs::remove_dir_all(&slot);
        if link_escape(&slot, &outside_path) {
            std::thread::sleep(std::time::Duration::from_millis(1));
            let _ = std::fs::remove_dir(&slot);
        }
        let _ = std::fs::create_dir_all(&slot_for_thread);
    }
    handle.join().expect("writer thread");
    let _ = std::fs::remove_dir_all(&slot);
    assert_eq!(
        std::fs::read_to_string(outside.path().join("victim.txt")).expect("victim"),
        "sentinel",
        "a link race must never write through the boundary"
    );
}
