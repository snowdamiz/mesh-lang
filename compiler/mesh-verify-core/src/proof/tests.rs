use super::*;

fn b<T>(value: T) -> Box<T> {
    Box::new(value)
}
fn eq(a: Term, b: Term) -> Proposition {
    Proposition::Equal(a, b)
}
fn forall(sort: Sort, body: Proposition) -> Proposition {
    Proposition::Forall(sort, b(body))
}
fn exists(sort: Sort, body: Proposition) -> Proposition {
    Proposition::Exists(sort, b(body))
}
fn imp(a: Proposition, c: Proposition) -> Proposition {
    Proposition::Implies(b(a), b(c))
}
fn and(a: Proposition, c: Proposition) -> Proposition {
    Proposition::And(b(a), b(c))
}
fn or(a: Proposition, c: Proposition) -> Proposition {
    Proposition::Or(b(a), b(c))
}
fn check(goal: Proposition, proof: Evidence) -> Result<()> {
    CheckedEnvironment::default().check(&goal, &proof, Limits::default())
}
fn id(ordinal: u32) -> DeclarationId {
    DeclarationId {
        module: [1; 32],
        ordinal,
    }
}
fn def(id: DeclarationId, sort: Sort, body: Term) -> Declaration {
    Declaration::Definition { id, sort, body }
}
fn theorem(id: DeclarationId, proposition: Proposition, evidence: Evidence) -> Declaration {
    Declaration::Theorem {
        id,
        proposition,
        evidence,
    }
}

fn unary(op: UnaryOp, value: Term) -> Term {
    Term::Unary(op, b(value))
}

fn binary(op: BinaryOp, lhs: Term, rhs: Term) -> Term {
    Term::Binary(op, b(lhs), b(rhs))
}

fn cases(variable: u32, on_false: Evidence, on_true: Evidence) -> Evidence {
    Evidence::BoolCases {
        variable,
        on_false: b(on_false),
        on_true: b(on_true),
    }
}

#[test]
fn scalar_operators_typecheck_exactly() {
    use BinaryOp::*;
    let literals = [
        Term::Bool(false),
        Term::Int(0),
        Term::Nat(0),
        Term::StringLiteral(StringLiteral::from_bytes(b"0").unwrap()),
    ];
    let sorts = [Sort::Bool, Sort::Int, Sort::Nat, Sort::String];
    for op in [UnaryOp::Neg, UnaryOp::Not] {
        for (sort, literal) in sorts.iter().zip(&literals) {
            let expected = match op {
                UnaryOp::Neg => Sort::Int,
                UnaryOp::Not => Sort::Bool,
            };
            let term = unary(op, literal.clone());
            let result = check(eq(term.clone(), term), Evidence::Refl);
            assert_eq!(result.is_ok(), *sort == expected, "{op:?} {sort:?}");
        }
    }
    for op in [Eq, NotEq, And, Or, Add, Sub, Mul, Lt, Gt, LtEq, GtEq] {
        for (lhs_sort, lhs) in sorts.iter().zip(&literals) {
            for (rhs_sort, rhs) in sorts.iter().zip(&literals) {
                let accepted = match op {
                    Eq | NotEq => {
                        lhs_sort == rhs_sort && matches!(lhs_sort, Sort::Bool | Sort::Int)
                    }
                    And | Or => *lhs_sort == Sort::Bool && *rhs_sort == Sort::Bool,
                    Add | Sub | Mul | Lt | Gt | LtEq | GtEq => {
                        *lhs_sort == Sort::Int && *rhs_sort == Sort::Int
                    }
                };
                let term = binary(op, lhs.clone(), rhs.clone());
                let result = check(eq(term.clone(), term.clone()), Evidence::Refl);
                assert_eq!(result.is_ok(), accepted, "{op:?} {lhs_sort:?} {rhs_sort:?}");
                if accepted {
                    let correct_sort = match op {
                        Add | Sub | Mul => Sort::Int,
                        _ => Sort::Bool,
                    };
                    // A reflexive check alone cannot detect a wrong result sort.
                    let other = if correct_sort == Sort::Int {
                        Term::Bool(false)
                    } else {
                        Term::Int(0)
                    };
                    assert!(matches!(
                        check(eq(term, other), Evidence::Refl),
                        Err(CheckError::SortMismatch { expected, .. }) if expected == correct_sort
                    ));
                }
            }
        }
    }
    // Boolean short circuit must not erase an unbound or ill-typed operand.
    assert_eq!(
        check(
            eq(
                binary(And, Term::Bool(false), Term::Var(0)),
                Term::Bool(false)
            ),
            Evidence::Refl
        ),
        Err(CheckError::UnboundVariable(0))
    );
    assert!(matches!(
        check(
            eq(binary(Or, Term::Bool(true), Term::Int(0)), Term::Bool(true)),
            Evidence::Refl
        ),
        Err(CheckError::SortMismatch { .. })
    ));
}

#[test]
fn scalar_closed_operations_use_wrapping_signed_semantics() {
    use BinaryOp::*;
    use Term::{Bool, Int};
    for (term, result) in [
        (unary(UnaryOp::Neg, Int(i64::MIN)), Int(i64::MIN)),
        (unary(UnaryOp::Neg, Int(7)), Int(-7)),
        (unary(UnaryOp::Not, Bool(true)), Bool(false)),
        (unary(UnaryOp::Not, Bool(false)), Bool(true)),
        (binary(Add, Int(i64::MAX), Int(1)), Int(i64::MIN)),
        (binary(Sub, Int(i64::MIN), Int(1)), Int(i64::MAX)),
        (binary(Mul, Int(i64::MIN), Int(-1)), Int(i64::MIN)),
        (binary(Mul, Int(i64::MAX), Int(2)), Int(-2)),
        (binary(Lt, Int(i64::MIN), Int(i64::MAX)), Bool(true)),
        (binary(Gt, Int(i64::MIN), Int(i64::MAX)), Bool(false)),
        (binary(LtEq, Int(i64::MIN), Int(i64::MIN)), Bool(true)),
        (binary(GtEq, Int(-1), Int(0)), Bool(false)),
        (binary(Eq, Int(-1), Int(-1)), Bool(true)),
        (binary(NotEq, Int(-1), Int(0)), Bool(true)),
        (binary(Eq, Bool(false), Bool(true)), Bool(false)),
        (binary(NotEq, Bool(false), Bool(false)), Bool(false)),
        (binary(And, Bool(true), Bool(false)), Bool(false)),
        (binary(Or, Bool(false), Bool(true)), Bool(true)),
        (
            binary(
                Lt,
                binary(Add, Int(i64::MAX), Int(1)),
                unary(UnaryOp::Neg, Int(1)),
            ),
            Bool(true),
        ),
    ] {
        assert_eq!(check(eq(term, result), Evidence::Refl), Ok(()));
    }
    assert_eq!(
        check(
            eq(binary(Add, Int(i64::MAX), Int(1)), Int(i64::MAX)),
            Evidence::Refl
        ),
        Err(CheckError::GoalMismatch)
    );
    let env = CheckedEnvironment::check_declarations(
        &[def(id(0), Sort::Int, binary(Mul, Int(i64::MAX), Int(2)))],
        Limits::default(),
    )
    .unwrap();
    assert_eq!(
        env.check(
            &eq(Term::Definition(id(0)), Int(-2)),
            &Evidence::Refl,
            Limits::default()
        ),
        Ok(())
    );
}

