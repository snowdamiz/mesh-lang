//! Every type error as `meshc` shows it, in the terminal and as JSON: one
//! of each kind (and a mismatch from each origin), so a change to how
//! errors render is a snapshot change to review.

use mesh_common::span::Span;
use mesh_diagnostics::{Code, Format, Reporter, SourceFile};
use mesh_parser::ParseError;
use mesh_typeck::error::{ConstraintOrigin, InterfaceDependencyCycle, TypeError};
use mesh_typeck::ty::{Ty, TyVar};
use rowan::TextRange;

const SOURCE: &str = "fn main() do\n  let value = compute(1, 2)\n  value + other\nend\n";

fn span(start: u32, end: u32) -> TextRange {
    TextRange::new(start.into(), end.into())
}

fn one_of_each() -> Vec<TypeError> {
    vec![
        TypeError::Mismatch {
            expected: Ty::int(),
            found: Ty::string(),
            origin: ConstraintOrigin::Expr { span: span(27, 40) },
        },
        TypeError::InfiniteType {
            var: TyVar(0),
            ty: Ty::Fun(vec![Ty::Var(TyVar(0))], Box::new(Ty::Var(TyVar(1)))),
            origin: ConstraintOrigin::Expr { span: span(27, 40) },
        },
        TypeError::ArityMismatch {
            expected: 2,
            found: 3,
            origin: ConstraintOrigin::Expr { span: span(27, 40) },
        },
        TypeError::ArityMismatch {
            expected: 2,
            found: 3,
            origin: ConstraintOrigin::PipePlaceholder {
                call_site: span(27, 40),
                placeholder_slot: 2,
            },
        },
        TypeError::SlotPipeOutOfRange {
            slot: 4,
            fn_name: "fn_name".to_string(),
            arity: 2,
            span: span(19, 24),
        },
        TypeError::SlotPipeOutOfRange {
            slot: 2,
            fn_name: "fn_name".to_string(),
            arity: 1,
            span: span(19, 24),
        },
        TypeError::UnboundVariable {
            name: "name".to_string(),
            span: span(19, 24),
            suggestion: Some("suggestion".to_string()),
        },
        TypeError::NotAFunction {
            ty: Ty::int(),
            span: span(19, 24),
        },
        TypeError::TraitNotSatisfied {
            ty: Ty::int(),
            trait_name: "trait_name".to_string(),
            builtin: false,
            origin: ConstraintOrigin::Expr { span: span(27, 40) },
        },
        TypeError::MissingTraitMethod {
            trait_name: "trait_name".to_string(),
            method_name: "method_name".to_string(),
            impl_ty: "impl_ty".to_string(),
            span: span(27, 40),
        },
        TypeError::TraitMethodSignatureMismatch {
            trait_name: "trait_name".to_string(),
            method_name: "method_name".to_string(),
            expected: Ty::int(),
            found: Ty::string(),
            span: span(27, 40),
        },
        TypeError::MissingField {
            struct_name: "struct_name".to_string(),
            field_name: "field_name".to_string(),
            span: span(19, 24),
        },
        TypeError::UnknownField {
            struct_name: "struct_name".to_string(),
            field_name: "field_name".to_string(),
            span: span(19, 24),
            suggestion: None,
        },
        TypeError::NoSuchField {
            ty: Ty::int(),
            field_name: "field_name".to_string(),
            span: span(19, 24),
            suggestion: None,
        },
        TypeError::NoSuchMethod {
            ty: Ty::list(Ty::Var(TyVar(0))),
            method_name: "method_name".to_string(),
            span: span(19, 24),
            suggestion: None,
        },
        TypeError::ManualContinuityPromotionDisabled { span: span(19, 24) },
        TypeError::UnknownVariant {
            name: "name".to_string(),
            span: span(19, 24),
            suggestion: Some("suggestion".to_string()),
            cons_tail: false,
        },
        TypeError::OrPatternBindingMismatch {
            expected_bindings: vec![
                "expected_bindings_a".to_string(),
                "expected_bindings_b".to_string(),
            ],
            found_bindings: vec![
                "found_bindings_a".to_string(),
                "found_bindings_b".to_string(),
            ],
            list_tail: false,
            span: span(19, 24),
        },
        TypeError::NonExhaustiveMatch {
            scrutinee_type: "scrutinee_type".to_string(),
            missing_patterns: vec![
                "missing_patterns_a".to_string(),
                "missing_patterns_b".to_string(),
            ],
            span: span(19, 24),
        },
        TypeError::NonExhaustiveClauses {
            scrutinee_type: "scrutinee_type".to_string(),
            missing_patterns: vec![
                "missing_patterns_a".to_string(),
                "missing_patterns_b".to_string(),
            ],
            span: span(19, 24),
        },
        TypeError::RedundantArm {
            arm_index: 2,
            span: span(19, 24),
        },
        TypeError::SendTypeMismatch {
            expected: Ty::int(),
            found: Ty::string(),
            span: span(19, 24),
        },
        TypeError::SelfOutsideActor { span: span(19, 24) },
        TypeError::MonitorOutsideActor { span: span(19, 24) },
        TypeError::SpawnNonFunction {
            found: Ty::string(),
            span: span(19, 24),
        },
        TypeError::SpawnByName { span: span(19, 24) },
        TypeError::SpawnNotActor { span: span(19, 24) },
        TypeError::UnderivableFieldType {
            trait_name: "Eq".to_string(),
            type_name: "Holder".to_string(),
            field_name: "p".to_string(),
            field_ty: Ty::Con(mesh_typeck::ty::TyCon::new("Point")),
            span: span(19, 24),
        },
        TypeError::DecodeTypeUnknown {
            ty: Ty::App(
                Box::new(Ty::Con(mesh_typeck::ty::TyCon::new("Box"))),
                vec![Ty::Var(TyVar(1))],
            ),
            span: span(19, 24),
        },
        TypeError::ReceiveOutsideActor { span: span(19, 24) },
        TypeError::InvalidChildStart {
            child_name: "child_name".to_string(),
            found: Ty::string(),
            span: span(19, 24),
        },
        TypeError::InvalidStrategy {
            found: "found".to_string(),
            span: span(19, 24),
        },
        TypeError::InvalidRestartType {
            found: "found".to_string(),
            child_name: "child_name".to_string(),
            span: span(19, 24),
        },
        TypeError::InvalidShutdownValue {
            found: "found".to_string(),
            child_name: "child_name".to_string(),
            span: span(19, 24),
        },
        TypeError::CatchAllNotLast {
            fn_name: "fn_name".to_string(),
            arity: 2,
            span: span(19, 24),
        },
        TypeError::NonConsecutiveClauses {
            fn_name: "fn_name".to_string(),
            arity: 2,
            first_span: span(19, 24),
            second_span: span(51, 56),
        },
        TypeError::NonFirstClauseAnnotation {
            fn_name: "fn_name".to_string(),
            what: "what".to_string(),
            span: span(19, 24),
        },
        TypeError::DuplicateImpl {
            trait_name: "trait_name".to_string(),
            impl_type: "impl_type".to_string(),
            first_impl: "first_impl".to_string(),
            span: span(19, 24),
        },
        TypeError::AmbiguousMethod {
            method_name: "method_name".to_string(),
            candidate_traits: vec![
                "candidate_traits_a".to_string(),
                "candidate_traits_b".to_string(),
            ],
            ty: Ty::int(),
            span: span(19, 24),
        },
        TypeError::UnsupportedDerive {
            trait_name: "trait_name".to_string(),
            type_name: "type_name".to_string(),
            span: span(19, 24),
        },
        TypeError::MissingDerivePrerequisite {
            trait_name: "trait_name".to_string(),
            requires: "requires".to_string(),
            type_name: "type_name".to_string(),
            span: span(19, 24),
        },
        TypeError::BreakOutsideLoop { span: span(19, 24) },
        TypeError::ContinueOutsideLoop { span: span(19, 24) },
        TypeError::ImportModuleNotFound {
            module_name: "module_name".to_string(),
            span: span(19, 24),
            suggestion: Some("suggestion".to_string()),
        },
        TypeError::ImportNameNotFound {
            module_name: "module_name".to_string(),
            name: "name".to_string(),
            span: span(19, 24),
            available: vec!["available_a".to_string(), "available_b".to_string()],
        },
        TypeError::PrivateItem {
            module_name: "module_name".to_string(),
            name: "name".to_string(),
            span: span(19, 24),
        },
        TypeError::HttpClusteredInvalidArguments {
            reason: "reason".to_string(),
            span: span(19, 24),
        },
        TypeError::HttpClusteredPrivateHandler {
            handler_name: "handler_name".to_string(),
            span: span(19, 24),
        },
        TypeError::HttpClusteredOutsideRouteHandlerPosition { span: span(19, 24) },
        TypeError::HttpClusteredConflictingReplicationCount {
            runtime_name: "runtime_name".to_string(),
            first_count: 4,
            current_count: 4,
            first_span: span(19, 24),
            span: span(19, 24),
        },
        TypeError::HttpClusteredImportedOriginMissing {
            handler_name: "handler_name".to_string(),
            span: span(19, 24),
        },
        TypeError::TryIncompatibleReturn {
            operand_ty: Ty::int(),
            fn_return_ty: Ty::int(),
            span: span(19, 24),
        },
        TypeError::TryOnNonResultOption {
            operand_ty: Ty::int(),
            span: span(19, 24),
        },
        TypeError::NonSerializableField {
            struct_name: "struct_name".to_string(),
            field_name: "field_name".to_string(),
            field_type: "field_type".to_string(),
            span: span(19, 24),
        },
        TypeError::NonMappableField {
            struct_name: "struct_name".to_string(),
            field_name: "field_name".to_string(),
            field_type: "field_type".to_string(),
            span: span(19, 24),
        },
        TypeError::MissingAssocType {
            trait_name: "trait_name".to_string(),
            assoc_name: "assoc_name".to_string(),
            impl_ty: "impl_ty".to_string(),
            span: span(19, 24),
        },
        TypeError::ExtraAssocType {
            trait_name: "trait_name".to_string(),
            assoc_name: "assoc_name".to_string(),
            impl_ty: "impl_ty".to_string(),
            span: span(19, 24),
        },
        TypeError::UnresolvedAssocType {
            assoc_name: "assoc_name".to_string(),
            span: span(19, 24),
        },
        TypeError::UndefinedType {
            alias_name: "alias_name".to_string(),
            target_name: "target_name".to_string(),
            span: span(19, 24),
        },
        TypeError::NativeDeclarationInvalid {
            reason: "reason".to_string(),
            span: span(19, 24),
        },
        TypeError::ExportDeclarationInvalid {
            reason: "reason".to_string(),
            span: span(19, 24),
        },
        TypeError::InvalidLetPattern {
            reason: "reason".to_string(),
            span: span(19, 24),
        },
        TypeError::InvalidPassThroughArm {
            reason: "reason".to_string(),
            span: span(19, 24),
        },
        TypeError::DuplicateBinding {
            name: "name".to_string(),
            span: span(19, 24),
        },
        TypeError::UnboundedTypeParam {
            param: "param".to_string(),
            trait_name: "trait_name".to_string(),
            origin: ConstraintOrigin::Expr { span: span(27, 40) },
        },
        TypeError::AmbiguousImplMethod {
            method: "method".to_string(),
            receiver: Ty::int(),
            candidates: vec![Ty::list(Ty::Var(TyVar(0))), Ty::string()],
            found: Some(Ty::list(Ty::Var(TyVar(1)))),
            span: span(19, 24),
            by_argument: false,
        },
        TypeError::AmbiguousImplMethod {
            method: "from".to_string(),
            receiver: Ty::Con(mesh_typeck::ty::TyCon::new("Meters")),
            candidates: vec![Ty::int(), Ty::string()],
            found: Some(Ty::bool()),
            span: span(19, 24),
            by_argument: true,
        },
        TypeError::AmbiguousImplMethod {
            method: "method".to_string(),
            receiver: Ty::int(),
            candidates: vec![Ty::int(), Ty::string()],
            found: None,
            span: span(19, 24),
            by_argument: false,
        },
        TypeError::AmbiguousImplMethod {
            method: "from".to_string(),
            receiver: Ty::Con(mesh_typeck::ty::TyCon::new("Meters")),
            candidates: vec![Ty::int(), Ty::string()],
            found: None,
            span: span(19, 24),
            by_argument: true,
        },
        TypeError::DuplicateDefinition {
            kind: "kind",
            name: "name".to_string(),
            span: span(19, 24),
        },
        TypeError::UnknownType {
            name: "name".to_string(),
            span: span(19, 24),
            suggestion: None,
        },
        TypeError::UnknownFieldOwner {
            field: "field".to_string(),
            span: span(19, 24),
        },
        TypeError::UntypedMethodParam {
            method: "method".to_string(),
            param: "param".to_string(),
            span: span(19, 24),
        },
        TypeError::MethodReturnUnknown {
            method: "poke".to_string(),
            ty: Ty::Con(mesh_typeck::ty::TyCon::new("Point")),
            span: span(19, 24),
        },
        TypeError::TypeNotValue {
            name: "Name".to_string(),
            builtin: false,
            span: span(19, 24),
        },
        TypeError::TypeNotValue {
            name: "Int".to_string(),
            builtin: true,
            span: span(19, 24),
        },
        TypeError::NestedDefinition {
            keyword: "fn",
            span: span(19, 24),
        },
        TypeError::NestedDefinition {
            keyword: "struct",
            span: span(19, 24),
        },
        TypeError::TypeArgumentCount {
            name: "Option".to_string(),
            expected: 1,
            found: 2,
            span: span(19, 24),
        },
        TypeError::UnknownInterface {
            name: "name".to_string(),
            span: span(19, 24),
            cycle: None,
        },
        TypeError::UnknownInterface {
            name: "name".to_string(),
            span: span(19, 24),
            cycle: Some(InterfaceDependencyCycle {
                module: "Numbers".to_string(),
                interface_module: "Greeting".to_string(),
            }),
        },
        TypeError::InvalidLiteral {
            reason: "reason".to_string(),
            span: span(19, 24),
        },
        TypeError::NoSuchModuleFunction {
            module: "module".to_string(),
            name: "name".to_string(),
            available: vec!["available_a".to_string(), "available_b".to_string()],
            span: span(19, 24),
        },
        TypeError::AssertReceiveOutsideTest { span: span(19, 24) },
        TypeError::GenericImplTarget {
            name: "name".to_string(),
            span: span(19, 24),
        },
        TypeError::OverloadedFunctionValue {
            name: "name".to_string(),
            arities: vec![0, 1, 3],
            span: span(19, 24),
        },
        TypeError::IndexingUnsupported { span: span(19, 24) },
        TypeError::ActorMessageTypeUnknown {
            actor: "actor".to_string(),
            span: span(19, 24),
        },
        TypeError::TopLevelLet {
            name: "name".to_string(),
            span: span(19, 24),
        },
        TypeError::TopLevelStatement { span: span(19, 24) },
        TypeError::TupleParameterSplit {
            elements: 2,
            origin: ConstraintOrigin::Expr { span: span(19, 24) },
        },
        TypeError::ModuleNotImported {
            name: "name".to_string(),
            module: "module".to_string(),
            span: span(19, 24),
        },
        TypeError::InvalidConcat {
            op: "op",
            ty: Ty::int(),
            span: span(19, 24),
        },
        TypeError::RigidTypeParam {
            param: "param".to_string(),
            found: Ty::string(),
            span: span(19, 24),
        },
        TypeError::AmbiguousStaticMethod {
            method: "method".to_string(),
            types: vec!["types_a".to_string(), "types_b".to_string()],
            span: span(19, 24),
        },
        TypeError::AmbiguousDefault { span: span(19, 24) },
        TypeError::CyclicAlias {
            alias_name: "alias_name".to_string(),
            span: span(19, 24),
        },
        TypeError::DuplicateVariant {
            variant: "variant".to_string(),
            first_type: "first_type".to_string(),
            second_type: "second_type".to_string(),
            span: span(19, 24),
        },
        TypeError::UnderivableField {
            trait_name: "trait_name".to_string(),
            type_name: "type_name".to_string(),
            field_name: "field_name".to_string(),
            span: span(19, 24),
        },
        TypeError::DuplicateField {
            field_name: "field_name".to_string(),
            span: span(19, 24),
        },
        TypeError::NotAStruct {
            ty: Ty::int(),
            span: span(19, 24),
        },
        TypeError::NotAStruct {
            ty: Ty::Var(TyVar(3)),
            span: span(19, 24),
        },
        TypeError::ResourceCrossesBoundary {
            reason: "resource `value` cannot enter an unrestricted collection".to_string(),
            span: span(19, 24),
        },
        TypeError::ResourceViolation {
            reason: "resource `value` was used after it moved".to_string(),
            span: span(19, 24),
        },
        TypeError::PlaintextViolation {
            reason: "reason".to_string(),
            span: span(19, 24),
        },
        TypeError::Mismatch {
            expected: Ty::int(),
            found: Ty::string(),
            origin: ConstraintOrigin::FnArg {
                call_site: span(27, 40),
                param_idx: 1,
            },
        },
        TypeError::Mismatch {
            expected: Ty::int(),
            found: Ty::string(),
            origin: ConstraintOrigin::BinOp {
                op_span: span(49, 50),
            },
        },
        TypeError::Mismatch {
            expected: Ty::int(),
            found: Ty::string(),
            origin: ConstraintOrigin::IfBranches {
                if_span: span(27, 40),
                then_span: span(19, 24),
                else_span: span(51, 56),
            },
        },
        TypeError::Mismatch {
            expected: Ty::int(),
            found: Ty::string(),
            origin: ConstraintOrigin::Annotation {
                annotation_span: span(19, 24),
            },
        },
        TypeError::Mismatch {
            expected: Ty::int(),
            found: Ty::string(),
            origin: ConstraintOrigin::Return {
                return_span: span(51, 56),
                fn_span: span(0, 12),
            },
        },
        TypeError::Mismatch {
            expected: Ty::int(),
            found: Ty::string(),
            origin: ConstraintOrigin::LetBinding {
                binding_span: span(19, 24),
            },
        },
        TypeError::Mismatch {
            expected: Ty::int(),
            found: Ty::string(),
            origin: ConstraintOrigin::Assignment {
                lhs_span: span(19, 24),
                rhs_span: span(27, 40),
            },
        },
        TypeError::Mismatch {
            expected: Ty::int(),
            found: Ty::string(),
            origin: ConstraintOrigin::Pattern {
                pattern_span: span(19, 24),
            },
        },
        TypeError::Mismatch {
            expected: Ty::int(),
            found: Ty::string(),
            origin: ConstraintOrigin::Builtin,
        },
        TypeError::JobsStartInvalid {
            reason: "pass a named function with type fn(String) -> String as the handler",
            span: span(27, 40),
        },
        TypeError::InvalidIndex {
            reason: "reason".to_string(),
            span: span(19, 24),
        },
        TypeError::InvalidIndexedType {
            reason: "each indexed constructor must declare its result type".to_string(),
            span: span(19, 24),
        },
        TypeError::ReservedProofName { span: span(19, 24) },
        TypeError::MissingEmbeddedProof {
            theorem: "theorem".to_string(),
            span: span(27, 40),
        },
        TypeError::DuplicateProofValue {
            name: "name".to_string(),
            first: span(19, 24),
            span: span(43, 48),
        },
        TypeError::InvalidProposition {
            reason: "`NatEq` requires exactly two Nat arguments".to_string(),
            span: span(27, 40),
        },
        TypeError::LogicSyntax {
            error: ParseError::new(
                Code::LogicSyntax,
                "expected `end`, found `=`",
                Span::new(27, 34),
            )
            .with_related("block opened here", Span::new(19, 24))
            .with_label("expected `end` here"),
        },
        TypeError::LogicSyntax {
            error: ParseError::new(
                Code::LogicTooLarge,
                "logic nesting limit exceeded",
                Span::new(27, 40),
            ),
        },
    ]
}

