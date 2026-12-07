//! Durable attention storage (schema revision 37).
//!
//! The engine owns the list; this store only persists dismissals. It is deliberately a small JSON
//! file beside the SQLite database: losing it degrades to "show everything", never to a false claim
//! that an item was handled. Agent approvals are not dismissible and never enter this file.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use codedon_model::AbsolutePath;

/// The persisted dismissal set.
#[derive(Debug)]
pub struct AttentionStore {
    path: PathBuf,
    dismissed: Mutex<BTreeSet<String>>,
}

impl AttentionStore {
    /// Load dismissals from `<data>/attention-dismissed.json` (missing/unreadable -> empty).
    #[must_use]
    pub fn load(data_dir: &AbsolutePath) -> Self {
        let path = PathBuf::from(data_dir.as_str()).join("attention-dismissed.json");
        let dismissed = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Vec<String>>(&bytes).ok())
            .map(|ids| ids.into_iter().collect())
            .unwrap_or_default();
        Self {
            path,
            dismissed: Mutex::new(dismissed),
        }
    }

    /// True when `id` was dismissed in this or an earlier run.
    #[must_use]
    pub fn is_dismissed(&self, id: &str) -> bool {
        self.dismissed
            .lock()
            .map(|set| set.contains(id))
            .unwrap_or(false)
    }

    /// Persist one dismissal. Returns false only when the local file could not be written.
    pub fn dismiss(&self, id: &str) -> bool {
        let snapshot = {
            let Ok(mut set) = self.dismissed.lock() else {
                return false;
            };
            set.insert(id.to_string());
            set.iter().cloned().collect::<Vec<_>>()
        };
        write_json(&self.path, &snapshot).is_ok()
    }
}

fn write_json(path: &Path, ids: &[String]) -> std::io::Result<()> {
    let body = serde_json::to_vec(ids)?;
    let temp = path.with_extension("json.tmp");
    {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(&body)?;
        file.sync_all()?;
    }
    // Windows cannot rename over an existing file; a same-directory replace is the durable shape.
    let _ = std::fs::remove_file(path);
    std::fs::rename(temp, path)
}


#[cfg(test)]
mod tests {
    use super::AttentionStore;
    use codedon_model::AbsolutePath;

    #[test]
    fn dismissals_survive_a_reload() {
        let directory = tempfile::TempDir::new().expect("temp");
        let data = AbsolutePath::parse_host(&directory.path().to_string_lossy()).expect("path");
        let store = AttentionStore::load(&data);
        assert!(!store.is_dismissed("job:job-1"));
        assert!(store.dismiss("job:job-1"));
        let reopened = AttentionStore::load(&data);
        assert!(reopened.is_dismissed("job:job-1"));
        assert!(!reopened.is_dismissed("job:job-2"));
    }
}
