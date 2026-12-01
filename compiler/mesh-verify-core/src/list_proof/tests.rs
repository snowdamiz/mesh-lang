use super::*;
use Term::*;

fn bx(t: Term) -> Box<Term> {
    Box::new(t)
}
fn list(t: Type) -> Type {
    Type::List(Box::new(t))
}
fn call(definition: u32, args: Vec<Term>) -> Term {
    Call { definition, args }
}
fn cons(h: Term, t: Term) -> Term {
    Cons(bx(h), bx(t))
}
fn concat(a: Term, b: Term) -> Term {
    Concat(bx(a), bx(b))
}
fn cases(s: Term, n: Term, c: Term) -> Term {
    MatchList {
        subject: bx(s),
        nil: bx(n),
        cons: bx(c),
    }
}
fn let_in(v: Term, b: Term) -> Term {
    Let {
        value: bx(v),
        body: bx(b),
    }
}
fn conditional(c: Term, a: Term, b: Term) -> Term {
    If(bx(c), bx(a), bx(b))
}
fn induction(i: u32, nil: Evidence, cons: Evidence) -> Evidence {
    Evidence::InductionList {
        variable: i,
        nil: Box::new(nil),
        cons: Box::new(cons),
    }
}
fn bool_cases(i: u32, f: Evidence, t: Evidence) -> Evidence {
    Evidence::CasesBool {
        variable: i,
        on_false: Box::new(f),
        on_true: Box::new(t),
    }
}
fn goal(params: Vec<Type>, actual: Term, expected: Term) -> Goal {
    Goal {
        params,
        actual,
        expected,
    }
}
fn verify(defs: &[Definition], goal: &Goal, ev: &Evidence) -> Result<()> {
    check(defs, goal, ev, Limits::default())
}
fn reflexive() -> Goal {
    goal(vec![], Unit, Unit)
}

fn flags() -> (Vec<Definition>, Goal, Evidence) {
    let ty = list(Type::Bool);
    let defs = vec![
        Definition {
            params: vec![ty.clone()],
            result: ty.clone(),
            decreasing: Some(0),
            body: cases(
                Var(0),
                Nil(Type::Bool),
                conditional(Var(1), Var(0), call(0, vec![Var(2)])),
            ),
        },
        Definition {
            params: vec![ty.clone()],
            result: ty.clone(),
            decreasing: Some(0),
            body: cases(
                Var(0),
                Nil(Type::Bool),
                conditional(
                    Unary(UnaryOp::Not, bx(Var(1))),
                    call(1, vec![Var(2)]),
                    Var(0),
                ),
            ),
        },
    ];
    let goal = goal(vec![ty], call(0, vec![Var(0)]), call(1, vec![Var(0)]));
    let ev = induction(
        0,
        Evidence::Refl,
        bool_cases(1, Evidence::Assumption(0), Evidence::Refl),
    );
    (defs, goal, ev)
}
#[test]
fn authored_drop_false_prefix() {
    let (mut defs, goal, ev) = flags();
    assert_eq!(verify(&defs, &goal, &ev), Ok(()));
    assert_eq!(
        verify(&defs, &goal, &Evidence::Refl),
        Err(CheckError::GoalMismatch)
    );
    assert_eq!(
        verify(
            &defs,
            &goal,
            &induction(
                0,
                Evidence::Refl,
                bool_cases(1, Evidence::Assumption(1), Evidence::Refl)
            )
        ),
        Err(CheckError::UnboundAssumption(1))
    );
    assert_eq!(
        verify(
            &defs,
            &goal,
            &induction(0, Evidence::Assumption(0), Evidence::Refl)
        ),
        Err(CheckError::UnboundAssumption(0))
    );
    assert_eq!(
        verify(
            &defs,
            &goal,
            &induction(
                0,
                Evidence::Refl,
                bool_cases(1, Evidence::Refl, Evidence::Assumption(0))
            )
        ),
        Err(CheckError::GoalMismatch)
    );
    defs[0].body = cases(
        Var(0),
        Nil(Type::Bool),
        conditional(Var(1), Nil(Type::Bool), call(0, vec![Var(2)])),
    );
    assert_eq!(verify(&defs, &goal, &ev), Err(CheckError::GoalMismatch));
}