/// Names every `TypeError` variant, in one list that makes both
/// `variant_name`, an exhaustive `match`, and `VARIANTS`: a new variant does
/// not compile until it is listed, and `one_of_each_covers_every_variant`
/// then fails until `one_of_each` has an example of it.
macro_rules! variants {
    ($($variant:ident),* $(,)?) => {
        fn variant_name(error: &TypeError) -> &'static str {
            match error {
                $(TypeError::$variant { .. } => stringify!($variant),)*
            }
        }

        const VARIANTS: &[&str] = &[$(stringify!($variant)),*];
    };
}

variants!(
    Mismatch,
    InfiniteType,
    ArityMismatch,
    TupleParameterSplit,
    SlotPipeOutOfRange,
    UnboundVariable,
    NotAFunction,
    TraitNotSatisfied,
    MissingTraitMethod,
    TraitMethodSignatureMismatch,
    MissingField,
    UnknownField,
    NoSuchField,
    NoSuchMethod,
    ManualContinuityPromotionDisabled,
    UnknownVariant,
    OrPatternBindingMismatch,
    NonExhaustiveMatch,
    NonExhaustiveClauses,
    RedundantArm,
    SendTypeMismatch,
    SelfOutsideActor,
    MonitorOutsideActor,
    SpawnNonFunction,
    SpawnByName,
    SpawnNotActor,
    UnderivableFieldType,
    DecodeTypeUnknown,
    ReceiveOutsideActor,
    InvalidChildStart,
    InvalidStrategy,
    InvalidRestartType,
    InvalidShutdownValue,
    CatchAllNotLast,
    NonConsecutiveClauses,
    NonFirstClauseAnnotation,
    DuplicateImpl,
    AmbiguousMethod,
    UnsupportedDerive,
    MissingDerivePrerequisite,
    BreakOutsideLoop,
    ContinueOutsideLoop,
    ImportModuleNotFound,
    ImportNameNotFound,
    PrivateItem,
    HttpClusteredInvalidArguments,
    JobsStartInvalid,
    HttpClusteredPrivateHandler,
    HttpClusteredOutsideRouteHandlerPosition,
    HttpClusteredConflictingReplicationCount,
    HttpClusteredImportedOriginMissing,
    TryIncompatibleReturn,
    TryOnNonResultOption,
    NonSerializableField,
    NonMappableField,
    MissingAssocType,
    ExtraAssocType,
    UnresolvedAssocType,
    UndefinedType,
    NativeDeclarationInvalid,
    ExportDeclarationInvalid,
    InvalidLetPattern,
    InvalidPassThroughArm,
    DuplicateBinding,
    UnboundedTypeParam,
    AmbiguousImplMethod,
    DuplicateDefinition,
    UnknownType,
    UnknownFieldOwner,
    TypeNotValue,
    NestedDefinition,
    TypeArgumentCount,
    UntypedMethodParam,
    MethodReturnUnknown,
    UnknownInterface,
    InvalidLiteral,
    InvalidIndex,
    InvalidIndexedType,
    ReservedProofName,
    MissingEmbeddedProof,
    DuplicateProofValue,
    InvalidProposition,
    LogicSyntax,
    NoSuchModuleFunction,
    AssertReceiveOutsideTest,
    GenericImplTarget,
    OverloadedFunctionValue,
    IndexingUnsupported,
    ActorMessageTypeUnknown,
    TopLevelLet,
    TopLevelStatement,
    ModuleNotImported,
    InvalidConcat,
    RigidTypeParam,
    AmbiguousStaticMethod,
    AmbiguousDefault,
    CyclicAlias,
    DuplicateVariant,
    UnderivableField,
    DuplicateField,
    NotAStruct,
    ResourceViolation,
    ResourceCrossesBoundary,
    PlaintextViolation,
);

