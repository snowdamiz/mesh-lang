//! Integration tests for Mesh trait system: interface definitions, impl blocks,
//! where clause constraints, compiler-known operator traits, and trait method dispatch.

use mesh_typeck::error::TypeError;
use mesh_typeck::ty::Ty;
use mesh_typeck::{ImportContext, ModuleExports, TypeckResult};

// ── Helpers ────────────────────────────────────────────────────────────

/// Parse Mesh source and run the type checker.
fn check_source(src: &str) -> TypeckResult {
    let parse = mesh_parser::parse(src);
    mesh_typeck::check(&parse)
}

/// Assert that the result has no errors and the final expression type
/// matches the expected type.
fn assert_result_type(result: &TypeckResult, expected: Ty) {
    assert!(
        result.errors.is_empty(),
        "expected no errors, got: {:?}",
        result.errors
    );
    let actual = result
        .result_type
        .as_ref()
        .expect("expected a result type from inference");
    let actual_str = format!("{}", actual);
    let expected_str = format!("{}", expected);
    assert_eq!(
        actual_str, expected_str,
        "expected type `{}`, got `{}`",
        expected_str, actual_str
    );
}

/// Assert that the result contains an error matching the given predicate.
fn assert_has_error<F: Fn(&TypeError) -> bool>(result: &TypeckResult, pred: F, desc: &str) {
    assert!(
        result.errors.iter().any(pred),
        "expected error matching `{}`, got errors: {:?}",
        desc,
        result.errors
    );
}

/// The error for a `Box` shown without a `Display` impl.
fn box_lacks_display(error: &TypeError) -> bool {
    matches!(error, TypeError::TraitNotSatisfied { ty, trait_name, .. }
        if trait_name == "Display" && ty.to_string() == "Box")
}

// ── Interface definition and impl ────────────────────────────────────

/// 1. Parse `interface Printable do fn to_string(self) -> String end`.
///    Check it registers without errors.
#[test]
fn test_interface_definition() {
    let result = check_source("interface Printable do\n  fn to_string(self) -> String\nend");
    assert!(
        result.errors.is_empty(),
        "interface definition should register without errors, got: {:?}",
        result.errors
    );
}

/// 2. Parse interface + impl for Int. Check it type-checks without errors.
#[test]
fn test_impl_block() {
    let result = check_source(
        "interface Printable do\n  fn to_string(self) -> String\nend\n\
         impl Printable for Int do\n  fn to_string(self) -> String do\n    \"int\"\n  end\nend",
    );
    assert!(
        result.errors.is_empty(),
        "impl block should type-check without errors, got: {:?}",
        result.errors
    );
}

/// 3. Impl block missing a required method. Check for error.
#[test]
fn test_impl_missing_method() {
    let result = check_source(
        "interface Printable do\n  fn to_string(self) -> String\nend\n\
         impl Printable for Int do\nend",
    );
    assert_has_error(
        &result,
        |e| matches!(e, TypeError::MissingTraitMethod { .. }),
        "MissingTraitMethod",
    );
}

/// 4. Impl with wrong return type. Check for mismatch.
#[test]
fn test_impl_wrong_method_signature() {
    let result = check_source(
        "interface Printable do\n  fn to_string(self) -> String\nend\n\
         impl Printable for Int do\n  fn to_string(self) -> Int do\n    42\n  end\nend",
    );
    assert_has_error(
        &result,
        |e| {
            matches!(
                e,
                TypeError::TraitMethodSignatureMismatch { .. } | TypeError::Mismatch { .. }
            )
        },
        "TraitMethodSignatureMismatch or Mismatch",
    );
}

// ── Where clauses ────────────────────────────────────────────────────

/// 5. Function with where clause called with satisfying type.
///    Note: Mesh uses `::` for type annotations in params (not `:`).
#[test]
fn test_where_clause_satisfied() {
    let result = check_source(
        "interface Printable do\n  fn to_string(self) -> String\nend\n\
         impl Printable for Int do\n  fn to_string(self) -> String do\n    \"int\"\n  end\nend\n\
         fn show<T>(x :: T) -> String where T: Printable do\n  to_string(x)\nend\n\
         show(42)",
    );
    assert_result_type(&result, Ty::string());
}

/// 6. Call with type lacking required impl.
#[test]
fn test_where_clause_unsatisfied() {
    let result = check_source(
        "interface Printable do\n  fn to_string(self) -> String\nend\n\
         fn show<T>(x :: T) -> String where T: Printable do\n  to_string(x)\nend\n\
         show(true)",
    );
    assert_has_error(
        &result,
        |e| matches!(e, TypeError::TraitNotSatisfied { .. }),
        "TraitNotSatisfied",
    );
}

#[test]
fn declared_bounds_follow_compound_signature_types() {
    let prelude = r#"
interface Label do
  fn label(self) -> String
end
impl Label for String do
  fn label(self) -> String = self
end
impl Label for Bool do
  fn label(self) -> String = "bool"
end
fn count<T>(xs :: List<T>) -> Int where T: Label = List.length(xs)
fn nested<T>(x :: (Int, Option<List<T>>)) -> Int where T: Label = 7
fn direct<T>(x :: T) -> Int where T: Label = 1
fn empty<T>() -> List<T> where T: Label = []
fn forward<T>(xs :: List<T>) -> Int where T: Label = count(xs)
fn apply(f, x) = f(x)
"#;
    for (body, call) in [
        ("count([1])", "count([1])"),
        ("nested((1, Some([1])))", "nested((1, Some([1])))"),
        ("direct(1)", "direct(1)"),
        ("let xs :: List<Int> = empty()", "empty()"),
        ("forward([1])", "forward([1])"),
        ("apply(count, [1])", "count"),
        ("count([\"ok\"])\n  count([1])", "count([1])"),
    ] {
        let source = format!("{prelude}fn main() do\n  {body}\nend\n");
        let result = check_source(&source);
        assert_eq!(result.errors.len(), 1, "{body}: {:?}", result.errors);
        let error = &result.errors[0];
        assert!(
            matches!(error, TypeError::TraitNotSatisfied { ty, trait_name, .. }
                if *ty == Ty::int() && trait_name == "Label"),
            "{body}: {error:?}"
        );
        let span = error.span().expect("call span");
        assert_eq!(
            &source[u32::from(span.start()) as usize..u32::from(span.end()) as usize],
            call,
            "{body}"
        );
        assert!(u32::from(span.start()) as usize >= prelude.len(), "{body}");
    }
    let bad_forward = format!("{prelude}fn unbounded<T>(xs :: List<T>) -> Int = count(xs)");
    assert_has_error(
        &check_source(&bad_forward),
        |e| {
            matches!(e, TypeError::UnboundedTypeParam { param, trait_name, .. }
            if param == "T" && trait_name == "Label")
        },
        "nested call must require the bound of its caller",
    );
    let good = format!(
        "{prelude}fn main() do\n  count([\"a\"])\n  count([true])\n  nested((1, Some([\"a\"])))\n  direct(true)\n  let xs :: List<String> = empty()\n  forward(xs)\n  apply(count, [true])\nend"
    );
    let result = check_source(&good);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
}