#[test]
fn scalar_open_terms_remain_structural_until_substituted() {
    let expr = binary(BinaryOp::Add, Term::Var(0), Term::Int(0));
    assert_eq!(
        check(
            forall(Sort::Int, eq(expr.clone(), expr.clone())),
            Evidence::ForallIntro(b(Evidence::Refl))
        ),
        Ok(())
    );
    assert_eq!(
        check(
            forall(Sort::Int, eq(expr, Term::Var(0))),
            Evidence::ForallIntro(b(Evidence::Refl))
        ),
        Err(CheckError::GoalMismatch)
    );
    assert_eq!(
        check(
            exists(
                Sort::Int,
                eq(
                    unary(
                        UnaryOp::Neg,
                        binary(BinaryOp::Add, Term::Var(0), Term::Int(1))
                    ),
                    Term::Int(i64::MIN)
                )
            ),
            Evidence::ExistsIntro {
                witness: Term::Int(i64::MAX),
                evidence: b(Evidence::Refl)
            }
        ),
        Ok(())
    );
}

#[test]
fn bool_cases_checks_both_specializations_and_renormalizes() {
    let goal = forall(
        Sort::Bool,
        or(
            eq(unary(UnaryOp::Not, Term::Var(0)), Term::Bool(true)),
            eq(
                binary(BinaryOp::And, Term::Var(0), Term::Bool(true)),
                Term::Bool(true),
            ),
        ),
    );
    let left = Evidence::OrLeft(b(Evidence::Refl));
    let right = Evidence::OrRight(b(Evidence::Refl));
    let split = |a, c| Evidence::ForallIntro(b(cases(0, a, c)));
    assert_eq!(
        check(goal.clone(), split(left.clone(), right.clone())),
        Ok(())
    );
    assert_eq!(
        check(goal.clone(), split(left.clone(), left)),
        Err(CheckError::GoalMismatch)
    );
    assert_eq!(
        check(goal, split(right.clone(), right)),
        Err(CheckError::GoalMismatch)
    );
    assert_eq!(
        check(
            Proposition::True,
            cases(0, Evidence::Truth, Evidence::Truth)
        ),
        Err(CheckError::UnboundVariable(0))
    );
    for sort in [Sort::Nat, Sort::Int] {
        assert_eq!(
            check(
                forall(sort, Proposition::True),
                split(Evidence::Truth, Evidence::Truth)
            ),
            Err(CheckError::SortMismatch {
                expected: Sort::Bool,
                actual: sort
            })
        );
    }
    assert_eq!(
        check(
            forall(Sort::Bool, Proposition::True),
            split(cases(0, Evidence::Truth, Evidence::Truth), Evidence::Truth)
        ),
        Err(CheckError::UnboundVariable(0))
    );
}

#[test]
fn bool_cases_shifts_outer_and_nested_binders_without_capture() {
    // The split is in the middle of the active term context. Under the
    // surviving Nat quantifier the witness denotes that Nat, not the Int,
    // and not the eliminated Bool; its absolute level is now 2.
    let goal = forall(
        Sort::Int,
        forall(
            Sort::Bool,
            forall(
                Sort::Int,
                forall(
                    Sort::Nat,
                    exists(
                        Sort::Nat,
                        and(
                            eq(Term::Var(4), Term::Var(3)),
                            eq(
                                Term::If(b(Term::Var(1)), b(Term::Var(0)), b(Term::Var(2))),
                                Term::If(b(Term::Var(1)), b(Term::Var(0)), b(Term::Var(2))),
                            ),
                        ),
                    ),
                ),
            ),
        ),
    );
    let branch = |witness| {
        Evidence::ForallIntro(b(Evidence::ExistsIntro {
            witness,
            evidence: b(Evidence::AndIntro(b(Evidence::Refl), b(Evidence::Refl))),
        }))
    };
    let wrap = |a, c| {
        Evidence::ForallIntro(b(Evidence::ForallIntro(b(Evidence::ForallIntro(b(
            cases(1, a, c),
        ))))))
    };
    assert_eq!(
        check(
            goal.clone(),
            wrap(branch(Term::Var(2)), branch(Term::Var(2)))
        ),
        Ok(())
    );
    assert!(check(goal, wrap(branch(Term::Var(2)), branch(Term::Var(1)))).is_err());
}

