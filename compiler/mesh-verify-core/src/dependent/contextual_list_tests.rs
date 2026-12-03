//! Non-admitted, closed semantic checks using the existing dependent kernel.
//! The projection carrier deliberately is not the authentic ScanInput type.
//! These closed equalities exercise ordinary inductive terms and both checkers;
//! they do not authorize extraction, universal definedness or replay of a law.
//! Missing denotes an undefined computation, not a Mesh return value; even
//! two missing outcomes cannot establish equality of actual law results.
//! A future source adapter must bind the exact nominal field and logical list
//! (including a view's length), justify representable length/index arithmetic,
//! and preserve eager failure versus selected-branch failure. Returning an
//! Int may require evidence of presence under a checked premise on both bodies;
//! record size is not an implicit premise. Full nominal/Bytes/closure and
//! authored proof/replay support remain separate.

use super::*;
use crate::dependent_independent::{check_declarations, IndependentDependentError};
use crate::held_list_domain::HeldListDomain;

fn int(value: i64) -> Expr {
    e(IntLit(value as u64))
}

struct ListDomain {
    declarations: Vec<Declaration>,
    list: GlobalId,
    nil: GlobalId,
    cons: GlobalId,
    domain: HeldListDomain,
    carrier: GlobalId,
    construct: GlobalId,
    other: GlobalId,
    other_construct: GlobalId,
    project: GlobalId,
    length: GlobalId,
    get: GlobalId,
}

impl ListDomain {
    fn new() -> Self {
        // Reuse the existing structural List A family, not a second list
        // evaluator or a pointer-shaped representation.
        let lists = list_family();
        let list = lists.id;
        let nil = lists.constructors[0].id;
        let cons = lists.constructors[1].id;
        let (outcome, missing, present) = (id(240, 0), id(240, 1), id(240, 2));
        let (carrier, construct) = (id(240, 3), id(240, 4));
        let (other, other_construct) = (id(241, 3), id(241, 4));
        let (project, length, get) = (id(240, 5), id(240, 6), id(240, 7));
        let li = family_app(list, [e(Int)]);
        let domain = HeldListDomain {
            list,
            outcome,
            missing,
            present,
            length,
            get,
        };
        // Synthetic two-field carrier: the size field is independent of the
        // structural list. This is not a projection of a fabricated ScanInput.
        let carrier_decl = |family, constructor| {
            Declaration::Inductive(InductiveFamily {
                id: family,
                parameters: vec![],
                indices: vec![],
                sort: 1,
                constructors: vec![Constructor {
                    id: constructor,
                    fields: vec![li.clone(), e(Int)],
                    result: global(family),
                }],
            })
        };
        let projection = Declaration::Definition {
            id: project,
            ty: pi(global(carrier), li.clone()),
            body: lam(
                global(carrier),
                eliminate(
                    carrier,
                    Elimination::Case,
                    1,
                    lam(global(carrier), li.clone()),
                    local(0),
                    vec![lam(li.clone(), lam(e(Int), local(1)))],
                ),
            ),
        };
        Self {
            declarations: [
                vec![Declaration::Inductive(lists)],
                domain.declarations().unwrap(),
                vec![
                    carrier_decl(carrier, construct),
                    carrier_decl(other, other_construct),
                    projection,
                ],
            ]
            .concat(),
            list,
            nil,
            cons,
            domain,
            carrier,
            construct,
            other,
            other_construct,
            project,
            length,
            get,
        }
    }

    fn list_type(&self, element: Expr) -> Expr {
        family_app(self.list, [element])
    }

    fn list_value(&self, items: &[i64]) -> Expr {
        items
            .iter()
            .rev()
            .fold(family_app(self.nil, [e(Int)]), |tail, value| {
                family_app(self.cons, [e(Int), int(*value), tail])
            })
    }

    fn outcome_type(&self, element: Expr) -> Expr {
        self.domain.outcome_type(element).unwrap()
    }
    fn missing(&self, element: Expr) -> Expr {
        self.domain.missing(element).unwrap()
    }
    fn present(&self, element: Expr, value: Expr) -> Expr {
        self.domain.present(element, value).unwrap()
    }

    fn projection(&self, items: &[i64], size: i64) -> Expr {
        let subject = family_app(self.construct, [self.list_value(items), int(size)]);
        app(global(self.project), subject)
    }

    fn lookup(&self, list: Expr, index: i64) -> Expr {
        self.domain.lookup(list, int(index)).unwrap()
    }
    fn defined(&self, value: Expr) -> Expr {
        self.domain.defined(value).unwrap()
    }
    fn index_domain(&self, list: Expr, index: i64) -> Expr {
        self.domain.index_domain(list, int(index)).unwrap()
    }
    fn required_then(&self, first: Expr, second: Expr) -> Expr {
        self.domain
            .required_then(first, second, &mut budget())
            .unwrap()
    }
    fn selected(&self, guard: Expr, yes: Expr, no: Expr) -> Expr {
        self.domain.selected(guard, yes, no, &mut budget()).unwrap()
    }

    fn expect(&self, ty: Expr, actual: Expr, expected: Expr) {
        let mut declarations = self.declarations.clone();
        declarations.push(Declaration::Theorem {
            id: id(240, 8),
            proposition: eq(ty.clone(), actual, expected.clone()),
            evidence: refl(ty, expected),
        });
        check_environment(&declarations, &mut budget()).unwrap();
        check_declarations(&declarations).unwrap();
    }

    fn reject(&self, declaration: Declaration) {
        let mut declarations = self.declarations.clone();
        declarations.push(declaration);
        let bad = id(240, 8);
        assert_eq!(
            check_environment(&declarations, &mut budget()).err(),
            Some(CheckError::InDeclaration(
                bad,
                Box::new(CheckError::TypeMismatch)
            ))
        );
        assert_eq!(
            check_declarations(&declarations).err(),
            Some(IndependentDependentError::InDeclaration(
                bad,
                Box::new(IndependentDependentError::TypeMismatch)
            ))
        );
    }
}

#[test]
fn contextual_list_projection_and_signed_lookup_domain() {
    let model = ListDomain::new();
    for (items, size, index, result) in [
        (&[][..], 2, 0, None),
        (&[0, -7][..], 0, 0, Some(0)),
        (&[0, -7][..], 1, 1, Some(-7)),
        (&[0, -7][..], 99, 2, None),
        (&[0, -7][..], 2, -1, None),
        (&[0, -7][..], 2, i64::MIN, None),
        (&[0, -7][..], 2, i64::MAX, None),
    ] {
        let field = model.projection(items, size);
        model.expect(
            model.list_type(e(Int)),
            field.clone(),
            model.list_value(items),
        );
        model.expect(
            e(Int),
            app(global(model.length), field.clone()),
            int(items.len() as i64),
        );
        let get = model.lookup(field.clone(), index);
        let expected = match result {
            Some(value) => model.present(e(Int), int(value)),
            None => model.missing(e(Int)),
        };
        model.expect(model.outcome_type(e(Int)), get.clone(), expected);
        model.expect(
            e(Bool),
            model.defined(get.clone()),
            bool_lit(result.is_some()),
        );
        model.expect(
            e(Bool),
            model.index_domain(field, index),
            model.defined(get),
        );
    }
}

#[test]
fn contextual_list_required_and_selected_definedness() {
    let model = ListDomain::new();
    let good = model.lookup(model.list_value(&[7]), 0);
    let bad = model.lookup(model.list_value(&[7]), 1);
    let yes = model.present(e(Bool), bool_lit(true));
    let no = model.present(e(Bool), bool_lit(false));
    let absent = model.missing(e(Int));
    let seven = model.present(e(Int), int(7));
    for (term, expected) in [
        (
            model.required_then(bad.clone(), good.clone()),
            absent.clone(),
        ),
        (
            model.required_then(good.clone(), bad.clone()),
            absent.clone(),
        ),
        (
            model.required_then(good.clone(), good.clone()),
            seven.clone(),
        ),
        (
            model.selected(yes.clone(), good.clone(), bad.clone()),
            seven.clone(),
        ),
        (model.selected(no.clone(), bad.clone(), good.clone()), seven),
        (
            model.selected(yes, bad.clone(), good.clone()),
            absent.clone(),
        ),
        (model.selected(no, good.clone(), bad), absent.clone()),
        (
            model.selected(model.missing(e(Bool)), good.clone(), good),
            absent,
        ),
    ] {
        model.expect(model.outcome_type(e(Int)), term, expected);
    }
}

