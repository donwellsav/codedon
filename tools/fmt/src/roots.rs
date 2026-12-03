//! Declared filesystem roots. Every path a tool reads must resolve inside one `--read-root`;
//! every path it writes must resolve inside one `--write-root`. Resolution is lexical first, then
//! `canonicalize`, so `..`, absolute spellings and symlinks cannot leave a root.

use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Roots {
    pub read: Vec<PathBuf>,
    pub write: Vec<PathBuf>,
}

/// Path `child` is `root` or below it. Canonical paths are compared case-insensitively on
/// Windows, where the filesystem is.
pub fn is_under(child: &Path, root: &Path) -> bool {
    if child == root {
        return true;
    }
    #[cfg(windows)]
    {
        // Roots are canonicalized at startup (hence `\\?\C:\...`), while a tool's absolute path
        // arrives in ordinary spelling (`C:\...`). Compare without the verbatim prefix so both
        // spellings of the same location match.
        fn plain(s: &str) -> String {
            let lower = s.to_lowercase();
            lower
                .strip_prefix("\\\\?\\")
                .map(str::to_string)
                .unwrap_or(lower)
        }
        let c = plain(&child.to_string_lossy());
        let r = plain(&root.to_string_lossy());
        let r = r.trim_end_matches(['\\', '/']);
        c == r || c.starts_with(&format!("{r}\\")) || c.starts_with(&format!("{r}/"))
    }
    #[cfg(not(windows))]
    {
        child.starts_with(root)
    }
}

/// Join a relative path onto `root` while refusing to climb out of it.
fn join_checked(root: &Path, given: &Path) -> Result<PathBuf, String> {
    let mut out = root.to_path_buf();
    let mut depth = 0usize;
    for component in given.components() {
        match component {
            Component::Normal(part) => {
                out.push(part);
                depth += 1;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if depth == 0 {
                    return Err("path climbs out of its root (`..`)".into());
                }
                out.pop();
                depth -= 1;
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err("absolute path is not allowed here".into());
            }
        }
    }
    Ok(out)
}

/// Resolve `.` and `..` in an absolute path without touching the filesystem.
fn lexical_absolute(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(part) => out.push(part),
        }
    }
    Some(out)
}

fn file_name_of(path: &Path) -> Result<&std::ffi::OsStr, String> {
    match path.file_name() {
        Some(name) if !name.is_empty() => Ok(name),
        _ => Err("path has no file name".into()),
    }
}

impl Roots {
    /// Resolve a tool `path` argument to an existing file inside a read root.
    pub fn resolve_read(&self, given: &str) -> Result<PathBuf, String> {
        if given.is_empty() {
            return Err("`path` must not be empty".into());
        }
        let given_path = Path::new(given);
        let lexical = if given_path.is_absolute() {
            let lexical = lexical_absolute(given_path).ok_or("not an absolute path")?;
            if !self.read.iter().any(|root| is_under(&lexical, root)) {
                return Err(format!("`{given}` is outside every --read-root"));
            }
            lexical
        } else {
            let mut found = None;
            for root in &self.read {
                let candidate = join_checked(root, given_path)?;
                if candidate.exists() {
                    found = Some(candidate);
                    break;
                }
            }
            found.ok_or_else(|| format!("`{given}` was not found under any --read-root"))?
        };
        let canonical = std::fs::canonicalize(&lexical).map_err(|e| format!("`{given}`: {e}"))?;
        if !self.read.iter().any(|root| is_under(&canonical, root)) {
            return Err(format!("`{given}` resolves outside every --read-root"));
        }
        let meta = std::fs::metadata(&canonical).map_err(|e| format!("`{given}`: {e}"))?;
        if !meta.is_file() {
            return Err(format!("`{given}` is not a regular file"));
        }
        Ok(canonical)
    }

    /// Resolve a tool `out` argument to a path inside a write root, creating its parent
    /// directories there. The final parent is canonicalized after creation so a symlink cannot
    /// redirect the write outside the root.
    pub fn resolve_write(&self, given: &str) -> Result<PathBuf, String> {
        if given.is_empty() {
            return Err("`out` must not be empty".into());
        }
        if self.write.is_empty() {
            return Err("no --write-root is declared, so this server cannot write files".into());
        }
        let given_path = Path::new(given);
        let candidate = if given_path.is_absolute() {
            let lexical = lexical_absolute(given_path).ok_or("not an absolute path")?;
            if !self.write.iter().any(|root| is_under(&lexical, root)) {
                return Err(format!("`{given}` is outside every --write-root"));
            }
            lexical
        } else {
            join_checked(&self.write[0], given_path)?
        };
        let name = file_name_of(&candidate)?.to_owned();
        let parent = candidate.parent().ok_or("`out` has no parent directory")?;
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create `{}`: {e}", parent.display()))?;
        let parent = std::fs::canonicalize(parent)
            .map_err(|e| format!("cannot resolve `{}`: {e}", parent.display()))?;
        if !self.write.iter().any(|root| is_under(&parent, root)) {
            return Err(format!("`{given}` resolves outside every --write-root"));
        }
        let out = parent.join(name);
        if out.exists() && out.is_dir() {
            return Err(format!("`{given}` is a directory"));
        }
        Ok(out)
    }
}

/// Read a file inside a root, refusing anything but a regular file no larger than `max`.
pub fn read_file(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("cannot stat `{}`: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("`{}` is not a regular file", path.display()));
    }
    if meta.len() > max {
        return Err(format!(
            "`{}` is {} bytes; this server reads at most {} bytes",
            path.display(),
            meta.len(),
            max
        ));
    }
    std::fs::read(path).map_err(|e| format!("cannot read `{}`: {e}", path.display()))
}

/// Read at most `max` leading bytes of a file inside a root (enough for every signature probe).
pub fn read_head(path: &Path, max: usize) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("cannot open `{}`: {e}", path.display()))?;
    let mut buffer = vec![0u8; max];
    let mut used = 0usize;
    loop {
        match file.read(&mut buffer[used..]) {
            Ok(0) => break,
            Ok(n) => {
                used += n;
                if used == buffer.len() {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("cannot read `{}`: {e}", path.display())),
        }
    }
    buffer.truncate(used);
    Ok(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_refuses_escape() {
        let root = Path::new("/tmp/root");
        assert!(join_checked(root, Path::new("a/b")).is_ok());
        assert!(join_checked(root, Path::new("../a")).is_err());
        assert!(join_checked(root, Path::new("a/../../b")).is_err());
        assert!(join_checked(root, Path::new("/etc/passwd")).is_err());
    }
}