#[test]
fn bool_cases_specializes_assumptions_but_not_their_unrelated_binders() {
    // Assumption 0 was formed before the split binder was introduced and
    // has its own quantifier at level 0. Assumption 1 contains the split
    // binder and must be specialized, then weakened under a later Nat.
    let early = forall(Sort::Int, eq(Term::Var(0), Term::Int(3)));
    let late = eq(Term::Var(0), Term::Bool(true));
    let goal = imp(
        early,
        forall(
            Sort::Bool,
            imp(
                late,
                forall(
                    Sort::Nat,
                    and(
                        or(
                            eq(Term::Bool(false), Term::Bool(true)),
                            eq(Term::Bool(true), Term::Bool(true)),
                        ),
                        forall(Sort::Int, eq(Term::Var(2), Term::Int(3))),
                    ),
                ),
            ),
        ),
    );
    let branch = |disjunction| {
        Evidence::ForallIntro(b(Evidence::AndIntro(
            b(disjunction),
            b(Evidence::Assumption(0)),
        )))
    };
    let wrap = |a, c| {
        Evidence::ImpliesIntro(b(Evidence::ForallIntro(b(Evidence::ImpliesIntro(b(
            cases(0, a, c),
        ))))))
    };
    let false_branch = branch(Evidence::OrLeft(b(Evidence::Assumption(1))));
    let true_branch = branch(Evidence::OrRight(b(Evidence::Assumption(1))));
    assert_eq!(
        check(goal.clone(), wrap(false_branch.clone(), true_branch)),
        Ok(())
    );
    assert_eq!(
        check(goal, wrap(false_branch.clone(), false_branch)),
        Err(CheckError::GoalMismatch)
    );

    // Splitting after introducing another term binder must also shift
    // nested quantifiers inside a premise formed after the split binder.
    let late = forall(
        Sort::Nat,
        eq(
            Term::If(b(Term::Var(0)), b(Term::Var(1)), b(Term::Nat(7))),
            Term::Var(1),
        ),
    );
    let goal = forall(
        Sort::Bool,
        imp(
            late,
            forall(
                Sort::Int,
                forall(
                    Sort::Nat,
                    eq(
                        Term::If(b(Term::Var(0)), b(Term::Var(2)), b(Term::Nat(7))),
                        Term::Var(2),
                    ),
                ),
            ),
        ),
    );
    let proof = Evidence::ForallIntro(b(Evidence::ImpliesIntro(b(Evidence::ForallIntro(b(
        cases(0, Evidence::Assumption(0), Evidence::Assumption(0)),
    ))))));
    assert_eq!(check(goal, proof), Ok(()));
}

#[test]
fn bool_cases_do_not_leak_specialization_to_a_sibling() {
    let goal = forall(
        Sort::Bool,
        and(
            eq(
                unary(UnaryOp::Not, unary(UnaryOp::Not, Term::Var(0))),
                Term::Var(0),
            ),
            eq(Term::Var(0), Term::Bool(true)),
        ),
    );
    let proof = Evidence::ForallIntro(b(Evidence::AndIntro(
        b(cases(0, Evidence::Refl, Evidence::Refl)),
        b(Evidence::Refl),
    )));
    assert_eq!(check(goal, proof), Err(CheckError::GoalMismatch));
}

#[test]
fn bool_cases_budget_covers_both_branches() {
    let goal = forall(Sort::Bool, Proposition::True);
    let proof = Evidence::ForallIntro(b(cases(0, Evidence::Truth, Evidence::Truth)));
    let env = CheckedEnvironment::default();
    assert_eq!(
        env.check(&goal, &proof, Limits { steps: 8, depth: 2 }),
        Ok(())
    );
    assert_eq!(
        env.check(&goal, &proof, Limits { steps: 7, depth: 2 }),
        Err(CheckError::StepLimit)
    );
    assert_eq!(
        env.check(&goal, &proof, Limits { steps: 8, depth: 1 }),
        Err(CheckError::DepthLimit)
    );
}

#[test]
fn proof_syntax_can_be_serialized_without_exposing_a_recursive_decoder() {
    let declarations = [theorem(
        id(0),
        forall(
            Sort::Bool,
            eq(
                unary(UnaryOp::Not, unary(UnaryOp::Not, Term::Var(0))),
                Term::Var(0),
            ),
        ),
        Evidence::ForallIntro(b(cases(0, Evidence::Refl, Evidence::Refl))),
    )];
    assert!(CheckedEnvironment::check_declarations(&declarations, Limits::default()).is_ok());
    let value = serde_json::to_value(&declarations).unwrap();
    assert_eq!(
        value[0]["Theorem"]["evidence"]["ForallIntro"]["BoolCases"]["variable"],
        0
    );
    assert_eq!(
        value[0]["Theorem"]["evidence"]["ForallIntro"]["BoolCases"]["on_true"],
        "Refl"
    );
    assert_eq!(
        value[0]["Theorem"]["proposition"]["Forall"][1]["Equal"][0]["Unary"][0],
        "Not"
    );
}

#[test]
fn closed_terms_and_conversion() {
    let env = CheckedEnvironment::check_declarations(
        &[
            def(id(0), Sort::Int, Term::Int(i64::MIN)),
            def(
                id(1),
                Sort::Int,
                Term::If(
                    b(Term::Bool(false)),
                    b(Term::Int(i64::MAX)),
                    b(Term::Definition(id(0))),
                ),
            ),
        ],
        Limits::default(),
    )
    .unwrap();
    assert_eq!(
        env.check(
            &eq(Term::Definition(id(1)), Term::Int(i64::MIN)),
            &Evidence::Refl,
            Limits::default()
        ),
        Ok(())
    );
    assert_eq!(
        check(eq(Term::Int(i64::MIN), Term::Int(i64::MAX)), Evidence::Refl),
        Err(CheckError::GoalMismatch)
    );
    assert_eq!(
        check(eq(Term::Nat(u64::MAX), Term::Nat(u64::MAX)), Evidence::Refl),
        Ok(())
    );
    assert_eq!(
        check(eq(Term::Bool(true), Term::Bool(true)), Evidence::Refl),
        Ok(())
    );
    assert_eq!(
        check(eq(Term::Int(0), Term::Nat(0)), Evidence::Refl),
        Err(CheckError::SortMismatch {
            expected: Sort::Int,
            actual: Sort::Nat
        })
    );
    assert_eq!(
        check(
            eq(
                Term::If(b(Term::Bool(true)), b(Term::Int(0)), b(Term::Nat(0))),
                Term::Int(0)
            ),
            Evidence::Refl
        ),
        Err(CheckError::SortMismatch {
            expected: Sort::Int,
            actual: Sort::Nat
        })
    );
    assert_eq!(
        check(
            eq(
                Term::If(b(Term::Int(1)), b(Term::Int(0)), b(Term::Int(0))),
                Term::Int(0)
            ),
            Evidence::Refl
        ),
        Err(CheckError::SortMismatch {
            expected: Sort::Bool,
            actual: Sort::Int
        })
    );
    // Even a discarded branch must be scoped and typed.
    assert_eq!(
        check(
            eq(
                Term::If(b(Term::Bool(true)), b(Term::Int(0)), b(Term::Var(0))),
                Term::Int(0)
            ),
            Evidence::Refl
        ),
        Err(CheckError::UnboundVariable(0))
    );
}