#[test]
fn authored_integer_append() {
    let ty = list(Type::Int);
    let mut defs = vec![Definition {
        params: vec![ty.clone(), ty.clone()],
        result: ty.clone(),
        decreasing: Some(0),
        body: cases(
            Var(0),
            Var(1),
            concat(cons(Var(2), Nil(Type::Int)), call(0, vec![Var(3), Var(1)])),
        ),
    }];
    let goal = goal(
        vec![ty.clone(), ty],
        call(0, vec![Var(0), Var(1)]),
        concat(Var(0), Var(1)),
    );
    let ev = induction(
        0,
        Evidence::Refl,
        Evidence::ConsCongruence {
            head: Var(2),
            hypothesis: 0,
        },
    );
    assert_eq!(verify(&defs, &goal, &ev), Ok(()));
    for head in [Int(0), Bool(false), Var(3)] {
        assert_eq!(
            verify(
                &defs,
                &goal,
                &induction(
                    0,
                    Evidence::Refl,
                    Evidence::ConsCongruence {
                        head,
                        hypothesis: 0
                    }
                )
            ),
            Err(CheckError::GoalMismatch)
        );
    }
    defs[0].body = cases(Var(0), Var(1), call(0, vec![Var(3), Var(1)]));
    assert_eq!(verify(&defs, &goal, &ev), Err(CheckError::GoalMismatch));
}

#[test]
fn recursion_requires_proven_tail_not_just_list_type() {
    let ty = list(Type::Int);
    let mut def = Definition {
        params: vec![ty.clone(), ty.clone()],
        result: ty.clone(),
        decreasing: Some(0),
        body: Unit,
    };
    for arg in [
        Var(0),
        Var(1),
        Nil(Type::Int),
        cons(Var(2), Var(3)),
        concat(Var(3), Nil(Type::Int)),
        call(0, vec![Var(3), Var(1)]),
        conditional(Bool(true), Var(3), Var(0)),
    ] {
        def.body = cases(Var(0), Nil(Type::Int), call(0, vec![arg, Var(1)]));
        assert_eq!(
            verify(&[def.clone()], &reflexive(), &Evidence::Refl),
            Err(CheckError::NondecreasingCall(0))
        );
    }
    // A tail of an unrelated parameter is not a tail of the designated one.
    def.body = cases(Var(1), Nil(Type::Int), call(0, vec![Var(3), Var(1)]));
    assert_eq!(
        verify(&[def.clone()], &reflexive(), &Evidence::Refl),
        Err(CheckError::NondecreasingCall(0))
    );
    // Aliases of both the root and its tail preserve provenance.
    def.body = let_in(
        Var(0),
        cases(
            Var(2),
            Nil(Type::Int),
            let_in(Var(4), call(0, vec![Var(5), Var(1)])),
        ),
    );
    assert_eq!(
        verify(&[def.clone()], &reflexive(), &Evidence::Refl),
        Ok(())
    );
    def.decreasing = None;
    assert_eq!(
        verify(&[def.clone()], &reflexive(), &Evidence::Refl),
        Err(CheckError::NondecreasingCall(0))
    );
    def.decreasing = Some(2);
    assert_eq!(
        verify(&[def], &reflexive(), &Evidence::Refl),
        Err(CheckError::InvalidDecreasingArgument)
    );
}

#[test]
fn invalid_dead_arms_and_references_are_rejected() {
    for bad in [
        conditional(Bool(true), Int(0), Bool(false)),
        conditional(Bool(true), Int(0), Var(0)),
        cases(Nil(Type::Int), Int(0), Var(2)),
        call(0, vec![]),
        cons(Bool(false), Nil(Type::Int)),
        concat(Nil(Type::Bool), Nil(Type::Int)),
        Binary(BinaryOp::Eq, bx(Unit), bx(Unit)),
        Unary(UnaryOp::Neg, bx(Bool(true))),
        let_in(Int(1), Var(1)),
    ] {
        assert!(verify(&[], &goal(vec![], bad.clone(), bad), &Evidence::Refl).is_err());
    }
    let def = Definition {
        params: vec![],
        result: Type::Int,
        body: conditional(Bool(true), Int(0), call(1, vec![])),
        decreasing: None,
    };
    let next = Definition {
        params: vec![],
        result: Type::Int,
        body: Int(0),
        decreasing: None,
    };
    assert_eq!(
        verify(&[def, next], &reflexive(), &Evidence::Refl),
        Err(CheckError::UnknownDefinition(1))
    );
    assert_eq!(
        verify(
            &[],
            &goal(vec![], Nil(Type::Int), Nil(Type::Bool)),
            &Evidence::Refl
        ),
        Err(CheckError::TypeMismatch)
    );
}

