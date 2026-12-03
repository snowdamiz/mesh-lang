//! Bounded typed rendering of the closed String equality proposition.
//! The source binder establishes Refl syntax; actual checking remains with
//! the existing pinned Lean reference checker.
use super::model::{declaration_symbol, DeclId};
use mesh_verify_core::ground_literal::{GroundStringEquality, StringValue};
use std::fmt::Write as _;

const MAX_REFERENCE_SCALARS: usize = 256;

pub(super) fn render(
    id: DeclId,
    equality: &GroundStringEquality,
) -> Result<(String, String), String> {
    let (left, right) = equality.operands();
    let left = lean_string(left)?;
    let right = lean_string(right)?;
    let symbol = declaration_symbol(id);
    Ok((
        format!("theorem {symbol} : ({left} = {right}) := by\n  rfl\n"),
        symbol,
    ))
}

// Exact scalar numerals, not source spellings. Valid UTF-8 excludes the
// pinned Lean Char.ofNat invalid-scalar fallback.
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