#[test]
fn inferred_callers_keep_declared_bounds_inside_parameter_types() {
    let prelude = r#"
interface Label do
  fn label(self) -> String
end
impl Label for String do
  fn label(self) -> String = self
end
fn count<T>(xs :: List<T>) -> Int where T: Label = List.length(xs)
fn relay(xs) = count(xs)
"#;
    let bad = format!("{prelude}fn main() do relay([1]) end");
    let result = check_source(&bad);
    assert_eq!(result.errors.len(), 1, "{:?}", result.errors);
    let error = &result.errors[0];
    assert!(
        matches!(error, TypeError::TraitNotSatisfied { ty, trait_name, .. }
        if *ty == Ty::int() && trait_name == "Label"),
        "{error:?}"
    );
    let span = error.span().expect("call span");
    assert_eq!(
        &bad[u32::from(span.start()) as usize..u32::from(span.end()) as usize],
        "relay([1])"
    );
    let good = format!("{prelude}fn main() do relay([\"ok\"]) end");
    let result = check_source(&good);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
}

const SIGNATURE_LABEL: &str = r#"
interface Label do
  fn label(self) -> String
end
impl Label for String do
  fn label(self) -> String = self
end
impl Label for Bool do
  fn label(self) -> String = "bool"
end
fn label_check<T>(x :: T) -> Int where T: Label = 1
fn count<T>(xs :: List<T>) -> Int where T: Label = List.length(xs)
fn empty<T>() -> List<T> where T: Label = []
"#;

fn assert_signature_bound_case(
    defs: &str,
    good: &str,
    bad: &str,
    call: &str,
    ty: Ty,
    trait_name: &str,
) {
    let prelude = format!("{SIGNATURE_LABEL}{defs}\n");
    let source = |body| format!("{prelude}fn main() do\n  {body}\nend\n");
    let valid = check_source(&source(good));
    assert!(valid.errors.is_empty(), "{good}: {:?}", valid.errors);
    let invalid = source(bad);
    let result = check_source(&invalid);
    assert_eq!(result.errors.len(), 1, "{bad}: {:?}", result.errors);
    let error = &result.errors[0];
    assert!(
        matches!(error, TypeError::TraitNotSatisfied { ty: actual, trait_name: actual_trait, .. }
            if *actual == ty && actual_trait == trait_name),
        "{bad}: {error:?}"
    );
    let span = error.span().expect("call span");
    let start = u32::from(span.start()) as usize;
    let end = u32::from(span.end()) as usize;
    assert!(start >= prelude.len(), "{bad}: {error:?}");
    assert_eq!(&invalid[start..end], call, "{bad}");
}

#[test]
fn inferred_tuple_bounds_follow_element_roles() {
    assert_signature_bound_case(
        "fn double_first(p) do let a = Tuple.first(p)\n a + a end",
        "double_first((1, \"hello\"))",
        "double_first((\"hello\", 1))",
        "double_first((\"hello\", 1))",
        Ty::string(),
        "Add",
    );
    let defs = r#"
fn first_label(p) = label_check(Tuple.first(p))
fn second_label(p) = label_check(Tuple.second(p))
fn nth_label(p) = label_check(Tuple.nth(p, 1))
fn nested(p) = first_label(Tuple.second(p))
fn extend_row(p) do
  let third = Tuple.nth(p, 2)
  second_label(p)
end
"#;
    for (good, bad) in [
        ("first_label((\"ok\", 1))", "first_label((1, \"ok\"))"),
        ("second_label((1, \"ok\"))", "second_label((\"ok\", 1))"),
        (
            "second_label((1, \"ok\", 1))",
            "second_label((1, 1, \"ok\"))",
        ),
        ("nth_label((1, \"ok\", 1))", "nth_label((1, 1, \"ok\"))"),
        ("nested((1, (\"ok\", 1)))", "nested((1, (1, \"ok\")))"),
        ("extend_row((1, \"ok\", 1))", "extend_row((1, 1, \"ok\"))"),
    ] {
        assert_signature_bound_case(defs, good, bad, bad, Ty::int(), "Label");
    }
}

#[test]
fn inferred_result_and_returned_callable_bounds_survive() {
    let defs = r#"
fn relay() = empty()
fn relay2() = relay()
fn declared_result<T>() -> List<T> where T: Label = relay2()
fn early(flag) do
  if flag do
    return relay()
  end
  []
end
fn make_counter() = fn xs -> count(xs) end
fn make_named() = count
"#;
    for (good, bad, call) in [
        (
            "let xs :: List<String> = relay()",
            "let xs :: List<Int> = relay()",
            "relay()",
        ),
        (
            "let xs :: List<Bool> = relay2()",
            "let xs :: List<Int> = relay2()",
            "relay2()",
        ),
        (
            "let xs :: List<String> = declared_result()",
            "let xs :: List<Int> = declared_result()",
            "declared_result()",
        ),
        (
            "let xs :: List<String> = early(true)",
            "let xs :: List<Int> = early(true)",
            "early(true)",
        ),
        (
            "let f = make_counter()\n f([\"ok\"])",
            "let f = make_counter()\n f([1])",
            "make_counter()",
        ),
        (
            "make_counter()([true])",
            "make_counter()([1])",
            "make_counter()",
        ),
        (
            "let f = make_named()\n f([true])",
            "let f = make_named()\n f([1])",
            "make_named()",
        ),
    ] {
        assert_signature_bound_case(defs, good, bad, call, Ty::int(), "Label");
    }
    let good = format!("{SIGNATURE_LABEL}{defs}fn main() do\n let a :: List<String> = relay2()\n let b :: List<Bool> = relay2()\n let f = count\n f([\"ok\"])\n f([true])\nend");
    let result = check_source(&good);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let wrong = format!(
        "{SIGNATURE_LABEL}{defs}fn main() do\n let x :: String = make_counter()([\"ok\"])\nend"
    );
    let result = check_source(&wrong);
    assert_eq!(result.errors.len(), 1, "{:?}", result.errors);
    assert!(matches!(result.errors[0], TypeError::Mismatch { .. }));
}

#[test]
fn later_clause_annotations_publish_declared_bounds() {
    let defs = r#"
fn count_nonempty<T>([]) -> Int where T: Label = 0
fn count_nonempty(xs :: List<T>) = List.length(xs)
fn relay_clause(xs) = count_nonempty(xs)
"#;
    for (good, bad, call) in [
        (
            "count_nonempty([\"a\"])\n count_nonempty([true])",
            "count_nonempty([1])",
            "count_nonempty([1])",
        ),
        (
            "let xs :: List<String> = []\n count_nonempty(xs)",
            "let xs :: List<Int> = []\n count_nonempty(xs)",
            "count_nonempty(xs)",
        ),
        (
            "relay_clause([true])",
            "relay_clause([1])",
            "relay_clause([1])",
        ),
    ] {
        assert_signature_bound_case(defs, good, bad, call, Ty::int(), "Label");
    }
    let repeated = defs.replace("fn count_nonempty(xs", "fn count_nonempty<T>(xs");
    assert_signature_bound_case(
        &repeated,
        "count_nonempty([true])",
        "count_nonempty([1])",
        "count_nonempty([1])",
        Ty::int(),
        "Label",
    );
    let warning = check_source(&format!(
        "{SIGNATURE_LABEL}{repeated}fn main() do count_nonempty([true]) end"
    ));
    assert!(warning.warnings.iter().any(|w| matches!(w, TypeError::NonFirstClauseAnnotation { what, .. } if what == "generic parameters")));
    let bad = format!(
        "{SIGNATURE_LABEL}{defs}fn unbounded<T>(xs :: List<T>) -> Int = count_nonempty(xs)"
    );
    let result = check_source(&bad);
    assert_eq!(result.errors.len(), 1, "{:?}", result.errors);
    assert!(
        matches!(&result.errors[0], TypeError::UnboundedTypeParam { param, trait_name, .. } if param == "T" && trait_name == "Label")
    );
}

