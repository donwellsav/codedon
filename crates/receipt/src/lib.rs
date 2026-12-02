//! `codedon-receipt` — receipt/1, the derived verdict engine, admissibility and export.
//!
//! The receipt is the product's one object that carries a task from *claim* to *verdict*: not a log,
//! not a chat transcript, not a test report, but a machine-checkable argument with a **derived**
//! five-state verdict (`verified | partial | unverified | contradicted | unassessable`), coverage and
//! independence facts, admissibility undercutters, and a closed reason vocabulary.
//!
//! Ported as-is from the previous implementation (`docs/receipt-design.md`; MIT/Apache-2.0), with
//! the standard-shaped output as the **export**: in-toto Statement v1 + DSSE. The pure half has no
//! IO; signing is behind the `sign` feature.
//!
//! ```text
//! receipt/1 model        model.rs           serde types, deny_unknown_fields, no logic
//! verdict engine         verdict.rs         the nine rules, the only producer of a state
//! admissibility          admissibility.rs   undercutters, applied before the tally
//! reason vocabulary      reason.rs          closed codes, never prose
//! export                 export.rs          in-toto Statement v1 / DSSE PAE / VSA guard
//! signing                sign.rs            minisign (feature `sign`), offline verify
//! ```

pub mod admissibility;
pub mod export;
pub mod model;
pub mod reason;
pub mod sign;
pub mod tests_support;
pub mod verdict;

pub use admissibility::{
    AdmissibilityOutcome, Undercut, evaluate as evaluate_admissibility, undercut,
};
pub use export::{
    DSSE_PAYLOAD_TYPE, DsseEnvelope, DsseSignature, PREDICATE_TYPE, STATEMENT_TYPE, Statement,
    SubjectDigest, export_dsse, export_statement, pae, slsa_vsa, svr_properties,
};
pub use model::{
    Admissibility, AgentProvenance, ApprovalProvenance, Baseline, BaselineCheck, Claim, Coverage,
    Evidence, EvidenceKind, EvidenceStatus, EvidenceTier, Freshness, Independence, Links, Material,
    ModelProvenance, Producer, ProducerRole, Provenance, RECEIPT_SCHEMA, Reason, Receipt,
    ReceiptSubject, Signing, Task, Tool, ToolProvenance, Verdict, WorkspaceRef,
};
pub use reason::{ReasonCode, Severity};
pub use sign::{SignError, generate_keypair, sign_receipt, signed_payload, verify_receipt};
pub use verdict::{COMPUTED_BY, DerivedVerdict, VerdictMismatch, derive, empty_verdict, verify};
