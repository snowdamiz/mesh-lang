//! Owner-bound replay for the isolated standalone closed String theorem.
//! The production adapter consumes the actual checked Program inventory row;
//! the narrow core artifact alone cannot authenticate source extraction.

use super::closed_string;
use mesh_common::span::{LineIndex, Span};
use mesh_pkg::project::laws::CheckedStandaloneLogicSource;
use mesh_verify_core::{
    proof::{Declaration, Proposition},
    proof_replay::{
        closed_string::{self as wire, ClosedStringArtifact},
        ProofRequirement,
    },
};
use sha2::{Digest, Sha256};
#[cfg(test)]
use std::path::Path;

// The actual existing inventory types and row builder. The lightweight test
// crate includes this same module, not a mock inventory.
use super::inventory::{
    closed_string_requirement_digest, portable_path, InventoryEntry, Location, Target,
    ROOT_LOGIC_MODULE,
};

pub(crate) struct Subject {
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

// Exact existing standalone logical owner identity, shared by held source
// fragments. The closed route retains the identical domain and field order.
pub(crate) fn owner_module(
    owner: &CheckedStandaloneLogicSource,
    module_name: &str,
    path: &str,
) -> [u8; 32] {
    let mut module = Sha256::new();
    module.update(b"mesh-held-standalone-logic-owner-v1\0");
    for part in [owner.package(), owner.version(), module_name, path] {
        field(&mut module, part.as_bytes());
    }
    module.finalize().into()
}

impl Subject {
    /// Build the exact native subject from the checked owner and actual
    /// inventory row (including both locations). This does not check truth:
    /// unequal well-typed literals must reach the selected proof authority.
    pub(crate) fn from_inventory(
        owner: &CheckedStandaloneLogicSource,
        entry: &InventoryEntry,
        proof_location: &Location,
    ) -> Result<Self, String> {
        let path = portable_path(owner.path())?;
        if path.contains('\\') {
            return Err("standalone logic carrier is not a portable path".into());
        }
        let parsed = mesh_parser::logic::closed_string::parse(owner.text())
            .map_err(|error| error.message)?;
        let target = Target::named_theorem(
            owner.package(),
            ROOT_LOGIC_MODULE.to_owned(),
            parsed.name(),
            0,
        );
        let lines = LineIndex::new(owner.text());
        let expected_location = Location::new(&path, &lines, parsed.theorem_span());
        if entry.target != target
            || entry.legacy_target.is_some()
            || entry.access.as_str() != "theorem"
            || entry.location != expected_location
            || entry.declaration != expected_location
        {
            return Err(
                "closed String inventory does not match the discovered owner theorem".into(),
            );
        }

        // A standalone named theorem has a logical package owner, not a
        // runtime ModuleId. Bind its precise discovered carrier as well as the
        // checked package identity. Equivalent checkouts of the same logical
        // package are portable; moving the theorem to another carrier is not.
        let module = owner_module(owner, &target.module, &path);
        let prepared = closed_string::prepare_in_module(&parsed, module)?;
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
        if entry.requirement_digest
            != closed_string_requirement_digest(&target.function, left, right)
            || *proof_location != Location::new(&path, &lines, prepared.proof_span())
        {
            return Err("closed String inventory requirement or proof location does not match the discovered source".into());
        }
        wire::validate_requirement(&entry.native_requirement())
            .map_err(|error| error.to_string())?;
        // Reference and native share the admitted source limits. Do not check
        // equality here; the renderer merely validates its bounded input.
        prepared.render_reference()?;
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
        field(&mut model, prepared.source().source().as_bytes());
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

        Ok(Self {
            requirement,
            declaration: prepared.declaration().clone(),
            source_model: model.finalize().into(),
        })
    }

    pub(crate) fn artifact(&self) -> Result<ClosedStringArtifact, wire::ClosedStringReplayError> {
        ClosedStringArtifact::new_bound(
            self.requirement.clone(),
            &self.declaration,
            self.source_model,
        )
    }

    pub(crate) fn replay(
        &self,
        artifact: &ClosedStringArtifact,
    ) -> Result<(), wire::ClosedStringReplayError> {
        // The saved proof is not a substitute for the current authored
        // proof. Check the fresh subject before matching/rechecking the wire.
        self.artifact()?;
        artifact.check_model_bound(&self.requirement, &self.declaration, self.source_model)
    }
}

// Dependency-light tests exercise the very same owner/row parity and model
// binding, constructing a fixture row with the shared inventory constructor.
// Production callers instead obtain that row from Program.inventory.
#[cfg(test)]
fn prepare_project(root: &Path) -> Result<Subject, String> {
    let owner = CheckedStandaloneLogicSource::load(root)?;
    let parsed =
        mesh_parser::logic::closed_string::parse(owner.text()).map_err(|error| error.message)?;
    let path = portable_path(owner.path())?;
    let lines = LineIndex::new(owner.text());
    let (left, right) = parsed.operands();
    let entry = InventoryEntry::named_theorem(
        Target::named_theorem(
            owner.package(),
            ROOT_LOGIC_MODULE.to_owned(),
            parsed.name(),
            0,
        ),
        None,
        closed_string_requirement_digest(
            parsed.name(),
            left.decoded().as_bytes(),
            right.decoded().as_bytes(),
        ),
        Location::new(&path, &lines, parsed.theorem_span()),
    );
    let mesh_parser::logic::Declaration::Proof { span, .. } = parsed.proof() else {
        return Err("missing proof".into());
    };
    let subject = Subject::from_inventory(&owner, &entry, &Location::new(&path, &lines, *span))?;
    // Preserve the existing fixture helper's checked-subject contract.
    subject.artifact().map_err(|error| error.to_string())?;
    Ok(subject)
}

#[cfg(test)]
pub(super) fn export(root: &Path) -> Result<Vec<u8>, String> {
    prepare_project(root)?
        .artifact()
        .and_then(|artifact| artifact.encode())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
pub(super) fn replay(root: &Path, bytes: &[u8]) -> Result<(), String> {
    let subject = prepare_project(root)?;
    ClosedStringArtifact::decode(bytes)
        .and_then(|artifact| subject.replay(&artifact))
        .map_err(|error| error.to_string())
}

#[cfg(test)]
#[path = "verify_logic_project_string_tests.rs"]
mod tests;
