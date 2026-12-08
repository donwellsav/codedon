//! Engine-mediated egress control and the append-only ledger.
//!
//! Offline mode is a **policy for this engine's own network verbs**: git fetch/pull/push and adapter
//! installs are refused before they start, and every decision is appended to
//! `<data>/egress-ledger.jsonl`. The mode is persisted in `<data>/egress-mode.json`.
//!
//! This is deliberately not an OS firewall: adapter/CLI child processes can still open sockets, and
//! every status read says so. It makes codedon deterministic about what *it* sends.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use codedon_api::{
    EgressEntryView, EgressLedgerQuery, EgressLedgerResponse, EgressMode, EgressStatusResponse,
};

/// What offline mode covers (shown on every status read).
pub const LIMITATIONS: &[&str] = &[
    "offline mode gates engine-mediated egress only (git fetch/pull/push, adapter installs)",
    "adapter and CLI child processes are not socket-intercepted by this mode",
    "inbound loopback routes are unaffected",
];

/// A refused egress attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressRefusal {
    /// A sentence safe to show.
    pub message: String,
}

#[derive(Debug)]
struct State {
    mode: EgressMode,
}

/// The egress service.
#[derive(Debug)]
pub struct EgressService {
    mode_path: PathBuf,
    ledger_path: PathBuf,
    state: Mutex<State>,
    seq: AtomicU64,
}

impl EgressService {
    /// Load the persisted mode (default online).
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        let mode_path = data_dir.join("egress-mode.json");
        let ledger_path = data_dir.join("egress-ledger.jsonl");
        let mode = std::fs::read(&mode_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<EgressMode>(&bytes).ok())
            .unwrap_or(EgressMode::Online);
        let seq = count_lines(&ledger_path);
        Self {
            mode_path,
            ledger_path,
            state: Mutex::new(State { mode }),
            seq: AtomicU64::new(seq),
        }
    }

    fn append(
        &self,
        operation: &str,
        target: Option<&str>,
        decision: &str,
        mode: EgressMode,
        reason: Option<&str>,
    ) -> EgressEntryView {
        let seq = self.seq.fetch_add(1, Ordering::SeqCst) + 1;
        let entry = EgressEntryView {
            seq,
            at: codedon_agents::clock::now().format(),
            operation: operation.to_string(),
            target: target.map(str::to_string),
            decision: decision.to_string(),
            mode,
            reason: reason.map(str::to_string),
        };
        if let Ok(line) = serde_json::to_string(&entry) {
            if let Some(parent) = self.ledger_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            use std::io::Write as _;
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.ledger_path)
            {
                let _ = writeln!(file, "{line}");
            }
        }
        entry
    }

    /// The current mode.
    #[must_use]
    pub fn mode(&self) -> EgressMode {
        self.state.lock().expect("egress state").mode
    }

    /// Check one engine-mediated egress operation, recording the decision.
    pub fn check(&self, operation: &str, target: Option<&str>) -> Result<(), EgressRefusal> {
        let mode = self.mode();
        if mode == EgressMode::Offline {
            let reason = "offline mode refused this engine-mediated network operation";
            self.append(operation, target, "refused", mode, Some(reason));
            return Err(EgressRefusal {
                message: format!("offline mode is on; `{operation}` was refused"),
            });
        }
        self.append(operation, target, "allowed", mode, None);
        Ok(())
    }

    /// Set the mode and record the change.
    pub fn set_offline(&self, offline: bool) -> EgressStatusResponse {
        let mode = if offline {
            EgressMode::Offline
        } else {
            EgressMode::Online
        };
        {
            let mut state = self.state.lock().expect("egress state");
            state.mode = mode;
        }
        if let Some(parent) = self.mode_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(bytes) = serde_json::to_vec(&mode) {
            let _ = std::fs::write(&self.mode_path, bytes);
        }
        self.append("mode.set", None, "allowed", mode, None);
        self.status(50)
    }

    fn read_entries(&self, limit: usize) -> (Vec<EgressEntryView>, u64) {
        let text = std::fs::read_to_string(&self.ledger_path).unwrap_or_default();
        let mut entries: Vec<EgressEntryView> = text
            .lines()
            .filter_map(|line| serde_json::from_str::<EgressEntryView>(line).ok())
            .collect();
        let retained = u64::try_from(entries.len()).unwrap_or(u64::MAX);
        if entries.len() > limit {
            entries = entries.split_off(entries.len() - limit);
        }
        (entries, retained)
    }

    /// The status card.
    #[must_use]
    pub fn status(&self, limit: usize) -> EgressStatusResponse {
        let (entries, _) = self.read_entries(limit);
        EgressStatusResponse {
            mode: self.mode(),
            entries,
            limitations: LIMITATIONS.iter().map(|line| (*line).to_string()).collect(),
        }
    }

    /// The ledger page.
    #[must_use]
    pub fn ledger(&self, query: &EgressLedgerQuery) -> EgressLedgerResponse {
        let limit = query.limit.unwrap_or(100).min(1000) as usize;
        let (entries, retained) = self.read_entries(limit);
        EgressLedgerResponse { entries, retained }
    }
}

fn count_lines(path: &Path) -> u64 {
    std::fs::read_to_string(path)
        .map(|text| u64::try_from(text.lines().count()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::EgressService;
    use codedon_api::EgressMode;

    #[test]
    fn offline_mode_refuses_and_records_and_persists() {
        let data = tempfile::tempdir().expect("data");
        let service = EgressService::new(data.path());
        assert_eq!(service.mode(), EgressMode::Online);
        assert!(service.check("git.fetch", Some("origin")).is_ok());
        service.set_offline(true);
        let error = service
            .check("git.push", Some("origin"))
            .expect_err("offline");
        assert!(error.message.contains("offline"));
        let status = service.status(20);
        assert_eq!(status.mode, EgressMode::Offline);
        assert!(
            status
                .entries
                .iter()
                .any(|entry| entry.decision == "refused")
        );
        let reloaded = EgressService::new(data.path());
        assert_eq!(reloaded.mode(), EgressMode::Offline);
    }
}