#[test]
fn contextual_list_rejects_wrong_owner_element_and_default() {
    let model = ListDomain::new();
    let wrong_owner = family_app(model.other_construct, [model.list_value(&[0]), int(1)]);
    model.expect(
        global(model.other),
        wrong_owner.clone(),
        wrong_owner.clone(),
    );
    model.reject(Declaration::Definition {
        id: id(240, 8),
        ty: model.list_type(e(Int)),
        body: app(global(model.project), wrong_owner),
    });
    let bool_list = family_app(
        model.cons,
        [e(Bool), bool_lit(false), family_app(model.nil, [e(Bool)])],
    );
    model.expect(
        model.list_type(e(Bool)),
        bool_list.clone(),
        bool_list.clone(),
    );
    model.reject(Declaration::Definition {
        id: id(240, 8),
        ty: global(model.carrier),
        body: family_app(model.construct, [bool_list.clone(), int(1)]),
    });
    model.reject(Declaration::Definition {
        id: id(240, 8),
        ty: model.outcome_type(e(Int)),
        body: apps(global(model.get), [bool_list, int(0)]),
    });
    model.reject(Declaration::Definition {
        id: id(240, 8),
        ty: model.outcome_type(e(Int)),
        body: apps(global(model.get), [model.list_value(&[0]), bool_lit(false)]),
    });
    let ty = model.outcome_type(e(Int));
    let fabricated = model.present(e(Int), int(0));
    model.reject(Declaration::Theorem {
        id: id(240, 8),
        proposition: eq(
            ty.clone(),
            model.lookup(model.list_value(&[]), 0),
            fabricated.clone(),
        ),
        evidence: refl(ty, fabricated),
    });
}

#[test]
fn held_list_open_operation_and_obligation_agree_on_checked_conditions() {
    use crate::held_list_domain::HeldListCondition;
    let model = ListDomain::new();
    for (condition, items, index, size, result) in [
        (
            HeldListCondition::LogicalLength,
            &[20, 30][..],
            1,
            0,
            Some(30),
        ),
        (
            HeldListCondition::LogicalLength,
            &[20, 30][..],
            2,
            4,
            Some(-1),
        ),
        (
            HeldListCondition::LogicalLength,
            &[][..],
            i64::MIN,
            4,
            Some(-1),
        ),
        (HeldListCondition::StoredSize, &[][..], 0, 2, None),
        (HeldListCondition::StoredSize, &[20, 30][..], 2, 4, None),
        (HeldListCondition::StoredSize, &[20, 30][..], 0, 4, Some(20)),
        (HeldListCondition::Eager, &[20, 30][..], 2, 4, None),
        (HeldListCondition::Eager, &[20, 30][..], -1, 4, None),
        (HeldListCondition::Eager, &[20, 30][..], 1, 0, Some(-1)),
    ] {
        let op = id(243, 0);
        let domain = id(243, 1);
        let generated = model
            .domain
            .refinement(condition, -1, op, domain, &mut budget())
            .unwrap();
        let mut declarations = model.declarations.clone();
        declarations.extend([generated.operation, generated.obligation]);
        let args = [model.list_value(items), int(index), int(size)];
        let outcome = apps(global(op), args.clone());
        let obligation = apps(global(domain), args);
        let expected = match result {
            Some(n) => model.present(e(Int), int(n)),
            None => model.missing(e(Int)),
        };
        for (ordinal, ty, actual, expected) in [
            (2, model.outcome_type(e(Int)), outcome.clone(), expected),
            (3, e(Bool), obligation.clone(), bool_lit(result.is_some())),
            (4, e(Bool), model.defined(outcome), obligation),
        ] {
            declarations.push(Declaration::Theorem {
                id: id(243, ordinal),
                proposition: eq(ty.clone(), actual, expected.clone()),
                evidence: refl(ty, expected),
            });
        }
        check_environment(&declarations, &mut budget()).unwrap();
        check_declarations(&declarations).unwrap();
    }
}

#[test]
fn held_logical_list_universal_definedness() {
    use crate::held_list_domain::HeldListCondition;
    use crate::held_list_universal::HeldListUniversal;

    let model = ListDomain::new();
    let operation = id(244, 0);
    let refinement = model
        .domain
        .refinement(
            HeldListCondition::LogicalLength,
            -1,
            operation,
            id(244, 1),
            &mut budget(),
        )
        .unwrap();
    let proof = HeldListUniversal {
        domain: model.domain,
        nil: model.nil,
        cons: model.cons,
        owner: [245; 32],
    };
    let mut declarations = model.declarations.clone();
    declarations.extend([refinement.operation, refinement.obligation]);
    declarations.extend(proof.declarations(operation, -1).unwrap());
    let mut limits = Budget::new(Limits {
        steps: crate::dependent_replay::CHECK_STEPS,
        ..Limits::default()
    })
    .unwrap();
    let env = check_environment(&declarations, &mut limits).unwrap();
    check_declarations(&declarations).unwrap();

    // The quantified result applies to the logical view sequence, not the
    // parent storage or stored size. Supply actual constructive evidence.
    let safe = e(Refl(e(Bool), e(BoolLit(true))));
    let nil = model.list_value(&[]);
    let rep_nil = global(proof.representable_nil());
    let one = model.list_value(&[30]);
    let rep_one = family_app(
        proof.representable_cons(),
        [int(30), nil, rep_nil.clone(), safe.clone()],
    );
    let view = model.list_value(&[20, 30]);
    let rep_view = family_app(
        proof.representable_cons(),
        [int(20), one, rep_one, safe.clone()],
    );
    env.check_term(&rep_view, &proof.rep(view.clone()), &mut budget())
        .unwrap();
    assert!(env
        .check_term(&rep_nil, &proof.rep(view.clone()), &mut budget())
        .is_err());
    let guarded = family_app(
        proof.guarded_theorem(),
        [view.clone(), rep_view.clone(), int(i64::MAX), int(i64::MIN)],
    );
    let target = e(Eq(
        e(Bool),
        model.defined(family_app(
            operation,
            [view.clone(), int(i64::MAX), int(i64::MIN)],
        )),
        e(BoolLit(true)),
    ));
    env.check_proof(&target, &guarded, &mut budget()).unwrap();
    // The premise proof cannot be fabricated for either end of the signed range.
    let premise = e(Refl(e(Bool), e(BoolLit(false))));
    let apply = |index| {
        family_app(
            proof.guard_premise_theorem(),
            [view.clone(), rep_view.clone(), int(index), premise.clone()],
        )
    };
    env.infer(&apply(1), &mut budget()).unwrap();
    for index in [i64::MIN, -1, 2, i64::MAX] {
        assert!(env.infer(&apply(index), &mut budget()).is_err());
    }

    // Core format round trip is mathematical replay, not authentic law proof.
    use crate::dependent_replay::{DependentArtifact, DependentReplayError};
    let requirements = vec![proof.held_requirement("held-core", "LogicalList", "guarded")];
    let artifact = DependentArtifact::new(requirements.clone(), declarations.clone()).unwrap();
    let wire = artifact.encode().unwrap();
    let recovered = DependentArtifact::decode(&wire).unwrap();
    recovered
        .check_project(&requirements, &declarations)
        .unwrap();
    check_declarations(&recovered.declarations).unwrap();
    let mut stale = requirements.clone();
    stale[0].requirement.signature.push('!');
    assert!(matches!(
        recovered.check_project(&stale, &declarations),
        Err(DependentReplayError::ProjectRequirementMismatch)
    ));

    // Same typed operation signature, but an independent stored size or eager
    // evaluation cannot substitute for the checked logical-length guard.
    for condition in [HeldListCondition::StoredSize, HeldListCondition::Eager] {
        let wrong = model
            .domain
            .refinement(condition, -1, operation, id(244, 1), &mut budget())
            .unwrap();
        let mut mismatch = declarations.clone();
        mismatch[model.declarations.len()] = wrong.operation;
        mismatch[model.declarations.len() + 1] = wrong.obligation;
        assert!(matches!(
            check_environment(&mismatch, &mut Budget::new(Limits { steps: crate::dependent_replay::CHECK_STEPS, ..Limits::default() }).unwrap()),
            Err(CheckError::InDeclaration(id, _)) if id == proof.guarded_theorem()
        ));
        assert!(matches!(
            check_declarations(&mismatch),
            Err(IndependentDependentError::InDeclaration(id, _)) if id == proof.guarded_theorem()
        ));
        assert!(matches!(
            recovered.check_project(&requirements, &mismatch),
            Err(DependentReplayError::ProjectDeclarationMismatch)
        ));
    }
}

