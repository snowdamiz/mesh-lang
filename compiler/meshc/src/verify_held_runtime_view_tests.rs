//! Held native construction observations checked against the qualified
//! structural List<Int> theorem. Not an executable verifier admission path.
use super::*;
use mesh_verify_core::dependent_independent::check_declarations;
use mesh_verify_core::dependent_replay::{
    DependentArtifact, DependentReplayError, DependentRequirement, CHECK_STEPS,
};
use mesh_verify_core::held_list_universal::view::LogicalWindow;
use mesh_verify_core::replay::Requirement;

// Deliberately pinned owning source for the held construction/refinement
// boundary. Real checked source/MIR identity still comes from Scope::bind;
// the digests below are *not* evidence or a runtime layout certificate.
fn native_source_identity(site: &CheckedSite) -> [u8; 32] {
    let sources: &[(&str, &str, &str)] = &[
        (
            "runtime list",
            include_str!("../../mesh-rt/src/collections/list.rs"),
            "859940e6e5e06bd335c4c2a6238f02b2487d0a7687f9b915a3574ebfdabfef93",
        ),
        (
            "checked List builtin signatures",
            include_str!("../../mesh-typeck/src/builtins.rs"),
            "1c777bc004efdace303b68920cda779d127160d34b3d27ffd64623cb68bd72a3",
        ),
        (
            "MIR lowering",
            include_str!("../../mesh-codegen/src/mir/lower.rs"),
            "f72e22ca0684b58b14a82e2e6860c86e400f677e4853e2371ec0812b84919f9c",
        ),
        (
            "LLVM intrinsic ABI",
            include_str!("../../mesh-codegen/src/codegen/intrinsics.rs"),
            "7608120e255b9a8cdb161f6e47e88f8c343334ce429b899555cefa507a460f75",
        ),
        (
            "Int slot conversions",
            include_str!("../../mesh-codegen/src/codegen/expr.rs"),
            "0f8676769255c0053d689e66138f12f34bce34eb32f9cf66500a533d1b894368",
        ),
        (
            "LLVM list read specialization",
            include_str!("../../mesh-codegen/src/codegen/list.rs"),
            "3bcbd3618e8666cec05d2edb24710d6807fe413ffcf37d8dd22a01bc2d55da8a",
        ),
        (
            "LLVM optimization dispatch",
            include_str!("../../mesh-codegen/src/codegen/mod.rs"),
            "d3b8460d6a0ef5b08e6de822bbcf73a5e4ea5d72bf76e4dfb3fc596f57a2fba2",
        ),
    ];
    let mut hash = Sha256::new();
    hash.update(b"mesh-held-native-list-window-v1\0");
    hash.update(site.identity);
    for (name, source, expected) in sources {
        assert!(
            exact_source(source, expected),
            "{name}: stale owning source"
        );
        hash.update((name.len() as u64).to_le_bytes());
        hash.update(name.as_bytes());
        hash.update(Sha256::digest(source.as_bytes()));
    }

    // The real extern ABI returns a word for List.get, not a native pointer.
    // Ty::Int and the exact checked call site establish the semantic slot
    // interpretation; the MIR generic Ptr return spelling is not equality
    // of representations. The LLVM intrinsic is i64, and Int conversion
    // preserves that word. These signatures also pin the actual native APIs.
    let _: extern "C-unwind" fn(*mut u8) -> i64 = mesh_rt::mesh_list_length;
    let _: extern "C-unwind" fn(*mut u8, i64) -> u64 = mesh_rt::mesh_list_get;
    let _: extern "C-unwind" fn(*const u64, i64) -> *mut u8 = mesh_rt::mesh_list_from_array;
    let _: extern "C-unwind" fn(*mut u8, i64) -> *mut u8 = mesh_rt::mesh_list_drop;
    let _: extern "C-unwind" fn(*mut u8, i64) -> *mut u8 = mesh_rt::mesh_list_take;
    let _: extern "C-unwind" fn(*mut u8) -> *mut u8 = mesh_rt::mesh_list_tail;
    hash.finalize().into()
}