#[test]
fn one_of_each_covers_every_variant() {
    let covered: std::collections::BTreeSet<&str> =
        one_of_each().iter().map(variant_name).collect();
    let missing: Vec<&str> = VARIANTS
        .iter()
        .copied()
        .filter(|variant| !covered.contains(variant))
        .collect();
    assert!(missing.is_empty(), "no example of {missing:?}");
}

const HUMAN: Format = Format::Human { color: false };

/// `error` in `SOURCE`, a file named `main.mpl`, as a reporter of its own
/// writes it: a report, then the footer for its code.
fn render(format: Format, error: &TypeError) -> String {
    let mut out = Vec::new();
    Reporter::new(format, &mut out).emit(error.to_diagnostic(&SourceFile::new("main.mpl", SOURCE)));
    String::from_utf8(out).unwrap()
}

fn render_json(error: &TypeError) -> serde_json::Value {
    serde_json::from_str(&render(Format::Json, error)).unwrap()
}

/// Each error is worded once: the terminal report's headline is the JSON
/// diagnostic's message, the error's `Display` text, which the language
/// server shows too. They used to be written twice, and most differed.
#[test]
fn every_type_error_has_one_headline() {
    for error in one_of_each() {
        let report = render(HUMAN, &error);
        let headline = report.lines().next().unwrap_or_default();
        let message = error.to_string();
        assert!(
            headline.ends_with(&format!(": {message}")),
            "{headline} / {message}"
        );
        assert_eq!(render_json(&error)["message"], message.as_str());
    }
}