#[test]
fn truth_assumptions_and_implication() {
    assert_eq!(check(Proposition::True, Evidence::Truth), Ok(()));
    assert_eq!(
        check(Proposition::False, Evidence::Truth),
        Err(CheckError::RuleMismatch)
    );
    assert_eq!(
        check(
            imp(Proposition::False, Proposition::False),
            Evidence::ImpliesIntro(b(Evidence::Assumption(0)))
        ),
        Ok(())
    );
    assert_eq!(
        check(
            imp(Proposition::True, Proposition::False),
            Evidence::ImpliesIntro(b(Evidence::Assumption(0)))
        ),
        Err(CheckError::GoalMismatch)
    );
    assert_eq!(
        check(Proposition::True, Evidence::Assumption(0)),
        Err(CheckError::UnboundAssumption(0))
    );
    assert_eq!(
        check(
            Proposition::True,
            Evidence::ImpliesIntro(b(Evidence::Truth))
        ),
        Err(CheckError::RuleMismatch)
    );
    assert_eq!(
        check(
            imp(Proposition::False, Proposition::True),
            Evidence::ImpliesIntro(b(Evidence::FalseElim(b(Evidence::Assumption(0)))))
        ),
        Ok(())
    );
    assert!(check(Proposition::False, Evidence::FalseElim(b(Evidence::Truth))).is_err());
}

#[test]
fn universal_and_assumption_weakening() {
    let reflexive = forall(Sort::Nat, eq(Term::Var(0), Term::Var(0)));
    assert_eq!(
        check(reflexive.clone(), Evidence::ForallIntro(b(Evidence::Refl))),
        Ok(())
    );
    // The original assumption binds level 0. Under the new Bool binder
    // the nested assumption's Nat binder must be shifted to level 1.
    let goal = imp(
        reflexive,
        forall(
            Sort::Bool,
            forall(Sort::Nat, eq(Term::Var(1), Term::Var(1))),
        ),
    );
    let proof = Evidence::ImpliesIntro(b(Evidence::ForallIntro(b(Evidence::Assumption(0)))));
    assert_eq!(check(goal, proof.clone()), Ok(()));
    let bad = imp(
        forall(Sort::Nat, eq(Term::Var(0), Term::Var(0))),
        forall(Sort::Nat, forall(Sort::Nat, eq(Term::Var(0), Term::Var(0)))),
    );
    assert_eq!(check(bad, proof), Err(CheckError::GoalMismatch));
    assert_eq!(
        check(
            forall(Sort::Nat, eq(Term::Var(0), Term::Var(1))),
            Evidence::ForallIntro(b(Evidence::Refl))
        ),
        Err(CheckError::UnboundVariable(1))
    );
    assert_eq!(
        check(Proposition::True, Evidence::ForallIntro(b(Evidence::Truth))),
        Err(CheckError::RuleMismatch)
    );
    // Weakening preserves captured outer variable levels.
    assert_eq!(
        check(
            forall(
                Sort::Int,
                imp(
                    eq(Term::Var(0), Term::Int(3)),
                    forall(Sort::Bool, eq(Term::Var(0), Term::Int(3)))
                )
            ),
            Evidence::ForallIntro(b(Evidence::ImpliesIntro(b(Evidence::ForallIntro(b(
                Evidence::Assumption(0)
            ))))))
        ),
        Ok(())
    );
}

#[test]
fn universal_instantiation_and_nested_substitution() {
    let p = Evidence::Instantiate {
        sort: Sort::Bool,
        body: eq(
            Term::If(b(Term::Var(0)), b(Term::Nat(1)), b(Term::Nat(0))),
            Term::If(b(Term::Var(0)), b(Term::Nat(1)), b(Term::Nat(0))),
        ),
        universal: b(Evidence::ForallIntro(b(Evidence::Refl))),
        witness: Term::Bool(false),
    };
    assert_eq!(check(eq(Term::Nat(0), Term::Nat(0)), p.clone()), Ok(()));
    assert_eq!(
        check(eq(Term::Nat(1), Term::Nat(1)), p),
        Err(CheckError::GoalMismatch)
    );
    let p = Evidence::Instantiate {
        sort: Sort::Int,
        body: forall(Sort::Int, eq(Term::Var(1), Term::Var(1))),
        universal: b(Evidence::ForallIntro(b(Evidence::ForallIntro(b(
            Evidence::Refl,
        ))))),
        witness: Term::Int(5),
    };
    assert_eq!(
        check(forall(Sort::Int, eq(Term::Var(0), Term::Var(0))), p),
        Ok(())
    );
    // A witness referencing a surrounding binder must not be captured.
    let body = exists(Sort::Nat, eq(Term::Var(1), Term::Var(0)));
    let goal = forall(Sort::Nat, body);
    assert_eq!(
        check(
            goal,
            Evidence::ForallIntro(b(Evidence::ExistsIntro {
                witness: Term::Var(0),
                evidence: b(Evidence::Refl)
            }))
        ),
        Ok(())
    );
    let p = Evidence::Instantiate {
        sort: Sort::Nat,
        body: Proposition::True,
        universal: b(Evidence::ForallIntro(b(Evidence::Truth))),
        witness: Term::Int(0),
    };
    assert!(matches!(
        check(Proposition::True, p),
        Err(CheckError::SortMismatch { .. })
    ));
}

#[test]
fn existential_witnesses() {
    let goal = exists(Sort::Int, eq(Term::Var(0), Term::Int(3)));
    let proof = |witness| Evidence::ExistsIntro {
        witness,
        evidence: b(Evidence::Refl),
    };
    assert_eq!(check(goal.clone(), proof(Term::Int(3))), Ok(()));
    assert_eq!(
        check(goal.clone(), proof(Term::Int(4))),
        Err(CheckError::GoalMismatch)
    );
    assert!(matches!(
        check(goal.clone(), proof(Term::Nat(3))),
        Err(CheckError::SortMismatch { .. })
    ));
    assert_eq!(
        check(goal, proof(Term::Var(0))),
        Err(CheckError::UnboundVariable(0))
    );
    assert_eq!(
        check(Proposition::True, proof(Term::Int(3))),
        Err(CheckError::RuleMismatch)
    );
}

#[test]
fn conjunction_rules() {
    let goal = and(Proposition::True, eq(Term::Bool(false), Term::Bool(false)));
    let proof = Evidence::AndIntro(b(Evidence::Truth), b(Evidence::Refl));
    assert_eq!(check(goal.clone(), proof.clone()), Ok(()));
    assert!(check(and(Proposition::True, Proposition::False), proof.clone()).is_err());
    assert_eq!(
        check(
            Proposition::True,
            Evidence::AndLeft {
                right: eq(Term::Bool(false), Term::Bool(false)),
                conjunction: b(proof.clone())
            }
        ),
        Ok(())
    );
    assert_eq!(
        check(
            eq(Term::Bool(false), Term::Bool(false)),
            Evidence::AndRight {
                left: Proposition::True,
                conjunction: b(proof.clone())
            }
        ),
        Ok(())
    );
    assert!(check(
        Proposition::True,
        Evidence::AndLeft {
            right: Proposition::False,
            conjunction: b(proof.clone())
        }
    )
    .is_err());
    assert!(check(
        Proposition::False,
        Evidence::AndRight {
            left: Proposition::True,
            conjunction: b(proof)
        }
    )
    .is_err());
}

