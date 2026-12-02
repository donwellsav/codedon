//! The third verification fact: re-checking the world.
//!
//! A receipt can be perfectly sealed and internally consistent and still describe a tree that no
//! longer exists. `derive` answers "is the stored argument consistent with its own evidence?";
//! a **re-check** answers "does the workspace artefact, the pinned suite, the commit and the
//! signature still match what the receipt recorded?" (research §9.3).
//!
//! This module is pure: the engine reads the workspace, the suite and git and hands the observed
//! facts in as an [`Observation`]. Nothing here is an input to [`crate::verdict::derive`].

use serde::{Deserialize, Serialize};

use crate::model::{CommitState, Drift, Material, Receipt, Recheck, RecheckSignature};
use crate::reason::ReasonCode;

/// What a re-check observed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    /// When the observations were taken.
    pub checked_at: codedon_model::time::Timestamp,
    /// Whether the workspace root could be read at all.
    pub root_available: bool,
    /// The observed artefact manifest digest.
    pub artifact_sha256: Option<String>,
    /// The observed workspace manifest (bounded), used for the drift list.
    pub materials: Vec<Material>,
    /// The observed pinned-suite digest.
    pub suite_sha256: Option<String>,
    /// The commit's state, as observed through the argv-only git reader.
    pub commit_state: CommitState,
    /// The signature's state, re-verified against the embedded public key.
    pub signature: RecheckSignature,
}

/// Compute the recorded drift between the receipt's material list and the observed one.
#[must_use]
pub fn drift_between(recorded: &[Material], observed: &[Material]) -> Drift {
    let recorded_map: std::collections::BTreeMap<&str, &str> = recorded
        .iter()
        .map(|material| (material.path.as_str(), material.sha256.as_str()))
        .collect();
    let observed_map: std::collections::BTreeMap<&str, &str> = observed
        .iter()
        .map(|material| (material.path.as_str(), material.sha256.as_str()))
        .collect();
    let mut drift = Drift::default();
    for (path, digest) in &recorded_map {
        match observed_map.get(path) {
            None => drift.removed.push((*path).to_string()),
            Some(observed) if observed != digest => drift.changed.push((*path).to_string()),
            Some(_) => {}
        }
    }
    for path in observed_map.keys() {
        if !recorded_map.contains_key(path) {
            drift.added.push((*path).to_string());
        }
    }
    drift.changed.sort();
    drift.added.sort();
    drift.removed.sort();
    drift
}

/// Build the [`Recheck`] block from the receipt and one observation.
#[must_use]
pub fn evaluate(receipt: &Receipt, observation: &Observation) -> Recheck {
    let artifact_match = if observation.root_available {
        observation
            .artifact_sha256
            .as_deref()
            .map(|observed| observed == receipt.subject.artifact_sha256)
    } else {
        None
    };
    let recorded_suite = receipt
        .baseline
        .as_ref()
        .and_then(|baseline| baseline.suite_sha256.as_deref());
    let suite_match = if observation.root_available {
        match (recorded_suite, observation.suite_sha256.as_deref()) {
            (Some(recorded), Some(observed)) => Some(recorded == observed),
            // A receipt that pinned no suite has nothing to compare; "match" would be a claim.
            _ => None,
        }
    } else {
        None
    };
    let drift = if observation.root_available {
        drift_between(&receipt.subject.materials, &observation.materials)
    } else {
        Drift::default()
    };
    Recheck {
        checked_at: observation.checked_at,
        root_available: observation.root_available,
        artifact_sha256: observation.artifact_sha256.clone(),
        artifact_match,
        suite_sha256: observation.suite_sha256.clone(),
        suite_match,
        commit_state: observation.commit_state,
        signature: observation.signature.clone(),
        drift,
    }
}

