//! `codedon-receipt` — the receipt/2 evidence model, the derived verdict engine, admissibility,
//! re-checking and the in-toto/DSSE/SVR export, with a `receipt/1` reader.
//!
//! The receipt is the product's one object that carries a task from *claim* to *verdict*: not a log,
//! not a chat transcript, not a test report, but a machine-checkable argument with a **derived**
//! five-state verdict (`verified | partial | unverified | contradicted | unassessable`), actionable
//! "what is missing / what would verify it / how long / who" rows, coverage and independence facts,
//! admissibility undercutters, and a closed reason vocabulary.
//!
//! Phase B2 changes:
//!
//! - **receipt/2** is written ([`model`]); **receipt/1** is read by [`v1`] and upcast for display by
//!   [`document`]. The export's predicate URI follows the source schema.
//! - **`derive` is self-contained** ([`verdict`]): it reads evidence, subject, claim, declared
//!   admissibility inputs and limits, never the stored verdict; `verify` compares the whole derived
//!   verdict and reports both digests.
//! - **Re-checking is a separate fact** ([`recheck`]): workspace artefact, pinned suite, commit and
//!   signature are compared to the recorded values; `verified` is accepted only with a current
//!   re-check.
//! - **Export is DSSE + minisign + SVR, with no VSA** ([`export`], [`sign`]).
//!
//! The pure half has no IO; signing is behind the `sign` feature and takes key material as text
//! (the engine owns the OS key store).
//!
//! ```text
//! receipt/2 model        model.rs           serde types, deny_unknown_fields, validation
//! receipt/1 reader       v1/                the shipped schema and its legacy derivation
//! dual reader            document.rs        schema dispatch, v1 upcast, verification facts
//! verdict engine         verdict.rs         the nine rules; the only producer of a state
//! admissibility          admissibility.rs   undercutters, applied before the tally
//! reason vocabulary      reason.rs          closed codes + action classes, never prose
//! re-check               recheck.rs         the third fact; drift, acceptance gate
//! export                 export.rs          in-toto Statement v1 / DSSE PAE / SVR (no VSA)
//! signing                sign.rs            minisign (feature `sign`), offline verify
//! ```

pub mod admissibility;
pub mod document;
pub mod export;
pub mod model;
pub mod reason;
pub mod recheck;
pub mod sign;
pub mod tests_support;
pub mod v1;
pub mod verdict;

pub use admissibility::{
    AdmissibilityOutcome, Undercut, evaluate as evaluate_admissibility, undercut,
};
pub use document::{DocumentVerification, ReceiptDocument, SchemaError};
pub use export::{
    DSSE_PAYLOAD_TYPE, DsseEnvelope, DsseSignature, POLICY_URI_V1, POLICY_URI_V2,
    PREDICATE_TYPE_V1, PREDICATE_TYPE_V2, STATEMENT_TYPE, SVR_PREDICATE_TYPE, SVR_VERIFIER_ID,
    Statement, SubjectDigest, export_dsse, export_statement, pae, predicate_type, sign_dsse,
    statement_payload, svr_statement, verify_dsse,
};
pub use model::{
    Admissibility, AdmissibilityFacts, AgentProvenance, ApprovalProvenance, Baseline,
    BaselineCheck, CheckSpec, Claim, ClaimKind, Collection, CollectionState, CommitState,
    Contradiction, ContradictionKind, Coverage, Drift, Evidence, EvidenceKind, EvidenceStatus,
    EvidenceTier, Freshness, Inadmissible, Independence, Limits, Links, Material, ModelError,
    ModelProvenance, NotRun, NoteLink, Owner, Producer, ProducerRole, Provenance, RECEIPT_SCHEMA,
    Reason, Receipt, ReceiptSubject, Recheck, RecheckSignature, SCHEMA_VERSION, Seal,
    SignatureStatus, Signing, Tally, Task, Tool, ToolProvenance, Unverified, Verdict, WorkspaceRef,
};
pub use reason::{ActionClass, ReasonCode, Severity};
pub use recheck::{
    Acceptance, Observation, acceptance, display_state, drift_between,
    evaluate as evaluate_recheck, signature_status,
};
pub use sign::{
    GeneratedKey, SignError, generate_keypair, public_key_of, sign_pae, sign_receipt,
    sign_v1_receipt, signed_payload, signed_payload_v1, verify_pae, verify_receipt,
    verify_v1_receipt,
};
pub use verdict::{
    COMPUTED_BY, DerivedVerdict, VerdictMismatch, derive, empty_verdict, matches_stored,
    verdict_digest, verify,
};
