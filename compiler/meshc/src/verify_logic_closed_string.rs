//! Held source-to-judgement and typed reference-rendering seam.
//!
//! The actual named-syntax parser and binder supply source and proof identity.
//! No caller-labeled requirement, project owner or source-model digest is
//! invented here. Production inventory and backend admission remain closed.

use super::model::{bind_closed_string, declaration_symbol, BoundClosedStringTheorem, BoundProof};
use mesh_parser::logic::closed_string;
use mesh_verify_core::{
    ground_literal::{GroundStringEquality, GroundValue, StringValue},
    proof::{CheckedEnvironment, Declaration, DeclarationId, Evidence, Limits, Proposition},
    proof_independent,
};
use std::fmt::Write as _;

/// Conservative rendering budget for the held reference encoding. Lean
/// expands the list of character terms; this is not a Mesh String limit.
const MAX_REFERENCE_SCALARS: usize = 256;

pub(super) struct PreparedClosedString<'a, 'src> {
    bound: BoundClosedStringTheorem<'a, 'src>,
    declaration: Declaration,
}

/// Elaborate the actual binder's one private closed String theorem. The
/// declaration ID is local to this one-file plan, just as the existing
/// no-import first-order adapter uses local ordinals. It is not a project ID.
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
    let bound = bind_closed_string(source)?;
    if !matches!(bound.proof, BoundProof::Refl) {
        return Err("held closed String equality admits only a resolved refl proof".into());
    }
    let (left, right) = bound.source.operands();
    let eq = GroundStringEquality::from_values(
        GroundValue::String(StringValue::from_str(left.decoded())),
        GroundValue::String(StringValue::from_str(right.decoded())),
    )
    .map_err(|error| format!("invalid held closed String operands: {error:?}"))?;
    let ordinal = u32::try_from(bound.id.0).map_err(|_| "too many bound declarations")?;
    let declaration = Declaration::Theorem {
        id: DeclarationId { module, ordinal },
        proposition: Proposition::GroundStringEqual(eq),
        evidence: Evidence::Refl,
    };
    Ok(PreparedClosedString { bound, declaration })
}

impl<'a, 'src> PreparedClosedString<'a, 'src> {
    pub(super) fn source(&self) -> &'a closed_string::ClosedStringFile<'src> {
        self.bound.source
    }

    pub(super) fn proof_span(&self) -> mesh_common::span::Span {
        self.bound.proof_span
    }

    pub(super) fn declaration(&self) -> &Declaration {
        &self.declaration
    }

    /// Reuse the two actual proof checkers; syntax and name binding alone
    /// are not proof evidence. Always recompute both judgments.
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
        let (left, right) = eq.operands();
        let left = lean_string(left)?;
        let right = lean_string(right)?;
        let symbol = declaration_symbol(self.bound.id);
        Ok((
            format!("theorem {symbol} : ({left} = {right}) := by\n  rfl\n"),
            symbol,
        ))
    }
}

/// Emit typed Lean String values using only decimal Unicode scalar numerals
/// and fixed, fully qualified library names. No raw user text reaches Lean
/// syntax. Pinned Lean 4.36's Char.ofNat maps invalid scalars to NUL; valid
/// UTF-8 and Rust char iteration exclude that fallback. String.ofList maps
/// the exact scalar list to its UTF-8 String value.
fn lean_string(bytes: &[u8]) -> Result<String, String> {
    let value = StringValue::from_utf8(bytes).map_err(|_| "invalid UTF-8 String operand")?;
    let chars = value.as_str().chars();
    if chars.clone().take(MAX_REFERENCE_SCALARS + 1).count() > MAX_REFERENCE_SCALARS {
        return Err("held reference String scalar limit exceeded".into());
    }
    let mut result = String::from("(_root_.String.ofList [");
    for (index, scalar) in chars.enumerate() {
        if index != 0 {
            result.push_str(", ");
        }
        write!(result, "_root_.Char.ofNat {}", u32::from(scalar)).unwrap();
    }
    result.push_str("])");
    Ok(result)
}
