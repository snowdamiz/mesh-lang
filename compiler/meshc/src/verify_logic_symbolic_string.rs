//! Held source-to-checked symbolic first-order proof subject. This is only
//! compiled into the compiler's tests: Program discovery, reference export,
//! ordinary inventory and CLI admission remain unchanged.

use super::super::inventory::{portable_path, InventoryEntry, Location, Target, ROOT_LOGIC_MODULE};
use super::{native, render::project_string::owner_module};
use mesh_common::span::{LineIndex, Span};
use mesh_parser::logic::{self, Declaration as SyntaxDeclaration};
use mesh_pkg::project::laws::CheckedStandaloneLogicSource;
use mesh_verify_core::{
    proof::Declaration,
    proof_replay::{
        symbolic_string::{self as wire, SymbolicStringArtifact},
        ProofRequirement,
    },
};
use sha2::{Digest, Sha256};
use std::path::Path;

struct Subject {
    entry: InventoryEntry,
    proof_location: Location,
    artifact: SymbolicStringArtifact,
}

fn field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}

fn span(hash: &mut Sha256, value: Span) {
    hash.update(value.start.to_le_bytes());
    hash.update(value.end.to_le_bytes());
}

impl Subject {
    /// Use the actual project frontend/discovery owner, exact source, named
    /// parser, lexical binder and native elaborator. Derive a held inventory
    /// row with the shared row constructor; it is NOT a Program.inventory row.
    /// A successful result includes checked evidence from both core checkers.
    fn prepare(root: &Path) -> Result<Self, String> {
        let owner = CheckedStandaloneLogicSource::load(root)?;
        let path = portable_path(owner.path())?;
        if path.contains('\\') {
            return Err("standalone logic carrier is not a portable path".into());
        }
        let parsed = logic::symbolic_string::parse(owner.text()).map_err(|error| error.message)?;
        let [SyntaxDeclaration::Theorem {
            name,
            params,
            span: declaration_span,
            ..
        }, SyntaxDeclaration::Proof {
            span: proof_span, ..
        }] = parsed.logic().declarations.as_slice()
        else {
            return Err("expected held theorem and proof".into());
        };
        let target = Target::named_theorem(
            owner.package(),
            ROOT_LOGIC_MODULE.to_owned(),
            name,
            params.len(),
        );
        let module = owner_module(&owner, &target.module, &path);
        let declaration = native::held_symbolic_declaration(&parsed, module)?;
        let Declaration::Theorem { id, .. } = &declaration else {
            return Err("expected typed theorem declaration".into());
        };
        let requirement_digest = wire::theorem_statement_digest(name, params.len(), &declaration)
            .map_err(|error| error.to_string())?;
        let lines = LineIndex::new(owner.text());
        let entry = InventoryEntry::named_theorem(
            target,
            None,
            requirement_digest,
            Location::new(&path, &lines, *declaration_span),
        );
        let proof_location = Location::new(&path, &lines, *proof_span);
        let requirement = ProofRequirement {
            requirement: entry.native_requirement(),
            theorem: *id,
        };

        // Portable discovered owner, exact typed requirement identity, exact
        // source including authored proof, declaration and literal byte spans.
        // No absolute checkout paths, caller digests or synthetic runtime IDs.
        let mut model = Sha256::new();
        model.update(b"mesh-held-symbolic-string-source-model-v1\0");
        field(&mut model, &id.module);
        model.update(id.ordinal.to_le_bytes());
        field(
            &mut model,
            requirement.requirement.requirement_digest.as_bytes(),
        );
        model.update((owner.law_roots().len() as u64).to_le_bytes());
        for root in owner.law_roots() {
            field(&mut model, portable_path(root)?.as_bytes());
        }
        field(&mut model, parsed.source().as_bytes());
        span(&mut model, *declaration_span);
        span(&mut model, *proof_span);
        model.update((parsed.literal_spans().len() as u64).to_le_bytes());
        for literal in parsed.literal_spans() {
            span(&mut model, *literal);
        }
        let artifact = SymbolicStringArtifact::new_bound(
            vec![requirement],
            vec![declaration],
            model.finalize().into(),
        )
        .map_err(|error| error.to_string())?;
        Ok(Self {
            entry,
            proof_location,
            artifact,
        })
    }

    /// Fresh owner discovery, parse, binding, typing and proof verification
    /// precede the saved wire's replay. A saved proof cannot excuse an invalid
    /// current proof script.
    fn replay(root: &Path, bytes: &[u8]) -> Result<(), String> {
        let fresh = Self::prepare(root)?;
        let saved = SymbolicStringArtifact::decode(bytes).map_err(|error| error.to_string())?;
        saved
            .check_expected_bound(
                fresh.artifact.requirements(),
                fresh.artifact.declarations(),
                fresh
                    .artifact
                    .source_model_digest()
                    .expect("held bound artifact"),
            )
            .map_err(|error| error.to_string())
    }
}

#[cfg(test)]
#[path = "verify_logic_symbolic_string_tests.rs"]
mod tests;