#[test]
fn final_signature_bounds_preserve_polymorphic_function_values_and_other_roles() {
    let defs = r#"
fn repeated<T, U>(x :: List<T>, y :: T, z :: U) -> T where T: Label = y
fn second<A, B>(x :: (A, B)) -> Int where B: Label = 1
fn empty_relay() = empty()
fn via<T>(xs :: List<T>) -> Int where T: Label = count(xs)
"#;
    for (good, bad, call) in [
        (
            "repeated([\"ok\"], \"yes\", 1)",
            "repeated([1], 1, \"yes\")",
            "repeated([1], 1, \"yes\")",
        ),
        (
            "second((1, \"ok\"))",
            "second((\"ok\", 1))",
            "second((\"ok\", 1))",
        ),
        (
            "let f = count\n f([\"ok\"])\n f([true])",
            "let f = count\n f([\"ok\"])\n f([1])",
            "count",
        ),
        ("[\"ok\"] |> via", "[1] |> via", "via"),
        (
            "let xs :: List<Bool> = empty_relay()",
            "let xs :: List<Int> = empty_relay()",
            "empty_relay()",
        ),
    ] {
        assert_signature_bound_case(defs, good, bad, call, Ty::int(), "Label");
    }
    let source = format!("{SIGNATURE_LABEL}{defs}fn unbounded<T>() -> List<T> = empty_relay()");
    let result = check_source(&source);
    assert_eq!(result.errors.len(), 1, "{:?}", result.errors);
    assert!(
        matches!(&result.errors[0], TypeError::UnboundedTypeParam { param, trait_name, .. } if param == "T" && trait_name == "Label")
    );

    let source = format!(
        "{SIGNATURE_LABEL}fn early_concrete(flag) do\n  if flag do return empty() end\n  [1]\nend"
    );
    let result = check_source(&source);
    assert_eq!(result.errors.len(), 1, "{:?}", result.errors);
    assert!(
        matches!(&result.errors[0], TypeError::TraitNotSatisfied { ty, trait_name, .. } if *ty == Ty::int() && trait_name == "Label")
    );
    let span = result.errors[0].span().unwrap();
    assert_eq!(
        &source[u32::from(span.start()) as usize..u32::from(span.end()) as usize],
        "empty()"
    );
}

/// 7. Multiple constraints on same type param.
#[test]
fn test_multiple_where_constraints() {
    let result = check_source(
        "interface Printable do\n  fn to_string(self) -> String\nend\n\
         interface Debuggable do\n  fn debug(self) -> String\nend\n\
         impl Printable for Int do\n  fn to_string(self) -> String do\n    \"int\"\n  end\nend\n\
         impl Debuggable for Int do\n  fn debug(self) -> String do\n    \"dbg:int\"\n  end\nend\n\
         fn show_debug<T>(x :: T) -> String where T: Printable, T: Debuggable do\n  to_string(x)\nend\n\
         show_debug(42)",
    );
    assert_result_type(&result, Ty::string());
}

// ── Compiler-known traits for operators ──────────────────────────────

/// 8. `1 + 2` -> Int (via Add trait for Int).
#[test]
fn test_add_trait_int() {
    let result = check_source("1 + 2");
    assert_result_type(&result, Ty::int());
}

/// 9. `1.0 + 2.0` -> Float (via Add trait for Float).
#[test]
fn test_add_trait_float() {
    let result = check_source("1.0 + 2.0");
    assert_result_type(&result, Ty::float());
}

/// 10. `"a" + "b"` fails (no Add for String).
#[test]
fn test_add_trait_string_fails() {
    let result = check_source("\"a\" + \"b\"");
    assert_has_error(
        &result,
        |e| {
            matches!(
                e,
                TypeError::TraitNotSatisfied { .. } | TypeError::Mismatch { .. }
            )
        },
        "TraitNotSatisfied or Mismatch (no Add for String)",
    );
}

/// 11. `1 == 2` -> Bool (via Eq trait).
#[test]
fn test_eq_trait() {
    let result = check_source("1 == 2");
    assert_result_type(&result, Ty::bool());
}

/// 12. `1 < 2` -> Bool (via Ord trait).
#[test]
fn test_ord_trait() {
    let result = check_source("1 < 2");
    assert_result_type(&result, Ty::bool());
}

// ── Trait method dispatch ────────────────────────────────────────────

/// 13. Call trait method on concrete type with registered impl.
#[test]
fn test_trait_method_call() {
    let interface = "interface Printable do\n  fn to_string(self) -> String\nend\n\
         impl Printable for Int do\n  fn to_string(self) -> String do\n    \"int\"\n  end\nend\n";
    // Display and Printable both give Int a `to_string`: a bare call, like
    // `42.to_string()`, is ambiguous, and naming the interface resolves it.
    let result = check_source(&format!("{interface}to_string(42)"));
    assert_has_error(
        &result,
        |e| matches!(e, TypeError::AmbiguousMethod { .. }),
        "AmbiguousMethod",
    );
    let result = check_source(&format!("{interface}Printable.to_string(42)"));
    assert_result_type(&result, Ty::string());
}

/// In an impl, `-> Self` is the implementing type: it was left as `Self`,
/// so the body (`Size { ... }`) mismatched and callers saw a type `Self`
/// with no fields.
#[test]
fn impl_method_self_is_the_implementing_type() {
    let result = check_source(
        "interface Growable do\n  fn grow(self) -> Self\nend\n\nstruct Size do\n  n :: Int\nend\n\nimpl Growable for Size do\n  fn grow(self) -> Self do\n    Size { n: self.n + 1 }\n  end\nend\n\nfn main() do\n  let s = Size { n: 1 }\n  s.grow().n\nend\n",
    );
    assert!(result.errors.is_empty(), "{:?}", result.errors);
}

/// `Iter<T>` is the pipeline type `Iter.*` returns; naming it in an
/// annotation was E0069 "unknown type".
#[test]
fn iter_is_a_known_type_in_annotations() {
    let result = check_source(
        "fn evens(xs :: List<Int>) -> Iter<Int> do\n  Iter.filter(Iter.from(xs), fn x -> x % 2 == 0 end)\nend\n",
    );
    assert!(result.errors.is_empty(), "{:?}", result.errors);
}

/// `describe`, `test`, `setup` and `teardown` are test-DSL builtins in every
/// file; a bare call of an interface method with one of those names reached
/// the builtin ("expected 2 argument(s), found 1").
#[test]
fn interface_methods_may_share_a_test_dsl_name() {
    let result = check_source(
        "interface Describe do\n  fn describe(self) -> String\nend\n\nstruct P do\n  x :: Int\nend\n\nimpl Describe for P do\n  fn describe(self) -> String do\n    \"p\"\n  end\nend\n\nfn main() do\n  let p = P { x: 1 }\n  describe(p)\nend\n",
    );
    assert!(result.errors.is_empty(), "{:?}", result.errors);
}

