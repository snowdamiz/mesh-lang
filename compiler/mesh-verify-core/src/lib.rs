//! Verification-only typed models and evidence checking, independent of the
//! Mesh compiler, runtime, LLVM, and external proof-checker processes.
#![forbid(unsafe_code)]

// Backend-neutral models and the evidence checkers live in separate modules.
pub mod dependent;
pub mod dependent_independent;
pub mod dependent_replay;
pub mod list_independent;
pub mod list_proof;
pub mod list_replay;
pub mod proof;
pub mod proof_independent;
pub mod proof_replay;
pub mod replay;
pub mod scalar;
pub mod scalar_certificate;
pub mod scalar_circuit;
pub mod scalar_decision;
pub mod scalar_independent;

#[cfg(any(test, feature = "held-list-domain"))]
pub mod held_list_domain;

#[cfg(any(test, feature = "held-list-domain"))]
pub mod held_list_universal;