#[test]
fn held_native_view_window_arithmetic() {
    use crate::dependent_replay::{
        DependentArtifact, DependentReplayError, DependentRequirement, CHECK_STEPS,
    };
    use crate::held_list_universal::view::{inline_bounds, window_arithmetic};
    use crate::replay::{Artifact, Requirement};
    use sha2::{Digest, Sha256};

    let declarations = vec![
        window_arithmetic(id(246, 0)).unwrap(),
        inline_bounds(id(246, 1)).unwrap(),
    ];
    let mut limits = Budget::new(Limits {
        steps: CHECK_STEPS,
        ..Limits::default()
    })
    .unwrap();
    check_environment(&declarations, &mut limits).unwrap();
    check_declarations(&declarations).unwrap();

    for (n, declaration) in declarations.into_iter().enumerate() {
        let Declaration::Theorem {
            id,
            proposition,
            evidence,
        } = &declaration
        else {
            panic!("arithmetic theorem")
        };
        let Node::ScalarProof { certificate, .. } = evidence.node() else {
            panic!("scalar evidence")
        };
        let signature = if n == 0 {
            "forall offset,length,skip within native window premises. drop preserves end and bounds; strict skip maps to an in-range slot"
        } else {
            "forall length,index with native length bound. unsigned inline get decision equals signed nonnegative index < length"
        };
        let requirement = Requirement {
            package: "held-core".into(),
            module: "NativeViewArithmetic".into(),
            function: format!("held_window_theorem_{n}"),
            arity: if n == 0 { 3 } else { 2 },
            signature: signature.into(),
            access: "public".into(),
            requirement_digest: format!("{:x}", Sha256::digest(signature.as_bytes())),
        };
        let env = check_environment(&[], &mut budget()).unwrap();
        let model = env.scalar_obligation(proposition, &mut budget()).unwrap();
        // Scalar mathematical replay is its own existing wire format; the
        // full wide arithmetic certificate may exceed dependent JSON tokens.
        // Do not relax that transport bound or conflate scalar replay with
        // the later source-bound structural list artifact.
        let saved =
            Artifact::new(requirement.clone(), model.clone(), (**certificate).clone()).unwrap();
        let replayed = Artifact::decode(&saved.encode().unwrap()).unwrap();
        replayed.check_project(&requirement, &model).unwrap();
        crate::scalar_independent::check(&model, &replayed.certificate).unwrap();

        let mut dependent_requirement = requirement;
        dependent_requirement.access = "theorem".into();
        dependent_requirement.arity += 1; // explicit premise binder in the dependent proposition
        let dep_target = DependentRequirement {
            theorem: *id,
            requirement: dependent_requirement,
        };
        match DependentArtifact::new(vec![dep_target.clone()], vec![declaration.clone()]) {
            Ok(artifact) => {
                let replayed = DependentArtifact::decode(&artifact.encode().unwrap()).unwrap();
                replayed
                    .check_project(&[dep_target], &[declaration])
                    .unwrap();
                check_declarations(&replayed.declarations).unwrap();
            }
            Err(DependentReplayError::LimitExceeded {
                resource: "JSON tokens",
                ..
            }) if n == 0 => {
                eprintln!("wide window arithmetic exceeds dependent replay JSON token ceiling; scalar replay passed");
            }
            Err(error) => panic!("unexpected dependent arithmetic replay failure: {error:?}"),
        }
    }
}

#[test]
fn held_native_view_reifies_exact_initialized_window_and_observations() {
    use crate::held_list_domain::HeldListCondition;
    use crate::held_list_universal::{
        view::{LogicalWindow, NATIVE_MAX_CAPACITY},
        HeldListUniversal,
    };

    let model = ListDomain::new();
    let operation = id(247, 0);
    let refinement = model
        .domain
        .refinement(
            HeldListCondition::LogicalLength,
            -1,
            operation,
            id(247, 1),
            &mut budget(),
        )
        .unwrap();
    let proof = HeldListUniversal {
        domain: model.domain,
        nil: model.nil,
        cons: model.cons,
        owner: [248; 32],
    };
    let mut declarations = model.declarations.clone();
    declarations.extend([refinement.operation, refinement.obligation]);
    declarations.extend(proof.declarations(operation, -1).unwrap());

    let written = [91, i64::MIN, -7, i64::MAX, 97];
    let root = LogicalWindow::owned(&written).unwrap();
    let view = root.drop(1).tail().unwrap();
    assert_eq!(
        (view.offset(), view.length(), view.values()),
        (2, 3, &written[2..])
    );
    let clipped = view.take(2);
    assert_eq!(
        (clipped.offset(), clipped.length(), clipped.values()),
        (0, 2, &written[2..4])
    );
    let empty = view.drop(i64::MAX);
    assert_eq!((empty.offset(), empty.length()), (5, 0));
    assert!(empty.tail().is_none());
    assert_eq!(view.drop(i64::MIN), view);
    assert!(view.take(i64::MIN).values().is_empty());
    assert!(LogicalWindow::checked(&written, 4, 0, 1).is_none());
    assert!(LogicalWindow::checked(&written, NATIVE_MAX_CAPACITY + 1, 0, 1).is_none());
    assert!(LogicalWindow::checked(&written, 5, u64::MAX, 0).is_none());
    assert!(LogicalWindow::checked(&written, 5, 4, 2).is_none());
    assert!(LogicalWindow::checked(&written, 5, 1, u64::MAX).is_none());
    // Written prefix, NOT the owned parent's logical length, is the bound:
    // a later extension can have initialized slots beyond that length.
    let extended = LogicalWindow::checked(&written, 8, 2, 3).unwrap();
    assert_eq!(extended.values(), view.values());

    let observed = [
        (i64::MIN, None),
        (-1, None),
        (0, Some(-7)),
        (1, Some(i64::MAX)),
        (2, Some(97)),
        (3, None),
        (i64::MAX, None),
    ];
    let ds = view
        .observation_declarations(proof, [249; 32], 3, &observed)
        .unwrap();
    let mut exact = declarations.clone();
    exact.extend(ds);
    let limits = || {
        Budget::new(Limits {
            steps: crate::dependent_replay::CHECK_STEPS,
            ..Limits::default()
        })
        .unwrap()
    };
    check_environment(&exact, &mut limits()).unwrap();
    check_declarations(&exact).unwrap();
    use crate::dependent_replay::{DependentArtifact, DependentReplayError};
    let requirements = vec![proof.held_requirement("held-core", "LogicalWindow", "guarded")];
    let artifact = DependentArtifact::new(requirements.clone(), exact.clone()).unwrap();
    let wire = artifact.encode().unwrap();
    let recovered = DependentArtifact::decode(&wire).unwrap();
    recovered.check_project(&requirements, &exact).unwrap();
    check_declarations(&recovered.declarations).unwrap();
    // The same logical sequence in a fresh owned allocation has different
    // written-prefix/offset provenance. Its mathematical proofs also check,
    // but it cannot be substituted into the original ordered replay model.
    let mut changed = declarations.clone();
    changed.extend(
        LogicalWindow::owned(view.values())
            .unwrap()
            .observation_declarations(proof, [249; 32], 3, &observed)
            .unwrap(),
    );
    check_environment(&changed, &mut limits()).unwrap();
    check_declarations(&changed).unwrap();
    assert!(matches!(
        recovered.check_project(&requirements, &changed),
        Err(DependentReplayError::ProjectDeclarationMismatch)
    ));

    // Exercise the complete bound of the planned source-side observation
    // trace under the existing dependent replay limits. These observations
    // come from known Rust slices, not native runtime execution.
    let windows = [
        root,
        root.drop(1),
        view,
        view.drop(1),
        clipped,
        view.take(i64::MAX),
        empty,
        view.drop(i64::MIN),
        view.take(i64::MIN),
    ];
    let mut trace = declarations.clone();
    for (n, window) in windows.into_iter().enumerate() {
        let values = window.values();
        let observations = [i64::MIN, -1]
            .into_iter()
            .chain(0..window.length())
            .chain([window.length(), i64::MAX])
            .map(|index| {
                (
                    index,
                    usize::try_from(index)
                        .ok()
                        .and_then(|i| values.get(i).copied()),
                )
            })
            .collect::<Vec<_>>();
        trace.extend(
            window
                .observation_declarations(
                    proof,
                    [200 + n as u8; 32],
                    window.length(),
                    &observations,
                )
                .unwrap(),
        );
    }
    check_environment(&trace, &mut limits()).unwrap();
    check_declarations(&trace).unwrap();
    let complete = DependentArtifact::new(requirements.clone(), trace.clone()).unwrap();
    let replayed = DependentArtifact::decode(&complete.encode().unwrap()).unwrap();
    replayed.check_project(&requirements, &trace).unwrap();
    check_declarations(&replayed.declarations).unwrap();

    // Wrong signed value, wrong length, and wrong missing observation fail
    // actual dependent proof checking, not only a separate Rust predicate.
    for (length, observations) in [
        (2, observed.to_vec()),
        (3, vec![(0, Some(91))]),
        (3, vec![(1, None)]),
        (3, vec![(i64::MIN, Some(0))]),
    ] {
        let mut wrong = declarations.clone();
        wrong.extend(
            view.observation_declarations(proof, [249; 32], length, &observations)
                .unwrap(),
        );
        assert!(check_environment(&wrong, &mut limits()).is_err());
        assert!(check_declarations(&wrong).is_err());
    }
}