/// Inspect only results of the ordinary native constructors used below.
/// A native panic is reported as Missing only for the exact bounds diagnostic,
/// never for an arbitrary runtime failure or a synthesized fallback value.
fn observations(list: *mut u8, expected_length: i64) -> (i64, Vec<(i64, Option<i64>)>) {
    let length = mesh_rt::mesh_list_length(list);
    let indices = [i64::MIN, -1]
        .into_iter()
        .chain(0..expected_length)
        .chain([expected_length, i64::MAX]);
    let values = indices.map(|index| {
        let result = match mesh_rt::panic::catch_panic(|| mesh_rt::mesh_list_get(list, index)) {
            Ok(word) => Some(word as i64),
            Err(diagnostic) => {
                assert_eq!(diagnostic.code(), mesh_diagnostics::Code::Panic);
                assert_eq!(
                    diagnostic.message(),
                    format!("List.get: index {index} is out of bounds for a list of length {length}")
                );
                None
            }
        };
        (index, result)
    }).collect();
    (length, values)
}

fn view_requirement(owner: [u8; 32], label: &str) -> DependentRequirement {
    const STATEMENT: &str =
        "forall signed Int index. defined(lookup(reified_view,index)) = (0 <= index < logical_length(reified_view))";
    DependentRequirement {
        theorem: GlobalId { owner, ordinal: 3 },
        requirement: Requirement {
            package: "held-list-fixture".into(),
            module: "Projection".into(),
            function: format!("held_runtime_{label}"),
            arity: 1,
            signature: STATEMENT.into(),
            access: "theorem".into(),
            requirement_digest: format!("{:x}", Sha256::digest(STATEMENT.as_bytes())),
        },
    }
}

struct RuntimeBinding {
    digest: [u8; 32],
    requirements: Vec<DependentRequirement>,
    declarations: Vec<Declaration>,
    copied_lineage: Vec<Declaration>,
}

fn regenerate(fixture: &SourceFixture) -> RuntimeBinding {
    let site = fixture
        .scope()
        .bind(fixture.owner(), "CheckedList", "guarded", "bytes")
        .unwrap();
    assert_eq!(site.guard, Guard::LogicalLength);
    let digest = native_source_identity(&site);

    let model = Refinement::new(&site);
    let proof = model.universal();
    let mut declarations = model.declarations;
    declarations.extend(proof.declarations(model.operation, -1).unwrap());
    let mut requirements =
        vec![proof.held_requirement("held-list-fixture", "Projection", "guarded")];

    // No forged object, pointer arithmetic, imported storage, shared mutation
    // or arbitrary call to a private allocator. The same immutable Int array
    // is both the known ordinary construction input and the model's written
    // backing. Int slots are the original signed values' 64-bit words.
    use mesh_rt::{mesh_list_drop, mesh_list_from_array, mesh_list_tail, mesh_list_take};
    mesh_rt::mesh_rt_init();
    let values = [91, i64::MIN, -7, i64::MAX, 97];
    let words = values.map(|value| value as u64);
    let native_root = mesh_list_from_array(words.as_ptr(), words.len() as i64);
    let root = LogicalWindow::owned(&values).unwrap();

    let native_drop = mesh_list_drop(native_root, 1);
    let shifted = root.drop(1);
    let native_tail = mesh_list_tail(native_drop);
    let suffix = shifted.tail().unwrap();
    let native_nested = mesh_list_drop(native_tail, 1);
    let nested = suffix.drop(1);
    let native_copy = mesh_list_take(native_tail, 2);
    let copy = suffix.take(2);
    let native_same_values = mesh_list_take(native_tail, i64::MAX);
    let same_values = suffix.take(i64::MAX);
    let native_empty = mesh_list_drop(native_tail, i64::MAX);
    let empty = suffix.drop(i64::MAX);
    let native_negative_drop = mesh_list_drop(native_tail, i64::MIN);
    let negative_drop = suffix.drop(i64::MIN);
    let native_negative_take = mesh_list_take(native_tail, i64::MIN);
    let negative_take = suffix.take(i64::MIN);
    let tail_error = mesh_rt::panic::catch_panic(|| mesh_list_tail(native_empty)).unwrap_err();
    assert_eq!(tail_error.code(), mesh_diagnostics::Code::Panic);
    assert_eq!(tail_error.message(), "List.tail: the list is empty");

    // take is an owned copy, drop and tail are flattened views. All are
    // observed at every in-bounds index and both signed extremes, including
    // still-live root after all derived constructions. No identity of raw
    // addresses is part of the theorem. Parent/offset metadata here derives
    // from this constrained constructor trace, not from any unchecked pointer.
    let trace = [
        ("owned", native_root, root),
        ("drop", native_drop, shifted),
        ("suffix", native_tail, suffix),
        ("nested", native_nested, nested),
        ("copy", native_copy, copy),
        ("same_values_copy", native_same_values, same_values),
        ("empty", native_empty, empty),
        ("negative_drop", native_negative_drop, negative_drop),
        ("negative_take", native_negative_take, negative_take),
    ];
    let mut replacement = None;
    for (label, native, window) in trace {
        let mut hash = Sha256::new();
        hash.update(b"mesh-held-native-list-window-instance-v1\0");
        hash.update(digest);
        hash.update(label.as_bytes());
        let owner: [u8; 32] = hash.finalize().into();
        let (length, observed) = observations(native, window.length());
        let start = declarations.len();
        declarations.extend(
            window
                .observation_declarations(proof, owner, length, &observed)
                .unwrap(),
        );
        requirements.push(view_requirement(owner, label));

        if label == "suffix" {
            // A different, genuinely constructed allocation with identical
            // logical values cannot stand in for the original window lineage.
            let (copy_length, copy_observed) =
                observations(native_same_values, same_values.length());
            assert_eq!((copy_length, &copy_observed), (length, &observed));
            let other = same_values
                .observation_declarations(proof, owner, copy_length, &copy_observed)
                .unwrap();
            replacement = Some((start..declarations.len(), other));
        }
    }
    let (range, other) = replacement.unwrap();
    let mut copied_lineage = declarations.clone();
    assert_eq!(range.len(), other.len());
    copied_lineage.splice(range, other);
    RuntimeBinding {
        digest,
        requirements,
        declarations,
        copied_lineage,
    }
}