/// What an interpolation or operator needs of its operand is checked in an
/// actor's body and in a multi-clause function as in any other function:
/// it went unchecked there, and code generation failed with no location.
#[test]
fn operand_traits_are_checked_outside_single_clause_functions() {
    for src in [
        "struct Box do\n  n :: Int\nend\n\nactor shower() do\n  receive do\n    n -> println(\"#{Box { n: n }}\")\n  end\nend\n\nfn main() do\n  let pid = spawn(shower)\n  send(pid, 1)\nend\n",
        "struct Box do\n  n :: Int\nend\n\nfn show(0) = \"zero\"\nfn show(n) = \"#{Box { n: n }}\"\n\nfn main() do\n  println(show(1))\nend\n",
    ] {
        let result = check_source(src);
        assert_has_error(
            &result,
            box_lacks_display,
            src,
        );
    }
}

/// What a function's body needs of a parameter it leaves generic is
/// required of the argument however the call is written: piped (`|>`,
/// `|N>`, a bare `|> f`) as well as direct, and of a function written
/// `fn f(x) = ...` as of one with a `do` body. Pipes and the `=` form let a
/// `Box` with no `Display` through to code generation.
#[test]
fn a_parameters_inferred_bounds_hold_for_every_call_form() {
    let prelude = "struct Box do\n  n :: Int\nend\n\nfn show_block(x) do\n  \"#{x}\"\nend\n\nfn show_eq(x) = \"#{x}\"\n\nfn pair(a, x) do\n  \"#{a} #{x}\"\nend\n\n";
    for call in [
        "show_block(b)",
        "b |> show_block()",
        "b |> show_block",
        "show_eq(b)",
        "b |> show_eq",
        "1 |2> pair(b)",
        "b |> String.from()",
    ] {
        let src =
            format!("{prelude}fn main() do\n  let b = Box {{ n: 1 }}\n  println({call})\nend\n");
        let result = check_source(&src);
        assert_has_error(&result, box_lacks_display, call);
    }
    let fine = format!(
        "{prelude}fn main() do\n  println(1 |> show_eq())\n  println(2 |2> pair(\"a\"))\nend\n"
    );
    assert!(check_source(&fine).errors.is_empty());
}

#[test]
fn signature_bounds_follow_the_resolved_lexical_binding() {
    let defs = SIGNATURE_LABEL.replace("fn count<T>", "pub fn count<T>");
    for (shadow, body) in [
        ("let count = fn x -> x end", "count(1)"),
        ("let count = fn x -> x end", "let f = count\n f(1)"),
        ("let count = fn xs -> List.length(xs) end", "count([1])"),
        ("let (count, _) = (fn x -> x end, 0)", "count(1)"),
    ] {
        let src = format!("{defs}{shadow}\nfn main() do {body} end\n");
        let parsed = mesh_parser::parse(&src);
        let result = mesh_typeck::check(&parsed);
        assert!(result.errors.is_empty(), "{shadow}: {:?}", result.errors);
        // The public function's signature is independent of its lexical shadow.
        let exports = mesh_typeck::collect_exports(&parsed, &result);
        assert!(exports.function_constraints.contains_key("count"));
    }
    assert_signature_bound_case(
        "",
        "let count = fn x -> x end\n count(1)",
        "count([1])",
        "count([1])",
        Ty::int(),
        "Label",
    );
}

#[test]
fn signature_bounds_follow_the_resolved_import_binding() {
    let mut imports = ImportContext::empty();
    let bounded = mesh_parser::parse(&format!(
        "{SIGNATURE_LABEL}pub fn length<T>(xs :: List<T>) -> Int where T: Label = List.length(xs)\npub fn worker<T>(xs :: List<T>) -> Int where T: Label = List.length(xs)"
    ));
    let unbounded = mesh_parser::parse(
        "pub fn length(x :: Int) -> Int = x\npub fn worker(x :: Int) -> Int = x",
    );
    for (path, module) in [("One.Bounds", &bounded), ("Two.Bounds", &unbounded)] {
        let result = mesh_typeck::check(module);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        imports.module_exports.insert(
            path.into(),
            ModuleExports::new(path.into(), &mesh_typeck::collect_exports(module, &result)),
        );
    }
    for source in [
        "from One.Bounds import length\nfrom String import length\nfn main() do length(\"hi\") end",
        "from One.Bounds import length\nfrom Two.Bounds import length\nfn main() do length(1) end",
        "import One.Bounds\nimport Two.Bounds\nfn main() do Bounds.length(1) end",
        "from One.Bounds import length\nlet length = fn x -> x end\nfn main() do length(1) end",
        "from One.Bounds import worker\nactor worker(n :: Int) do n end\nfn main() do worker(1) end",
        "from One.Bounds import length\nfn length(xs) = List.length(xs)\nfn main() do length([1]) end",
        "import One.Bounds\nfrom One.Bounds import length\nfn length(x :: Int) -> Int = x\nfn main() do length(1)\n Bounds.length([\"ok\"]) end",
        "from Two.Bounds import length\nfrom One.Bounds import length\nfn main() do length([\"ok\"]) end",
        "import Two.Bounds\nimport One.Bounds\nfn main() do Bounds.length([\"ok\"]) end",
    ] {
        // The import itself carries its exported trait registry in a project;
        // these synthetically supplied modules only exercise name resolution.
        let source = format!("{SIGNATURE_LABEL}{source}");
        let result = mesh_typeck::check_with_imports(&mesh_parser::parse(&source), &imports);
        assert!(result.errors.is_empty(), "{source}: {:?}", result.errors);
    }
    for (prefix, call) in [
        (
            "import One.Bounds\nfrom One.Bounds import length\nfrom String import length",
            "Bounds.length([1])",
        ),
        (
            "from Two.Bounds import length\nfrom One.Bounds import length",
            "length([1])",
        ),
        ("import Two.Bounds\nimport One.Bounds", "Bounds.length([1])"),
    ] {
        let source = format!("{SIGNATURE_LABEL}{prefix}\nfn main() do {call} end");
        let result = mesh_typeck::check_with_imports(&mesh_parser::parse(&source), &imports);
        assert_eq!(result.errors.len(), 1, "{source}: {:?}", result.errors);
        let error = &result.errors[0];
        assert!(
            matches!(error, TypeError::TraitNotSatisfied { ty, trait_name, .. }
            if *ty == Ty::int() && trait_name == "Label"),
            "{error:?}"
        );
        let span = error.span().expect("call span");
        let start = u32::from(span.start()) as usize;
        let end = u32::from(span.end()) as usize;
        assert_eq!(&source[start..end], call);
    }
}

#[test]
fn signature_annotation_generics_stay_in_their_inline_module() {
    let valid = r#"
module Bounds do
  pub fn count_nonempty<T>([]) -> Int where T: Label = 0
  fn count_nonempty(xs :: List<T>) = List.length(xs)
end
"#;
    let source = format!("{SIGNATURE_LABEL}{valid}");
    let result = check_source(&source);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let invalid = format!(
        "{SIGNATURE_LABEL}{}",
        valid.replace("List<T>", "List<Misspelled>")
    );
    let result = check_source(&invalid);
    assert_eq!(result.errors.len(), 1, "{:?}", result.errors);
    assert!(
        matches!(&result.errors[0], TypeError::UnknownType { name, .. } if name == "Misspelled")
    );
}