#[test]
fn disjunction_rules_and_branch_scope() {
    let left = or(Proposition::True, Proposition::False);
    let right = or(Proposition::False, Proposition::True);
    assert_eq!(
        check(left.clone(), Evidence::OrLeft(b(Evidence::Truth))),
        Ok(())
    );
    assert_eq!(
        check(right.clone(), Evidence::OrRight(b(Evidence::Truth))),
        Ok(())
    );
    assert!(check(left.clone(), Evidence::OrRight(b(Evidence::Truth))).is_err());
    assert!(check(right, Evidence::OrLeft(b(Evidence::Truth))).is_err());
    let elimination = Evidence::OrElim {
        left: Proposition::True,
        right: Proposition::True,
        disjunction: b(Evidence::OrLeft(b(Evidence::Truth))),
        left_case: b(Evidence::Assumption(0)),
        right_case: b(Evidence::Assumption(0)),
    };
    assert_eq!(check(Proposition::True, elimination.clone()), Ok(()));
    assert!(check(Proposition::False, elimination).is_err());
    let invalid = Evidence::OrElim {
        left: Proposition::True,
        right: Proposition::False,
        disjunction: b(Evidence::OrLeft(b(Evidence::Truth))),
        left_case: b(Evidence::Assumption(0)),
        right_case: b(Evidence::Assumption(0)),
    };
    assert_eq!(
        check(Proposition::True, invalid),
        Err(CheckError::GoalMismatch)
    );
    // A proof discharged in the first branch cannot enter the second branch.
    let leaks = Evidence::AndIntro(
        b(Evidence::ImpliesIntro(b(Evidence::Assumption(0)))),
        b(Evidence::Assumption(0)),
    );
    assert_eq!(
        check(
            and(imp(Proposition::True, Proposition::True), Proposition::True),
            leaks
        ),
        Err(CheckError::UnboundAssumption(0))
    );
}

#[test]
fn checked_theorem_application_and_structural_ids() {
    let p = forall(
        Sort::Int,
        imp(eq(Term::Var(0), Term::Var(0)), Proposition::True),
    );
    let theorem_proof = Evidence::ForallIntro(b(Evidence::ImpliesIntro(b(Evidence::Truth))));
    let env = CheckedEnvironment::check_declarations(
        &[
            theorem(id(0), p.clone(), theorem_proof),
            theorem(id(1), p, Evidence::Theorem(id(0))),
        ],
        Limits::default(),
    )
    .unwrap();
    let inst = Evidence::Instantiate {
        sort: Sort::Int,
        body: imp(eq(Term::Var(0), Term::Var(0)), Proposition::True),
        universal: b(Evidence::Theorem(id(1))),
        witness: Term::Int(-7),
    };
    let proof = Evidence::Apply {
        premise: eq(Term::Int(-7), Term::Int(-7)),
        implication: b(inst),
        argument: b(Evidence::Refl),
    };
    assert_eq!(
        env.check(&Proposition::True, &proof, Limits::default()),
        Ok(())
    );
    assert!(env
        .check(&Proposition::False, &proof, Limits::default())
        .is_err());
    let other_module = DeclarationId {
        module: [2; 32],
        ordinal: 0,
    };
    assert_eq!(
        env.check(
            &Proposition::True,
            &Evidence::Theorem(other_module),
            Limits::default()
        ),
        Err(CheckError::UnknownDeclaration(other_module))
    );
    // Closed theorem under an outer variable must shift its internal binder.
    let nested = forall(
        Sort::Bool,
        forall(
            Sort::Int,
            imp(eq(Term::Var(1), Term::Var(1)), Proposition::True),
        ),
    );
    assert_eq!(
        env.check(
            &nested,
            &Evidence::ForallIntro(b(Evidence::Theorem(id(0)))),
            Limits::default()
        ),
        Ok(())
    );
    // Even a well-formed but unproved premise is rejected.
    let invalid = Evidence::Apply {
        premise: Proposition::False,
        implication: b(Evidence::ImpliesIntro(b(Evidence::Truth))),
        argument: b(Evidence::Truth),
    };
    assert!(check(Proposition::True, invalid).is_err());
}

#[test]
fn transport_checks_predicate_and_equality() {
    let p = eq(Term::Var(0), Term::Int(7));
    let goal = forall(
        Sort::Int,
        forall(
            Sort::Int,
            imp(
                eq(Term::Var(0), Term::Var(1)),
                imp(
                    eq(Term::Var(0), Term::Int(7)),
                    eq(Term::Var(1), Term::Int(7)),
                ),
            ),
        ),
    );
    let transport = |equality| {
        Evidence::ForallIntro(b(Evidence::ForallIntro(b(Evidence::ImpliesIntro(b(
            Evidence::ImpliesIntro(b(Evidence::Transport {
                sort: Sort::Int,
                from: Term::Var(0),
                to: Term::Var(1),
                predicate: eq(Term::Var(2), Term::Int(7)),
                equality: b(equality),
                evidence: b(Evidence::Assumption(1)),
            })),
        ))))))
    };
    assert_eq!(
        check(goal.clone(), transport(Evidence::Assumption(0))),
        Ok(())
    );
    assert_eq!(
        check(goal, transport(Evidence::Refl)),
        Err(CheckError::GoalMismatch)
    );
    // An annotation cannot substitute a different predicate for the goal.
    let wrong = Evidence::Transport {
        sort: Sort::Int,
        from: Term::Int(7),
        to: Term::Int(7),
        predicate: p,
        equality: b(Evidence::Refl),
        evidence: b(Evidence::Refl),
    };
    assert_eq!(
        check(Proposition::False, wrong),
        Err(CheckError::GoalMismatch)
    );
}