#[test]
fn capture_safe_specialization_and_beta_reduction() {
    let ty = list(Type::Int);
    // Splitting slot 0 adds head/tail at 1/2; the local match binders
    // originally at 1/2 must shift to 3/4, not capture the branch vars.
    let actual = cases(Var(0), Int(0), let_in(Int(9), Var(1)));
    let expected = cases(Var(0), Int(0), Var(1));
    assert_eq!(
        verify(
            &[],
            &goal(vec![ty.clone()], actual, expected),
            &induction(0, Evidence::Refl, Evidence::Refl)
        ),
        Ok(())
    );
    // Inlining a neutral match containing local binders beneath another
    // neutral match must move its local binders as well as the outer ones.
    let value = cases(Var(0), Int(0), Var(1));
    let actual = let_in(value, cases(Var(0), Var(1), Var(1)));
    let expected = cases(
        Var(0),
        cases(Var(0), Int(0), Var(1)),
        cases(Var(0), Int(0), Var(3)),
    );
    assert_eq!(
        verify(&[], &goal(vec![ty], actual, expected), &Evidence::Refl),
        Ok(())
    );
    let actual = let_in(Int(99), conditional(Var(0), Var(1), Int(4)));
    let expected = conditional(Var(0), Int(99), Int(4));
    assert_eq!(
        verify(
            &[],
            &goal(vec![Type::Bool], actual, expected),
            &bool_cases(0, Evidence::Refl, Evidence::Refl)
        ),
        Ok(())
    );
}

#[test]
fn nested_induction_rejects_dependent_assumptions_and_specialized_slots() {
    let ty = list(Type::Int);
    let g = goal(vec![ty.clone(), ty.clone()], Var(1), Var(1));
    let ev = induction(
        0,
        Evidence::Refl,
        induction(1, Evidence::Refl, Evidence::Refl),
    );
    assert_eq!(
        verify(&[], &g, &ev),
        Err(CheckError::DependentAssumption(1))
    );
    let g = goal(vec![ty], Var(0), Var(0));
    assert_eq!(
        verify(
            &[],
            &g,
            &induction(
                0,
                induction(0, Evidence::Refl, Evidence::Refl),
                Evidence::Refl
            )
        ),
        Err(CheckError::AlreadySpecialized(0))
    );
    assert_eq!(
        verify(
            &[],
            &g,
            &induction(
                0,
                Evidence::Refl,
                induction(2, Evidence::Refl, Evidence::Refl)
            )
        ),
        Err(CheckError::DependentAssumption(2))
    );
    assert_eq!(
        verify(&[], &g, &bool_cases(0, Evidence::Refl, Evidence::Refl)),
        Err(CheckError::TypeMismatch)
    );
    assert_eq!(
        verify(&[], &g, &induction(9, Evidence::Refl, Evidence::Refl)),
        Err(CheckError::UnboundVariable(9))
    );
}

#[test]
fn concrete_conversion_and_limits() {
    let goal = goal(
        vec![],
        Binary(BinaryOp::Add, bx(Int(i64::MAX)), bx(Int(1))),
        Int(i64::MIN),
    );
    assert_eq!(verify(&[], &goal, &Evidence::Refl), Ok(()));
    let (defs, goal, ev) = flags();
    assert_eq!(
        check(
            &defs,
            &goal,
            &ev,
            Limits {
                steps: 0,
                depth: MAX_DEPTH
            }
        ),
        Err(CheckError::StepLimit)
    );
    assert_eq!(
        check(
            &defs,
            &goal,
            &ev,
            Limits {
                steps: 100_000,
                depth: 1
            }
        ),
        Err(CheckError::DepthLimit)
    );
    assert_eq!(
        check(
            &defs,
            &goal,
            &ev,
            Limits {
                steps: 100_000,
                depth: MAX_DEPTH + 1
            }
        ),
        Err(CheckError::InvalidLimits)
    );
    let mut t = Int(0);
    for _ in 0..MAX_DEPTH + 1 {
        t = Unary(UnaryOp::Neg, bx(t));
    }
    assert_eq!(
        verify(&[], &super::tests::goal(vec![], t, Int(0)), &Evidence::Refl),
        Err(CheckError::DepthLimit)
    );
}

