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