/// An imported function requires of its callers' arguments what it would
/// of calls in its own module: its where-clause and the bounds its body
/// infers. Neither crossed the module boundary, and a `Box` with no
/// `Display` was interpolated anyway.
#[test]
fn an_imported_functions_requirements_hold_for_its_callers() {
    let util = mesh_parser::parse(
        "pub fn show(x) do\n  \"#{x}\"\nend\n\npub fn show_eq(x) = \"#{x}\"\n\npub fn show_where<T>(x :: T) -> String where T: Display do\n  \"#{x}\"\nend\n",
    );
    let exports = mesh_typeck::collect_exports(&util, &mesh_typeck::check(&util));
    let mut imports = ImportContext::empty();
    imports
        .module_exports
        .insert("Util".into(), ModuleExports::new("Util".into(), &exports));
    let check = |body: &str| {
        let src = format!("import Util\nfrom Util import show\n\nstruct Box do\n  n :: Int\nend\n\nfn main() do\n  let b = Box {{ n: 1 }}\n  {body}\nend\n");
        mesh_typeck::check_with_imports(&mesh_parser::parse(&src), &imports)
    };
    for call in [
        "show(b)",
        "Util.show(b)",
        "b |> Util.show()",
        "Util.show_eq(b)",
        "Util.show_where(b)",
    ] {
        assert_has_error(&check(&format!("println({call})")), box_lacks_display, call);
    }
    let fine = check("println(show(1))\n  println(Util.show_where(b.n))");
    assert!(fine.errors.is_empty(), "{:?}", fine.errors);
}

/// A named function passed as a value requires of whatever its parameters
/// become what a call of it would: its where-clause and the bounds its body
/// infers. Passed to `apply` or `List.map`, or bound with `let` and
/// called, `show_block` interpolated a `Box` with no `Display`, or code
/// generation failed with no location.
/// A parameter that shadows the function is a value of its own.
#[test]
fn a_function_used_as_a_value_keeps_its_requirements() {
    let prelude = "struct Box do\n  n :: Int\nend\n\nfn show_block(x) do\n  \"#{x}\"\nend\n\nfn show_where<T>(x :: T) -> String where T: Display do\n  \"shown\"\nend\n\nfn apply(f, x) do\n  f(x)\nend\n\n";
    for body in [
        "apply(show_block, b)",
        "apply(show_where, b)",
        "List.map([b], show_block)",
        "show_where(b)",
        "let f = show_block\n  f(b)",
        "let f = show_block\n  let g = f\n  g(b)",
    ] {
        let src = format!("{prelude}fn main() do\n  let b = Box {{ n: 1 }}\n  {body}\nend\n");
        assert_has_error(&check_source(&src), box_lacks_display, body);
    }
    let shadowed = format!("{prelude}fn g(show_block, b) do\n  show_block(b)\nend\n\nfn main() do\n  g(fn(x) -> x.n end, Box {{ n: 1 }})\nend\n");
    let result = check_source(&shadowed);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
}

/// A where-clause holds for a function written `fn f<T>(x :: T) = ...`:
/// its parameters' annotations were ignored, so no argument was checked
/// against the clause.
#[test]
fn a_where_clause_holds_for_an_expression_bodied_function() {
    let src = "struct Box do\n  n :: Int\nend\n\nfn show<T>(x :: T) -> String where T: Display = \"shown\"\n\nfn main() do\n  show(Box { n: 1 })\nend\n";
    assert_has_error(&check_source(src), box_lacks_display, "show(Box)");
}

/// A method is compiled once, for the type it is implemented for, so a
/// parameter whose type nothing fixes cannot be compiled: `label(self, x)`
/// read a `Box` argument as `()`, and an `Int` one failed in LLVM. A type
/// the body fixes, or an annotation, is enough.
#[test]
fn a_method_parameter_needs_a_type() {
    let prelude = "struct Wrap do\n  tag :: String\nend\n\ninterface Labeler do\n  fn label(self, x) -> String\nend\n\n";
    let open = format!("{prelude}impl Labeler for Wrap do\n  fn label(self, x) -> String do\n    \"#{{self.tag}}: #{{x}}\"\n  end\nend\n\nfn main() do\n  println(Wrap {{ tag: \"t\" }}.label(5))\nend\n");
    let result = check_source(&open);
    assert!(
        result.errors.iter().any(|error| matches!(
            error,
            TypeError::UntypedMethodParam { method, param, .. } if method == "label" && param == "x"
        )),
        "{:?}",
        result.errors
    );
    for body in [
        "x :: Int) -> String do\n    \"#{self.tag}: #{x}\"",
        "x) -> String do\n    \"#{self.tag}: #{x + 1}\"",
    ] {
        let typed = format!("{prelude}impl Labeler for Wrap do\n  fn label(self, {body}\n  end\nend\n\nfn main() do\n  println(Wrap {{ tag: \"t\" }}.label(5))\nend\n");
        let result = check_source(&typed);
        assert!(result.errors.is_empty(), "{body}: {:?}", result.errors);
    }
}

/// A struct's name is no value: `let x = Wrap` and `Wrap.tag` type checked
/// as a `Wrap` value and failed in code generation, and `Wrap.label(5)` in
/// LLVM. An instance method named on the type takes the value first, as
/// one named on its interface does: `Wrap.label(w, 5)` said "expected 2
/// argument(s), found 3".
#[test]
fn a_type_is_not_a_value_but_names_its_methods() {
    let prelude = "struct Wrap do\n  tag :: String\nend\n\ninterface Labeler do\n  fn label(self, x :: Int) -> String\nend\n\nimpl Labeler for Wrap do\n  fn label(self, x :: Int) -> String do\n    \"#{self.tag}: #{x}\"\n  end\nend\n\n";
    let check = |body: &str| {
        check_source(&format!(
            "{prelude}fn main() do\n  let w = Wrap {{ tag: \"t\" }}\n  {body}\nend\n"
        ))
    };
    let not_value = check("let x = Wrap\n  x");
    assert!(
        not_value.errors.iter().any(|error| matches!(
            error,
            TypeError::TypeNotValue { name, .. } if name == "Wrap"
        )),
        "{:?}",
        not_value.errors
    );
    for body in ["Wrap.tag", "Wrap.label(5)"] {
        assert!(!check(body).errors.is_empty(), "{body}");
    }
    for body in [
        "Wrap.label(w, 5)",
        "w |> Wrap.label(5)",
        "w |> Labeler.label(5)",
        "5 |2> Wrap.label(w)",
    ] {
        let result = check(body);
        assert!(result.errors.is_empty(), "{body}: {:?}", result.errors);
    }
}

