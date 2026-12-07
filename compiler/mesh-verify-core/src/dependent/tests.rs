use super::*;
use Node::*;

fn e(node: Node) -> Expr {
    Expr::new(node).unwrap()
}

fn budget() -> Budget {
    Budget::new(Limits::default()).unwrap()
}

fn env() -> CheckedEnv {
    check_environment(&[], &mut budget()).unwrap()
}

fn id(owner: u8, ordinal: u32) -> GlobalId {
    GlobalId {
        owner: [owner; 32],
        ordinal,
    }
}

fn local(i: u32) -> Expr {
    e(Local(i))
}
fn sort(i: u8) -> Expr {
    e(Sort(i))
}
fn nat(n: u64) -> Expr {
    e(NatLit(n))
}
fn pi(a: Expr, b: Expr) -> Expr {
    e(Pi(a, b))
}
fn lam(a: Expr, b: Expr) -> Expr {
    e(Lam(a, b))
}
fn app(a: Expr, b: Expr) -> Expr {
    e(App(a, b))
}
fn eq(a: Expr, x: Expr, y: Expr) -> Expr {
    e(Eq(a, x, y))
}
fn refl(a: Expr, x: Expr) -> Expr {
    e(Refl(a, x))
}
fn prim(op: Primitive, args: Vec<Expr>) -> Expr {
    e(Prim(op, args))
}