/// The UI's acceptance gate: the word `verified` (and "accepted") requires the derived state
/// `verified` **and** a current re-check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Acceptance {
    /// The derived state (the factual verdict, whether or not it is accepted).
    pub state: codedon_model::ReceiptVerdict,
    /// True when the seal matches and the re-check is current.
    pub accepted: bool,
    /// True when the stored verdict is the derivation (the second fact).
    pub seal_matches: bool,
    /// True when a re-check exists.
    pub rechecked: bool,
    /// True when the existing re-check is current.
    pub recheck_current: bool,
    /// Why accepted is false (closed codes only).
    pub blocked_by: Vec<ReasonCode>,
    /// One sentence for the UI.
    pub detail: String,
}

/// Evaluate the acceptance gate for a receipt (the seal and the re-check are the caller's facts).
#[must_use]
pub fn acceptance(receipt: &Receipt, seal_matches: bool) -> Acceptance {
    let derived = crate::verdict::derive(receipt);
    let rechecked = receipt.recheck.is_some();
    let recheck_current = receipt.recheck.as_ref().is_some_and(Recheck::is_current);
    let mut blocked_by = Vec::new();
    if !seal_matches {
        blocked_by.push(ReasonCode::VerdictMismatch);
    }
    if let Some(recheck) = &receipt.recheck {
        blocked_by.extend(recheck.reasons());
    } else {
        blocked_by.push(ReasonCode::VerifierUnavailable);
    }
    let accepted = derived.state == codedon_model::ReceiptVerdict::Verified
        && seal_matches
        && rechecked
        && recheck_current;
    let detail = if accepted {
        "the seal matches the derivation and the re-check is current".to_string()
    } else {
        match receipt.recheck.as_ref() {
            None => {
                "the workspace has not been re-checked since this receipt was sealed; it is not \
                 shown as verified until a current re-check exists"
                    .to_string()
            }
            Some(recheck) if !recheck.root_available => {
                "the workspace could not be re-read; the re-check is unavailable, not a pass"
                    .to_string()
            }
            Some(recheck) => format!(
                "the workspace has changed since this receipt was sealed ({} drifted paths); this \
                 verdict describes the older tree",
                recheck.drift.paths().len()
            ),
        }
    };
    Acceptance {
        state: derived.state,
        accepted,
        seal_matches,
        rechecked,
        recheck_current,
        blocked_by,
        detail,
    }
}

/// The display state for a receipt: never promotes a receipt beyond its derived state.
#[must_use]
pub fn display_state(receipt: &Receipt) -> codedon_model::ReceiptVerdict {
    crate::verdict::derive(receipt).state
}

/// The signature status for a receipt, computed from its signing block and a verified result.
#[must_use]
pub fn signature_status(
    receipt: &Receipt,
    verified: Result<(), &crate::sign::SignError>,
    trusted: Option<bool>,
) -> RecheckSignature {
    use crate::model::SignatureStatus as Status;
    let state = match receipt.signing.profile.as_str() {
        "unsigned" => Status::Unsigned,
        "minisign" => match verified {
            Ok(()) => Status::Valid,
            Err(crate::sign::SignError::Invalid | crate::sign::SignError::Signature(_)) => {
                Status::Invalid
            }
            // FeatureDisabled / Key: a signature is present but this build cannot check it.
            Err(_) => Status::Unverifiable,
        },
        _ => Status::Unverifiable,
    };
    RecheckSignature {
        state,
        key_id: receipt.signing.key_id.clone(),
        trusted,
        detail: None,
    }
}

#[cfg(test)]
mod tests {
    use codedon_model::ReceiptVerdict;

    use super::{Observation, acceptance, drift_between, evaluate, signature_status};
    use crate::model::{CommitState, Material, RecheckSignature, SignatureStatus};
    use crate::tests_support::sample_receipt;

    fn material(path: &str, digest: &str) -> Material {
        Material {
            path: path.to_string(),
            sha256: digest.to_string(),
        }
    }