/// Each error is at one place: where the terminal report and the JSON
/// diagnostic put it (their first span) is `TypeError::span`, where the
/// language server shows it. An error at no one place is about the file,
/// and has no span.
#[test]
fn every_type_error_is_at_one_place() {
    for error in one_of_each() {
        let parsed = render_json(&error);
        let spans = parsed["spans"].as_array().unwrap();
        match error.span() {
            Some(span) => assert_eq!(
                (spans[0]["start"].as_u64(), spans[0]["end"].as_u64()),
                (
                    Some(u32::from(span.start()).into()),
                    Some(u32::from(span.end()).into())
                ),
                "{error:?}"
            ),
            None => {
                assert!(spans.is_empty(), "{error:?}");
                assert_eq!(parsed["file"], "main.mpl", "{error:?}");
            }
        }
    }
}

/// Each error has a repair: its own, or its code's.
#[test]
fn every_type_error_has_a_repair() {
    for error in one_of_each() {
        let fix = render_json(&error)["fix"].clone();
        assert!(fix.as_str().is_some_and(|fix| !fix.is_empty()), "{error:?}");
    }
}

#[test]
fn every_type_error_renders() {
    let mut rendered = String::new();
    for error in one_of_each() {
        rendered.push_str(&render(HUMAN, &error));
        rendered.push_str(&render(Format::Json, &error));
        rendered.push('\n');
    }
    insta::assert_snapshot!(rendered);
}