#[test]
fn held_bytes_constructor_universal_conversion() {
    use crate::held_list_domain::HeldListCondition;
    use crate::held_list_universal::{bytes::HeldBytes, HeldListUniversal};
    let model = ListDomain::new();
    let operation = id(244, 0);
    let stored = id(244, 2);
    let mut declarations = model.declarations.clone();
    for (condition, op, obligation) in [
        (HeldListCondition::LogicalLength, operation, id(244, 1)),
        (HeldListCondition::StoredSize, stored, id(244, 3)),
    ] {
        let refinement = model
            .domain
            .refinement(condition, -1, op, obligation, &mut budget())
            .unwrap();
        declarations.extend([refinement.operation, refinement.obligation]);
    }
    let proof = HeldListUniversal {
        domain: model.domain,
        nil: model.nil,
        cons: model.cons,
        owner: [245; 32],
    };
    declarations.extend(proof.declarations(operation, -1).unwrap());
    let bytes = HeldBytes {
        list: proof,
        owner: [246; 32],
    };
    declarations.extend(bytes.declarations(stored));
    let mut limits = Budget::new(Limits {
        steps: crate::dependent_replay::CHECK_STEPS,
        ..Limits::default()
    })
    .unwrap();
    check_environment(&declarations, &mut limits).unwrap();
    check_declarations(&declarations).unwrap();
    // Distinct Bytes carrier cannot be replaced by a structural List or
    // by a signed value outside the byte range.
    let env = check_environment(
        &declarations,
        &mut Budget::new(Limits {
            steps: crate::dependent_replay::CHECK_STEPS,
            ..Limits::default()
        })
        .unwrap(),
    )
    .unwrap();
    assert!(env
        .check_term(&model.list_value(&[1]), &bytes.bytes_type(), &mut budget())
        .is_err());
    for invalid in [-1, 256, i64::MAX] {
        let wrong = bytes.cons_with_range(
            int(invalid),
            e(Refl(e(Bool), e(BoolLit(true)))),
            bytes.empty(),
        );
        assert!(env
            .check_term(&wrong, &bytes.bytes_type(), &mut budget())
            .is_err());
    }
    // Distinct Bytes semantics also covers non-UTF8 raw bytes. This is
    // deliberately NOT a String constructor instance.
    let (binary, witness) = bytes.reify(&[0, 127, 128, 255]).unwrap();
    env.check_term(&witness, &bytes.convertible(binary.clone()), &mut budget())
        .unwrap();
    let expected = model.list_value(&[0, 127, 128, 255]);
    env.check_proof(
        &eq(
            model.list_type(e(Int)),
            bytes.to_list(binary),
            expected.clone(),
        ),
        &refl(model.list_type(e(Int)), expected),
        &mut budget(),
    )
    .unwrap();
    let limits = || {
        Budget::new(Limits {
            steps: crate::dependent_replay::CHECK_STEPS,
            ..Limits::default()
        })
        .unwrap()
    };
    let mut exact = declarations.clone();
    for (n, text) in ["", "Ascii", "é", "💡", "a\0é", "\u{7f}"]
        .into_iter()
        .enumerate()
    {
        let values = text
            .as_bytes()
            .iter()
            .map(|b| i64::from(*b))
            .collect::<Vec<_>>();
        exact.extend(
            bytes
                .observation_declarations(
                    [200 + n as u8; 32],
                    stored,
                    text,
                    text.as_bytes(),
                    &values,
                    values.len() as i64,
                    values.len() as i64,
                )
                .unwrap(),
        );
    }
    check_environment(&exact, &mut limits()).unwrap();
    check_declarations(&exact).unwrap();
    use crate::dependent_replay::{DependentArtifact, DependentReplayError, DependentRequirement};
    use crate::replay::Requirement;
    use sha2::{Digest, Sha256};
    let statement="forall bounded Bytes. exact conversion preserves ordered unsigned Int slots and raw length; stored-size byte guard defined";
    let requirement = DependentRequirement {
        theorem: bytes.constructor_totality(),
        requirement: Requirement {
            package: "held-core".into(),
            module: "BytesConstruction".into(),
            function: "constructor_subset".into(),
            arity: 3,
            signature: statement.into(),
            access: "theorem".into(),
            requirement_digest: format!("{:x}", Sha256::digest(statement.as_bytes())),
        },
    };
    let requirements = vec![requirement];
    let artifact = DependentArtifact::new(requirements.clone(), exact.clone()).unwrap();
    let recovered = DependentArtifact::decode(&artifact.encode().unwrap()).unwrap();
    recovered.check_project(&requirements, &exact).unwrap();
    check_declarations(&recovered.declarations).unwrap();

    // Same-length unrelated Bytes, reordered/signed/wrong Int slots and
    // independently wrong size or list length all fail the actual proof.
    for (raw, list, size, list_len) in [
        (b"bb".as_slice(), vec![97, 97], 2, 2),
        (b"aa".as_slice(), vec![97, 98], 2, 2),
        (b"aa".as_slice(), vec![-159, 97], 2, 2),
        (b"aa".as_slice(), vec![97, 97], 3, 2),
        (b"aa".as_slice(), vec![97, 97], 2, 1),
    ] {
        let mut wrong = declarations.clone();
        wrong.extend(
            bytes
                .observation_declarations([230; 32], stored, "aa", raw, &list, size, list_len)
                .unwrap(),
        );
        assert!(check_environment(&wrong, &mut limits()).is_err());
        assert!(check_declarations(&wrong).is_err());
        assert!(matches!(
            recovered.check_project(&requirements, &wrong),
            Err(DependentReplayError::ProjectDeclarationMismatch)
        ));
    }
}

