//! Held source-to-judgement and typed reference-rendering seam.
//!
//! The actual named-syntax parser and binder supply source and proof identity.
//! No caller-labeled requirement, project owner or source-model digest is
//! invented here. Project admission supplies the discovered owner identity.

use super::model::{bind, BoundDeclarationKind, DeclId, ImportBindings};
use super::string_render;
use mesh_parser::logic::closed_string;
use mesh_verify_core::proof::{Declaration, DeclarationId, Evidence, Proposition};
#[cfg(test)]
use mesh_verify_core::{
    proof::{CheckedEnvironment, Limits},
    proof_independent,
};
use std::collections::BTreeSet;

pub(super) struct PreparedClosedString<'a, 'src> {
    source: &'a closed_string::ClosedStringFile<'src>,
    id: DeclId,
    proof_span: mesh_common::span::Span,
    declaration: Declaration,
}

/// Elaborate the actual binder's one private closed String theorem. The
/// declaration ID is local to this one-file plan, just as the existing
/// no-import first-order adapter uses local ordinals. It is not a project ID.
#[cfg(test)]
pub(super) fn prepare<'a, 'src>(
    source: &'a closed_string::ClosedStringFile<'src>,
) -> Result<PreparedClosedString<'a, 'src>, String> {
    prepare_in_module(source, [0; 32])
}

/// The project adapter supplies a module identity derived from the checked
/// standalone owner. No project-facing caller supplies an arbitrary digest.
pub(super) fn prepare_in_module<'a, 'src>(
    source: &'a closed_string::ClosedStringFile<'src>,
    module: [u8; 32],
) -> Result<PreparedClosedString<'a, 'src>, String> {
    let plan = bind(&source.logic().declarations, &BTreeSet::new(), || {
        Ok(ImportBindings::default())
    })?;
    let [bound] = plan.declarations.as_slice() else {
        return Err("expected one bound closed String theorem".into());
    };
    let BoundDeclarationKind::ClosedStringTheorem {
        equality,
        proof_span,
        ..
    } = &bound.kind
    else {
        return Err("expected a typed closed String Refl theorem".into());
    };
    let ordinal = u32::try_from(bound.id.0).map_err(|_| "too many bound declarations")?;
    let declaration = Declaration::Theorem {
        id: DeclarationId { module, ordinal },
        proposition: Proposition::GroundStringEqual(equality.clone()),
        evidence: Evidence::Refl,
    };
    Ok(PreparedClosedString {
        source,
        id: bound.id,
        proof_span: *proof_span,
        declaration,
    })
}

impl<'a, 'src> PreparedClosedString<'a, 'src> {
    pub(super) fn source(&self) -> &'a closed_string::ClosedStringFile<'src> {
        self.source
    }

    pub(super) fn proof_span(&self) -> mesh_common::span::Span {
        self.proof_span
    }

    pub(super) fn declaration(&self) -> &Declaration {
        &self.declaration
    }

    /// Reuse the two actual proof checkers; syntax and name binding alone
    /// are not proof evidence. Always recompute both judgments.
    #[cfg(test)]
    pub(super) fn check_native(&self) -> Result<(), String> {
        let declarations = std::slice::from_ref(&self.declaration);
        let primary = CheckedEnvironment::check_declarations(declarations, Limits::default());
        let independent = proof_independent::check_declarations(declarations, Limits::default());
        primary.map_err(|error| error.to_string())?;
        independent.map_err(|error| error.to_string())?;
        Ok(())
    }

    /// Render the exact typed closed judgement for the existing Lean
    /// reference checker. Rendering itself is not verification. Unequal
    /// literals deliberately still render, so a reference checker must
    /// reject their Refl evidence.
    pub(super) fn render_reference(&self) -> Result<(String, String), String> {
        let Declaration::Theorem {
            proposition: Proposition::GroundStringEqual(eq),
            evidence: Evidence::Refl,
            ..
        } = &self.declaration
        else {
            return Err("held reference renderer requires closed String equality and Refl".into());
        };
        string_render::render(self.id, eq)
    }
}
