//! Held project-bound replay of the singleton standalone source fragment.
//! This uses checked source discovery and the ordinary inventory row schema;
//! it is not full Program inventory admission. No embedded theorem or
//! production backend accepts this fragment.

use super::closed_string;
use mesh_common::span::{LineIndex, Span};
use mesh_pkg::project::laws::CheckedStandaloneLogicSource;
use mesh_verify_core::{
    proof::{Declaration, Proposition},
    proof_replay::{closed_string::ClosedStringArtifact, ProofRequirement},
};
use sha2::{Digest, Sha256};
use std::path::Path;

// The actual existing inventory types and row builder. The lightweight test
// crate includes this same module, not a mock inventory.
use super::inventory::{portable_path, InventoryEntry, Location, Target, ROOT_LOGIC_MODULE};

struct Subject {
    requirement: ProofRequirement,
    declaration: Declaration,
    source_model: [u8; 32],
}

/// Canonical framed fields in distinct versioned domains. No platform
/// ordinals, absolute checkout paths, or caller-provided digest enter here.
fn field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

fn span(hash: &mut Sha256, value: Span) {
    hash.update(value.start.to_le_bytes());
    hash.update(value.end.to_le_bytes());
}

fn prepare_project(root: &Path) -> Result<Subject, String> {
    // This is a fresh check on each export and replay. The only allowed
    // carrier is the actual singleton file under the manifest's law roots.
    let owner = CheckedStandaloneLogicSource::load(root)?;
    let path = portable_path(owner.path())?;
    if path.contains('\\') {
        return Err("standalone logic carrier is not a portable path".into());
    }
    let parsed =
        mesh_parser::logic::closed_string::parse(owner.text()).map_err(|error| error.message)?;
    let target = Target::named_theorem(
        owner.package(),
        ROOT_LOGIC_MODULE.to_owned(),
        parsed.name(),
        0,
    );

    // A standalone named theorem has a logical package owner, not a
    // runtime ModuleId. Bind its precise discovered carrier as well as the
    // checked package identity. Equivalent checkouts of the same logical
    // package are portable; moving the theorem to another carrier is not.
    let mut module = Sha256::new();
    module.update(b"mesh-held-standalone-logic-owner-v1\0");
    for part in [owner.package(), owner.version(), &target.module, &path] {
        field(&mut module, part.as_bytes());
    }
    let module = module.finalize().into();
    let prepared = closed_string::prepare_in_module(&parsed, module)?;
    prepared.check_native()?;
    let Declaration::Theorem {
        id,
        proposition: Proposition::GroundStringEqual(eq),
        ..
    } = prepared.declaration()
    else {
        return Err("expected the checked ground String theorem".into());
    };
    let (left, right) = eq.operands();

    // Requirement identity excludes spelling and proof body, as the ordinary
    // named inventory does. This held typed statement has its own domain;
    // do not serialize it as an existing ordinary Term or Scalar.
    let mut statement = Sha256::new();
    statement.update(b"mesh-held-closed-string-specification-v1\0");
    field(&mut statement, target.function.as_bytes());
    field(&mut statement, b"String.eq:Prop");
    field(&mut statement, left);
    field(&mut statement, right);
    let entry = InventoryEntry::named_theorem(
        target,
        None,
        format!("{:x}", statement.finalize()),
        Location::new(&path, &LineIndex::new(owner.text()), parsed.theorem_span()),
    );
    let requirement = ProofRequirement {
        requirement: entry.native_requirement(),
        theorem: *id,
    };

    // The exact source binding includes the real owner and inventory
    // requirement, typed value bytes, proof and both literal spans, and
    // effective law roots. The existing artifact already binds the theorem,
    // requirement and evidence; this additional digest is derived here.
    let mut model = Sha256::new();
    model.update(b"mesh-held-closed-string-source-model-v1\0");
    field(&mut model, &id.module);
    model.update(id.ordinal.to_le_bytes());
    field(
        &mut model,
        requirement.requirement.requirement_digest.as_bytes(),
    );
    field(&mut model, requirement.requirement.function.as_bytes());
    model.update((owner.law_roots().len() as u64).to_le_bytes());
    for root in owner.law_roots() {
        field(&mut model, portable_path(root)?.as_bytes());
    }
    field(&mut model, owner.text().as_bytes());
    let (a, b) = parsed.operands();
    for range in [
        parsed.theorem_span(),
        prepared.proof_span(),
        a.span(),
        b.span(),
    ] {
        span(&mut model, range);
    }
    field(&mut model, left);
    field(&mut model, right);
    field(&mut model, b"Refl");

    Ok(Subject {
        requirement,
        declaration: prepared.declaration().clone(),
        source_model: model.finalize().into(),
    })
}

fn export(root: &Path) -> Result<Vec<u8>, String> {
    let subject = prepare_project(root)?;
    ClosedStringArtifact::new_bound(
        subject.requirement,
        &subject.declaration,
        subject.source_model,
    )
    .and_then(|artifact| artifact.encode())
    .map_err(|error| error.to_string())
}

fn replay(root: &Path, bytes: &[u8]) -> Result<(), String> {
    let subject = prepare_project(root)?;
    ClosedStringArtifact::decode(bytes)
        .and_then(|artifact| {
            artifact.check_model_bound(
                &subject.requirement,
                &subject.declaration,
                subject.source_model,
            )
        })
        .map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "verify_logic_project_string_tests.rs"]
mod tests;