#[test]
fn held_bytes_builder_prefix_arithmetic_replays_separately() {
    use crate::dependent_replay::{DependentArtifact, DependentRequirement, CHECK_STEPS};
    use crate::held_list_universal::bytes::builder_prefix_arithmetic;
    use crate::replay::Requirement;
    use sha2::{Digest, Sha256};
    let theorem_id = id(248, 0);
    let declarations = vec![builder_prefix_arithmetic(theorem_id).unwrap()];
    let env = check_environment(
        &declarations,
        &mut Budget::new(Limits {
            steps: CHECK_STEPS,
            ..Limits::default()
        })
        .unwrap(),
    )
    .unwrap();
    // No huge allocation: exercise the actual native cap edge through
    // the checked arithmetic premise, including invalid signs/overflow.
    let cap = crate::held_list_universal::view::NATIVE_MAX_CAPACITY as i64;
    let apply = |n| family_app(theorem_id, [int(n), refl(e(Bool), e(BoolLit(true)))]);
    for n in [0, cap - 1] {
        env.infer(&apply(n), &mut budget()).unwrap();
    }
    for n in [-1, cap, i64::MAX] {
        assert!(env.infer(&apply(n), &mut budget()).is_err());
    }
    check_declarations(&declarations).unwrap();
    let statement =
        "forall native List prefix length n with 0 <= n < cap. signed room and 0 <= n+1 <= cap";
    let requirements = vec![DependentRequirement {
        theorem: theorem_id,
        requirement: Requirement {
            package: "held-core".into(),
            module: "BytesConstruction".into(),
            function: "bounded_prefix".into(),
            arity: 2,
            signature: statement.into(),
            access: "theorem".into(),
            requirement_digest: format!("{:x}", Sha256::digest(statement.as_bytes())),
        },
    }];
    let saved = DependentArtifact::new(requirements.clone(), declarations.clone()).unwrap();
    let replayed = DependentArtifact::decode(&saved.encode().unwrap()).unwrap();
    replayed
        .check_project(&requirements, &declarations)
        .unwrap();
    check_declarations(&replayed.declarations).unwrap();
}

#[test]
fn held_bytes_slice_structural_refinement() {
    use crate::held_list_domain::HeldListCondition;
    use crate::held_list_universal::{
        bytes::{slice::HeldSlice, HeldBytes},
        HeldListUniversal,
    };
    let model = ListDomain::new();
    let (logical, stored) = (id(244, 0), id(244, 2));
    let mut declarations = model.declarations.clone();
    for (condition, op, obligation) in [
        (HeldListCondition::LogicalLength, logical, id(244, 1)),
        (HeldListCondition::StoredSize, stored, id(244, 3)),
    ] {
        let refinement = model
            .domain
            .refinement(condition, -1, op, obligation, &mut budget())
            .unwrap();
        declarations.extend([refinement.operation, refinement.obligation]);
    }
    let proof = HeldListUniversal {
        domain: model.domain,
        nil: model.nil,
        cons: model.cons,
        owner: [245; 32],
    };
    declarations.extend(proof.declarations(logical, -1).unwrap());
    let bytes = HeldBytes {
        list: proof,
        owner: [246; 32],
    };
    declarations.extend(bytes.declarations(stored));
    let slice = HeldSlice {
        bytes,
        owner: [247; 32],
    };
    declarations.extend(slice.declarations());
    let env = check_environment(
        &declarations,
        &mut Budget::new(Limits {
            steps: crate::dependent_replay::CHECK_STEPS,
            ..Limits::default()
        })
        .unwrap(),
    )
    .unwrap();
    check_declarations(&declarations).unwrap();
    let (raw, convertible) = bytes.reify(&[1, 2]).unwrap();
    assert!(env
        .check_term(&convertible, &slice.representable(raw), &mut budget())
        .is_err());
    assert!(env
        .infer(
            &slice.operation(model.list_value(&[1]), int(0), int(1)),
            &mut budget()
        )
        .is_err());

    use crate::dependent_replay::{
        DependentArtifact, DependentReplayError, DependentRequirement, CHECK_STEPS,
    };
    use crate::held_list_universal::bytes::slice::SliceObservation;
    use crate::replay::Requirement;
    use sha2::{Digest, Sha256};
    let limits = || {
        Budget::new(Limits {
            steps: CHECK_STEPS,
            ..Limits::default()
        })
        .unwrap()
    };
    let raw = [0, 0xc3, 0xa9, 0xff, 97];
    let cases = [
        (0, 0, SliceObservation::Ok(&[])),
        (5, 0, SliceObservation::Ok(&[])),
        (1, 2, SliceObservation::Ok(&raw[1..3])),
        (2, 1, SliceObservation::Ok(&raw[2..3])),
        (0, 5, SliceObservation::Ok(&raw)),
        (6, 0, SliceObservation::BoundsError),
        (-1, 1, SliceObservation::BoundsError),
        (0, -1, SliceObservation::BoundsError),
        (i64::MIN, 0, SliceObservation::BoundsError),
        (i64::MAX, i64::MAX, SliceObservation::BoundsError),
        (4, 2, SliceObservation::BoundsError),
    ];
    let mut exact = declarations.clone();
    let mut changed_slot = None;
    for (ordinal, (a, n, obs)) in cases.into_iter().enumerate() {
        let start = exact.len();
        exact.extend(
            slice
                .observation_declarations([200 + ordinal as u8; 32], &raw, a, n, obs)
                .unwrap(),
        );
        if (a, n) == (1, 2) {
            changed_slot = Some((start..exact.len(), [200 + ordinal as u8; 32]));
        }
    }
    for (ordinal, input, start, count, observed) in [
        (
            220u8,
            raw.as_slice(),
            1,
            i64::MAX,
            SliceObservation::BoundsError,
        ),
        (221, "é\0".as_bytes(), 1, 1, SliceObservation::Ok(&[0xa9])),
        (222, &[][..], 0, 0, SliceObservation::Ok(&[])),
        (
            223,
            raw.as_slice(),
            i64::MAX,
            i64::MIN.wrapping_sub(i64::MAX),
            SliceObservation::BoundsError,
        ),
    ] {
        exact.extend(
            slice
                .observation_declarations([ordinal; 32], input, start, count, observed)
                .unwrap(),
        );
    }
    check_environment(&exact, &mut limits()).unwrap();
    check_declarations(&exact).unwrap();
    let requirements=[
        ("definedness",4,slice.definedness_theorem(),"forall representable raw Bytes and signed start,count. Ok iff exact safe native bounds"),
        ("failure",5,slice.failure_theorem(),"forall representable raw and signed start,count failing guard. Err exact bounds identity"),
        ("success",11,slice.success_theorem(),"forall representable raw signed start,count and two exact splits with successful guard. Ok exact ordered payload"),
    ].into_iter().map(|(name,arity,theorem,statement)|DependentRequirement{
        theorem,requirement:Requirement{package:"held-core".into(),module:"BytesSlice".into(),function:name.into(),arity,
        signature:statement.into(),access:"theorem".into(),requirement_digest:format!("{:x}",Sha256::digest(statement.as_bytes()))},
    }).collect::<Vec<_>>();
    let saved = DependentArtifact::new(requirements.clone(), exact.clone()).unwrap();
    let recovered = DependentArtifact::decode(&saved.encode().unwrap()).unwrap();
    recovered.check_project(&requirements, &exact).unwrap();
    check_declarations(&recovered.declarations).unwrap();
    let (range, owner) = changed_slot.unwrap();
    let mut changed = exact.clone();
    let alternative = slice
        .observation_declarations(owner, &raw, 0, 2, SliceObservation::Ok(&raw[..2]))
        .unwrap();
    assert_eq!(range.len(), alternative.len());
    changed.splice(range, alternative);
    check_environment(&changed, &mut limits()).unwrap();
    check_declarations(&changed).unwrap();
    assert!(matches!(
        recovered.check_project(&requirements, &changed),
        Err(DependentReplayError::ProjectDeclarationMismatch)
    ));

    assert!(SliceObservation::checked_error("invalid utf-8").is_none());
    assert_eq!(
        SliceObservation::checked_error("byte slice out of bounds"),
        Some(SliceObservation::BoundsError)
    );
    for (a, n, obs) in [
        (1, 2, SliceObservation::Ok(&raw[..2])),
        (1, 2, SliceObservation::BoundsError),
        (6, 0, SliceObservation::Ok(&[])),
    ] {
        let mut wrong = declarations.clone();
        wrong.extend(
            slice
                .observation_declarations([250; 32], &raw, a, n, obs)
                .unwrap(),
        );
        assert!(check_environment(&wrong, &mut limits()).is_err());
        assert!(check_declarations(&wrong).is_err());
        assert!(matches!(
            recovered.check_project(&requirements, &wrong),
            Err(DependentReplayError::ProjectDeclarationMismatch)
        ));
    }
}