/// Each error code names one kind of error, except where kinds are the same
/// mistake told apart (E0003's argument counts, E0009's fields): E0086 was
/// given to a second, unrelated error.
#[test]
fn every_error_code_names_one_kind() {
    let mut kinds: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        Default::default();
    for error in one_of_each() {
        let code = render_json(&error)["code"]
            .as_str()
            .expect("a JSON diagnostic has a code")
            .to_string();
        let kind = format!("{error:?}")
            .split(|c: char| !c.is_alphanumeric())
            .next()
            .unwrap_or_default()
            .to_string();
        kinds.entry(code).or_default().insert(kind);
    }
    let shared: Vec<_> = kinds
        .iter()
        .filter(|(code, kinds)| kinds.len() > 1 && !matches!(code.as_str(), "E0003" | "E0009"))
        .collect();
    assert!(shared.is_empty(), "{shared:?}");
}

/// A type's variables are named `a` to `z` in the order they appear, then
/// numbered: the 27th is `a1`.
#[test]
fn type_variables_past_z_are_numbered() {
    let vars: Vec<Ty> = (0..28).map(|n| Ty::Var(TyVar(n))).collect();
    let named: Vec<String> = Ty::with_named_vars_across(&vars)
        .iter()
        .map(Ty::to_string)
        .collect();
    assert_eq!(named[..2], ["a", "b"]);
    assert_eq!(named[25..], ["z", "a1", "b1"]);
}

/// ena names the key in its debug logs.
#[test]
fn a_type_variable_key_names_itself() {
    assert_eq!(<TyVar as ena::unify::UnifyKey>::tag(), "TyVar");
}

#[test]
fn diagnostics_hide_inference_variable_ids() {
    let file = SourceFile::new("main.mpl", SOURCE);
    for error in one_of_each() {
        let diagnostic = error.to_diagnostic(&file);
        let texts = [diagnostic.message(), diagnostic.repair()]
            .into_iter()
            .chain(diagnostic.primary_label())
            .chain(diagnostic.labels().iter().map(|label| label.message()))
            .chain(diagnostic.notes().iter().map(String::as_str));
        for text in texts {
            assert!(
                !text
                    .as_bytes()
                    .windows(2)
                    .any(|pair| pair[0] == b'?' && pair[1].is_ascii_digit()),
                "{} leaked an inference variable ID in {text:?}",
                diagnostic.code().id()
            );
        }
    }
}