/// An interface's default method is compiled for each implementing type,
/// so it needs its parameters' types as an impl's method does: `times`
/// failed LLVM verification ("Call parameter type does not match").
#[test]
fn a_default_method_parameter_needs_a_type() {
    let src = "interface Greeter do\n  fn name(self) -> String\n  fn greet(self, greeting :: String, times) -> String do\n    \"#{greeting} #{self.name()} x#{times}\"\n  end\nend\n\nfn main() do\n  nil\nend\n";
    let result = check_source(src);
    assert!(
        result.errors.iter().any(|error| matches!(
            error,
            TypeError::UntypedMethodParam { method, param, .. } if method == "greet" && param == "times"
        )),
        "{:?}",
        result.errors
    );
    let typed = check_source(&src.replace("times)", "times :: Int)"));
    assert!(typed.errors.is_empty(), "{:?}", typed.errors);
}

/// A default method written without a return type returns what its body
/// does, as if written: calling it on an implementing type has that type
/// ("the return type of method `greet` on `Person` is not known"), and so
/// does one returning `Self`, as the implementing type.
#[test]
fn a_default_method_returns_what_its_body_does() {
    let src = "interface Greeter do\n  fn name(self) -> String\n  fn greet(self) do\n    \"hello #{self.name()}\"\n  end\n  fn me(self) do\n    self\n  end\nend\n\n\
struct Person do\n  who :: String\nend\n\n\
impl Greeter for Person do\n  fn name(self) -> String do\n    self.who\n  end\nend\n\n\
struct Robot do\n  id :: Int\nend\n\n\
impl Greeter for Robot do\n  fn name(self) -> String do\n    \"robot\"\n  end\n  fn greet(self) -> String do\n    \"beep\"\n  end\nend\n\n\
fn main() do\n  let p = Person { who: \"ada\" }\n  let n :: Int = String.length(p.greet())\n  p.me().who\nend\n";
    let result = check_source(src);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
}

/// An operator needs its trait of a known operand type: `<` Ord, `+` Add,
/// unary `-` Neg. A struct deriving nothing has none of them, and `Bool`
/// cannot be added or negated.
#[test]
fn operators_need_their_traits_of_known_types() {
    let prelude = "struct Box do\n  n :: Int\nend deriving()\n\n";
    for (body, trait_name) in [
        ("Box { n: 1 } < Box { n: 2 }", "Ord"),
        ("true + false", "Add"),
        ("-true", "Neg"),
        ("-Box { n: 1 }", "Neg"),
    ] {
        let result = check_source(&format!("{prelude}fn main() do\n  {body}\nend\n"));
        assert_has_error(
            &result,
            |error| matches!(error, TypeError::TraitNotSatisfied { trait_name: found, .. } if found == trait_name),
            body,
        );
    }
}

/// A method two interfaces give one type is ambiguous called on a value,
/// as it is called bare or through the type: the interface must be named.
#[test]
fn a_method_two_interfaces_provide_is_ambiguous_on_a_value() {
    let src = "interface A do\n  fn hello(self) -> String\nend\n\ninterface B do\n  fn hello(self) -> String\nend\n\nstruct Cat do\n  n :: Int\nend\n\nimpl A for Cat do\n  fn hello(self) -> String do\n    \"a\"\n  end\nend\n\nimpl B for Cat do\n  fn hello(self) -> String do\n    \"b\"\n  end\nend\n\nfn main() do\n  Cat { n: 1 }.hello()\nend\n";
    assert_has_error(
        &check_source(src),
        |error| matches!(error, TypeError::AmbiguousMethod { method_name, .. } if method_name == "hello"),
        "AmbiguousMethod",
    );
}

/// Failover is automatic: `Continuity.promote()` is refused, not an unknown
/// function of the module.
#[test]
fn manual_continuity_promotion_is_refused() {
    assert_has_error(
        &check_source("fn main() do\n  Continuity.promote()\nend\n"),
        |error| matches!(error, TypeError::ManualContinuityPromotionDisabled { .. }),
        "ManualContinuityPromotionDisabled",
    );
}

/// A `for` over an `Iter<T>` binds `T`: it bound the type parameter of the
/// iterator handle's impl, and `v + 1.0` was E0006.
#[test]
fn a_for_over_an_iterator_binds_its_element_type() {
    for (iterable, body, expected) in [
        ("Iter.from([1.0, 2.0])", "v + 1.0", Ty::list(Ty::float())),
        (
            "Iter.from([\"a\"]) |> Iter.map(fn s -> String.length(s) end)",
            "v * 2",
            Ty::list(Ty::int()),
        ),
        (
            "Iter.from([1.5]) |> Iter.filter(fn x -> x > 1.0 end)",
            "v / 2.0",
            Ty::list(Ty::float()),
        ),
        (
            "Iter.from([\"a\"]) |> Iter.enumerate()",
            "v",
            Ty::list(Ty::Tuple(vec![Ty::int(), Ty::string()])),
        ),
    ] {
        let result = check_source(&format!(
            "fn main() do\n  for v in {iterable} do\n    {body}\n  end\nend\n"
        ));
        assert_result_type(&result, Ty::fun(vec![], expected));
    }
    let result = check_source(
        "struct Halves do\n  n :: Int\nend\n\nimpl Iterator for Halves do\n  type Item = Float\n  fn next(self) -> Float? do\n    None\n  end\nend\n\nfn main() do\n  for h in Halves { n: 1 } do\n    h + 0.5\n  end\nend\n",
    );
    assert_result_type(&result, Ty::fun(vec![], Ty::list(Ty::float())));
}

/// An impl's interface arguments are types in full: `From<(Int, Int)>` was
/// read by its names alone as `From<Int, Int>`, a duplicate of `From<Int>`,
/// and `From<List<Int>>` as `From<List>`, a duplicate of `From<List<String>>`.
#[test]
fn impl_interface_arguments_are_read_in_full() {
    let src = "struct Bag do\n  n :: Int\nend\n\n\
        impl From<(Int, Int)> for Bag do\n  fn from(p :: (Int, Int)) -> Bag do\n    let (a, b) = p\n    Bag { n: a + b }\n  end\nend\n\n\
        impl From<Int> for Bag do\n  fn from(n :: Int) -> Bag do\n    Bag { n: n }\n  end\nend\n\n\
        impl From<List<Int>> for Bag do\n  fn from(xs :: List<Int>) -> Bag do\n    Bag { n: List.length(xs) }\n  end\nend\n\n\
        impl From<List<String>> for Bag do\n  fn from(xs :: List<String>) -> Bag do\n    Bag { n: 0 - List.length(xs) }\n  end\nend\n\n\
        fn main() do\n  let t :: Bag = (4, 5).into()\n  Bag.from((4, 5)).n + Bag.from([1, 2]).n + t.n\nend\n";
    let result = check_source(src);
    assert_result_type(&result, Ty::fun(vec![], Ty::int()));
    let bag = Ty::Con(mesh_typeck::ty::TyCon::new("Bag"));
    for arg in [
        Ty::Tuple(vec![Ty::int(), Ty::int()]),
        Ty::int(),
        Ty::list(Ty::int()),
        Ty::list(Ty::string()),
    ] {
        let found = result
            .trait_registry
            .find_impl_with_type_args("From", std::slice::from_ref(&arg), &bag)
            .map(|imp| imp.trait_type_args.clone());
        assert_eq!(found, Some(vec![arg]));
    }
    assert!(!result
        .trait_registry
        .has_impl_with_type_args("From", &[Ty::list(Ty::float())], &bag));
}