#[test]
fn held_bytes_slice_native_arithmetic() {
    use crate::dependent_replay::{
        DependentArtifact, DependentReplayError, DependentRequirement, CHECK_STEPS,
    };
    use crate::held_list_universal::bytes::slice::{
        native_bounds_arithmetic, split_step_arithmetic,
    };
    use crate::replay::{Artifact, Requirement};
    use sha2::{Digest, Sha256};
    let declarations = vec![
        native_bounds_arithmetic(id(249, 0)).unwrap(),
        split_step_arithmetic(id(249, 1)).unwrap(),
    ];
    check_environment(
        &declarations,
        &mut Budget::new(Limits {
            steps: CHECK_STEPS,
            ..Limits::default()
        })
        .unwrap(),
    )
    .unwrap();
    check_declarations(&declarations).unwrap();
    for (n, declaration) in declarations.into_iter().enumerate() {
        let Declaration::Theorem {
            id,
            proposition,
            evidence,
        } = &declaration
        else {
            panic!("theorem")
        };
        let Node::ScalarProof { certificate, .. } = evidence.node() else {
            panic!("scalar proof")
        };
        let statement = if n == 0 {
            "exact signed and unsigned native Bytes slice bounds equivalence"
        } else {
            "representable split successor is positive with exact predecessor"
        };
        let mut requirement = Requirement {
            package: "held-core".into(),
            module: "BytesSlice".into(),
            function: format!("arithmetic_{n}"),
            arity: if n == 0 { 3 } else { 1 },
            signature: statement.into(),
            access: "public".into(),
            requirement_digest: format!("{:x}", Sha256::digest(statement.as_bytes())),
        };
        let env = check_environment(&[], &mut budget()).unwrap();
        let model = env.scalar_obligation(proposition, &mut budget()).unwrap();
        let artifact =
            Artifact::new(requirement.clone(), model.clone(), (**certificate).clone()).unwrap();
        let recovered = Artifact::decode(&artifact.encode().unwrap()).unwrap();
        recovered.check_project(&requirement, &model).unwrap();
        crate::scalar_independent::check(&model, &recovered.certificate).unwrap();
        requirement.access = "theorem".into();
        requirement.arity += 1;
        let target = DependentRequirement {
            theorem: *id,
            requirement,
        };
        match DependentArtifact::new(vec![target.clone()], vec![declaration.clone()]) {
            Ok(saved) => {
                let recovered = DependentArtifact::decode(&saved.encode().unwrap()).unwrap();
                recovered.check_project(&[target], &[declaration]).unwrap();
                check_declarations(&recovered.declarations).unwrap();
            }
            Err(DependentReplayError::LimitExceeded {
                resource: "JSON tokens",
                ..
            }) if n == 0 => eprintln!(
                "wide native slice arithmetic exceeds dependent JSON limit; scalar replay passed"
            ),
            Err(error) => panic!("unexpected dependent replay limit {error:?}"),
        }
    }
}

#[test]
fn held_utf8_typed_result_and_exact_image_replay() {
    use crate::dependent_replay::{
        DependentArtifact, DependentReplayError, DependentRequirement, CHECK_STEPS,
    };
    use crate::held_list_universal::{
        bytes::{
            slice::utf8::{HeldUtf8, StringValue, INVALID_UTF8},
            HeldBytes,
        },
        HeldListUniversal,
    };
    use crate::replay::Requirement;
    use sha2::{Digest, Sha256};
    let list = ListDomain::new();
    let utf8 = HeldUtf8 {
        bytes: HeldBytes {
            list: HeldListUniversal {
                domain: list.domain,
                nil: list.nil,
                cons: list.cons,
                owner: [245; 32],
            },
            owner: [246; 32],
        },
        owner: [248; 32],
    };
    let base = utf8.declarations();
    let limits = || {
        Budget::new(Limits {
            steps: CHECK_STEPS,
            ..Limits::default()
        })
        .unwrap()
    };
    check_environment(&base, &mut limits()).unwrap();
    check_declarations(&base).unwrap();
    let mut wrong_type = list.declarations.clone();
    wrong_type.extend(base.clone());
    let env = check_environment(&wrong_type, &mut limits()).unwrap();
    let wrong_call = utf8.operation(list.list_value(&[65]));
    assert!(matches!(
        env.infer(&wrong_call, &mut budget()),
        Err(CheckError::TypeMismatch)
    ));
    wrong_type.push(Declaration::Definition {
        id: id(90, 0),
        ty: utf8.result_ty(),
        body: wrong_call,
    });
    assert!(check_declarations(&wrong_type).is_err());
    let mut forged_validity = base.clone();
    forged_validity.push(Declaration::Theorem {
        id: id(90, 0),
        proposition: e(Eq(
            e(Bool),
            utf8.valid(utf8.reify(&[0xa9]).unwrap()),
            e(BoolLit(true)),
        )),
        evidence: e(Refl(e(Bool), e(BoolLit(true)))),
    });
    assert!(check_environment(&forged_validity, &mut limits()).is_err());
    assert!(check_declarations(&forged_validity).is_err());
    let valid: &[&str] = &[
        "",
        "a\0b",
        "\u{7f}\u{80}",
        "\u{7ff}\u{800}",
        "\u{d7ff}\u{e000}",
        "\u{ffff}\u{10000}",
        "\u{10ffff}",
        "e\u{301}",
        "é",
    ];
    let invalid: &[&[u8]] = &[
        &[0x80],
        &[0xc0, 0x80],
        &[0xe0, 0x80, 0x80],
        &[0xf0, 0x80, 0x80, 0x80],
        &[0xed, 0xa0, 0x80],
        &[0xf4, 0x90, 0x80, 0x80],
        &[0xf5, 0x80, 0x80, 0x80],
        &[0xff],
        &[0xc2],
        &[0xe2, 0x82],
        &[0xf0, 0x9f, 0x92],
        &[0xc3, b'a'],
        &[b'a', 0, 0xff],
        &[0xa9],
    ];
    let mut ds = base.clone();
    for (ordinal, text) in valid.iter().enumerate() {
        ds.extend(
            utf8.observation_declarations(
                [ordinal as u8; 32],
                text.as_bytes(),
                Ok(StringValue::from_str(text)),
            )
            .unwrap(),
        );
    }
    for (ordinal, input) in invalid.iter().enumerate() {
        assert!(StringValue::from_utf8(input).is_err());
        ds.extend(
            utf8.observation_declarations(
                [50 + ordinal as u8; 32],
                input,
                Err(StringValue::from_str(INVALID_UTF8)),
            )
            .unwrap(),
        );
    }
    check_environment(&ds, &mut limits()).unwrap();
    check_declarations(&ds).unwrap();
    let requirements = [
        (
            "operation_image", 1, utf8.operation_image_theorem(),
            "forall Bytes. actual decode Result image is exact input on valid UTF8 or exact invalid utf-8 on invalid input",
        ),
        (
            "classify",
            1,
            utf8.classification_theorem(),
            "forall Bytes. Ok iff canonical UTF8 grammar accepts",
        ),
        (
            "roundtrip",
            2,
            utf8.roundtrip_theorem(),
            "forall Bytes and validity witness. encode(validated image)=input",
        ),
        (
            "success",
            2,
            utf8.success_theorem(),
            "forall Bytes and true witness. selected Result is Ok exact image",
        ),
        (
            "failure",
            2,
            utf8.failure_theorem(),
            "forall Bytes and false witness. selected Result is Err exact invalid utf-8",
        ),
    ]
    .into_iter()
    .map(|(name, arity, theorem, statement)| DependentRequirement {
        theorem,
        requirement: Requirement {
            package: "held-core".into(),
            module: "BytesUtf8".into(),
            function: name.into(),
            arity,
            signature: statement.into(),
            access: "theorem".into(),
            requirement_digest: format!("{:x}", Sha256::digest(statement.as_bytes())),
        },
    })
    .collect::<Vec<_>>();
    let saved = DependentArtifact::new(requirements.clone(), ds.clone()).unwrap();
    let recovered = DependentArtifact::decode(&saved.encode().unwrap()).unwrap();
    recovered.check_project(&requirements, &ds).unwrap();
    check_declarations(&recovered.declarations).unwrap();
    for (input, observation) in [
        ("é".as_bytes(), Ok(StringValue::from_str("e\u{301}"))),
        ("é".as_bytes(), Err(StringValue::from_str(INVALID_UTF8))),
        (&[0xa9][..], Ok(StringValue::from_str(""))),
        (
            &[0xa9][..],
            Err(StringValue::from_str("byte slice out of bounds")),
        ),
    ] {
        let mut wrong = base.clone();
        wrong.extend(
            utf8.observation_declarations([90; 32], input, observation)
                .unwrap(),
        );
        assert!(check_environment(&wrong, &mut limits()).is_err());
        assert!(check_declarations(&wrong).is_err());
        assert!(matches!(
            recovered.check_project(&requirements, &wrong),
            Err(DependentReplayError::ProjectDeclarationMismatch)
        ));
    }
}