#[test]
fn declarations_reject_invalid_cycles_and_references() {
    fn rejects(ds: &[Declaration], id: DeclarationId, cause: CheckError) {
        let failure = CheckedEnvironment::check_declarations(ds, Limits::default()).err();
        assert_eq!(
            failure,
            Some(CheckError::InDeclaration {
                id,
                cause: b(cause)
            })
        );
    }
    rejects(
        &[def(id(0), Sort::Int, Term::Definition(id(0)))],
        id(0),
        CheckError::UnknownDeclaration(id(0)),
    );
    rejects(
        &[
            def(id(0), Sort::Int, Term::Definition(id(1))),
            def(id(1), Sort::Int, Term::Definition(id(0))),
        ],
        id(0),
        CheckError::UnknownDeclaration(id(1)),
    );
    rejects(
        &[theorem(id(0), Proposition::False, Evidence::Theorem(id(0)))],
        id(0),
        CheckError::UnknownDeclaration(id(0)),
    );
    rejects(
        &[
            theorem(id(0), Proposition::True, Evidence::Theorem(id(1))),
            theorem(id(1), Proposition::True, Evidence::Truth),
        ],
        id(0),
        CheckError::UnknownDeclaration(id(1)),
    );
    rejects(
        &[theorem(id(0), Proposition::False, Evidence::Truth)],
        id(0),
        CheckError::RuleMismatch,
    );
    rejects(
        &[theorem(id(0), Proposition::True, Evidence::Assumption(0))],
        id(0),
        CheckError::UnboundAssumption(0),
    );
    rejects(
        &[def(id(0), Sort::Nat, Term::Int(0))],
        id(0),
        CheckError::SortMismatch {
            expected: Sort::Nat,
            actual: Sort::Int,
        },
    );
    rejects(
        &[def(id(0), Sort::Nat, Term::Var(0))],
        id(0),
        CheckError::UnboundVariable(0),
    );
    rejects(
        &[
            def(id(0), Sort::Bool, Term::Bool(true)),
            theorem(id(0), Proposition::True, Evidence::Truth),
        ],
        id(0),
        CheckError::DuplicateDeclaration(id(0)),
    );
    rejects(
        &[
            def(id(0), Sort::Bool, Term::Bool(true)),
            theorem(id(1), Proposition::True, Evidence::Theorem(id(0))),
        ],
        id(1),
        CheckError::WrongDeclarationKind(id(0)),
    );
    rejects(
        &[
            theorem(id(0), Proposition::True, Evidence::Truth),
            def(id(1), Sort::Bool, Term::Definition(id(0))),
        ],
        id(1),
        CheckError::WrongDeclarationKind(id(0)),
    );
}

#[test]
fn deterministic_depth_and_step_limits() {
    let env = CheckedEnvironment::default();
    let goal = Proposition::True;
    let proof = Evidence::Truth;
    for _ in 0..2 {
        assert_eq!(
            env.check(&goal, &proof, Limits { steps: 1, depth: 0 }),
            Err(CheckError::StepLimit)
        );
        assert_eq!(
            env.check(&goal, &proof, Limits { steps: 2, depth: 0 }),
            Ok(())
        );
    }
    assert_eq!(
        env.check(
            &goal,
            &proof,
            Limits {
                steps: 2,
                depth: MAX_DEPTH + 1
            }
        ),
        Err(CheckError::InvalidLimits)
    );
    let deep = (0..MAX_DEPTH + 1).fold(Proposition::True, |p, _| forall(Sort::Nat, p));
    assert_eq!(
        env.check(&deep, &proof, Limits::default()),
        Err(CheckError::DepthLimit)
    );
    let deep = (0..MAX_DEPTH + 1).fold(Evidence::Truth, |p, _| Evidence::FalseElim(b(p)));
    assert_eq!(
        env.check(&goal, &deep, Limits::default()),
        Err(CheckError::DepthLimit)
    );
    let deep = (0..MAX_DEPTH).fold(Term::Int(0), |t, _| {
        Term::If(b(Term::Bool(true)), b(t), b(Term::Int(0)))
    });
    assert_eq!(
        check(eq(deep, Term::Int(0)), Evidence::Refl),
        Err(CheckError::DepthLimit)
    );
    let declarations = [
        theorem(id(0), Proposition::True, Evidence::Truth),
        theorem(id(1), Proposition::True, Evidence::Truth),
    ];
    assert_eq!(
        CheckedEnvironment::check_declarations(
            &declarations,
            Limits {
                steps: 5,
                depth: MAX_DEPTH
            }
        )
        .err(),
        Some(CheckError::InDeclaration {
            id: id(1),
            cause: b(CheckError::StepLimit)
        })
    );
}

#[test]
fn substitution_cannot_bypass_depth_budget() {
    // Each input individually fits, while replacing the bound Int with the
    // open conditional witness grows the normalized instance beyond the limit.
    fn nested(n: usize, tail: Term) -> Term {
        (0..n).fold(tail, |a, _| {
            Term::If(b(Term::Var(0)), b(a), b(Term::Int(0)))
        })
    }
    let body = eq(nested(5, Term::Var(1)), Term::Int(0));
    let witness = nested(5, Term::Int(0));
    let proof = Evidence::ForallIntro(b(Evidence::Instantiate {
        sort: Sort::Int,
        body,
        universal: b(Evidence::ForallIntro(b(Evidence::Refl))),
        witness,
    }));
    let goal = forall(Sort::Bool, eq(Term::Int(0), Term::Int(0)));
    let env = CheckedEnvironment::default();
    assert_eq!(
        env.check(
            &goal,
            &proof,
            Limits {
                steps: 10000,
                depth: 8
            }
        ),
        Err(CheckError::DepthLimit)
    );
}

#[test]
fn normalization_and_substitution_are_step_metered() {
    // Short-circuit evaluation is not an excuse to skip work validating the
    // dead arm. All nodes count, including those that disappear on reduction.
    let expensive = (0..16).fold(Term::Int(0), |t, _| {
        Term::If(b(Term::Bool(true)), b(Term::Int(0)), b(t))
    });
    let goal = eq(expensive, Term::Int(0));
    let env = CheckedEnvironment::default();
    assert_eq!(env.check(&goal, &Evidence::Refl, Limits::default()), Ok(()));
    for _ in 0..2 {
        assert_eq!(
            env.check(
                &goal,
                &Evidence::Refl,
                Limits {
                    steps: 24,
                    depth: MAX_DEPTH
                }
            ),
            Err(CheckError::StepLimit)
        );
    }

    // Replacing multiple occurrences of a bound term is charged for every
    // copy, not merely for original input size.
    let repeated = (0..5).fold(eq(Term::Var(1), Term::Var(1)), |p, _| and(p.clone(), p));
    let witness = (0..5).fold(Term::Int(0), |t, _| {
        Term::If(b(Term::Var(0)), b(t), b(Term::Int(1)))
    });
    let proof_tree = (0..5).fold(Evidence::Refl, |p, _| {
        Evidence::AndIntro(b(p.clone()), b(p))
    });
    let goal_body = (0..5).fold(eq(witness.clone(), witness.clone()), |p, _| {
        and(p.clone(), p)
    });
    let goal = forall(Sort::Bool, goal_body);
    let proof = Evidence::ForallIntro(b(Evidence::Instantiate {
        sort: Sort::Int,
        body: repeated,
        universal: b(Evidence::ForallIntro(b(proof_tree))),
        witness,
    }));
    assert_eq!(env.check(&goal, &proof, Limits::default()), Ok(()));
    assert_eq!(
        env.check(
            &goal,
            &proof,
            Limits {
                steps: 1500,
                depth: MAX_DEPTH
            }
        ),
        Err(CheckError::StepLimit)
    );
}