    fn observation(receipt: &crate::model::Receipt) -> Observation {
        Observation {
            checked_at: crate::tests_support::captured(),
            root_available: true,
            artifact_sha256: Some(receipt.subject.artifact_sha256.clone()),
            materials: receipt.subject.materials.clone(),
            suite_sha256: receipt
                .baseline
                .as_ref()
                .and_then(|baseline| baseline.suite_sha256.clone()),
            commit_state: CommitState::Present,
            signature: RecheckSignature {
                state: SignatureStatus::Unsigned,
                key_id: None,
                trusted: None,
                detail: None,
            },
        }
    }

    #[test]
    fn a_clean_recheck_is_current() {
        let receipt = sample_receipt();
        let recheck = evaluate(&receipt, &observation(&receipt));
        assert!(recheck.is_current());
        assert!(recheck.drift.is_clean());
        assert_eq!(recheck.artifact_match, Some(true));
        assert_eq!(recheck.suite_match, Some(true));
    }

    #[test]
    fn a_changed_file_is_drift_and_blocks_acceptance() {
        let mut receipt = sample_receipt();
        let mut observed = observation(&receipt);
        observed.artifact_sha256 = Some("9".repeat(64));
        observed.materials = vec![material("src/lib.rs", &"9".repeat(64))];
        let recheck = evaluate(&receipt, &observed);
        assert!(!recheck.is_current());
        assert_eq!(recheck.drift.changed, vec!["src/lib.rs"]);
        receipt.recheck = Some(recheck);
        let gate = acceptance(&receipt, true);
        assert!(!gate.accepted);
        assert!(
            gate.blocked_by
                .contains(&crate::reason::ReasonCode::ArtifactDrifted)
        );
    }

    #[test]
    fn a_missing_root_is_not_a_pass() {
        let mut receipt = sample_receipt();
        let mut observed = observation(&receipt);
        observed.root_available = false;
        observed.artifact_sha256 = None;
        let recheck = evaluate(&receipt, &observed);
        assert!(!recheck.is_current());
        assert_eq!(recheck.artifact_match, None);
        receipt.recheck = Some(recheck);
        let gate = acceptance(&receipt, true);
        assert!(!gate.accepted);
        assert!(gate.detail.contains("could not be re-read"));
    }

    #[test]
    fn no_recheck_means_not_accepted() {
        let receipt = sample_receipt();
        let gate = acceptance(&receipt, true);
        assert!(!gate.accepted);
        assert!(!gate.rechecked);
        assert!(gate.detail.contains("not been re-checked"));
    }

    #[test]
    fn a_current_recheck_accepts_a_verified_receipt() {
        let mut receipt = sample_receipt();
        receipt.recheck = Some(evaluate(&receipt, &observation(&receipt)));
        let gate = acceptance(&receipt, true);
        assert!(gate.accepted);
        assert_eq!(gate.state, ReceiptVerdict::Verified);
        assert!(gate.blocked_by.is_empty());
    }

    #[test]
    fn an_edited_seal_is_never_accepted() {
        let mut receipt = sample_receipt();
        receipt.recheck = Some(evaluate(&receipt, &observation(&receipt)));
        let gate = acceptance(&receipt, false);
        assert!(!gate.accepted);
        assert!(
            gate.blocked_by
                .contains(&crate::reason::ReasonCode::VerdictMismatch)
        );
    }

    #[test]
    fn drift_between_reports_added_changed_and_removed() {
        let recorded = vec![material("a", "1"), material("b", "2"), material("c", "3")];
        let observed = vec![material("a", "1"), material("b", "9"), material("d", "4")];
        let drift = drift_between(&recorded, &observed);
        assert_eq!(drift.changed, vec!["b"]);
        assert_eq!(drift.removed, vec!["c"]);
        assert_eq!(drift.added, vec!["d"]);
    }

    #[test]
    fn an_unsigned_receipt_is_valid_and_reports_unsigned() {
        let receipt = sample_receipt();
        let status = signature_status(&receipt, Err(&crate::sign::SignError::Invalid), None);
        assert_eq!(status.state, SignatureStatus::Unsigned);
    }
}