#[test]
fn held_scan_while_window_prefix_and_selected_lookup() {
    use crate::dependent_replay::{
        DependentArtifact, DependentReplayError, DependentRequirement, CHECK_STEPS,
    };
    use crate::held_list_domain::HeldListCondition;
    use crate::held_list_universal::{
        scan::{HeldScan, Predicate},
        view::LogicalWindow,
        HeldListUniversal,
    };
    use crate::replay::Requirement;
    use sha2::{Digest, Sha256};
    let model = ListDomain::new();
    let mut base = model.declarations.clone();
    let logical = id(244, 0);
    let refinement = model
        .domain
        .refinement(
            HeldListCondition::LogicalLength,
            -1,
            logical,
            id(244, 1),
            &mut budget(),
        )
        .unwrap();
    base.extend([refinement.operation, refinement.obligation]);
    let list = HeldListUniversal {
        domain: model.domain,
        nil: model.nil,
        cons: model.cons,
        owner: [245; 32],
    };
    base.extend(list.declarations(logical, -1).unwrap());
    let scan = HeldScan {
        list,
        owner: [248; 32],
    };
    base.extend(scan.declarations());
    let limits = || {
        Budget::new(Limits {
            steps: CHECK_STEPS,
            ..Limits::default()
        })
        .unwrap()
    };
    check_environment(&base, &mut limits()).unwrap();
    check_declarations(&base).unwrap();
    let mut exact = base.clone();
    let backing = [99, 48, 57, 65, 102, 103, 49, 98];
    let view = LogicalWindow::owned(&backing).unwrap().drop(1);
    let cases = [
        (view, 0, 6, Predicate::HexDigit, 4),
        (view, 0, 6, Predicate::Digit, 2),
        (view, 2, 4, Predicate::HexDigit, 4),
        (view, 4, 6, Predicate::HexDigit, 4),
        (view, 7, 7, Predicate::HexDigit, 7),
        (
            LogicalWindow::owned(&[]).unwrap(),
            0,
            0,
            Predicate::Digit,
            0,
        ),
        (
            LogicalWindow::owned(&[i64::MIN, 48]).unwrap(),
            0,
            2,
            Predicate::HexDigit,
            0,
        ),
    ];
    for (n, (w, a, l, p, r)) in cases.into_iter().enumerate() {
        exact.extend(
            scan.observation_declarations(
                [200 + n as u8; 32],
                w,
                a,
                l,
                p,
                &w.values()[a as usize..l as usize],
                r,
            )
            .unwrap(),
        );
    }
    check_environment(&exact, &mut limits()).unwrap();
    check_declarations(&exact).unwrap();
    let requirements=[
        ("prefix",6,scan.prefix_theorem(),"forall witnessed interval and exact predicate. scan stops at limit or first rejected member after only accepted members"),
        ("defined",6,scan.defined_theorem(),"forall witnessed finite interval and predicate. scan is defined"),
        ("fuel",5,scan.fuel_theorem(),"forall witnessed window. exact fuel length equals limit-at"),
        ("lookup",6,scan.selected_lookup_theorem(),"forall witnessed window and representable list. selected lookup is defined"),
    ].into_iter().map(|(name,arity,theorem,statement)|DependentRequirement{
        theorem,requirement:Requirement{package:"held-core".into(),module:"ScanWhile".into(),function:name.into(),arity,
            signature:statement.into(),access:"theorem".into(),requirement_digest:format!("{:x}",Sha256::digest(statement.as_bytes()))}
    }).collect::<Vec<_>>();
    let saved = DependentArtifact::new(requirements.clone(), exact.clone()).unwrap();
    let restored = DependentArtifact::decode(&saved.encode().unwrap()).unwrap();
    restored.check_project(&requirements, &exact).unwrap();
    check_declarations(&restored.declarations).unwrap();
    for (p, fuel, stop) in [
        (Predicate::Digit, &view.values()[..6], 4),
        (Predicate::HexDigit, &[48, 57, 102, 65, 103, 49][..], 4),
        (Predicate::HexDigit, &view.values()[..6], 5),
    ] {
        let mut wrong = base.clone();
        wrong.extend(
            scan.observation_declarations([230; 32], view, 0, 6, p, fuel, stop)
                .unwrap(),
        );
        assert!(check_environment(&wrong, &mut limits()).is_err());
        assert!(check_declarations(&wrong).is_err());
        assert!(matches!(
            restored.check_project(&requirements, &wrong),
            Err(DependentReplayError::ProjectDeclarationMismatch)
        ));
    }
    for (a, l, fuel) in [
        (-1, 2, &[][..]),
        (0, 8, &[][..]),
        (4, 3, &[][..]),
        (0, 6, &[48][..]),
    ] {
        assert!(scan
            .observation_declarations([239; 32], view, a, l, Predicate::Digit, fuel, 0)
            .is_err());
    }
}

#[test]
fn held_scan_while_signed_progress_scalar_replay() {
    use crate::dependent_replay::CHECK_STEPS;
    use crate::held_list_universal::scan::signed_step;
    use crate::replay::{Artifact, Requirement};
    use sha2::{Digest, Sha256};
    let declaration = signed_step(id(249, 0)).unwrap();
    check_environment(
        &[declaration.clone()],
        &mut Budget::new(Limits {
            steps: CHECK_STEPS,
            ..Limits::default()
        })
        .unwrap(),
    )
    .unwrap();
    check_declarations(&[declaration.clone()]).unwrap();
    let Declaration::Theorem {
        proposition,
        evidence,
        ..
    } = &declaration
    else {
        panic!("theorem")
    };
    let Node::ScalarProof { certificate, .. } = evidence.node() else {
        panic!("certificate")
    };
    let statement="nonnegative at strictly below signed limit implies nonwrapping at+1 and exact remaining decrement";
    let requirement = Requirement {
        package: "held-core".into(),
        module: "ScanWhile".into(),
        function: "signed_step".into(),
        arity: 2,
        signature: statement.into(),
        access: "public".into(),
        requirement_digest: format!("{:x}", Sha256::digest(statement.as_bytes())),
    };
    let env = check_environment(&[], &mut budget()).unwrap();
    let model = env.scalar_obligation(proposition, &mut budget()).unwrap();
    let artifact =
        Artifact::new(requirement.clone(), model.clone(), (**certificate).clone()).unwrap();
    let recovered = Artifact::decode(&artifact.encode().unwrap()).unwrap();
    recovered.check_project(&requirement, &model).unwrap();
    crate::scalar_independent::check(&model, &recovered.certificate).unwrap();
}