#[test]
fn max_depth_evidence_and_mixed_annotations_on_small_stack() {
    // Well below the former recursive evidence dispatch's ~1.8 MiB of
    // frames alone. Exercise both successful judgments and deterministic
    // exhaustion, without changing the production thread configuration.
    std::thread::Builder::new()
        .stack_size(768 * 1024)
        .spawn(|| {
            let env = CheckedEnvironment::default();
            let goal = (0..MAX_DEPTH).fold(Proposition::True, |p, _| forall(Sort::Nat, p));
            let proof = (0..MAX_DEPTH).fold(Evidence::Truth, |p, _| Evidence::ForallIntro(b(p)));
            let exact = 2 * (MAX_DEPTH as u64 + 1);
            assert_eq!(
                env.check(
                    &goal,
                    &proof,
                    Limits {
                        steps: exact,
                        depth: MAX_DEPTH
                    }
                ),
                Ok(())
            );
            assert_eq!(
                env.check(
                    &goal,
                    &proof,
                    Limits {
                        steps: exact - 1,
                        depth: MAX_DEPTH
                    }
                ),
                Err(CheckError::StepLimit)
            );

            let false_elims = |n, tail| (0..n).fold(tail, |p, _| Evidence::FalseElim(b(p)));
            let goal = imp(Proposition::False, Proposition::True);
            let proof =
                Evidence::ImpliesIntro(b(false_elims(MAX_DEPTH - 1, Evidence::Assumption(0))));
            // Three goal nodes, one copied premise, MAX_DEPTH + 1 evidence
            // visits and two assumption comparison visits.
            let exact = MAX_DEPTH as u64 + 7;
            assert_eq!(
                env.check(
                    &goal,
                    &proof,
                    Limits {
                        steps: exact,
                        depth: MAX_DEPTH
                    }
                ),
                Ok(())
            );
            assert_eq!(
                env.check(
                    &goal,
                    &proof,
                    Limits {
                        steps: exact - 1,
                        depth: MAX_DEPTH
                    }
                ),
                Err(CheckError::StepLimit)
            );

            let proof = false_elims(MAX_DEPTH + 1, Evidence::Truth);
            assert_eq!(
                env.check(
                    &Proposition::True,
                    &proof,
                    Limits {
                        steps: MAX_DEPTH as u64 + 2,
                        depth: MAX_DEPTH
                    }
                ),
                Err(CheckError::DepthLimit)
            );

            // The witness traversal starts at depth zero even at evidence
            // depth MAX_DEPTH - 1. Each traversal fits independently.
            let goal = imp(forall(Sort::Int, Proposition::False), Proposition::True);
            let mixed = |witness_depth, proof_wrappers| {
                let witness = (0..witness_depth).fold(Term::Int(0), |t, _| {
                    Term::If(b(Term::Bool(true)), b(t), b(Term::Int(0)))
                });
                Evidence::ImpliesIntro(b(false_elims(
                    proof_wrappers,
                    Evidence::Instantiate {
                        sort: Sort::Int,
                        body: Proposition::False,
                        universal: b(Evidence::Assumption(0)),
                        witness,
                    },
                )))
            };
            let proof = mixed(MAX_DEPTH, MAX_DEPTH - 2);
            assert_eq!(env.check(&goal, &proof, Limits::default()), Ok(()));
            assert_eq!(
                env.check(
                    &goal,
                    &mixed(MAX_DEPTH + 1, MAX_DEPTH - 2),
                    Limits::default()
                ),
                Err(CheckError::DepthLimit)
            );
            assert_eq!(
                env.check(&goal, &mixed(MAX_DEPTH, MAX_DEPTH - 1), Limits::default()),
                Err(CheckError::DepthLimit)
            );

            // Proposition annotations in AndLeft start at depth one, not
            // the current evidence depth, and are checked before the child.
            let goal = imp(Proposition::False, Proposition::True);
            let annotated = |annotation_depth| {
                let right =
                    (0..annotation_depth).fold(Proposition::True, |p, _| forall(Sort::Nat, p));
                Evidence::ImpliesIntro(b(false_elims(
                    MAX_DEPTH - 2,
                    Evidence::AndLeft {
                        right,
                        conjunction: b(Evidence::Truth),
                    },
                )))
            };
            assert_eq!(
                env.check(&goal, &annotated(MAX_DEPTH - 1), Limits::default()),
                Err(CheckError::RuleMismatch)
            );
            assert_eq!(
                env.check(&goal, &annotated(MAX_DEPTH), Limits::default()),
                Err(CheckError::DepthLimit)
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn continuations_restore_entered_scopes_on_error() {
    let env = CheckedEnvironment::default();
    let mut budget = Budget::new(Limits::default()).unwrap();
    let mut checker = Checker::new(&env, &mut budget);
    checker.variables.push(Sort::Nat);
    checker.assumptions.push((1, Proposition::True));
    let goal = forall(
        Sort::Bool,
        imp(eq(Term::Var(1), Term::Bool(true)), Proposition::True),
    );
    let goal = checker.proposition(&goal, 0).unwrap();
    let proof = Evidence::ForallIntro(b(Evidence::ImpliesIntro(b(cases(
        1,
        Evidence::Assumption(1),
        Evidence::Assumption(99),
    )))));
    // The first branch fails; the second branch is not attempted. The
    // specialized context, introduced premise and binder must all unwind.
    assert_eq!(
        checker.evidence(&goal, &proof, 0),
        Err(CheckError::GoalMismatch)
    );
    assert_eq!(checker.variables, vec![Sort::Nat]);
    assert_eq!(checker.assumptions, vec![(1, Proposition::True)]);
}

fn closed_strings(left: &[u8], right: &[u8]) -> Proposition {
    Proposition::GroundStringEqual(GroundStringEquality::from_byte_literals(left, right).unwrap())
}

fn check_both_ground_string_proofs(decls: &[Declaration], limits: Limits, expected: bool) {
    let primary = CheckedEnvironment::check_declarations(decls, limits);
    let independent = crate::proof_independent::check_declarations(decls, limits);
    assert_eq!(primary.is_ok(), expected, "primary: {:?}", primary.err());
    assert_eq!(
        independent.is_ok(),
        expected,
        "independent: {independent:?}"
    );
}

#[test]
fn ground_string_refl_is_a_typed_in_memory_proof_judgement() {
    for (left, right, equal) in [
        (&[][..], &[][..], true),
        (&[0, 0x61][..], &[0, 0x61][..], true),
        ("é".as_bytes(), &[0xc3, 0xa9][..], true),
        ("é".as_bytes(), "e\u{301}".as_bytes(), false),
        ("😀".as_bytes(), "😃".as_bytes(), false),
        (b"a\0", b"a", false),
        (b"A", b"a", false),
        (b"abc", b"ab", false),
        (b"abc", b"abd", false),
    ] {
        let goal = closed_strings(left, right);
        let decl = theorem(id(0), goal.clone(), Evidence::Refl);
        check_both_ground_string_proofs(&[decl], Limits::default(), equal);
        assert_eq!(
            check(goal.clone(), Evidence::Refl),
            if equal {
                Ok(())
            } else {
                Err(CheckError::GoalMismatch)
            }
        );
        check_both_ground_string_proofs(
            &[theorem(id(0), goal, Evidence::Truth)],
            Limits::default(),
            false,
        );
    }
}

#[test]
fn ground_string_refuses_malformed_and_mixed_carriers() {
    use crate::ground_literal::{GroundStringInputError, MAX_GROUND_STRING_BYTES};
    use crate::proof_independent::IndependentProofError as I;

    for invalid in [
        &[0xff][..],
        &[0xc0, 0x80],
        &[0xed, 0xa0, 0x80],
        &[0xf0, 0x9f, 0x8e],
        &[0xf4, 0x90, 0x80, 0x80],
    ] {
        for (left, right) in [(invalid, &[][..]), (&[][..], invalid), (invalid, invalid)] {
            let goal = closed_strings(left, right);
            assert_eq!(
                check(goal.clone(), Evidence::Refl),
                Err(CheckError::InvalidGroundString)
            );
            assert_eq!(
                crate::proof_independent::check_declarations(
                    &[theorem(id(0), goal.clone(), Evidence::Refl)],
                    Limits::default()
                ),
                Err(I::InDeclaration {
                    id: id(0),
                    cause: Box::new(I::InvalidGroundString)
                })
            );
            // Even a branch not needed by evidence must be well typed.
            check_both_ground_string_proofs(
                &[theorem(
                    id(0),
                    or(Proposition::True, goal),
                    Evidence::OrLeft(b(Evidence::Truth)),
                )],
                Limits::default(),
                false,
            );
        }
    }
    let text = GroundValue::String(StringValue::from_str("1"));
    for wrong in [
        GroundValue::Bool(true),
        GroundValue::Int(1),
        GroundValue::Nat(1),
    ] {
        for (a, b) in [(text, wrong), (wrong, text), (wrong, wrong)] {
            assert_eq!(
                GroundStringEquality::from_values(a, b),
                Err(GroundStringInputError::ExpectedStrings {
                    left: a.sort(),
                    right: b.sort()
                })
            );
        }
    }
    let long = vec![b'a'; MAX_GROUND_STRING_BYTES + 1];
    assert_eq!(
        GroundStringEquality::from_byte_literals(&long, b""),
        Err(GroundStringInputError::TooLarge)
    );
    assert_eq!(
        GroundStringEquality::from_byte_literals(b"", &long),
        Err(GroundStringInputError::TooLarge)
    );
}

#[test]
fn ground_string_composes_in_existing_proof_contexts_without_sort_admission() {
    let s = closed_strings("é".as_bytes(), "é".as_bytes());
    let other = closed_strings(b"b", b"b");
    let quantified = forall(Sort::Bool, s.clone());
    let proof = Evidence::Instantiate {
        sort: Sort::Bool,
        body: s.clone(),
        universal: b(Evidence::Theorem(id(0))),
        witness: Term::Bool(true),
    };
    check_both_ground_string_proofs(
        &[
            theorem(id(0), quantified, Evidence::ForallIntro(b(Evidence::Refl))),
            theorem(id(1), s.clone(), proof),
            theorem(
                id(2),
                imp(s.clone(), s.clone()),
                Evidence::ImpliesIntro(b(Evidence::Assumption(0))),
            ),
            theorem(id(3), s.clone(), Evidence::Theorem(id(1))),
        ],
        Limits::default(),
        true,
    );
    // Do not collapse two different true equalities to one fact.
    check_both_ground_string_proofs(
        &[
            theorem(id(0), s.clone(), Evidence::Refl),
            theorem(id(1), other, Evidence::Theorem(id(0))),
        ],
        Limits::default(),
        false,
    );
    check_both_ground_string_proofs(
        &[
            theorem(id(0), eq(Term::Int(1), Term::Int(1)), Evidence::Refl),
            theorem(id(1), s, Evidence::Theorem(id(0))),
        ],
        Limits::default(),
        false,
    );
}

#[test]
fn ground_string_proof_work_is_bounded_and_cumulative() {
    use crate::ground_literal::MAX_GROUND_STRING_BYTES;
    let a = vec![b'x'; MAX_GROUND_STRING_BYTES];
    let goal = closed_strings(&a, &a);
    let one = [theorem(id(0), goal.clone(), Evidence::Refl)];
    check_both_ground_string_proofs(&one, Limits::default(), true);
    check_both_ground_string_proofs(
        &one,
        Limits {
            steps: 10,
            depth: MAX_DEPTH,
        },
        false,
    );
    check_both_ground_string_proofs(
        &one,
        Limits {
            steps: 40_000,
            depth: MAX_DEPTH,
        },
        false,
    );
    check_both_ground_string_proofs(
        &one,
        Limits {
            steps: 100_000,
            depth: 0,
        },
        false,
    );
    let pair = [one[0].clone(), theorem(id(1), goal, Evidence::Refl)];
    check_both_ground_string_proofs(&pair, Limits::default(), false);
}
