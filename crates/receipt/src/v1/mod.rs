//! The `receipt/1` **reader** — the schema exactly as it shipped in scaffold step 10.
//!
//! Phase B2 writes `receipt/2` only ([`crate::model`]); this module exists so a receipt issued by
//! an earlier build still parses, derives, verifies, lists and exports (with the v1 predicate URI).
//! It is not a second implementation of the *product* rules: the v1 derivation is kept because a
//! stored v1 seal was produced by it and re-deriving with v2 rules would turn every old receipt
//! into a false `verdict_mismatch`. The one v1 defect B2 *did* fix here is the comparison width:
//! [`verdict::DerivedVerdict::matches`] now compares the whole derived verdict (reasons,
//! unverified rows, freshness, coverage details), not seven fields — see research §3.3 D1.
//!
//! The v1 reader is **read-only**: [`crate::document::ReceiptDocument::to_v2`] upcasts a v1
//! document into the v2 view for display and collection, and the upcast always names what it
//! cannot preserve (the actionable `not_run`/`unverified` rows) instead of inventing them.

pub mod admissibility;
pub mod model;
pub mod verdict;

pub use admissibility::{
    AdmissibilityOutcome, Undercut, evaluate as evaluate_admissibility, undercut,
};
pub use model::{
    Admissibility, AgentProvenance, ApprovalProvenance, Baseline, BaselineCheck, Claim, Coverage,
    Evidence, EvidenceKind, EvidenceStatus, EvidenceTier, Freshness, Independence, Links, Material,
    ModelProvenance, Producer, ProducerRole, Provenance, RECEIPT_SCHEMA, Reason, Receipt,
    ReceiptSubject, Signing, Task, Tool, ToolProvenance, Verdict, WorkspaceRef,
};
pub use verdict::{
    COMPUTED_BY, DerivedVerdict, VerdictMismatch, derive, empty_verdict, matches_stored, verify,
};