#[test]
fn universes_and_impredicative_prop() {
    let env = env();
    for i in 0..MAX_SORT {
        assert!(
            matches!(env.infer(&sort(i), &mut budget()).unwrap().ty().node(), Sort(j) if *j == i + 1)
        );
    }
    assert_eq!(
        env.infer(&sort(MAX_SORT), &mut budget()).err(),
        Some(CheckError::UniverseLimit)
    );
    assert_eq!(
        env.infer(&sort(u8::MAX), &mut budget()).err(),
        Some(CheckError::UniverseLimit)
    );
    assert_eq!(
        env.check_term(&sort(1), &sort(1), &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );
    assert_eq!(
        env.check_term(&e(Nat), &sort(2), &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );
    // For every proposition P, P -> P. The domain Prop is Type(0).
    let prop = pi(sort(0), pi(local(0), local(1)));
    let proof = lam(sort(0), lam(local(0), local(0)));
    assert!(matches!(
        env.infer(&prop, &mut budget()).unwrap().ty().node(),
        Sort(0)
    ));
    assert!(env.check_proof(&prop, &proof, &mut budget()).is_ok());
    // Quantification over types into data remains in the higher universe.
    let poly = pi(sort(1), pi(local(0), local(1)));
    assert!(matches!(
        env.infer(&poly, &mut budget()).unwrap().ty().node(),
        Sort(2)
    ));
    assert_eq!(
        env.check_proof(&poly, &proof, &mut budget()).err(),
        Some(CheckError::ExpectedProposition)
    );
}

#[test]
fn polymorphic_identity_and_dependent_local_weakening() {
    let env = env();
    let proof = lam(sort(1), lam(local(0), local(0)));
    let ty = pi(sort(1), pi(local(0), local(1)));
    env.check_term(&proof, &ty, &mut budget()).unwrap();
    let term = app(app(proof, e(Nat)), nat(7));
    let checked = env.check_term(&term, &e(Nat), &mut budget()).unwrap();
    assert!(matches!(
        checked.normalize(&mut budget()).unwrap().node(),
        NatLit(7)
    ));
    // The type of h refers to x, even across the extra Bool binder.
    let proposition = pi(
        e(Nat),
        pi(
            eq(e(Nat), local(0), local(0)),
            pi(e(Bool), eq(e(Nat), local(2), local(2))),
        ),
    );
    let evidence = lam(
        e(Nat),
        lam(eq(e(Nat), local(0), local(0)), lam(e(Bool), local(1))),
    );
    env.check_proof(&proposition, &evidence, &mut budget())
        .unwrap();
}

#[test]
fn beta_substitution_preserves_open_argument_under_binders() {
    let env = env();
    // λ x. (λ y. λ z. y) x  ==> λ x. λ z. x, not λ x. λ z. z.
    let expr = lam(e(Nat), app(lam(e(Nat), lam(e(Nat), local(1))), local(0)));
    let expected = lam(e(Nat), lam(e(Nat), local(1)));
    let captured = lam(e(Nat), lam(e(Nat), local(0)));
    let checked = env.infer(&expr, &mut budget()).unwrap();
    assert!(checked
        .convertible(&env.infer(&expected, &mut budget()).unwrap(), &mut budget())
        .unwrap());
    assert!(!checked
        .convertible(&env.infer(&captured, &mut budget()).unwrap(), &mut budget())
        .unwrap());
    let result = app(app(expr, nat(3)), nat(4));
    assert!(matches!(
        env.infer(&result, &mut budget())
            .unwrap()
            .normalize(&mut budget())
            .unwrap()
            .node(),
        NatLit(3)
    ));
}

#[test]
fn substitution_in_dependent_result_and_let() {
    let env = env();
    let term = app(lam(e(Nat), refl(e(Nat), local(0))), nat(11));
    env.check_proof(&eq(e(Nat), nat(11), nat(11)), &term, &mut budget())
        .unwrap();
    let expr = e(Let(e(Nat), nat(14), refl(e(Nat), local(0))));
    env.check_proof(&eq(e(Nat), nat(14), nat(14)), &expr, &mut budget())
        .unwrap();
    // A let inside a lambda preserves the outer binder when the let binder
    // is removed, including in the type of a resulting lambda.
    let expr = lam(e(Nat), e(Let(e(Nat), nat(2), lam(e(Nat), local(2)))));
    let applied = app(app(expr, nat(7)), nat(8));
    assert!(matches!(
        env.infer(&applied, &mut budget())
            .unwrap()
            .normalize(&mut budget())
            .unwrap()
            .node(),
        NatLit(7)
    ));
}

#[test]
fn transport_can_change_proposition_and_data_type() {
    let env = env();
    // λ x y h, transport along h in the family (λ z. x = z).
    let prop = pi(
        e(Nat),
        pi(
            e(Nat),
            pi(
                eq(e(Nat), local(1), local(0)),
                eq(e(Nat), local(2), local(1)),
            ),
        ),
    );
    let transfer = e(Transport(
        e(Nat),
        local(2),
        local(1),
        lam(e(Nat), eq(e(Nat), local(3), local(0))),
        local(0),
        refl(e(Nat), local(2)),
    ));
    let evidence = lam(
        e(Nat),
        lam(e(Nat), lam(eq(e(Nat), local(1), local(0)), transfer)),
    );
    env.check_proof(&prop, &evidence, &mut budget()).unwrap();
    // Equality of types, identity family into Type(0).
    let cast = e(Transport(
        sort(1),
        e(Nat),
        e(Nat),
        lam(sort(1), local(0)),
        refl(sort(1), e(Nat)),
        nat(5),
    ));
    let checked = env.check_term(&cast, &e(Nat), &mut budget()).unwrap();
    assert!(matches!(
        checked.normalize(&mut budget()).unwrap().node(),
        NatLit(5)
    ));
}

#[test]
fn transport_rejects_malformed_motives_endpoints_and_values() {
    let env = env();
    let motive = lam(e(Nat), eq(e(Nat), local(0), local(0)));
    let proof = refl(e(Nat), nat(1));
    let value = proof.clone();
    let wrong_endpoint = e(Transport(
        e(Nat),
        nat(1),
        nat(2),
        motive.clone(),
        proof.clone(),
        value.clone(),
    ));
    assert_eq!(
        env.infer(&wrong_endpoint, &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );
    let wrong_value = e(Transport(
        e(Nat),
        nat(1),
        nat(1),
        motive,
        proof.clone(),
        nat(1),
    ));
    assert_eq!(
        env.infer(&wrong_value, &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );
    let wrong_family = e(Transport(
        e(Nat),
        nat(1),
        nat(1),
        lam(e(Nat), nat(0)),
        proof.clone(),
        value.clone(),
    ));
    assert_eq!(
        env.infer(&wrong_family, &mut budget()).err(),
        Some(CheckError::ExpectedSort)
    );
    let wrong_domain = e(Transport(
        e(Nat),
        nat(1),
        nat(1),
        lam(e(Bool), e(Nat)),
        proof,
        value,
    ));
    assert_eq!(
        env.infer(&wrong_domain, &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );
    // A local equality is not reflected into definitional conversion.
    let prop = pi(
        e(Nat),
        pi(
            e(Nat),
            pi(
                eq(e(Nat), local(1), local(0)),
                eq(e(Nat), local(2), local(1)),
            ),
        ),
    );
    let fake = lam(
        e(Nat),
        lam(
            e(Nat),
            lam(eq(e(Nat), local(1), local(0)), refl(e(Nat), local(2))),
        ),
    );
    assert_eq!(
        env.check_proof(&prop, &fake, &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );
}

#[test]
fn declarations_are_checked_and_dependency_ordered() {
    let a = id(1, 0);
    let b = id(2, 0);
    let thm = id(1, 1);
    let da = Declaration::Definition {
        id: a,
        ty: e(Nat),
        body: nat(4),
    };
    let db = Declaration::Definition {
        id: b,
        ty: e(Nat),
        body: nat(5),
    };
    let theorem = Declaration::Theorem {
        id: thm,
        proposition: eq(e(Nat), e(Global(a)), nat(4)),
        evidence: refl(e(Nat), nat(4)),
    };
    let env = check_environment(&[da.clone(), db, theorem.clone()], &mut budget()).unwrap();
    env.check_proof(&eq(e(Nat), nat(4), nat(4)), &e(Global(thm)), &mut budget())
        .unwrap();
    assert_eq!(
        env.check_proof(
            &eq(e(Nat), e(Global(b)), nat(4)),
            &e(Global(thm)),
            &mut budget()
        )
        .err(),
        Some(CheckError::TypeMismatch)
    );
    assert!(
        matches!(check_environment(&[theorem, da.clone()], &mut budget()).err(), Some(CheckError::InDeclaration(i, cause)) if i == thm && *cause == CheckError::UnknownGlobal(a))
    );
    assert_eq!(
        check_environment(&[da.clone(), da], &mut budget()).err(),
        Some(CheckError::DuplicateGlobal(a))
    );
    let selfref = Declaration::Definition {
        id: a,
        ty: e(Nat),
        body: e(Global(a)),
    };
    assert!(
        matches!(check_environment(&[selfref], &mut budget()).err(), Some(CheckError::InDeclaration(i, cause)) if i == a && *cause == CheckError::UnknownGlobal(a))
    );
    let circular = Declaration::Theorem {
        id: thm,
        proposition: eq(e(Nat), nat(0), nat(1)),
        evidence: e(Global(thm)),
    };
    assert!(
        matches!(check_environment(&[circular], &mut budget()).err(), Some(CheckError::InDeclaration(i, cause)) if i == thm && *cause == CheckError::UnknownGlobal(thm))
    );
}

#[test]
fn checked_handles_do_not_cross_environments() {
    let global = id(1, 0);
    let left = check_environment(
        &[Declaration::Definition {
            id: global,
            ty: e(Nat),
            body: nat(1),
        }],
        &mut budget(),
    )
    .unwrap();
    let right = check_environment(
        &[Declaration::Definition {
            id: global,
            ty: e(Nat),
            body: nat(2),
        }],
        &mut budget(),
    )
    .unwrap();
    let l = left.infer(&e(Global(global)), &mut budget()).unwrap();
    let r = right.infer(&e(Global(global)), &mut budget()).unwrap();
    assert_eq!(
        l.convertible(&r, &mut budget()),
        Err(CheckError::EnvironmentMismatch)
    );
}

#[test]
fn malformed_and_unused_subterms_rejected() {
    let env = env();
    for (expr, error) in [
        (local(u32::MAX), CheckError::UnboundLocal(u32::MAX)),
        (pi(nat(0), e(Nat)), CheckError::ExpectedSort),
        (lam(e(Nat), local(1)), CheckError::UnboundLocal(1)),
        (app(nat(0), nat(1)), CheckError::ExpectedFunction),
        (
            app(lam(e(Nat), nat(0)), e(BoolLit(true))),
            CheckError::TypeMismatch,
        ),
        (
            e(Let(e(Nat), e(Global(id(9, 0))), nat(0))),
            CheckError::UnknownGlobal(id(9, 0)),
        ),
        (
            eq(e(Nat), nat(0), e(BoolLit(false))),
            CheckError::TypeMismatch,
        ),
        (refl(nat(0), nat(0)), CheckError::ExpectedSort),
        (
            prim(Primitive::NatAdd, vec![nat(0)]),
            CheckError::PrimitiveArity,
        ),
        (
            prim(Primitive::NatAdd, vec![nat(0), e(IntLit(0))]),
            CheckError::TypeMismatch,
        ),
    ] {
        assert_eq!(
            env.infer(&expr, &mut budget()).err(),
            Some(error),
            "{:?}",
            expr.node()
        );
    }
    assert_eq!(
        env.check_proof(
            &eq(e(Bool), e(BoolLit(true)), e(BoolLit(false))),
            &refl(e(Bool), e(BoolLit(true))),
            &mut budget()
        )
        .err(),
        Some(CheckError::TypeMismatch)
    );
    assert_eq!(
        env.check_proof(&e(Bool), &e(BoolLit(true)), &mut budget())
            .err(),
        Some(CheckError::ExpectedProposition)
    );
}

#[test]
fn primitive_computation_distinguishes_machine_int_and_nat() {
    let env = env();
    use Primitive::*;
    let wrap = prim(IntAdd, vec![e(IntLit(i64::MAX as u64)), e(IntLit(1))]);
    let checked = env.infer(&wrap, &mut budget()).unwrap();
    assert!(
        matches!(checked.normalize(&mut budget()).unwrap().node(), IntLit(n) if *n == i64::MIN as u64)
    );
    let comparison = prim(IntLt, vec![wrap, e(IntLit(0))]);
    env.check_proof(
        &eq(e(Bool), comparison, e(BoolLit(true))),
        &refl(e(Bool), e(BoolLit(true))),
        &mut budget(),
    )
    .unwrap();
    let truncated = prim(NatSub, vec![nat(3), nat(8)]);
    assert!(matches!(
        env.infer(&truncated, &mut budget())
            .unwrap()
            .normalize(&mut budget())
            .unwrap()
            .node(),
        NatLit(0)
    ));
    let overflow = prim(NatSucc, vec![nat(u64::MAX)]);
    assert_eq!(
        env.infer(&overflow, &mut budget())
            .unwrap()
            .normalize(&mut budget())
            .err(),
        Some(CheckError::NaturalLimit)
    );
    let negmin = prim(IntNeg, vec![e(IntLit(i64::MIN as u64))]);
    assert!(
        matches!(env.infer(&negmin,&mut budget()).unwrap().normalize(&mut budget()).unwrap().node(), IntLit(n) if *n == i64::MIN as u64)
    );
}

#[test]
fn deterministic_resource_limits() {
    let env = env();
    let mut deep = nat(0);
    for _ in 1..MAX_DEPTH {
        deep = lam(e(Nat), deep);
    }
    assert_eq!(
        Expr::new(Lam(e(Nat), deep)).err(),
        Some(CheckError::DepthLimit)
    );
    let mut huge = nat(0);
    for _ in 0..17 {
        huge = e(App(huge.clone(), huge));
    }
    assert_eq!(
        Expr::new(App(huge.clone(), huge)).err(),
        Some(CheckError::SizeLimit)
    );
    assert_eq!(
        Budget::new(Limits {
            steps: 1,
            depth: MAX_DEPTH + 1
        })
        .err(),
        Some(CheckError::InvalidLimits)
    );
    let expr = app(lam(e(Nat), local(0)), nat(4));
    for _ in 0..2 {
        let mut b = Budget::new(Limits {
            steps: 5,
            depth: MAX_DEPTH,
        })
        .unwrap();
        assert_eq!(env.infer(&expr, &mut b).err(), Some(CheckError::StepLimit));
        assert_eq!(b.remaining(), 0);
    }
    let mut b = Budget::new(Limits {
        steps: 10000,
        depth: 2,
    })
    .unwrap();
    assert_eq!(env.infer(&expr, &mut b).err(), Some(CheckError::DepthLimit));
    let checked = env.infer(&expr, &mut budget()).unwrap();
    let mut b = Budget::new(Limits {
        steps: 0,
        depth: MAX_DEPTH,
    })
    .unwrap();
    assert_eq!(checked.normalize(&mut b).err(), Some(CheckError::StepLimit));
}

#[test]
fn conversion_budget_is_independent_of_sharing() {
    let env = env();
    let ty = e(Nat);
    let literal = env.check_term(&nat(7), &ty, &mut budget()).unwrap();
    let separate = env.check_term(&nat(7), &ty, &mut budget()).unwrap();
    // The former pointer shortcut accepted comparison with itself in two
    // steps (one for the type and one for the expression).
    for other in [&literal, &separate] {
        let mut tight = Budget::new(Limits {
            steps: 2,
            depth: MAX_DEPTH,
        })
        .unwrap();
        assert_eq!(
            literal.convertible(other, &mut tight),
            Err(CheckError::StepLimit)
        );
        assert_eq!(tight.remaining(), 0);
    }

    // Exercise sharing within a compound expression as well as between roots.
    let x = nat(7);
    let shared_expr = eq(ty, x.clone(), x);
    let shared = env.infer(&shared_expr, &mut budget()).unwrap();
    let same_children = env
        .infer(&e(shared_expr.node().clone()), &mut budget())
        .unwrap();
    let unshared = env
        .infer(&eq(e(Nat), nat(7), nat(7)), &mut budget())
        .unwrap();
    for (term, other_terms) in [
        (&literal, &[&literal, &separate][..]),
        (&shared, &[&shared, &same_children, &unshared][..]),
    ] {
        let mut full = budget();
        let start = full.remaining();
        let independent = other_terms.last().unwrap();
        assert_eq!(term.convertible(independent, &mut full), Ok(true));
        let cost = start - full.remaining();
        for depth in [1, 2, MAX_DEPTH] {
            for steps in 0..=cost + 1 {
                let compare = |other: &CheckedTerm<'_>| {
                    let mut b = Budget::new(Limits { steps, depth }).unwrap();
                    (term.convertible(other, &mut b), b.remaining())
                };
                let expected = compare(independent);
                for other in other_terms {
                    assert_eq!(compare(other), expected, "steps={steps}, depth={depth}");
                }
                if depth == MAX_DEPTH {
                    assert_eq!(
                        expected,
                        if steps < cost {
                            (Err(CheckError::StepLimit), 0)
                        } else {
                            (Ok(true), steps - cost)
                        }
                    );
                }
            }
        }
    }
}

#[test]
fn no_proof_irrelevance_or_unrestricted_axioms() {
    let env = env();
    // ∀ P : Prop, P is a well-formed proposition, not a theorem.
    let all = pi(sort(0), local(0));
    assert!(matches!(
        env.infer(&all, &mut budget()).unwrap().ty().node(),
        Sort(0)
    ));
    let bogus = lam(sort(0), local(0));
    assert_eq!(
        env.check_proof(&all, &bogus, &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );

    // Distinct proof locals of the same proposition cannot be identified
    // definitionally. Refl proves only equality of a proof with itself.
    let p = eq(e(Nat), nat(0), nat(0));
    let proposition = pi(p.clone(), pi(p.clone(), eq(p.clone(), local(1), local(0))));
    let evidence = lam(p.clone(), lam(p.clone(), refl(p, local(1))));
    assert_eq!(
        env.check_proof(&proposition, &evidence, &mut budget())
            .err(),
        Some(CheckError::TypeMismatch)
    );

    let not_a_theorem = Declaration::Theorem {
        id: id(0, 0),
        proposition: e(Nat),
        evidence: nat(0),
    };
    assert!(
        matches!(check_environment(&[not_a_theorem], &mut budget()).err(), Some(CheckError::InDeclaration(_, cause)) if *cause == CheckError::ExpectedProposition)
    );
    let self_app = lam(e(Nat), app(local(0), local(0)));
    assert_eq!(
        env.infer(&self_app, &mut budget()).err(),
        Some(CheckError::ExpectedFunction)
    );
}

#[test]
fn normalization_delta_budget_and_deep_input() {
    // Each declaration references only an earlier fully checked definition.
    // Unfolding still consumes user fuel, even when every step is a global.
    let declarations: Vec<_> = (0..100)
        .map(|i| Declaration::Definition {
            id: id(1, i),
            ty: e(Nat),
            body: if i == 0 {
                nat(3)
            } else {
                e(Global(id(1, i - 1)))
            },
        })
        .collect();
    let env = check_environment(&declarations, &mut budget()).unwrap();
    let term = env.infer(&e(Global(id(1, 99))), &mut budget()).unwrap();
    let mut small = Budget::new(Limits {
        steps: 25,
        depth: MAX_DEPTH,
    })
    .unwrap();
    assert_eq!(
        term.normalize(&mut small).err(),
        Some(CheckError::StepLimit)
    );
    assert!(matches!(
        term.normalize(&mut budget()).unwrap().node(),
        NatLit(3)
    ));
    // Hardly any new memory is required to create this tree; checking it
    // nevertheless visits the semantic occurrences, with a bounded stack.
    let mut deep = nat(0);
    for _ in 1..MAX_DEPTH {
        deep = lam(e(Nat), deep);
    }
    assert_eq!(
        env.infer(&deep, &mut budget()).err(),
        Some(CheckError::DepthLimit)
    );
}

#[test]
fn transport_with_abstract_family_remains_neutral_until_reflexivity() {
    let env = env();
    // λ (D : Nat → Type) (x y : Nat) (h : x = y) (v : D x).
    //   transport Nat x y D h v
    let d_ty = pi(e(Nat), sort(1));
    let h_ty = eq(e(Nat), local(1), local(0));
    let v_ty = app(local(3), local(2));
    let body = e(Transport(
        e(Nat),
        local(3),
        local(2),
        local(4),
        local(1),
        local(0),
    ));
    let function = lam(
        d_ty.clone(),
        lam(
            e(Nat),
            lam(e(Nat), lam(h_ty.clone(), lam(v_ty.clone(), body))),
        ),
    );
    let expected = pi(
        d_ty,
        pi(
            e(Nat),
            pi(e(Nat), pi(h_ty, pi(v_ty, app(local(4), local(2))))),
        ),
    );
    env.check_term(&function, &expected, &mut budget()).unwrap();
    let reduced = app(
        app(
            app(app(app(function, lam(e(Nat), e(Bool))), nat(9)), nat(9)),
            refl(e(Nat), nat(9)),
        ),
        e(BoolLit(true)),
    );
    let checked = env.check_term(&reduced, &e(Bool), &mut budget()).unwrap();
    assert!(matches!(
        checked.normalize(&mut budget()).unwrap().node(),
        BoolLit(true)
    ));
}

fn global(id: GlobalId) -> Expr {
    e(Global(id))
}

fn apps(fun: Expr, args: impl IntoIterator<Item = Expr>) -> Expr {
    args.into_iter().fold(fun, app)
}

fn family_app(id: GlobalId, args: impl IntoIterator<Item = Expr>) -> Expr {
    apps(global(id), args)
}

fn eliminate(
    family: GlobalId,
    kind: Elimination,
    motive_sort: u8,
    motive: Expr,
    subject: Expr,
    branches: Vec<Expr>,
) -> Expr {
    e(Eliminate {
        family,
        kind,
        motive_sort,
        motive,
        subject,
        branches,
    })
}

fn list_family() -> InductiveFamily {
    let (list, nil, cons) = (id(20, 0), id(20, 1), id(20, 2));
    InductiveFamily {
        id: list,
        parameters: vec![sort(1)],
        indices: vec![],
        sort: 1,
        constructors: vec![
            Constructor {
                id: nil,
                fields: vec![],
                result: family_app(list, [local(0)]),
            },
            Constructor {
                id: cons,
                fields: vec![local(0), family_app(list, [local(1)])],
                result: family_app(list, [local(2)]),
            },
        ],
    }
}

#[test]
fn list_case_and_structural_recursion_in_open_parameter_context() {
    let family = list_family();
    let (list, nil, cons) = (
        family.id,
        family.constructors[0].id,
        family.constructors[1].id,
    );
    let list_at = |a| family_app(list, [a]);
    let list_decl = Declaration::Inductive(family);
    // length : (A : Type) -> List A -> Nat.
    let motive = lam(list_at(local(1)), e(Nat));
    let branch = lam(
        local(1),
        lam(
            list_at(local(2)),
            lam(e(Nat), prim(Primitive::NatSucc, vec![local(0)])),
        ),
    );
    let length = lam(
        sort(1),
        lam(
            list_at(local(0)),
            eliminate(
                list,
                Elimination::Induction,
                1,
                motive,
                local(0),
                vec![nat(0), branch],
            ),
        ),
    );
    let length_id = id(20, 3);
    let length_decl = Declaration::Definition {
        id: length_id,
        ty: pi(sort(1), pi(list_at(local(0)), e(Nat))),
        body: length,
    };
    let env = check_environment(&[list_decl, length_decl], &mut budget()).unwrap();
    let empty = family_app(nil, [e(Nat)]);
    let one = family_app(cons, [e(Nat), nat(4), empty]);
    let two = family_app(cons, [e(Nat), nat(8), one]);
    let computed = apps(global(length_id), [e(Nat), two.clone()]);
    let checked = env.check_term(&computed, &e(Nat), &mut budget()).unwrap();
    assert!(matches!(
        checked.normalize(&mut budget()).unwrap().node(),
        NatLit(2)
    ));
    env.check_proof(
        &eq(e(Nat), computed, nat(2)),
        &refl(e(Nat), nat(2)),
        &mut budget(),
    )
    .unwrap();

    let case = eliminate(
        list,
        Elimination::Case,
        1,
        lam(list_at(e(Nat)), e(Nat)),
        two,
        vec![nat(0), lam(e(Nat), lam(list_at(e(Nat)), local(1)))],
    );
    assert!(matches!(
        env.infer(&case, &mut budget())
            .unwrap()
            .normalize(&mut budget())
            .unwrap()
            .node(),
        NatLit(8)
    ));

    // A neutral scrutinee cannot trigger iota.
    let open_case = eliminate(
        list,
        Elimination::Case,
        1,
        lam(list_at(e(Nat)), e(Nat)),
        local(0),
        vec![nat(0), lam(e(Nat), lam(list_at(e(Nat)), local(1)))],
    );
    let telescope = [list_at(e(Nat))];
    assert!(env
        .convertible_open(
            &telescope,
            &env.infer_open(&telescope, &open_case, &mut budget())
                .unwrap(),
            &e(Nat),
            &mut budget()
        )
        .unwrap());
    assert!(!env
        .convertible_open(&telescope, &open_case, &nat(0), &mut budget())
        .unwrap());
    assert_eq!(
        env.infer_open(&[local(0)], &nat(0), &mut budget()).err(),
        Some(CheckError::UnboundLocal(0))
    );
}

#[test]
fn generic_tree_induction_uses_each_recursive_field_in_order() {
    let (tree, leaf, fork) = (id(21, 0), id(21, 1), id(21, 2));
    let at = |a| family_app(tree, [a]);
    let family = InductiveFamily {
        id: tree,
        parameters: vec![sort(1)],
        indices: vec![],
        sort: 1,
        constructors: vec![
            Constructor {
                id: leaf,
                fields: vec![local(0)],
                result: at(local(1)),
            },
            Constructor {
                id: fork,
                fields: vec![at(local(0)), at(local(1))],
                result: at(local(2)),
            },
        ],
    };
    let env = check_environment(&[Declaration::Inductive(family)], &mut budget()).unwrap();
    let leaf_at = |n| family_app(leaf, [e(Nat), nat(n)]);
    let fork_at = |a, b| family_app(fork, [e(Nat), a, b]);
    let ty = at(e(Nat));
    // Asymmetric combination distinguishes the left IH from the right.
    let branch = lam(
        ty.clone(),
        lam(
            ty.clone(),
            lam(
                e(Nat),
                lam(e(Nat), prim(Primitive::NatSub, vec![local(1), local(0)])),
            ),
        ),
    );
    let term = eliminate(
        tree,
        Elimination::Induction,
        1,
        lam(ty, e(Nat)),
        fork_at(leaf_at(9), fork_at(leaf_at(5), leaf_at(3))),
        vec![lam(e(Nat), local(0)), branch],
    );
    assert!(matches!(
        env.infer(&term, &mut budget())
            .unwrap()
            .normalize(&mut budget())
            .unwrap()
            .node(),
        NatLit(7)
    ));
}

fn vec_family() -> InductiveFamily {
    let (vec, nil, cons) = (id(22, 0), id(22, 1), id(22, 2));
    InductiveFamily {
        id: vec,
        parameters: vec![sort(1)],
        indices: vec![e(Nat)],
        sort: 1,
        constructors: vec![
            Constructor {
                id: nil,
                fields: vec![],
                result: family_app(vec, [local(0), nat(0)]),
            },
            Constructor {
                id: cons,
                // A : Type, n : Nat, head : A, tail : Vec A n
                fields: vec![e(Nat), local(1), family_app(vec, [local(2), local(1)])],
                result: family_app(vec, [local(3), prim(Primitive::NatSucc, vec![local(2)])]),
            },
        ],
    }
}

#[test]
fn indexed_vec_induction_motive_depends_on_both_index_and_constructor_subject() {
    let family = vec_family();
    let (vec, nil, cons) = (
        family.id,
        family.constructors[0].id,
        family.constructors[1].id,
    );
    let at = |n| family_app(vec, [e(Nat), n]);
    let zero = family_app(nil, [e(Nat)]);
    let one = family_app(cons, [e(Nat), nat(0), nat(3), zero.clone()]);
    let two = family_app(cons, [e(Nat), nat(1), nat(4), one.clone()]);
    let env = check_environment(&[Declaration::Inductive(family)], &mut budget()).unwrap();
    env.check_term(&two, &at(nat(2)), &mut budget()).unwrap();
    assert_eq!(
        env.check_term(&two, &at(nat(1)), &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );
    let motive = lam(
        e(Nat),
        lam(at(local(0)), eq(at(local(1)), local(0), local(0))),
    );
    let nil_branch = refl(at(nat(0)), zero.clone());
    let ih_ty = eq(at(local(2)), local(0), local(0));
    let succ = prim(Primitive::NatSucc, vec![local(3)]);
    let built = family_app(cons, [e(Nat), local(3), local(2), local(1)]);
    let cons_branch = lam(
        e(Nat),
        lam(e(Nat), lam(at(local(1)), lam(ih_ty, refl(at(succ), built)))),
    );
    let proof = eliminate(
        vec,
        Elimination::Induction,
        0,
        motive.clone(),
        two.clone(),
        vec![nil_branch.clone(), cons_branch],
    );
    let expected = eq(at(nat(2)), two.clone(), two.clone());
    let checked = env.check_proof(&expected, &proof, &mut budget()).unwrap();
    let proof = env.infer(checked.evidence(), &mut budget()).unwrap();
    let normal = proof.normalize(&mut budget()).unwrap();
    env.check_proof(&expected, &normal, &mut budget()).unwrap();
    // Branch IH must be at the recursive field's actual index, not the result index.
    let wrong_ih = lam(
        e(Nat),
        lam(
            e(Nat),
            lam(
                at(local(1)),
                lam(
                    eq(e(Nat), local(2), local(2)),
                    refl(
                        at(prim(Primitive::NatSucc, vec![local(3)])),
                        family_app(cons, [e(Nat), local(3), local(2), local(1)]),
                    ),
                ),
            ),
        ),
    );
    assert_eq!(
        env.infer(
            &eliminate(
                vec,
                Elimination::Induction,
                0,
                motive.clone(),
                two.clone(),
                vec![nil_branch.clone(), wrong_ih]
            ),
            &mut budget()
        )
        .err(),
        Some(CheckError::TypeMismatch)
    );
    assert_eq!(
        env.infer(
            &eliminate(
                vec,
                Elimination::Case,
                0,
                motive,
                two.clone(),
                vec![nil_branch]
            ),
            &mut budget()
        )
        .err(),
        Some(CheckError::BranchCount)
    );

    // With a constant data motive indexed induction computes over the
    // smaller tail; no recursive definition is introduced.
    let length = eliminate(
        vec,
        Elimination::Induction,
        1,
        lam(e(Nat), lam(at(local(0)), e(Nat))),
        two,
        vec![
            nat(0),
            lam(
                e(Nat),
                lam(
                    e(Nat),
                    lam(
                        at(local(1)),
                        lam(e(Nat), prim(Primitive::NatSucc, vec![local(0)])),
                    ),
                ),
            ),
        ],
    );
    assert!(matches!(
        env.infer(&length, &mut budget())
            .unwrap()
            .normalize(&mut budget())
            .unwrap()
            .node(),
        NatLit(2)
    ));
}

#[test]
fn prop_family_restricted_to_prop_elimination_and_empty_case() {
    let (pred, witness, empty) = (id(23, 0), id(23, 1), id(23, 2));
    let at = |n| family_app(pred, [n]);
    let family = InductiveFamily {
        id: pred,
        parameters: vec![],
        indices: vec![e(Nat)],
        sort: 0,
        constructors: vec![Constructor {
            id: witness,
            fields: vec![e(Nat)],
            result: at(local(0)),
        }],
    };
    let env = check_environment(
        &[
            Declaration::Inductive(family),
            Declaration::Inductive(InductiveFamily {
                id: empty,
                parameters: vec![],
                indices: vec![],
                sort: 0,
                constructors: vec![],
            }),
        ],
        &mut budget(),
    )
    .unwrap();
    let subject = family_app(witness, [nat(5)]);
    let proof = eliminate(
        pred,
        Elimination::Case,
        0,
        lam(e(Nat), lam(at(local(0)), eq(e(Nat), local(1), local(1)))),
        subject.clone(),
        vec![lam(e(Nat), refl(e(Nat), local(0)))],
    );
    env.check_proof(&eq(e(Nat), nat(5), nat(5)), &proof, &mut budget())
        .unwrap();
    let bad = eliminate(
        pred,
        Elimination::Case,
        1,
        lam(e(Nat), lam(at(local(0)), e(Nat))),
        subject,
        vec![lam(e(Nat), local(0))],
    );
    assert_eq!(
        env.infer(&bad, &mut budget()).err(),
        Some(CheckError::PropElimination)
    );
    let impossible = lam(
        global(empty),
        eliminate(
            empty,
            Elimination::Case,
            0,
            lam(global(empty), eq(e(Nat), nat(0), nat(1))),
            local(0),
            vec![],
        ),
    );
    env.check_proof(
        &pi(global(empty), eq(e(Nat), nat(0), nat(1))),
        &impossible,
        &mut budget(),
    )
    .unwrap();
    assert!(env
        .check_proof(&global(empty), &refl(e(Nat), nat(0)), &mut budget())
        .is_err());

    // Large elimination is justified by the declaration being empty, not
    // by a caller choosing zero branches. It still requires an inhabitant
    // of the empty family, which here is only a bound assumption.
    for kind in [Elimination::Case, Elimination::Induction] {
        let absurd = eliminate(empty, kind, 1, lam(global(empty), e(Nat)), local(0), vec![]);
        env.check_term(
            &lam(global(empty), absurd.clone()),
            &pi(global(empty), e(Nat)),
            &mut budget(),
        )
        .unwrap();
        assert!(matches!(
            env.whnf_open(&[global(empty)], &absurd, &mut budget())
                .unwrap()
                .node(),
            Eliminate { branches, .. } if branches.is_empty()
        ));
        let bogus = eliminate(empty, kind, 1, lam(global(empty), e(Nat)), nat(0), vec![]);
        assert_eq!(
            env.infer(&bogus, &mut budget()).err(),
            Some(CheckError::InvalidFamilyApplication)
        );
        let bogus = eliminate(
            pred,
            kind,
            1,
            lam(e(Nat), lam(at(local(0)), e(Nat))),
            family_app(witness, [nat(5)]),
            vec![],
        );
        assert_eq!(
            env.infer(&bogus, &mut budget()).err(),
            Some(CheckError::PropElimination)
        );
    }
}

#[test]
fn empty_indexed_prop_large_elimination_checks_actual_subject_and_motive() {
    let empty = id(27, 0);
    let at = |i| family_app(empty, [i]);
    let env = check_environment(
        &[Declaration::Inductive(InductiveFamily {
            id: empty,
            parameters: vec![],
            indices: vec![e(Nat)],
            sort: 0,
            constructors: vec![],
        })],
        &mut budget(),
    )
    .unwrap();
    let motive = lam(e(Nat), lam(at(local(0)), e(Nat)));
    let term = eliminate(
        empty,
        Elimination::Case,
        1,
        motive.clone(),
        local(0),
        vec![],
    );
    let ctx = [e(Nat), at(local(0))];
    let ty = env.infer_open(&ctx, &term, &mut budget()).unwrap();
    assert!(env
        .convertible_open(&ctx, &ty, &e(Nat), &mut budget())
        .unwrap());
    let wrong_motive = eliminate(
        empty,
        Elimination::Case,
        1,
        lam(e(Nat), lam(at(nat(0)), e(Nat))),
        local(0),
        vec![],
    );
    assert_eq!(
        env.infer_open(&ctx, &wrong_motive, &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );
    let bogus_branch = eliminate(empty, Elimination::Case, 1, motive, local(0), vec![nat(0)]);
    assert_eq!(
        env.infer_open(&ctx, &bogus_branch, &mut budget()).err(),
        Some(CheckError::BranchCount)
    );
}

#[test]
fn impossible_index_does_not_make_a_nonempty_prop_family_empty() {
    let (family, ctor) = (id(29, 0), id(29, 1));
    let at = |i| family_app(family, [i]);
    let env = check_environment(
        &[Declaration::Inductive(InductiveFamily {
            id: family,
            parameters: vec![],
            indices: vec![e(Nat)],
            sort: 0,
            constructors: vec![Constructor {
                id: ctor,
                fields: vec![],
                result: at(nat(0)),
            }],
        })],
        &mut budget(),
    )
    .unwrap();
    // The sole constructor has index zero, but neither the nonmatching
    // index nor an empty supplied branch list grants large elimination.
    let ctx = [at(nat(1))];
    let term = eliminate(
        family,
        Elimination::Case,
        1,
        lam(e(Nat), lam(at(local(0)), e(Nat))),
        local(0),
        vec![],
    );
    assert_eq!(
        env.infer_open(&ctx, &term, &mut budget()).err(),
        Some(CheckError::PropElimination)
    );
    let term = eliminate(
        family,
        Elimination::Case,
        0,
        lam(e(Nat), lam(at(local(0)), eq(e(Nat), nat(0), nat(1)))),
        local(0),
        vec![],
    );
    assert_eq!(
        env.infer_open(&ctx, &term, &mut budget()).err(),
        Some(CheckError::BranchCount)
    );
}

fn family_error(family: InductiveFamily) -> CheckError {
    fn unwrap_decl(err: CheckError) -> CheckError {
        match err {
            CheckError::InDeclaration(_, inner) => unwrap_decl(*inner),
            other => other,
        }
    }
    unwrap_decl(
        check_environment(&[Declaration::Inductive(family)], &mut budget())
            .err()
            .expect("expected invalid inductive"),
    )
}

#[test]
fn rejects_negative_nested_nonuniform_partial_and_malformed_inductives() {
    let mut family = list_family();
    let list = family.id;
    family.constructors[1].fields[1] = pi(family_app(list, [local(1)]), e(Nat));
    assert_eq!(family_error(family), CheckError::NonPositiveOccurrence);
    let mut family = list_family();
    family.constructors[1].fields[1] = eq(sort(1), family_app(list, [local(1)]), e(Nat));
    assert_eq!(family_error(family), CheckError::NonPositiveOccurrence);
    let mut family = list_family();
    family.constructors[1].fields[1] = family_app(list, [e(Nat)]);
    assert_eq!(family_error(family), CheckError::NonUniformParameters);
    let mut family = list_family();
    family.constructors[1].fields[1] = global(list);
    assert_eq!(family_error(family), CheckError::NonPositiveOccurrence);
    let mut family = list_family();
    family.constructors[1].result = family_app(list, [e(Nat)]);
    assert_eq!(family_error(family), CheckError::NonUniformParameters);
    let mut family = list_family();
    family.constructors[0].result = e(Nat);
    assert_eq!(family_error(family), CheckError::InvalidFamilyApplication);
    let mut family = list_family();
    family.constructors[1].fields[0] = sort(1);
    assert_eq!(family_error(family), CheckError::FieldUniverse);
    let mut family = vec_family();
    family.constructors[0].result = family_app(family.id, [local(0), e(BoolLit(true))]);
    assert_eq!(family_error(family), CheckError::TypeMismatch);
    let mut family = vec_family();
    family.constructors[1].fields[2] = family_app(family.id, [local(2), e(BoolLit(true))]);
    assert_eq!(family_error(family), CheckError::TypeMismatch);
    let mut family = list_family();
    family.parameters[0] = global(family.id);
    assert_eq!(family_error(family), CheckError::UnknownGlobal(list));
    let mut family = list_family();
    family.constructors[1].id = family.constructors[0].id;
    assert_eq!(family_error(family), CheckError::DuplicateGlobal(id(20, 1)));
    let mut family = list_family();
    family.constructors[1].fields[0] = global(family.constructors[0].id);
    assert_eq!(family_error(family), CheckError::UnknownGlobal(id(20, 1)));
}

#[test]
fn inductive_limits_and_wrong_family_checks_fail_closed() {
    let family = list_family();
    let list = family.id;
    let nil = family.constructors[0].id;
    let mut small = Budget::new(Limits {
        steps: 5,
        depth: MAX_DEPTH,
    })
    .unwrap();
    assert!(
        matches!(check_environment(&[Declaration::Inductive(family.clone())], &mut small).err(),
        Some(CheckError::InDeclaration(_, e)) if *e == CheckError::StepLimit)
    );
    let env = check_environment(&[Declaration::Inductive(family)], &mut budget()).unwrap();
    let at = family_app(list, [e(Nat)]);
    let wrong_subject = eliminate(
        list,
        Elimination::Case,
        1,
        lam(at.clone(), e(Nat)),
        nat(0),
        vec![nat(0), nat(0)],
    );
    assert_eq!(
        env.infer(&wrong_subject, &mut budget()).err(),
        Some(CheckError::InvalidFamilyApplication)
    );
    let wrong_motive = eliminate(
        list,
        Elimination::Case,
        0,
        lam(at, e(Nat)),
        family_app(nil, [e(Nat)]),
        vec![nat(0), nat(0)],
    );
    assert_eq!(
        env.infer(&wrong_motive, &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );
    let mut family = list_family();
    family.indices = vec![e(Nat); MAX_TELESCOPE];
    assert_eq!(family_error(family), CheckError::SizeLimit);
}

#[test]
fn dependent_parameter_and_index_telescopes() {
    let (f, c) = (id(24, 0), id(24, 1));
    // F (A : Type) (a : A) (n : Nat) (p : Eq Nat n n) : Type.
    let family = InductiveFamily {
        id: f,
        parameters: vec![sort(1), local(0)],
        indices: vec![e(Nat), eq(e(Nat), local(0), local(0))],
        sort: 1,
        constructors: vec![Constructor {
            id: c,
            fields: vec![e(Nat), eq(e(Nat), local(0), local(0))],
            result: family_app(f, [local(3), local(2), local(1), local(0)]),
        }],
    };
    let env = check_environment(&[Declaration::Inductive(family)], &mut budget()).unwrap();
    let at = |n, p| family_app(f, [e(Nat), nat(8), n, p]);
    let subject = family_app(c, [e(Nat), nat(8), nat(5), refl(e(Nat), nat(5))]);
    let ty = at(nat(5), refl(e(Nat), nat(5)));
    env.check_term(&subject, &ty, &mut budget()).unwrap();
    let motive = lam(
        e(Nat),
        lam(
            eq(e(Nat), local(0), local(0)),
            lam(at(local(1), local(0)), e(Nat)),
        ),
    );
    let term = eliminate(
        f,
        Elimination::Case,
        1,
        motive.clone(),
        subject.clone(),
        vec![lam(e(Nat), lam(eq(e(Nat), local(0), local(0)), local(1)))],
    );
    assert!(matches!(
        env.infer(&term, &mut budget())
            .unwrap()
            .normalize(&mut budget())
            .unwrap()
            .node(),
        NatLit(5)
    ));
    let invalid_index = at(nat(5), refl(e(Nat), nat(4)));
    assert_eq!(
        env.infer(&invalid_index, &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );
    let wrong_branch = lam(e(Nat), lam(eq(e(Nat), nat(0), nat(0)), local(1)));
    assert_eq!(
        env.infer(
            &eliminate(f, Elimination::Case, 1, motive, subject, vec![wrong_branch]),
            &mut budget()
        )
        .err(),
        Some(CheckError::TypeMismatch)
    );
}

#[test]
fn recursive_prop_induction_uses_indexed_proof_hypothesis() {
    let (reach, base, step) = (id(25, 0), id(25, 1), id(25, 2));
    let at = |n| family_app(reach, [n]);
    let family = InductiveFamily {
        id: reach,
        parameters: vec![],
        indices: vec![e(Nat)],
        sort: 0,
        constructors: vec![
            Constructor {
                id: base,
                fields: vec![],
                result: at(nat(0)),
            },
            Constructor {
                id: step,
                fields: vec![e(Nat), at(local(0))],
                result: at(prim(Primitive::NatSucc, vec![local(1)])),
            },
        ],
    };
    let env = check_environment(&[Declaration::Inductive(family)], &mut budget()).unwrap();
    let witness = family_app(step, [nat(1), family_app(step, [nat(0), global(base)])]);
    // Rebuild the proof by induction, using the IH rather than the original
    // proof in each step. The target is the actual recursive index.
    let motive = lam(e(Nat), lam(at(local(0)), at(local(1))));
    let branch = lam(
        e(Nat),
        lam(
            at(local(0)),
            lam(at(local(1)), family_app(step, [local(2), local(0)])),
        ),
    );
    let proof = eliminate(
        reach,
        Elimination::Induction,
        0,
        motive,
        witness.clone(),
        vec![global(base), branch],
    );
    let checked = env.check_proof(&at(nat(2)), &proof, &mut budget()).unwrap();
    let checked = env.infer(checked.evidence(), &mut budget()).unwrap();
    assert!(checked
        .convertible(&env.infer(&witness, &mut budget()).unwrap(), &mut budget())
        .unwrap());
    let mut small = Budget::new(Limits {
        steps: 10,
        depth: MAX_DEPTH,
    })
    .unwrap();
    assert_eq!(
        checked.normalize(&mut small).err(),
        Some(CheckError::StepLimit)
    );
}

fn bool_lit(b: bool) -> Expr {
    e(BoolLit(b))
}

fn bool_eliminate(
    motive_sort: u8,
    motive: Expr,
    subject: Expr,
    on_false: Expr,
    on_true: Expr,
) -> Expr {
    e(BoolEliminate {
        motive_sort,
        motive,
        subject,
        on_false,
        on_true,
    })
}

#[test]
fn bool_elimination_computes_both_branches_and_signed_conditions() {
    let env = env();
    let motive = lam(e(Bool), e(Int));
    for (subject, expected) in [
        (bool_lit(false), 0),
        (bool_lit(true), 1),
        (
            prim(Primitive::IntLt, vec![e(IntLit(u64::MAX)), e(IntLit(0))]),
            1,
        ),
        (
            prim(Primitive::IntLe, vec![e(IntLit(0)), e(IntLit(u64::MAX))]),
            0,
        ),
    ] {
        let term = bool_eliminate(1, motive.clone(), subject, e(IntLit(0)), e(IntLit(1)));
        let checked = env.check_term(&term, &e(Int), &mut budget()).unwrap();
        assert!(matches!(
            checked.normalize(&mut budget()).unwrap().node(),
            IntLit(n) if *n == expected
        ));
    }
}

#[test]
fn signed_comparison_propositions_use_boolean_equality() {
    let env = env();
    let minus_one = e(IntLit(u64::MAX));
    let zero = e(IntLit(0));
    let proven = eq(
        e(Bool),
        prim(Primitive::IntLt, vec![minus_one.clone(), zero.clone()]),
        bool_lit(true),
    );
    let false_claim = eq(
        e(Bool),
        prim(Primitive::IntLt, vec![zero, minus_one]),
        bool_lit(true),
    );
    let proof = refl(e(Bool), bool_lit(true));
    env.check_proof(&proven, &proof, &mut budget()).unwrap();
    assert_eq!(
        env.check_proof(&false_claim, &proof, &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );
}

#[test]
fn bool_elimination_supports_dependent_proofs_and_data() {
    let env = env();
    // Each branch proves the predicate at its own boolean, and the case
    // expression has the predicate instantiated at the arbitrary subject.
    let motive = lam(e(Bool), eq(e(Bool), local(0), local(0)));
    let case = bool_eliminate(
        0,
        motive.clone(),
        local(0),
        refl(e(Bool), bool_lit(false)),
        refl(e(Bool), bool_lit(true)),
    );
    let theorem = pi(e(Bool), eq(e(Bool), local(0), local(0)));
    let proof = lam(e(Bool), case);
    env.check_proof(&theorem, &proof, &mut budget()).unwrap();
    for b in [false, true] {
        let evaluated = app(proof.clone(), bool_lit(b));
        let checked = env.infer(&evaluated, &mut budget()).unwrap();
        let reflexivity = env
            .infer(&refl(e(Bool), bool_lit(b)), &mut budget())
            .unwrap();
        assert!(checked.convertible(&reflexivity, &mut budget()).unwrap());
    }

    // A data motive whose false case is Nat and true case is Bool.
    let motive = lam(
        e(Bool),
        bool_eliminate(2, lam(e(Bool), sort(1)), local(0), e(Nat), e(Bool)),
    );
    for (b, ty) in [(false, e(Nat)), (true, e(Bool))] {
        let term = bool_eliminate(1, motive.clone(), bool_lit(b), nat(5), bool_lit(false));
        let checked = env.check_term(&term, &ty, &mut budget()).unwrap();
        let value = checked.normalize(&mut budget()).unwrap();
        if b {
            assert!(matches!(value.node(), BoolLit(false)));
        } else {
            assert!(matches!(value.node(), NatLit(5)));
        }
    }
}

#[test]
fn bool_elimination_rejects_bad_subject_motive_and_unselected_branch() {
    let env = env();
    let motive = lam(e(Bool), eq(e(Bool), local(0), local(0)));
    let f = refl(e(Bool), bool_lit(false));
    let t = refl(e(Bool), bool_lit(true));
    let cases = [
        (
            0,
            motive.clone(),
            nat(0),
            f.clone(),
            t.clone(),
            CheckError::TypeMismatch,
        ),
        (
            1,
            motive.clone(),
            bool_lit(true),
            f.clone(),
            t.clone(),
            CheckError::TypeMismatch,
        ),
        (
            MAX_SORT,
            motive.clone(),
            bool_lit(true),
            f.clone(),
            t.clone(),
            CheckError::UniverseLimit,
        ),
        (
            0,
            lam(e(Nat), eq(e(Bool), bool_lit(false), bool_lit(false))),
            bool_lit(true),
            f.clone(),
            t.clone(),
            CheckError::TypeMismatch,
        ),
        (
            0,
            motive.clone(),
            bool_lit(true),
            t.clone(),
            t.clone(),
            CheckError::TypeMismatch,
        ),
        (
            0,
            motive.clone(),
            bool_lit(false),
            f.clone(),
            f.clone(),
            CheckError::TypeMismatch,
        ),
        (
            0,
            motive,
            bool_lit(true),
            local(0),
            t,
            CheckError::UnboundLocal(0),
        ),
    ];
    for (sort, motive, subject, on_false, on_true, error) in cases {
        let term = bool_eliminate(sort, motive, subject, on_false, on_true);
        assert_eq!(env.infer(&term, &mut budget()).err(), Some(error));
    }
}

#[test]
fn bool_neutral_conversion_and_open_syntax_helpers() {
    let env = env();
    // Context: x : Nat, b : Bool. No implicit binders in case branches.
    let ctx = [e(Nat), e(Bool)];
    let motive = lam(e(Bool), e(Nat));
    let term = bool_eliminate(1, motive.clone(), local(0), local(1), nat(3));
    let same = bool_eliminate(1, motive.clone(), local(0), local(1), nat(3));
    let different_false = bool_eliminate(1, motive.clone(), local(0), nat(4), nat(3));
    let different_true = bool_eliminate(1, motive.clone(), local(0), local(1), nat(4));
    assert!(env
        .convertible_open(&ctx, &term, &same, &mut budget())
        .unwrap());
    assert!(!env
        .convertible_open(&ctx, &term, &different_false, &mut budget())
        .unwrap());
    assert!(!env
        .convertible_open(&ctx, &term, &different_true, &mut budget())
        .unwrap());
    let shifted = shift(&term, 1, 0, &mut budget()).unwrap();
    let Node::BoolEliminate {
        subject, on_false, ..
    } = shifted.node()
    else {
        panic!("expected neutral Bool eliminator");
    };
    assert!(matches!(subject.node(), Local(1)));
    assert!(matches!(on_false.node(), Local(2)));
    // Substitute the b binder. The former x local is decremented and remains
    // in the outer context; the selected branch becomes that local.
    let selected = substitute(&term, &bool_lit(false), 0, &mut budget()).unwrap();
    let result = env.whnf_open(&ctx[..1], &selected, &mut budget()).unwrap();
    assert!(matches!(result.node(), Local(0)));
    let full = env
        .normalize_open(&ctx[..1], &selected, &mut budget())
        .unwrap();
    assert!(matches!(full.node(), Local(0)));
    // Beta reduction with an open argument, crossing the motive's binder.
    let dependent_motive = lam(e(Bool), eq(e(Nat), local(2), local(2)));
    let proof = bool_eliminate(
        0,
        dependent_motive,
        local(0),
        refl(e(Nat), local(1)),
        refl(e(Nat), local(1)),
    );
    let weakened = shift(&proof, 1, 0, &mut budget()).unwrap();
    let restored = substitute(&weakened, &nat(99), 0, &mut budget()).unwrap();
    assert!(env
        .convertible_open(&ctx, &proof, &restored, &mut budget())
        .unwrap());

    // Context and all erased branches are validated before either reducer.
    let invalid = bool_eliminate(1, motive, bool_lit(true), local(0), nat(3));
    assert_eq!(
        env.normalize_open(&[], &invalid, &mut budget()).err(),
        Some(CheckError::UnboundLocal(0))
    );
    assert_eq!(
        env.whnf_open(&[nat(2)], &nat(3), &mut budget()).err(),
        Some(CheckError::ExpectedSort)
    );
}

#[test]
fn bool_elimination_and_syntax_helpers_obey_limits() {
    let env = env();
    let term = bool_eliminate(1, lam(e(Bool), e(Nat)), bool_lit(true), nat(0), nat(1));
    let checked = env.infer(&term, &mut budget()).unwrap();
    let exhausted = || {
        Budget::new(Limits {
            steps: 1,
            depth: MAX_DEPTH,
        })
        .unwrap()
    };
    assert_eq!(
        checked.normalize(&mut exhausted()).err(),
        Some(CheckError::StepLimit)
    );
    assert_eq!(
        shift(&term, 1, 0, &mut exhausted()).err(),
        Some(CheckError::StepLimit)
    );
    assert_eq!(
        substitute(&term, &nat(3), 0, &mut exhausted()).err(),
        Some(CheckError::StepLimit)
    );
    assert_eq!(
        shift(&local(u32::MAX), 1, 0, &mut budget()).err(),
        Some(CheckError::SizeLimit)
    );
    let binder = lam(e(Nat), local(0));
    assert_eq!(
        shift(&binder, 1, u32::MAX, &mut budget()).err(),
        Some(CheckError::SizeLimit)
    );
    assert_eq!(
        substitute(&binder, &nat(0), u32::MAX, &mut budget()).err(),
        Some(CheckError::SizeLimit)
    );

    let shallow = || {
        Budget::new(Limits {
            steps: 100_000,
            depth: 2,
        })
        .unwrap()
    };
    assert_eq!(
        shift(&term, 0, 0, &mut shallow()).err(),
        Some(CheckError::DepthLimit)
    );
    assert_eq!(
        substitute(&local(0), &term, 0, &mut shallow()).err(),
        Some(CheckError::DepthLimit)
    );
    assert_eq!(
        env.normalize_open(&[], &term, &mut exhausted()).err(),
        Some(CheckError::StepLimit)
    );

    // Shared child expressions count at every occurrence, including branches.
    let mut shared = term.clone();
    loop {
        match Expr::new(BoolEliminate {
            motive_sort: 1,
            motive: shared.clone(),
            subject: shared.clone(),
            on_false: shared.clone(),
            on_true: shared.clone(),
        }) {
            Ok(next) => shared = next,
            Err(error) => {
                assert_eq!(error, CheckError::SizeLimit);
                break;
            }
        }
    }
}

#[test]
fn positivity_check_traverses_all_bool_eliminator_children() {
    let family_id = id(26, 0);
    let ctor_id = id(26, 1);
    // The field could reduce to Nat, but the unreduced, discarded branch
    // mentions the family. It is not an admitted literal recursive field.
    let field = bool_eliminate(
        2,
        lam(e(Bool), sort(1)),
        bool_lit(false),
        e(Nat),
        global(family_id),
    );
    let family = InductiveFamily {
        id: family_id,
        parameters: vec![],
        indices: vec![],
        sort: 1,
        constructors: vec![Constructor {
            id: ctor_id,
            fields: vec![field],
            result: global(family_id),
        }],
    };
    assert_eq!(
        check_environment(&[Declaration::Inductive(family)], &mut budget()).err(),
        Some(CheckError::InDeclaration(
            family_id,
            Box::new(CheckError::InDeclaration(
                ctor_id,
                Box::new(CheckError::NonPositiveOccurrence)
            ))
        ))
    );
}

fn succ(n: Expr) -> Expr {
    prim(Primitive::NatSucc, vec![n])
}

fn nat_eliminate(
    kind: Elimination,
    motive_sort: u8,
    motive: Expr,
    subject: Expr,
    zero: Expr,
    succ: Expr,
) -> Expr {
    e(NatEliminate {
        kind,
        motive_sort,
        motive,
        subject,
        zero,
        succ,
    })
}

#[test]
fn nat_case_and_induction_reduce_literals_and_symbolic_successors() {
    let env = env();
    let case = |subject| {
        nat_eliminate(
            Elimination::Case,
            1,
            lam(e(Nat), e(Nat)),
            subject,
            nat(42),
            lam(e(Nat), local(0)),
        )
    };
    for (subject, expected) in [(0, 42), (1, 0), (5, 4), (u64::MAX, u64::MAX - 1)] {
        let term = case(nat(subject));
        let result = env
            .check_term(&term, &e(Nat), &mut budget())
            .unwrap()
            .normalize(&mut budget())
            .unwrap();
        assert!(matches!(result.node(), NatLit(n) if *n == expected));
    }
    let ctx = [e(Nat)];
    assert!(env
        .convertible_open(&ctx, &case(succ(local(0))), &local(0), &mut budget())
        .unwrap());
    // The subject is not itself syntactically succ, but unfolds to it.
    let beta_subject = app(lam(e(Nat), succ(local(0))), local(0));
    assert!(env
        .convertible_open(&ctx, &case(beta_subject), &local(0), &mut budget())
        .unwrap());
    assert!(matches!(
        env.whnf_open(&ctx, &case(local(0)), &mut budget())
            .unwrap()
            .node(),
        NatEliminate { .. }
    ));

    let double = |subject| {
        nat_eliminate(
            Elimination::Induction,
            1,
            lam(e(Nat), e(Nat)),
            subject,
            nat(0),
            lam(e(Nat), lam(e(Nat), succ(succ(local(0))))),
        )
    };
    let term = double(nat(3));
    let checked = env.check_term(&term, &e(Nat), &mut budget()).unwrap();
    assert!(matches!(
        checked.normalize(&mut budget()).unwrap().node(),
        NatLit(6)
    ));
    let unfolded = succ(succ(double(local(0))));
    assert!(env
        .convertible_open(&ctx, &double(succ(local(0))), &unfolded, &mut budget())
        .unwrap());
    let normal = env
        .normalize_open(&ctx, &double(succ(local(0))), &mut budget())
        .unwrap();
    assert!(env
        .convertible_open(&ctx, &normal, &unfolded, &mut budget())
        .unwrap());
}

#[test]
fn nat_dependent_motives_and_predecessor_hypothesis() {
    let env = env();
    // M(p) = p = p. The successor branch actually uses its hypothesis
    // at p to transport reflexivity along the successor function.
    let motive = lam(e(Nat), eq(e(Nat), local(0), local(0)));
    let ih_ty = eq(e(Nat), local(0), local(0));
    let step = lam(
        e(Nat),
        lam(
            ih_ty,
            e(Transport(
                e(Nat),
                local(1),
                local(1),
                lam(e(Nat), eq(e(Nat), succ(local(2)), succ(local(0)))),
                local(0),
                refl(e(Nat), succ(local(1))),
            )),
        ),
    );
    let induction = |subject| {
        nat_eliminate(
            Elimination::Induction,
            0,
            motive.clone(),
            subject,
            refl(e(Nat), nat(0)),
            step.clone(),
        )
    };
    let theorem = pi(e(Nat), eq(e(Nat), local(0), local(0)));
    env.check_proof(&theorem, &lam(e(Nat), induction(local(0))), &mut budget())
        .unwrap();
    let checked = env.infer(&induction(nat(3)), &mut budget()).unwrap();
    let normalized = checked.normalize(&mut budget()).unwrap();
    env.check_proof(&eq(e(Nat), nat(3), nat(3)), &normalized, &mut budget())
        .unwrap();
    assert!(matches!(normalized.node(), Refl(..)));

    // A motive into Type(0) selects different data types at zero and succ.
    let data_motive = lam(
        e(Nat),
        nat_eliminate(
            Elimination::Case,
            2,
            lam(e(Nat), sort(1)),
            local(0),
            e(Nat),
            lam(e(Nat), e(Bool)),
        ),
    );
    for (input, expected) in [(0, e(Nat)), (7, e(Bool))] {
        let term = nat_eliminate(
            Elimination::Case,
            1,
            data_motive.clone(),
            nat(input),
            nat(41),
            lam(e(Nat), bool_lit(true)),
        );
        let value = env
            .check_term(&term, &expected, &mut budget())
            .unwrap()
            .normalize(&mut budget())
            .unwrap();
        assert!(if input == 0 {
            matches!(value.node(), NatLit(41))
        } else {
            matches!(value.node(), BoolLit(true))
        });
    }
}

#[test]
fn nat_elimination_rejects_malformed_motives_and_both_branches() {
    let env = env();
    let motive = lam(e(Nat), eq(e(Nat), local(0), local(0)));
    let zero = refl(e(Nat), nat(0));
    let step = lam(e(Nat), refl(e(Nat), succ(local(0))));
    let bad = [
        (
            0,
            motive.clone(),
            bool_lit(false),
            zero.clone(),
            step.clone(),
            CheckError::TypeMismatch,
        ),
        (
            1,
            motive.clone(),
            nat(0),
            zero.clone(),
            step.clone(),
            CheckError::TypeMismatch,
        ),
        (
            MAX_SORT,
            motive.clone(),
            nat(0),
            zero.clone(),
            step.clone(),
            CheckError::UniverseLimit,
        ),
        (
            0,
            lam(e(Bool), eq(e(Nat), nat(0), nat(0))),
            nat(0),
            zero.clone(),
            step.clone(),
            CheckError::TypeMismatch,
        ),
        (
            0,
            lam(e(Nat), nat(0)),
            nat(0),
            zero.clone(),
            step.clone(),
            CheckError::TypeMismatch,
        ),
        (
            0,
            motive.clone(),
            nat(1),
            refl(e(Nat), nat(1)),
            step.clone(),
            CheckError::TypeMismatch,
        ),
        (
            0,
            motive.clone(),
            nat(0),
            zero.clone(),
            lam(e(Nat), refl(e(Nat), local(0))),
            CheckError::TypeMismatch,
        ),
        (
            0,
            motive.clone(),
            nat(0),
            zero.clone(),
            local(0),
            CheckError::UnboundLocal(0),
        ),
    ];
    for (level, m, subject, z, s, error) in bad {
        let term = nat_eliminate(Elimination::Case, level, m, subject, z, s);
        assert_eq!(env.infer(&term, &mut budget()).err(), Some(error));
    }
    // Induction cannot omit the IH, give it the successor predicate, or
    // return the predecessor proof in place of the successor proof.
    for invalid_step in [
        step,
        lam(
            e(Nat),
            lam(eq(e(Nat), succ(local(0)), succ(local(0))), local(0)),
        ),
        lam(e(Nat), lam(eq(e(Nat), local(0), local(0)), local(0))),
    ] {
        let term = nat_eliminate(
            Elimination::Induction,
            0,
            motive.clone(),
            nat(0),
            zero.clone(),
            invalid_step,
        );
        assert_eq!(
            env.infer(&term, &mut budget()).err(),
            Some(CheckError::TypeMismatch)
        );
    }
    let no_ih_for_case = nat_eliminate(
        Elimination::Case,
        0,
        motive,
        nat(0),
        zero,
        lam(
            e(Nat),
            lam(eq(e(Nat), local(0), local(0)), refl(e(Nat), succ(local(1)))),
        ),
    );
    assert_eq!(
        env.infer(&no_ih_for_case, &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );
}

#[test]
fn nat_elimination_neutral_conversion_and_capture_avoidance() {
    let env = env();
    // Context: x:Nat, n:Nat. All four eliminator children refer to this
    // context, including the motive/branch through their explicit binders.
    let term = nat_eliminate(
        Elimination::Case,
        0,
        lam(e(Nat), eq(e(Nat), local(2), local(2))),
        local(0),
        refl(e(Nat), local(1)),
        lam(e(Nat), refl(e(Nat), local(2))),
    );
    let ctx = [e(Nat), e(Nat)];
    let shifted = shift(&term, 1, 0, &mut budget()).unwrap();
    let restored = substitute(&shifted, &nat(99), 0, &mut budget()).unwrap();
    assert!(env
        .convertible_open(&ctx, &term, &restored, &mut budget())
        .unwrap());
    for subject in [nat(0), succ(local(0))] {
        let selected = substitute(&term, &subject, 0, &mut budget()).unwrap();
        assert!(env
            .convertible_open(&ctx[..1], &selected, &refl(e(Nat), local(0)), &mut budget())
            .unwrap());
    }
    let case = |z, s| {
        nat_eliminate(
            Elimination::Case,
            1,
            lam(e(Nat), e(Nat)),
            local(0),
            z,
            lam(e(Nat), s),
        )
    };
    let neutral = case(nat(0), local(0));
    assert!(env
        .convertible_open(&ctx[..1], &neutral, &case(nat(0), local(0)), &mut budget())
        .unwrap());
    assert!(!env
        .convertible_open(&ctx[..1], &neutral, &case(nat(1), local(0)), &mut budget())
        .unwrap());
    assert!(!env
        .convertible_open(&ctx[..1], &neutral, &case(nat(0), nat(1)), &mut budget())
        .unwrap());
    let induction = nat_eliminate(
        Elimination::Induction,
        1,
        lam(e(Nat), e(Nat)),
        local(0),
        nat(0),
        lam(e(Nat), lam(e(Nat), local(1))),
    );
    assert!(!env
        .convertible_open(&ctx[..1], &neutral, &induction, &mut budget())
        .unwrap());
}

#[test]
fn nat_elimination_obeys_arithmetic_and_resource_limits() {
    let env = env();
    let induction = |subject| {
        nat_eliminate(
            Elimination::Induction,
            1,
            lam(e(Nat), e(Nat)),
            subject,
            nat(0),
            lam(e(Nat), lam(e(Nat), local(0))),
        )
    };
    // The IH must be evaluated for this branch. The compact literal does
    // not hide unmetered unary expansion or trigger wrapping computation.
    let huge = induction(nat(u64::MAX));
    let checked = env.check_term(&huge, &e(Nat), &mut budget()).unwrap();
    let mut limited = Budget::new(Limits {
        steps: 1000,
        depth: MAX_DEPTH,
    })
    .unwrap();
    assert_eq!(
        checked.normalize(&mut limited).err(),
        Some(CheckError::StepLimit)
    );
    let overflow = induction(succ(nat(u64::MAX)));
    assert_eq!(
        env.infer(&overflow, &mut budget())
            .unwrap()
            .normalize(&mut budget())
            .err(),
        Some(CheckError::NaturalLimit)
    );
    let mut shared = huge;
    loop {
        match Expr::new(NatEliminate {
            kind: Elimination::Induction,
            motive_sort: 1,
            motive: shared.clone(),
            subject: shared.clone(),
            zero: shared.clone(),
            succ: shared.clone(),
        }) {
            Ok(next) => shared = next,
            Err(error) => {
                assert_eq!(error, CheckError::SizeLimit);
                break;
            }
        }
    }
}

#[test]
fn positivity_check_traverses_discarded_nat_branches() {
    let family = id(28, 0);
    let field = nat_eliminate(
        Elimination::Case,
        2,
        lam(e(Nat), sort(1)),
        nat(0),
        e(Nat),
        lam(e(Nat), global(family)),
    );
    assert_eq!(
        family_error(InductiveFamily {
            id: family,
            parameters: vec![],
            indices: vec![],
            sort: 1,
            constructors: vec![Constructor {
                id: id(28, 1),
                fields: vec![field],
                result: global(family)
            }],
        }),
        CheckError::NonPositiveOccurrence
    );
}

#[test]
fn nat_discrimination_and_empty_elimination_derive_an_impossible_branch() {
    let empty = id(30, 0);
    let env = check_environment(
        &[Declaration::Inductive(InductiveFamily {
            id: empty,
            parameters: vec![],
            indices: vec![],
            sort: 0,
            constructors: vec![],
        })],
        &mut budget(),
    )
    .unwrap();
    // Define a proposition-valued family D with D(0) = (0 = 0)
    // and D(succ p) = Empty. Transport along an assumed 0 = succ p
    // produces actual Empty evidence, which permits Type elimination.
    let discriminator = lam(
        e(Nat),
        nat_eliminate(
            Elimination::Case,
            1,
            lam(e(Nat), sort(0)),
            local(0),
            eq(e(Nat), nat(0), nat(0)),
            lam(e(Nat), global(empty)),
        ),
    );
    let contradiction = e(Transport(
        e(Nat),
        nat(0),
        succ(local(1)),
        discriminator,
        local(0),
        refl(e(Nat), nat(0)),
    ));
    let impossible = eliminate(
        empty,
        Elimination::Case,
        1,
        lam(global(empty), e(Nat)),
        contradiction,
        vec![],
    );
    let assumption = eq(e(Nat), nat(0), succ(local(0)));
    env.check_term(
        &lam(e(Nat), lam(assumption.clone(), impossible)),
        &pi(e(Nat), pi(assumption, e(Nat))),
        &mut budget(),
    )
    .unwrap();
}

fn scalar_budget() -> Budget {
    Budget::new(Limits {
        steps: 3 * SCALAR_PROOF_CHECK_COST,
        ..Limits::default()
    })
    .unwrap()
}

fn scalar_cert(env: &CheckedEnv, proposition: &Expr) -> Arc<scalar_certificate::Certificate> {
    use crate::scalar_decision::{decide_for_profile, Decision};
    let model = env.scalar_obligation(proposition, &mut budget()).unwrap();
    let Decision::Equivalent(certificate) =
        decide_for_profile(&model, crate::scalar_circuit::CircuitProfile::V2).unwrap()
    else {
        panic!("expected a scalar tautology");
    };
    Arc::new(certificate)
}

fn asserted_bool(value: Expr) -> Expr {
    eq(e(Bool), value, e(BoolLit(true)))
}

fn signed_le(a: u32, b: u32) -> Expr {
    prim(Primitive::IntLe, vec![local(a), local(b)])
}

fn scalar_evidence(proposition: Expr, certificate: Arc<scalar_certificate::Certificate>) -> Expr {
    e(ScalarProof {
        proposition,
        certificate,
    })
}

#[test]
fn scalar_signed_transitivity_and_totality() {
    let env = env();
    // forall a b c : Int. a <= b -> b <= c -> a <= c.
    let transitivity = pi(
        e(Int),
        pi(
            e(Int),
            pi(
                e(Int),
                pi(
                    asserted_bool(signed_le(2, 1)),
                    pi(
                        asserted_bool(signed_le(2, 1)),
                        asserted_bool(signed_le(4, 2)),
                    ),
                ),
            ),
        ),
    );
    let cert = scalar_cert(&env, &transitivity);
    assert!(env
        .check_proof(
            &transitivity,
            &scalar_evidence(transitivity.clone(), cert),
            &mut scalar_budget()
        )
        .is_ok());

    let totality = pi(
        e(Int),
        pi(
            e(Int),
            asserted_bool(prim(
                Primitive::BoolOr,
                vec![signed_le(1, 0), signed_le(0, 1)],
            )),
        ),
    );
    let model = env.scalar_obligation(&totality, &mut budget()).unwrap();
    use crate::scalar::Value;
    let (actual, expected) = model
        .evaluate(&[Value::Int(i64::MIN), Value::Int(i64::MAX)])
        .unwrap();
    assert_eq!((actual, expected), (Value::Bool(true), Value::Bool(true)));
    let cert = scalar_cert(&env, &totality);
    let proof = scalar_evidence(totality.clone(), cert.clone());
    env.check_proof(&totality, &proof, &mut scalar_budget())
        .unwrap();

    let wrong = pi(e(Int), pi(e(Int), asserted_bool(signed_le(1, 0))));
    assert_eq!(
        env.infer(&scalar_evidence(wrong, cert), &mut scalar_budget())
            .err(),
        Some(CheckError::InvalidScalarCertificate)
    );
    assert_eq!(
        env.check_proof(
            &asserted_bool(e(BoolLit(false))),
            &proof,
            &mut scalar_budget()
        )
        .err(),
        Some(CheckError::TypeMismatch)
    );
}

#[test]
fn scalar_normalizes_checked_not_and_rejects_other_families() {
    let bottom = id(99, 0);
    let not = id(99, 1);
    let truth = id(99, 2);
    let env = check_environment(
        &[
            Declaration::Inductive(InductiveFamily {
                id: bottom,
                parameters: vec![],
                indices: vec![],
                sort: 0,
                constructors: vec![],
            }),
            Declaration::Definition {
                id: not,
                ty: pi(sort(0), sort(0)),
                body: lam(sort(0), pi(local(0), e(Global(bottom)))),
            },
            Declaration::Inductive(InductiveFamily {
                id: truth,
                parameters: vec![],
                indices: vec![],
                sort: 0,
                constructors: vec![Constructor {
                    id: id(99, 3),
                    fields: vec![],
                    result: e(Global(truth)),
                }],
            }),
        ],
        &mut budget(),
    )
    .unwrap();

    // forall a b, Not (a <= b) -> b <= a, expressed with a checked Not.
    let reversal = pi(
        e(Int),
        pi(
            e(Int),
            pi(
                app(e(Global(not)), asserted_bool(signed_le(1, 0))),
                asserted_bool(signed_le(1, 2)),
            ),
        ),
    );
    let cert = scalar_cert(&env, &reversal);
    env.check_proof(
        &reversal,
        &scalar_evidence(reversal.clone(), cert),
        &mut scalar_budget(),
    )
    .unwrap();
    assert_eq!(
        env.scalar_obligation(&e(Global(truth)), &mut budget())
            .err(),
        Some(CheckError::UnsupportedScalarProposition)
    );
    assert!(matches!(
        env.scalar_obligation(&e(Global(id(99, 50))), &mut budget()),
        Err(CheckError::UnknownGlobal(_))
    ));
}

#[test]
fn scalar_proof_rejects_unsupported_and_ill_typed_propositions() {
    let env = env();
    let tautology = asserted_bool(e(BoolLit(true)));
    let cert = scalar_cert(&env, &tautology);
    let nat_prop = eq(e(Nat), nat(0), nat(0));
    let quantified_antecedent = pi(pi(e(Bool), asserted_bool(local(0))), tautology.clone());
    // A proof hypothesis used to transport a Bool value is neutral; do
    // not erase the hypothesis and pretend it is another scalar input.
    let transport = e(Transport(
        e(Bool),
        e(BoolLit(true)),
        e(BoolLit(true)),
        lam(e(Bool), e(Bool)),
        local(0),
        e(BoolLit(true)),
    ));
    let proof_dependent = pi(tautology.clone(), asserted_bool(transport));
    for proposition in [nat_prop, quantified_antecedent, proof_dependent] {
        assert_eq!(
            env.scalar_obligation(&proposition, &mut budget()).err(),
            Some(CheckError::UnsupportedScalarProposition)
        );
        assert_eq!(
            env.infer(
                &scalar_evidence(proposition, cert.clone()),
                &mut scalar_budget()
            )
            .err(),
            Some(CheckError::UnsupportedScalarProposition)
        );
    }
    assert_eq!(
        env.scalar_obligation(&e(BoolLit(true)), &mut budget())
            .err(),
        Some(CheckError::ExpectedSort)
    );
    let free = asserted_bool(local(0));
    assert_eq!(
        env.infer_open(
            &[e(Bool)],
            &scalar_evidence(free, cert.clone()),
            &mut scalar_budget()
        )
        .err(),
        Some(CheckError::UnboundLocal(0))
    );
    let discarded_free = e(Let(e(Bool), local(0), tautology.clone()));
    assert_eq!(
        env.scalar_obligation(&discarded_free, &mut budget()).err(),
        Some(CheckError::UnboundLocal(0))
    );
    let ill_typed = asserted_bool(prim(Primitive::IntLe, vec![e(BoolLit(true)), e(IntLit(0))]));
    assert_eq!(
        env.scalar_obligation(&ill_typed, &mut budget()).err(),
        Some(CheckError::TypeMismatch)
    );

    let mut malformed = (*cert).clone();
    malformed.nodes.push(scalar_certificate::BddNode {
        var: u32::MAX,
        low: 0,
        high: 1,
    });
    assert_eq!(
        env.infer(
            &scalar_evidence(tautology, Arc::new(malformed)),
            &mut scalar_budget()
        )
        .err(),
        Some(CheckError::InvalidScalarCertificate)
    );
}

#[test]
fn scalar_proof_traversals_and_budget() {
    let env = env();
    let proposition = pi(e(Bool), eq(e(Bool), local(0), local(0)));
    let cert = scalar_cert(&env, &proposition);
    let proof = scalar_evidence(proposition.clone(), cert.clone());
    let raised = shift(&proof, 2, 0, &mut budget()).unwrap();
    let lowered = substitute(&raised, &e(BoolLit(false)), 0, &mut budget()).unwrap();
    let ScalarProof { certificate, .. } = lowered.node() else {
        panic!("expected scalar proof")
    };
    assert!(Arc::ptr_eq(certificate, &cert));
    env.check_proof(&proposition, &lowered, &mut scalar_budget())
        .unwrap();

    env.infer_open(&[e(Int), e(Bool)], &proof, &mut scalar_budget())
        .unwrap();
    // Even a syntactically closed proof under ambient binders is valid,
    // but any replay must reserve its internal bounded checking work.
    let mut tiny = budget();
    assert_eq!(
        env.infer(&proof, &mut tiny).err(),
        Some(CheckError::StepLimit)
    );
    assert_eq!(tiny.remaining(), 0);
    let mut finite = Budget::new(Limits {
        steps: SCALAR_PROOF_CHECK_COST + 100_000,
        ..Limits::default()
    })
    .unwrap();
    env.infer(&proof, &mut finite).unwrap();
    assert_eq!(
        env.infer(&proof, &mut finite).err(),
        Some(CheckError::StepLimit)
    );
    let separate = scalar_evidence(proposition.clone(), Arc::new((*cert).clone()));
    let mut shared_budget = scalar_budget();
    let mut separate_budget = scalar_budget();
    assert!(env
        .convertible_open(&[], &proof, &proof, &mut shared_budget)
        .unwrap());
    assert!(env
        .convertible_open(&[], &proof, &separate, &mut separate_budget)
        .unwrap());
    assert_eq!(shared_budget.remaining(), separate_budget.remaining());
    let mut different = (*cert).clone();
    different.nodes.push(scalar_certificate::BddNode {
        var: 0,
        low: 0,
        high: 1,
    });
    let different = scalar_evidence(proposition.clone(), Arc::new(different));
    env.check_proof(&proposition, &different, &mut scalar_budget())
        .unwrap();
    assert!(!env
        .convertible_open(&[], &proof, &different, &mut scalar_budget())
        .unwrap());
}

#[test]
fn scalar_consequent_quantification_preserves_input_binding() {
    use crate::scalar::Value;
    let env = env();
    // forall a:Bool. a = true -> forall b:Bool. (a && b) = b
    let proposition = pi(
        e(Bool),
        pi(
            asserted_bool(local(0)),
            pi(
                e(Bool),
                eq(
                    e(Bool),
                    prim(Primitive::BoolAnd, vec![local(2), local(0)]),
                    local(0),
                ),
            ),
        ),
    );
    let model = env.scalar_obligation(&proposition, &mut budget()).unwrap();
    for a in [false, true] {
        for b in [false, true] {
            assert_eq!(
                model.evaluate(&[Value::Bool(a), Value::Bool(b)]).unwrap(),
                (Value::Bool(true), Value::Bool(true))
            );
        }
    }
    let cert = scalar_cert(&env, &proposition);
    env.check_proof(
        &proposition,
        &scalar_evidence(proposition.clone(), cert),
        &mut scalar_budget(),
    )
    .unwrap();
}

#[test]
fn incremental_environment_matches_whole_with_shared_budget() {
    let family = list_family();
    let list = family.id;
    let nil = family.constructors[0].id;
    let alias = id(20, 3);
    let theorem = id(20, 4);
    let list_nat = app(global(list), e(Nat));
    let empty = app(global(nil), e(Nat));
    let proposition = eq(list_nat.clone(), global(alias), empty.clone());
    let declarations = [
        Declaration::Inductive(family),
        Declaration::Definition {
            id: alias,
            ty: list_nat.clone(),
            body: empty.clone(),
        },
        Declaration::Theorem {
            id: theorem,
            proposition: proposition.clone(),
            evidence: refl(list_nat, empty),
        },
    ];
    let mut whole_budget = budget();
    let whole = check_environment(&declarations, &mut whole_budget).unwrap();
    let mut incremental_budget = budget();
    let mut incremental = env();
    for decl in &declarations {
        incremental.append(decl, &mut incremental_budget).unwrap();
    }
    assert_eq!(whole_budget.remaining(), incremental_budget.remaining());
    let spent = Limits::default().steps - whole_budget.remaining();
    assert_eq!(whole.checked.steps, u128::from(spent));
    assert_eq!(incremental.checked.steps, whole.checked.steps);
    assert_eq!(whole.nodes, incremental.nodes);
    assert_eq!(whole.globals.len(), 5);
    assert_eq!(incremental.globals.len(), 5);
    assert_eq!(incremental.families.len(), 1);
    for checked in [&whole, &incremental] {
        let proof = checked
            .check_proof(&proposition, &global(theorem), &mut budget())
            .unwrap();
        assert!(std::ptr::eq(proof.environment(), checked));
    }
    let a = whole.infer(&global(alias), &mut budget()).unwrap();
    let b = incremental.infer(&global(alias), &mut budget()).unwrap();
    assert_eq!(
        a.convertible(&b, &mut budget()),
        Err(CheckError::EnvironmentMismatch)
    );

    // Every insufficient fuel allowance has the same error and charge
    // whether the declarations are supplied together or one at a time.
    for steps in 0..spent {
        let mut whole_budget = Budget::new(Limits {
            steps,
            ..Limits::default()
        })
        .unwrap();
        let mut append_budget = Budget::new(Limits {
            steps,
            ..Limits::default()
        })
        .unwrap();
        let mut prefix = env();
        let result = declarations
            .iter()
            .try_for_each(|d| prefix.append(d, &mut append_budget));
        assert_eq!(
            result.err(),
            check_environment(&declarations, &mut whole_budget).err()
        );
        assert_eq!(append_budget.remaining(), whole_budget.remaining());
        // Both pending constructors and the provisional arity must disappear
        // if fuel expired at any point in the family check.
        if !prefix.families.contains_key(&list) {
            assert!(prefix.globals.is_empty());
            assert_eq!(prefix.nodes, 0);
            assert!(prefix.checked.as_slice().is_empty());
            assert_eq!(prefix.checked.steps, 0);
        }
    }
}

#[test]
fn checked_declarations_retain_order_and_only_successful_append_work() {
    let mut checked = env();
    let family = list_family();
    let family_id = family.id;
    let alias = id(20, 42);
    let mut declaration = Declaration::Inductive(family);
    let mut first = budget();
    let before = first.remaining();
    checked.append(&declaration, &mut first).unwrap();
    let first_spent = before - first.remaining();

    // The caller may alter its original syntax; the checked token retains
    // the original constructor vector and exact expressions, in order.
    let Declaration::Inductive(family) = &mut declaration else {
        unreachable!()
    };
    family.constructors.clear();
    let mut second = budget();
    let invalid = Declaration::Definition {
        id: alias,
        ty: e(Nat),
        body: e(BoolLit(true)),
    };
    assert!(checked.append(&invalid, &mut second).is_err());
    checked.infer(&e(Nat), &mut second).unwrap();
    let before = second.remaining();
    let body = nat(9);
    checked
        .append(
            &Declaration::Definition {
                id: alias,
                ty: e(Nat),
                body: body.clone(),
            },
            &mut second,
        )
        .unwrap();
    let second_spent = before - second.remaining();

    let token = checked.into_checked_declarations();
    assert_eq!(token.steps, u128::from(first_spent + second_spent));
    let [Declaration::Inductive(family), Declaration::Definition {
        id, body: saved, ..
    }] = token.as_slice()
    else {
        panic!("expected exactly the checked family and definition");
    };
    assert_eq!(family.id, family_id);
    assert_eq!(family.constructors.len(), 2);
    assert_eq!(*id, alias);
    assert!(Arc::ptr_eq(&saved.0, &body.0));
}

#[test]
fn incremental_failures_rollback_family_and_theorem() {
    let mut checked = env();
    let existing = id(20, 9);
    checked
        .append(
            &Declaration::Definition {
                id: existing,
                ty: e(Nat),
                body: nat(7),
            },
            &mut budget(),
        )
        .unwrap();
    let family = list_family();
    let initial_nodes = checked.nodes;
    let mut bad = family.clone();
    // Fail after the first constructor was checked. The failing constructor
    // collides with an existing global (which must not be removed).
    bad.constructors[1].id = existing;
    let mut fuel = budget();
    assert_eq!(
        checked.append(&Declaration::Inductive(bad), &mut fuel),
        Err(CheckError::InDeclaration(
            family.id,
            Box::new(CheckError::DuplicateGlobal(existing))
        ))
    );
    assert!(fuel.remaining() < Limits::default().steps);
    assert_eq!(checked.nodes, initial_nodes);
    assert_eq!(checked.globals.len(), 1);
    assert!(checked.families.is_empty());
    for missing in std::iter::once(family.id).chain(family.constructors.iter().map(|c| c.id)) {
        assert_eq!(
            checked.infer(&global(missing), &mut budget()).err(),
            Some(CheckError::UnknownGlobal(missing))
        );
    }
    assert!(matches!(
        checked
            .infer(&global(existing), &mut budget())
            .unwrap()
            .normalize(&mut budget())
            .unwrap()
            .node(),
        NatLit(7)
    ));
    checked
        .append(&Declaration::Inductive(family.clone()), &mut budget())
        .unwrap();
    let before = checked.nodes;
    // Collision with a checked constructor must not overwrite it.
    assert_eq!(
        checked.append(
            &Declaration::Definition {
                id: family.constructors[0].id,
                ty: e(Nat),
                body: nat(1),
            },
            &mut budget()
        ),
        Err(CheckError::DuplicateGlobal(family.constructors[0].id))
    );
    let theorem = id(20, 10);
    assert_eq!(
        checked.append(
            &Declaration::Theorem {
                id: theorem,
                proposition: eq(e(Nat), global(existing), nat(8)),
                evidence: refl(e(Nat), nat(7)),
            },
            &mut budget()
        ),
        Err(CheckError::InDeclaration(
            theorem,
            Box::new(CheckError::TypeMismatch)
        ))
    );
    assert_eq!(checked.nodes, before);
    assert_eq!(
        checked.infer(&global(theorem), &mut budget()).err(),
        Some(CheckError::UnknownGlobal(theorem))
    );
    checked
        .append(
            &Declaration::Theorem {
                id: theorem,
                proposition: eq(e(Nat), global(existing), nat(7)),
                evidence: refl(e(Nat), nat(7)),
            },
            &mut budget(),
        )
        .unwrap();
    checked
        .check_proof(&eq(e(Nat), nat(7), nat(7)), &global(theorem), &mut budget())
        .unwrap();
}

#[test]
fn incremental_global_limit_counts_constructors() {
    let mut checked = env();
    let mut fuel = Budget::new(Limits {
        steps: 1_000_000,
        ..Limits::default()
    })
    .unwrap();
    for ordinal in 0..MAX_DECLARATIONS as u32 - 2 {
        checked
            .append(
                &Declaration::Definition {
                    id: id(31, ordinal),
                    ty: e(Bool),
                    body: e(BoolLit(true)),
                },
                &mut fuel,
            )
            .unwrap();
    }
    let family = id(32, 0);
    let mut decl = InductiveFamily {
        id: family,
        parameters: vec![],
        indices: vec![],
        sort: 1,
        constructors: (1..=2)
            .map(|i| Constructor {
                id: id(32, i),
                fields: vec![],
                result: global(family),
            })
            .collect(),
    };
    assert_eq!(
        checked.append(&Declaration::Inductive(decl.clone()), &mut fuel),
        Err(CheckError::InDeclaration(
            family,
            Box::new(CheckError::SizeLimit)
        ))
    );
    decl.constructors.pop();
    checked
        .append(&Declaration::Inductive(decl), &mut fuel)
        .unwrap();
    assert_eq!(checked.globals.len(), MAX_DECLARATIONS);
    assert_eq!(
        checked.append(
            &Declaration::Definition {
                id: id(32, 3),
                ty: e(Bool),
                body: e(BoolLit(false)),
            },
            &mut fuel
        ),
        Err(CheckError::SizeLimit)
    );
}

#[test]
fn incremental_environment_node_limit_and_late_family_rollback() {
    let mut checked = env();
    let mut fuel = Budget::new(Limits {
        steps: 20_000_000,
        ..Limits::default()
    })
    .unwrap();
    // Shared balanced trees still count by expanded nodes. Build bodies
    // of MAX_NODES - 1 and MAX_NODES - 3 respectively.
    let mut full = e(BoolLit(true));
    let mut trimmed = full.clone();
    while full.0.size < MAX_NODES - 1 {
        if full.0.size > 1 {
            trimmed = prim(Primitive::BoolAnd, vec![trimmed, full.clone()]);
        }
        full = prim(Primitive::BoolAnd, vec![full.clone(), full]);
    }
    assert_eq!(full.0.size, MAX_NODES - 1);
    assert_eq!(trimmed.0.size, MAX_NODES - 3);
    for (ordinal, body) in [full.clone(), full.clone(), full, trimmed]
        .into_iter()
        .enumerate()
    {
        checked
            .append(
                &Declaration::Definition {
                    id: id(33, ordinal as u32),
                    ty: e(Bool),
                    body,
                },
                &mut fuel,
            )
            .unwrap();
    }
    assert_eq!(checked.nodes, MAX_ENV_NODES - 2);
    let family = id(33, 4);
    let ctor = id(33, 5);
    let mut decl = InductiveFamily {
        id: family,
        parameters: vec![],
        indices: vec![],
        sort: 1,
        constructors: vec![Constructor {
            id: ctor,
            fields: vec![e(Bool)],
            result: global(family),
        }],
    };
    // The arity alone fits. The generated Pi(Bool, F) signature does not.
    assert_eq!(
        checked.append(&Declaration::Inductive(decl.clone()), &mut fuel),
        Err(CheckError::InDeclaration(
            family,
            Box::new(CheckError::InDeclaration(
                ctor,
                Box::new(CheckError::SizeLimit)
            ))
        ))
    );
    assert_eq!(checked.nodes, MAX_ENV_NODES - 2);
    assert_eq!(
        checked.infer(&global(family), &mut budget()).err(),
        Some(CheckError::UnknownGlobal(family))
    );
    assert!(checked.families.is_empty());
    decl.constructors[0].fields.clear();
    checked
        .append(&Declaration::Inductive(decl), &mut fuel)
        .unwrap();
    assert_eq!(checked.nodes, MAX_ENV_NODES);
    assert_eq!(
        checked.append(
            &Declaration::Definition {
                id: id(33, 6),
                ty: e(Bool),
                body: e(BoolLit(true)),
            },
            &mut fuel
        ),
        Err(CheckError::SizeLimit)
    );
}

#[test]
fn incremental_extension_does_not_replay_checked_scalar_theorem() {
    let mut checked = env();
    let proposition = pi(e(Bool), eq(e(Bool), local(0), local(0)));
    let cert = scalar_cert(&checked, &proposition);
    let theorem = id(34, 0);
    checked
        .append(
            &Declaration::Theorem {
                id: theorem,
                proposition: proposition.clone(),
                evidence: scalar_evidence(proposition.clone(), cert),
            },
            &mut scalar_budget(),
        )
        .unwrap();
    // This allowance cannot replay even one ScalarProof, but checking a
    // new theorem that references the previously checked ID needs no replay.
    let mut fuel = budget();
    checked
        .append(
            &Declaration::Theorem {
                id: id(34, 1),
                proposition,
                evidence: global(theorem),
            },
            &mut fuel,
        )
        .unwrap();
    assert!(fuel.remaining() > 0);
}

/// Valid but deliberately padded evidence. The checker validates unused
/// records too; repeated well-ordered nodes are permitted.
fn padded_scalar_evidence(checked: &CheckedEnv, elements: usize) -> (Expr, Expr) {
    let proposition = pi(e(Bool), eq(e(Bool), local(0), local(0)));
    let mut cert = (*scalar_cert(checked, &proposition)).clone();
    cert.nodes.resize(
        elements - cert.gate_roots.len(),
        scalar_certificate::BddNode {
            var: 0,
            low: 0,
            high: 1,
        },
    );
    let evidence = scalar_evidence(proposition.clone(), Arc::new(cert));
    assert_eq!(evidence.0.certificate_elements, elements);
    (proposition, evidence)
}

#[test]
fn scalar_payload_limit_counts_expanded_occurrences() {
    let checked = env();
    let (_, proof) = padded_scalar_evidence(&checked, MAX_CERTIFICATE_ELEMENTS / 2);
    let pair = app(proof.clone(), proof.clone());
    assert_eq!(pair.0.certificate_elements, MAX_CERTIFICATE_ELEMENTS);
    assert_eq!(
        Expr::new(App(pair, proof.clone())).err(),
        Some(CheckError::SizeLimit)
    );
    let ScalarProof {
        proposition,
        certificate,
    } = proof.node()
    else {
        panic!("expected scalar proof")
    };
    let separate = scalar_evidence(proposition.clone(), Arc::new((**certificate).clone()));
    let pair = app(proof.clone(), separate.clone());
    assert_eq!(pair.0.certificate_elements, MAX_CERTIFICATE_ELEMENTS);
    assert_eq!(
        Expr::new(App(pair, separate)).err(),
        Some(CheckError::SizeLimit)
    );
}

#[test]
fn incremental_certificate_payload_limit_and_late_family_rollback() {
    let mut checked = env();
    let elements = MAX_CERTIFICATE_ELEMENTS / 2;
    let (proposition, evidence) = padded_scalar_evidence(&checked, elements);
    // Fresh budgets do not reset the retained element count. Separately
    // allocated certificates and shared evidence cost the same per occurrence.
    let ScalarProof { certificate, .. } = evidence.node() else {
        panic!("expected scalar proof")
    };
    let prefix = MAX_ENV_CERTIFICATE_ELEMENTS / elements - 2;
    for ordinal in 0..prefix {
        let proof = if ordinal % 2 == 0 {
            evidence.clone()
        } else {
            scalar_evidence(proposition.clone(), Arc::new((**certificate).clone()))
        };
        checked
            .append(
                &Declaration::Theorem {
                    id: id(35, ordinal as u32),
                    proposition: proposition.clone(),
                    evidence: proof,
                },
                &mut scalar_budget(),
            )
            .unwrap();
    }
    let before_nodes = checked.nodes;
    let before_elements = checked.certificate_elements;
    assert_eq!(before_elements, MAX_ENV_CERTIFICATE_ELEMENTS - 2 * elements);

    // The parameter domain retains the evidence even though its normal form
    // is Bool. It is present in the arity and in each generated constructor
    // signature. The arity and first constructor fit; the second does not.
    let family = id(36, 0);
    let mut declaration = InductiveFamily {
        id: family,
        parameters: vec![e(Let(proposition.clone(), evidence.clone(), e(Bool)))],
        indices: vec![],
        sort: 1,
        constructors: (1..=2)
            .map(|ordinal| Constructor {
                id: id(36, ordinal),
                fields: vec![],
                result: app(global(family), local(0)),
            })
            .collect(),
    };
    let mut fuel = Budget::new(Limits {
        steps: 20 * SCALAR_PROOF_CHECK_COST,
        ..Limits::default()
    })
    .unwrap();
    let before_fuel = fuel.remaining();
    assert_eq!(
        checked.append(&Declaration::Inductive(declaration.clone()), &mut fuel),
        Err(CheckError::InDeclaration(
            family,
            Box::new(CheckError::InDeclaration(
                id(36, 2),
                Box::new(CheckError::SizeLimit)
            ))
        ))
    );
    assert!(fuel.remaining() < before_fuel);
    assert_eq!(checked.nodes, before_nodes);
    assert_eq!(checked.certificate_elements, before_elements);
    assert_eq!(checked.globals.len(), prefix);
    assert!(checked.families.is_empty());
    for ordinal in 0..=2 {
        assert_eq!(
            checked.infer(&global(id(36, ordinal)), &mut budget()).err(),
            Some(CheckError::UnknownGlobal(id(36, ordinal)))
        );
    }
    declaration.constructors.pop();
    checked
        .append(&Declaration::Inductive(declaration), &mut fuel)
        .unwrap();
    assert_eq!(checked.certificate_elements, MAX_ENV_CERTIFICATE_ELEMENTS);
    let before_nodes = checked.nodes;
    assert_eq!(
        checked.append(
            &Declaration::Theorem {
                id: id(36, 2),
                proposition: proposition.clone(),
                evidence,
            },
            &mut scalar_budget(),
        ),
        Err(CheckError::SizeLimit)
    );
    assert_eq!(checked.nodes, before_nodes);
    assert_eq!(checked.certificate_elements, MAX_ENV_CERTIFICATE_ELEMENTS);
    // Referencing an already checked theorem retains no fresh certificate.
    checked
        .append(
            &Declaration::Theorem {
                id: id(36, 2),
                proposition,
                evidence: global(id(35, 0)),
            },
            &mut budget(),
        )
        .unwrap();
}

#[test]
fn incremental_failed_scalar_replay_rolls_back_payload() {
    let mut checked = env();
    let (proposition, evidence) = padded_scalar_evidence(&checked, 100);
    let ScalarProof { certificate, .. } = evidence.node() else {
        panic!("expected scalar proof")
    };
    let mut bad = (**certificate).clone();
    bad.nodes.last_mut().unwrap().var = u32::MAX;
    let theorem = id(37, 0);
    let declaration = Declaration::Theorem {
        id: theorem,
        proposition: proposition.clone(),
        evidence: scalar_evidence(proposition.clone(), Arc::new(bad)),
    };
    let mut fuel = scalar_budget();
    let before = fuel.remaining();
    assert_eq!(
        checked.append(&declaration, &mut fuel),
        Err(CheckError::InDeclaration(
            theorem,
            Box::new(CheckError::InvalidScalarCertificate)
        ))
    );
    assert!(before - fuel.remaining() >= SCALAR_PROOF_CHECK_COST);
    assert_eq!(checked.nodes, 0);
    assert_eq!(checked.certificate_elements, 0);
    assert!(checked.globals.is_empty());
    checked
        .append(
            &Declaration::Theorem {
                id: theorem,
                proposition,
                evidence,
            },
            &mut scalar_budget(),
        )
        .unwrap();
    assert_eq!(checked.certificate_elements, 100);
}

#[test]
fn scalar_reconstruction_resource_error_is_not_invalid_evidence() {
    let checked = env();
    // Distinct products of unconstrained inputs exceed the circuit gate
    // ceiling, before even a malformed certificate could be replayed.
    let mut comparisons = Vec::new();
    for a in 0..8 {
        for b in 8..16 {
            let product = prim(Primitive::IntMul, vec![local(a), local(b)]);
            comparisons.push(prim(Primitive::IntEq, vec![product, e(IntLit(0))]));
        }
    }
    // Keep the typing traversal below its independent depth ceiling.
    while comparisons.len() > 1 {
        comparisons = comparisons
            .chunks_exact(2)
            .map(|pair| prim(Primitive::BoolAnd, pair.to_vec()))
            .collect();
    }
    let mut proposition = asserted_bool(comparisons.pop().unwrap());
    for _ in 0..16 {
        proposition = pi(e(Int), proposition);
    }
    let model = checked
        .scalar_obligation(&proposition, &mut budget())
        .unwrap();
    assert!(matches!(
        crate::scalar_circuit::Circuit::build_for_profile(
            &model,
            crate::scalar_circuit::CircuitProfile::V2
        ),
        Err(crate::scalar_circuit::CircuitError::LimitExceeded {
            resource: "gates",
            ..
        })
    ));
    let evidence = scalar_evidence(
        proposition.clone(),
        Arc::new(scalar_certificate::Certificate {
            nodes: vec![],
            gate_roots: vec![],
        }),
    );
    let mut fuel = scalar_budget();
    let before = fuel.remaining();
    assert_eq!(
        checked
            .check_proof(&proposition, &evidence, &mut fuel)
            .err(),
        Some(CheckError::SizeLimit)
    );
    assert!(before - fuel.remaining() >= SCALAR_PROOF_CHECK_COST);
}