#[test]
fn helper_calls_and_recursion_on_second_parameter() {
    let ty = list(Type::Int);
    let helper = Definition {
        params: vec![Type::Int],
        result: Type::Int,
        decreasing: None,
        body: Binary(BinaryOp::Add, bx(Var(0)), bx(Int(1))),
    };
    let rec = Definition {
        params: vec![Type::Int, ty.clone()],
        result: ty.clone(),
        decreasing: Some(1),
        body: cases(
            Var(1),
            Nil(Type::Int),
            cons(call(0, vec![Var(2)]), call(1, vec![Var(0), Var(3)])),
        ),
    };
    let input = cons(Int(2), cons(Int(i64::MAX), Nil(Type::Int)));
    let output = cons(Int(3), cons(Int(i64::MIN), Nil(Type::Int)));
    let g = goal(vec![], call(1, vec![Int(99), input]), output);
    assert_eq!(
        verify(&[helper.clone(), rec.clone()], &g, &Evidence::Refl),
        Ok(())
    );
    let mut bad = rec;
    bad.body = conditional(Bool(true), Nil(Type::Int), call(1, vec![Int(0), Var(1)]));
    assert_eq!(
        verify(&[helper, bad], &reflexive(), &Evidence::Refl),
        Err(CheckError::NondecreasingCall(1))
    );
}

#[test]
fn assumptions_are_specialized_and_congruence_cannot_invent_a_tail() {
    let ty = list(Type::Int);
    // The two branches differ syntactically before Bool specialization;
    // specializing the IH must happen along with the goal.
    let g = goal(
        vec![ty, Type::Bool],
        concat(Var(0), conditional(Var(1), Nil(Type::Int), Nil(Type::Int))),
        Var(0),
    );
    let congr = Evidence::ConsCongruence {
        head: Var(2),
        hypothesis: 0,
    };
    let ev = induction(
        0,
        bool_cases(1, Evidence::Refl, Evidence::Refl),
        bool_cases(1, congr.clone(), congr),
    );
    assert_eq!(verify(&[], &g, &ev), Ok(()));
    let g = goal(
        vec![list(Type::Int)],
        concat(Var(0), Nil(Type::Int)),
        Nil(Type::Int),
    );
    let ev = induction(0, Evidence::Refl, Evidence::Assumption(0));
    assert_eq!(verify(&[], &g, &ev), Err(CheckError::GoalMismatch));
}

#[test]
fn nested_independent_induction_and_context_limits() {
    let g = goal(vec![list(Type::Int), list(Type::Bool)], Var(0), Var(0));
    let ev = induction(
        0,
        Evidence::Refl,
        induction(1, Evidence::Assumption(0), Evidence::Assumption(1)),
    );
    // The outer IH is on the fresh tail, whereas the outer step goal is
    // on a cons. An unrelated induction cannot make them convertible.
    assert_eq!(verify(&[], &g, &ev), Err(CheckError::GoalMismatch));
    let ev = induction(
        0,
        Evidence::Refl,
        induction(1, Evidence::Refl, Evidence::Refl),
    );
    assert_eq!(verify(&[], &g, &ev), Ok(()));
    let g = goal(vec![Type::Bool; MAX_CONTEXT + 1], Unit, Unit);
    assert_eq!(
        verify(&[], &g, &Evidence::Refl),
        Err(CheckError::ContextLimit)
    );
    let g = goal(vec![Type::Bool; MAX_DEPTH + 1], Unit, Unit);
    let mut ev = Evidence::Refl;
    for i in (0..=MAX_DEPTH).rev() {
        ev = bool_cases(i as u32, ev, Evidence::Refl);
    }
    assert_eq!(
        check(
            &[],
            &g,
            &ev,
            Limits {
                steps: 1_000_000,
                depth: MAX_DEPTH
            }
        ),
        Err(CheckError::DepthLimit)
    );
}