/// An impl method whose annotation leaves a type argument out (`-> List`)
/// returns what its body settles: it was registered as returning nothing
/// known, and a call of it was "no method `listed`".
#[test]
fn an_impl_method_returns_what_its_body_settles() {
    let result = check_source(
        "interface Lister do\n  fn listed(self) -> List\nend\n\nstruct Box do\n  items :: List<Int>\nend\n\nimpl Lister for Box do\n  fn listed(self) -> List do\n    self.items\n  end\nend\n\nfn main() do\n  Box { items: [1] }.listed()\nend\n",
    );
    assert_result_type(&result, Ty::fun(vec![], Ty::list(Ty::int())));
}

/// An iterator handle's name in an annotation is `Iter`, its element type
/// inferred: `-> ListIterator` was a type of its own with no element type,
/// so `Iter.next`, `List.collect` and a `for` over it read `()` or bits.
#[test]
fn an_iterator_handle_name_is_an_iter_of_inferred_elements() {
    let floats = "fn floats() -> ListIterator do\n  Iter.from([1.0, 2.0])\nend\n\n";
    for (body, expected) in [
        ("Iter.next(floats())", Ty::option(Ty::float())),
        ("floats() |> List.collect()", Ty::list(Ty::float())),
        (
            "for v in floats() do\n    v + 0.5\n  end",
            Ty::list(Ty::float()),
        ),
    ] {
        let result = check_source(&format!("{floats}fn main() do\n  {body}\nend\n"));
        assert_result_type(&result, Ty::fun(vec![], expected));
    }
    for (handle, source, element) in [
        ("MapIterator", "%{\"a\" => 1}", "(String, Int)"),
        ("SetIterator", "Set.from_list([true])", "Bool"),
        ("RangeIterator", "1..3", "Int"),
    ] {
        let result = check_source(&format!(
            "fn items() -> {handle} do\n  Iter.from({source})\nend\n\nfn main() do\n  Iter.next(items())\nend\n"
        ));
        assert!(result.errors.is_empty(), "{handle}: {:?}", result.errors);
        let found = result.result_type.map(|ty| ty.to_string());
        assert_eq!(found, Some(format!("() -> Option<{element}>")), "{handle}");
    }
}

/// A user `Iterable` names its iterator `ListIterator`, as the guide's
/// example does, in its signature, through `Self.Iter`, or through an
/// interface's declared return type: its iterator yields the elements the
/// body gives it.
#[test]
fn a_user_iterable_names_its_iterator_by_a_handle_name() {
    for (declared, method) in [
        ("", "fn iter(self) -> ListIterator do"),
        ("", "fn iter(self) -> Self.Iter do"),
        (
            "interface Source do\n  type Iter\n  fn iter(self) -> Self.Iter\nend\n\n",
            "fn iter(self) do",
        ),
    ] {
        let interface = if declared.is_empty() {
            "Iterable"
        } else {
            "Source"
        };
        let item = if declared.is_empty() {
            "  type Item = Int\n"
        } else {
            ""
        };
        let src = format!(
            "{declared}struct Evens do\n  items :: List<Int>\nend\n\nimpl {interface} for Evens do\n{item}  type Iter = ListIterator\n  {method}\n    Iter.from(self.items)\n  end\nend\n\nfn main() do\n  Iter.next(Evens {{ items: [2] }}.iter())\nend\n"
        );
        let result = check_source(&src);
        assert_result_type(&result, Ty::fun(vec![], Ty::option(Ty::int())));
    }
}

/// A declared type of the same name is that type, not `Iter`.
#[test]
fn a_declared_type_named_like_an_iterator_handle_is_itself() {
    let result = check_source(
        "struct MapIterator do\n  n :: Int\nend\n\nfn make() -> MapIterator do\n  MapIterator { n: 1 }\nend\n\nfn main() do\n  make().n\nend\n",
    );
    assert_result_type(&result, Ty::fun(vec![], Ty::int()));
}

/// A call through an interface (`Add.add(v, v)`) returns the receiver's
/// associated type as soon as its arguments fix the receiver, so a method
/// called on the result finds its type. It was settled only after the
/// whole program, and the method call failed with E0070.
#[test]
fn an_interface_call_result_takes_methods() {
    let result = check_source(
        "struct V do\n  x :: Int\nend\n\nimpl Add for V do\n  type Output = V\n  fn add(self, other :: V) -> V do\n    V { x: self.x + other.x }\n  end\nend\n\nfn main() do\n  let v = V { x: 2 }\n  Add.add(v, v).add(v).x\nend\n",
    );
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert_result_type(&result, Ty::fun(vec![], Ty::int()));
}

/// An interface method written without its name (a parse error) still has
/// its default body checked, under the name the interface registered it
/// by, without a panic.
#[test]
fn a_default_method_without_a_name_is_checked() {
    let result = check_source("interface Greeter do\n  fn (self) do\n    \"hi\"\n  end\nend\n");
    assert!(
        !result
            .errors
            .iter()
            .any(|e| matches!(e, TypeError::MethodReturnUnknown { .. })),
        "{:?}",
        result.errors
    );
}

const EXPORT_LABEL: &str = r#"
interface Label do
  fn label(self) -> String
end
impl Label for String do
  fn label(self) -> String = self
end
"#;

#[test]
fn exported_overload_metadata_follows_the_current_declaration() {
    let overloads = "pub fn foo<T>(xs :: List<T>) -> Int where T: Label = List.length(xs)\npub fn foo(a :: Int, b :: Int) -> Int = a + b\n";
    for (replacement, arg, expected) in [
        (
            "pub fn foo__1(xs :: List<Int>) -> Int = List.length(xs)",
            "[1]",
            Ty::list(Ty::int()),
        ),
        ("pub fn foo__1(x :: Int) -> Int = x", "1", Ty::int()),
    ] {
        let source = format!("{EXPORT_LABEL}{overloads}{replacement}\n");
        let parse = mesh_parser::parse(&source);
        assert!(parse.errors().is_empty(), "{:?}", parse.errors());
        let result = mesh_typeck::check(&parse);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let exports = mesh_typeck::collect_exports(&parse, &result);
        assert_eq!(
            exports.functions["foo__1"].ty,
            Ty::fun(vec![expected], Ty::int())
        );
        assert!(!exports.function_constraints.contains_key("foo__1"));
        assert_eq!(
            exports.function_ownership["foo__1"],
            [mesh_parser::ast::item::ParamOwnership::Move]
        );
        let local = format!("{source}fn main() do foo__1({arg})\n foo({arg}) end");
        let result = check_source(&local);
        assert!(result.errors.is_empty(), "{local}: {:?}", result.errors);

        let mut imports = ImportContext::empty();
        imports.module_exports.insert(
            "Bounds".into(),
            ModuleExports::new("Bounds".into(), &exports),
        );
        for (import, name) in [
            ("from Bounds import foo__1", "foo__1"),
            ("from Bounds import foo", "foo"),
            ("import Bounds", "Bounds.foo"),
        ] {
            let source = format!("{EXPORT_LABEL}{import}\nfn main() do {name}({arg}) end");
            let result = mesh_typeck::check_with_imports(&mesh_parser::parse(&source), &imports);
            assert!(result.errors.is_empty(), "{source}: {:?}", result.errors);
        }
    }

    // Reversing the declarations must replace the export with the bounded
    // scheme, not drop the bound for all colliding names.
    let source = format!(
        "{EXPORT_LABEL}pub fn foo__1(xs :: List<Int>) -> Int = List.length(xs)\n{overloads}"
    );
    let parse = mesh_parser::parse(&source);
    let result = mesh_typeck::check(&parse);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let exports = mesh_typeck::collect_exports(&parse, &result);
    assert!(exports.function_constraints.contains_key("foo__1"));
    let mut imports = ImportContext::empty();
    imports.module_exports.insert(
        "Bounds".into(),
        ModuleExports::new("Bounds".into(), &exports),
    );
    for (import, name) in [
        ("from Bounds import foo__1", "foo__1"),
        ("from Bounds import foo", "foo"),
        ("import Bounds", "Bounds.foo"),
    ] {
        let source = format!("{EXPORT_LABEL}{import}\nfn main() do {name}([\"ok\"]) end");
        let result = mesh_typeck::check_with_imports(&mesh_parser::parse(&source), &imports);
        assert!(result.errors.is_empty(), "{source}: {:?}", result.errors);
        let source = source.replace("[\"ok\"]", "[1]");
        let result = mesh_typeck::check_with_imports(&mesh_parser::parse(&source), &imports);
        let [error] = &result.errors[..] else {
            panic!("{source}: {:?}", result.errors)
        };
        assert!(
            matches!(error, TypeError::TraitNotSatisfied { ty, trait_name, .. }
            if *ty == Ty::int() && trait_name == "Label"),
            "{error:?}"
        );
        let span = error.span().unwrap();
        assert_eq!(
            &source[u32::from(span.start()) as usize..u32::from(span.end()) as usize],
            format!("{name}([1])")
        );
    }
}