#[test]
fn held_scan_constructive_interval_and_constructor_window_replay() {
    use crate::dependent_replay::{
        DependentArtifact, DependentReplayError, DependentRequirement, CHECK_STEPS,
    };
    use crate::held_list_domain::HeldListCondition;
    use crate::held_list_universal::{bytes::HeldBytes, scan::HeldScan, HeldListUniversal};
    use crate::replay::Requirement;
    use sha2::{Digest, Sha256};

    let model = ListDomain::new();
    let mut declarations = model.declarations.clone();
    let (logical, stored) = (id(244, 0), id(244, 2));
    for (condition, op, obligation) in [
        (HeldListCondition::LogicalLength, logical, id(244, 1)),
        (HeldListCondition::StoredSize, stored, id(244, 3)),
    ] {
        let refinement = model
            .domain
            .refinement(condition, -1, op, obligation, &mut budget())
            .unwrap();
        declarations.extend([refinement.operation, refinement.obligation]);
    }
    let list = HeldListUniversal {
        domain: model.domain,
        nil: model.nil,
        cons: model.cons,
        owner: [245; 32],
    };
    declarations.extend(list.declarations(logical, -1).unwrap());
    let bytes = HeldBytes {
        list,
        owner: [246; 32],
    };
    declarations.extend(bytes.declarations(stored));
    let scan = HeldScan {
        list,
        owner: [248; 32],
    };
    declarations.extend(scan.declarations());
    declarations.extend(scan.constructive_window_declarations(bytes));
    let limits = || {
        Budget::new(Limits {
            steps: CHECK_STEPS,
            ..Limits::default()
        })
        .unwrap()
    };
    check_environment(&declarations, &mut limits()).unwrap();
    check_declarations(&declarations).unwrap();

    // Instantiate the quantified theorem, not a finite fuel observation.
    // The plan depends on the length and indices only. The actual words
    // and recursive suffix are determined by the theorem's exact lookups.
    let instance = |ordinal, raw: &[u8], at, limit, plan_at, plan_limit, plan_length| {
        let (raw, convertible) = bytes.reify(raw).unwrap();
        let plan = scan
            .closed_interval_plan(plan_length, plan_at, plan_limit)
            .unwrap();
        Declaration::Theorem {
            id: id(249, ordinal),
            proposition: scan.window_exists(
                bytes.to_list(raw.clone()),
                int(at),
                int(limit),
                int(limit - at),
            ),
            evidence: family_app(
                scan.constructor_window_theorem(),
                [raw, convertible, int(at), int(limit), int(limit - at), plan],
            ),
        }
    };
    let mut exact = declarations.clone();
    exact.extend([
        instance(0, b"", 0, 0, 0, 0, 0),
        instance(1, b"0x1fX", 2, 5, 2, 5, 5),
        instance(2, b"azQ12", 2, 5, 2, 5, 5),
        instance(3, b"0x1fX", 3, 5, 3, 5, 5),
        instance(4, b"0x1fX", 5, 5, 5, 5, 5),
    ]);
    let (raw, convertible) = bytes.reify(b"0x1fX").unwrap();
    exact.push(Declaration::Theorem {
        id: id(249, 6),
        proposition: scan.hex_prefix_exists(bytes.to_list(raw.clone()), int(2), int(5), int(3)),
        evidence: family_app(
            scan.constructor_hex_prefix_theorem(),
            [
                raw,
                convertible,
                int(2),
                int(5),
                int(3),
                scan.closed_interval_plan(5, 2, 5).unwrap(),
            ],
        ),
    });
    // Arithmetic certificates also check the signed endpoint independently
    // from the much smaller legitimate native Bytes conversion domain.
    for (ordinal, at, count) in [(7, i64::MAX, 0), (8, i64::MAX - 1, 1)] {
        exact.push(Declaration::Theorem {
            id: id(249, ordinal),
            proposition: scan.interval_plan(int(i64::MAX), int(at), int(i64::MAX), int(count)),
            evidence: scan.closed_interval_plan(i64::MAX, at, i64::MAX).unwrap(),
        });
    }
    check_environment(&exact, &mut limits()).unwrap();
    check_declarations(&exact).unwrap();
    let requirements = [
        ("present_slot", 2, scan.selected_slot_theorem(), "forall lookup outcomes. checked definedness constructs an exact present-value witness"),
        ("window_from_plan", 8, scan.window_from_plan_theorem(), "forall checked arithmetic interval plans, representable lists and exact logical length. exists fuel with exact count and scan window"),
        ("constructor_window", 6, scan.constructor_window_theorem(), "forall convertible Bytes and checked arithmetic interval plans on the raw length. exists exact scan window on the converted List<Int>"),
        ("constructor_hex_prefix", 6, scan.constructor_hex_prefix_theorem(), "forall convertible Bytes and checked arithmetic interval plans on the raw length. exists exact selected window and defined maximal HexDigit prefix"),
    ].into_iter().map(|(name, arity, theorem, statement)| DependentRequirement {
        theorem,
        requirement: Requirement {
            package: "held-core".into(), module: "ScanWhile".into(), function: name.into(),
            arity, signature: statement.into(), access: "theorem".into(),
            requirement_digest: format!("{:x}", Sha256::digest(statement.as_bytes())),
        }
    }).collect::<Vec<_>>();
    let artifact = DependentArtifact::new(requirements.clone(), exact.clone()).unwrap();
    let restored = DependentArtifact::decode(&artifact.encode().unwrap()).unwrap();
    restored.check_project(&requirements, &exact).unwrap();
    check_declarations(&restored.declarations).unwrap();

    // Same count but a different interval; same indices but a different
    // length; wrong suffix count/limit; and a conversion witness for a
    // same-length different raw value must all be rejected.
    let (raw, _) = bytes.reify(b"0x1fX").unwrap();
    let (_, wrong_conversion) = bytes.reify(b"0x2fX").unwrap();
    let wrong_raw = Declaration::Theorem {
        id: id(249, 5),
        proposition: scan.hex_prefix_exists(bytes.to_list(raw.clone()), int(2), int(5), int(3)),
        evidence: family_app(
            scan.constructor_hex_prefix_theorem(),
            [
                raw,
                wrong_conversion,
                int(2),
                int(5),
                int(3),
                scan.closed_interval_plan(5, 2, 5).unwrap(),
            ],
        ),
    };
    for wrong_instance in [
        instance(5, b"0x1fX", 2, 5, 1, 4, 5),
        instance(5, b"0x1fX", 2, 5, 2, 5, 6),
        instance(5, b"0x1fX", 2, 5, 2, 4, 5),
        wrong_raw,
    ] {
        let mut wrong = declarations.clone();
        wrong.push(wrong_instance);
        assert!(check_environment(&wrong, &mut limits()).is_err());
        assert!(check_declarations(&wrong).is_err());
        assert!(matches!(
            restored.check_project(&requirements, &wrong),
            Err(DependentReplayError::ProjectDeclarationMismatch)
        ));
    }
    for (len, at, limit) in [(5, -1, 3), (5, 4, 3), (5, 0, 6), (-1, 0, 0)] {
        assert!(scan.closed_interval_plan(len, at, limit).is_err());
    }
}