fn check_model(declarations: &[Declaration]) {
    let mut budget = Budget::new(Limits {
        steps: CHECK_STEPS,
        ..Limits::default()
    })
    .unwrap();
    dependent::check_environment(declarations, &mut budget).unwrap();
    check_declarations(declarations).unwrap();
}

#[test]
fn held_checked_source_and_ordinary_native_view_construction_rebind_versioned_model() {
    // Both the interval/inline arithmetic and this finite construction proof
    // use the ordinary existing kernels. No combined artifact with four
    // scalar certificates is invented to bypass their resource limits.
    let first = regenerate(&SourceFixture::new());
    check_model(&first.declarations);
    let artifact =
        DependentArtifact::new_bound(first.requirements, first.declarations, first.digest).unwrap();
    let replayed = DependentArtifact::decode(&artifact.encode().unwrap()).unwrap();

    // Fresh native allocations, freshly parsed/checked/lowered source and
    // independently regenerated model, not data recovered from the artifact.
    let rebound = regenerate(&SourceFixture::new());
    assert_eq!(rebound.digest, first.digest);
    replayed
        .check_project_bound(&rebound.requirements, &rebound.declarations, rebound.digest)
        .unwrap();
    check_model(&rebound.declarations);
    check_declarations(&replayed.declarations).unwrap();
    check_model(&rebound.copied_lineage);
    assert!(matches!(
        replayed.check_project_bound(
            &rebound.requirements,
            &rebound.copied_lineage,
            rebound.digest
        ),
        Err(DependentReplayError::ProjectDeclarationMismatch)
    ));
    let mut stale = rebound.digest;
    stale[0] ^= 1;
    assert!(matches!(
        replayed.check_project_bound(&rebound.requirements, &rebound.declarations, stale),
        Err(DependentReplayError::ProjectSourceModelMismatch)
    ));
}

#[path = "verify_held_scan_while_tests.rs"]
mod scan;