#[test]
fn exported_metadata_replacement_preserves_duplicate_diagnostics_and_current_bounds() {
    let concat = mesh_parser::parse("pub fn count(x, y) = x <> y");
    let original = mesh_typeck::check(&concat);
    assert!(original.errors.is_empty(), "{:?}", original.errors);
    let original = mesh_typeck::collect_exports(&concat, &original);
    assert!(original.function_constraints.contains_key("count"));

    for (defs, call, rejected) in [
        (
            "pub fn count<T>(xs :: List<T>) -> Int where T: Label = List.length(xs)\nfn sep() = 0\npub fn count(xs :: List<Int>) -> Int = List.length(xs)",
            "count([1])",
            None,
        ),
        (
            "pub fn count<T>(xs :: List<T>) -> Int where T: Label = List.length(xs)\nfn sep() = 0\npub fn count(x :: Int) -> Int = x",
            "count(1)",
            None,
        ),
        (
            "pub fn count<T>(xs :: List<T>) -> Int where T: Label = List.length(xs)\nfn sep() = 0\npub fn count<T>(x :: T) -> Int where T: Display = 1",
            "count(1)",
            Some(("count(Box { n: 1 })", "Display")),
        ),
        (
            "pub fn count<T>(x :: T) -> Bytes!String where T: Label = Ok(Bytes.empty())\n@export(\"c_count\")\npub fn count(request :: Bytes) -> Bytes!String do Ok(request) end",
            "count(Bytes.empty())",
            None,
        ),
        (
            "pub fn count(x, y) = x <> y\nfn sep() = 0\npub fn count(x :: Int, y :: Int) -> Int = x + y",
            "count(1, 2)",
            None,
        ),
    ] {
        let parse = mesh_parser::parse(&format!("{EXPORT_LABEL}{defs}"));
        assert!(parse.errors().is_empty(), "{:?}", parse.errors());
        let result = mesh_typeck::check(&parse);
        assert!(matches!(&result.errors[..], [TypeError::NonConsecutiveClauses { .. }]), "{defs}: {:?}", result.errors);
        let exports = mesh_typeck::collect_exports(&parse, &result);
        assert_eq!(exports.function_constraints.contains_key("count"), rejected.is_some(), "{defs}");
        let mut imports = ImportContext::empty();
        imports.module_exports.insert("Bounds".into(), ModuleExports::new("Bounds".into(), &exports));
        let check = |call| {
            mesh_typeck::check_with_imports(&mesh_parser::parse(&format!("{EXPORT_LABEL}from Bounds import count\nstruct Box do n :: Int end\nfn main() do {call} end")), &imports)
        };
        let result = check(call);
        assert!(result.errors.is_empty(), "{defs}: {:?}", result.errors);
        if let Some((call, trait_name)) = rejected {
            let result = check(call);
            assert!(matches!(&result.errors[..], [TypeError::TraitNotSatisfied { ty, trait_name: actual, .. }]
                if ty.to_string() == "Box" && actual == trait_name), "{:?}", result.errors);
        }
    }
}

#[test]
fn proof_value_exports_have_only_their_own_metadata() {
    let proof = r#"
logic do
  pub theorem two() do Nat.succ(1) == 2 end
  proof two do refl end
  pub theorem add_zero(n :: Nat) do n + 0 == n end
  proof add_zero do refl end
  theorem private_two() do 2 == 2 end
  proof private_two do refl end
end
"#;
    let source = format!("{EXPORT_LABEL}{proof}pub fn bounded<T>(xs :: List<T>) -> Int where T: Label = List.length(xs)");
    let parse = mesh_parser::parse(&source);
    let result = mesh_typeck::check(&parse);
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let exports = mesh_typeck::collect_exports(&parse, &result);
    assert!(exports.function_constraints.contains_key("bounded"));
    assert!(!exports.functions.contains_key("private_two"));
    for name in ["two", "add_zero"] {
        assert_eq!(exports.functions[name].ty, result.proof_values[name]);
        assert!(!exports.function_constraints.contains_key(name));
        assert!(!exports.function_ownership.contains_key(name));
    }
    let mut imports = ImportContext::empty();
    imports.module_exports.insert(
        "Equalities".into(),
        ModuleExports::new("Equalities".into(), &exports),
    );
    let source = "from Equalities import two\nimport Equalities\nfn use_two() -> Proof<NatEq<2, 2>> = two\nfn use_add() -> Proof<NatEq<4, 4>> = Equalities.add_zero(4)\nfn shadow(two :: Int) -> Int = two";
    let result = mesh_typeck::check_with_imports(&mesh_parser::parse(source), &imports);
    assert!(result.errors.is_empty(), "{:?}", result.errors);

    // The existing duplicate-value rule prevents a theorem from taking the
    // place of an ordinary function in the module's scope.
    let source = format!(
        "{EXPORT_LABEL}{proof}pub fn two<T>(xs :: List<T>) -> Int where T: Label = List.length(xs)"
    );
    let parse = mesh_parser::parse(&source);
    let result = mesh_typeck::check(&parse);
    assert!(
        matches!(&result.errors[..], [TypeError::DuplicateDefinition { name, .. }] if name == "two"),
        "{:?}",
        result.errors
    );
    let exports = mesh_typeck::collect_exports(&parse, &result);
    assert!(exports.function_constraints.contains_key("two"));
    assert!(exports.function_ownership.contains_key("two"));
    assert!(!result.proof_values.contains_key("two"));
}
