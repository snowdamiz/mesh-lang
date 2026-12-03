//! Held refinement of the selected scan loop. No model of arbitrary closures,
//! ScanInput records, or stored sizes. The indexed window is an explicit
//! constructive premise, not an inference from a law comment.
use super::*;

fn le(a: Expr, b: Expr) -> Expr {
    p(Primitive::IntLe, vec![a, b])
}
fn lt(a: Expr, b: Expr) -> Expr {
    p(Primitive::IntLt, vec![a, b])
}
fn sub(a: Expr, b: Expr) -> Expr {
    p(Primitive::IntSub, vec![a, b])
}
fn ieq(a: Expr, b: Expr) -> Expr {
    p(Primitive::IntEq, vec![a, b])
}
fn equality(ty: Expr, a: Expr, b: Expr) -> Expr {
    e(Node::Eq(ty, a, b))
}
fn reflexive(ty: Expr, a: Expr) -> Expr {
    e(Node::Refl(ty, a))
}
fn shift(x: &Expr) -> Expr {
    dependent::shift(x, 1, 0, &mut budget()).unwrap()
}
fn backwards(ty: Expr, a: Expr, b: Expr, motive: Expr, proof: Expr, at_b: Expr) -> Expr {
    let reverse = e(Node::Transport(
        ty.clone(),
        a.clone(),
        b.clone(),
        e(Node::Lam(
            ty.clone(),
            equality(shift(&ty), e(Node::Local(0)), shift(&a)),
        )),
        proof,
        reflexive(ty.clone(), a.clone()),
    ));
    e(Node::Transport(ty, b, a, motive, reverse, at_b))
}
fn choose(ty: Expr, guard: Expr, no: Expr, yes: Expr) -> Expr {
    bool_case(1, e(Node::Lam(bool_ty(), ty)), guard, no, yes)
}
fn bound(len: Expr, at: Expr, limit: Expr) -> Expr {
    eq(
        and(
            and(le(i(0), at.clone()), le(at, limit.clone())),
            le(limit, len),
        ),
        b(true),
    )
}
fn progress(at: Expr, limit: Expr) -> Expr {
    let next = inc(at.clone());
    let remaining = sub(limit.clone(), at.clone());
    eq(
        and(
            and(le(i(0), next.clone()), lt(at, next.clone())),
            and(
                le(next.clone(), limit.clone()),
                and(
                    lt(i(0), remaining.clone()),
                    ieq(sub(limit, next), dec(remaining)),
                ),
            ),
        ),
        b(true),
    )
}
fn guard(at: Expr, limit: Expr) -> Expr {
    le(limit, at)
}
fn in_range(c: Expr, lo: i64, hi: i64) -> Expr {
    and(le(i(lo), c.clone()), le(c, i(hi)))
}

/// Separate scalar certificate: no third scalar request is added to the
/// already-qualified universal lookup environment.
pub fn signed_step(id: GlobalId) -> Result<Declaration, String> {
    let proposition = Scope(0).pi(int_ty(), |s, at| {
        s.pi(int_ty(), |s, limit| {
            s.pi(
                eq(
                    and(le(i(0), s.v(at)), not(guard(s.v(at), s.v(limit)))),
                    b(true),
                ),
                |s, _| progress(s.v(at), s.v(limit)),
            )
        })
    });
    let env = dependent::check_environment(&[], &mut budget()).map_err(|e| format!("{e:?}"))?;
    let model = env
        .scalar_obligation(&proposition, &mut budget())
        .map_err(|e| format!("{e:?}"))?;
    let Decision::Equivalent(certificate) = decide(&model).map_err(|e| format!("{e:?}"))? else {
        return Err("invalid signed scan step".into());
    };
    Ok(theorem(
        id,
        proposition.clone(),
        e(Node::ScalarProof {
            proposition,
            certificate: Arc::new(certificate),
        }),
    ))
}

// Lexical-level telescope for existing Pi/Lam/constructor syntax only.
struct Tel {
    scope: Scope,
    types: Vec<Expr>,
}
impl Tel {
    fn new(scope: Scope) -> Self {
        Self {
            scope,
            types: vec![],
        }
    }
    fn bind(&mut self, ty: Expr) -> Var {
        let v = Var(self.scope.0);
        self.scope.0 += 1;
        self.types.push(ty);
        v
    }
    fn v(&self, v: Var) -> Expr {
        self.scope.v(v)
    }
    fn finish(self, body: Expr, lambda: bool) -> Expr {
        self.types.into_iter().rev().fold(body, |body, ty| {
            e(if lambda {
                Node::Lam(ty, body)
            } else {
                Node::Pi(ty, body)
            })
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Predicate {
    Digit,
    HexDigit,
}

#[derive(Clone, Copy)]
pub struct HeldScan {
    pub list: HeldListUniversal,
    pub owner: [u8; 32],
}

#[derive(Clone, Copy)]
struct WindowVars {
    xs: Var,
    at: Var,
    limit: Var,
    fuel: Var,
    witness: Var,
}
#[derive(Clone, Copy)]
struct StepVars {
    xs: Var,
    at: Var,
    limit: Var,
    head: Var,
    tail: Var,
    _bounds: Var,
    live: Var,
    index_live: Var,
    _progress: Var,
    count: Var,
    lookup: Var,
    _previous: Var,
}
#[derive(Clone, Copy)]
struct BaseVars {
    xs: Var,
    limit: Var,
    _bounds: Var,
    stop: Var,
    count: Var,
}

impl HeldScan {
    fn id(self, n: u32) -> GlobalId {
        GlobalId {
            owner: self.owner,
            ordinal: n,
        }
    }
    fn li(self) -> Expr {
        self.list.list_ty()
    }
    fn outcome(self) -> Expr {
        self.list.outcome_ty()
    }
    fn mode(self) -> Expr {
        g(self.id(0), [])
    }
    fn tag(self, which: Predicate) -> Expr {
        g(
            self.id(match which {
                Predicate::Digit => 1,
                Predicate::HexDigit => 2,
            }),
            [],
        )
    }
    fn digit(self, c: Expr) -> Expr {
        g(self.id(3), [c])
    }
    fn accepts(self, mode: Expr, c: Expr) -> Expr {
        g(self.id(5), [mode, c])
    }
    fn window(self, xs: Expr, at: Expr, limit: Expr, fuel: Expr) -> Expr {
        g(self.id(6), [xs, at, limit, fuel])
    }
    fn spec(self, mode: Expr, fuel: Expr, at: Expr, limit: Expr, outcome: Expr) -> Expr {
        g(self.id(9), [mode, fuel, at, limit, outcome])
    }
    fn scan(self, fuel: Expr, mode: Expr, xs: Expr, at: Expr, limit: Expr) -> Expr {
        g(self.id(13), [fuel, mode, xs, at, limit])
    }
    pub fn prefix_theorem(self) -> GlobalId {
        self.id(14)
    }
    pub fn defined_theorem(self) -> GlobalId {
        self.id(16)
    }
    pub fn fuel_theorem(self) -> GlobalId {
        self.id(17)
    }
    pub fn selected_lookup_theorem(self) -> GlobalId {
        self.id(18)
    }
    fn count(self, fuel: Expr, at: Expr, limit: Expr) -> Expr {
        eq(ieq(self.list.length(fuel), sub(limit, at)), b(true))
    }
    fn index_live(self, xs: Expr, at: Expr) -> Expr {
        eq(bad_guard(self.list.length(xs), at), b(false))
    }

    fn predicates(self) -> Vec<Declaration> {
        let family = Declaration::Inductive(InductiveFamily {
            id: self.id(0),
            parameters: vec![],
            indices: vec![],
            sort: 1,
            constructors: [Predicate::Digit, Predicate::HexDigit]
                .into_iter()
                .enumerate()
                .map(|(n, _)| Constructor {
                    id: self.id(1 + n as u32),
                    fields: vec![],
                    result: self.mode(),
                })
                .collect(),
        });
        let fun = |id, body| Declaration::Definition {
            id,
            ty: e(Node::Pi(int_ty(), bool_ty())),
            body,
        };
        let digit = fun(
            self.id(3),
            Scope(0).lam(int_ty(), |s, c| in_range(s.v(c), 48, 57)),
        );
        let hex = fun(
            self.id(4),
            Scope(0).lam(int_ty(), |s, c| {
                or(
                    or(self.digit(s.v(c)), in_range(s.v(c), 65, 70)),
                    in_range(s.v(c), 97, 102),
                )
            }),
        );
        let accepts = Declaration::Definition {
            id: self.id(5),
            ty: e(Node::Pi(self.mode(), e(Node::Pi(int_ty(), bool_ty())))),
            body: Scope(0).lam(self.mode(), |s, m| {
                e(Node::Eliminate {
                    family: self.id(0),
                    kind: Elimination::Case,
                    motive_sort: 1,
                    motive: e(Node::Lam(self.mode(), e(Node::Pi(int_ty(), bool_ty())))),
                    subject: s.v(m),
                    branches: vec![g(self.id(3), []), g(self.id(4), [])],
                })
            }),
        };
        vec![family, digit, hex, accepts]
    }
    fn base_args(self, t: &mut Tel) -> BaseVars {
        let xs = t.bind(self.li());
        let limit = t.bind(int_ty());
        let bounds = t.bind(bound(self.list.length(t.v(xs)), t.v(limit), t.v(limit)));
        let stop = t.bind(eq(guard(t.v(limit), t.v(limit)), b(true)));
        let count = t.bind(self.count(self.list.nil_value(), t.v(limit), t.v(limit)));
        BaseVars {
            xs,
            limit,
            _bounds: bounds,
            stop,
            count,
        }
    }
    fn step_args(self, t: &mut Tel) -> StepVars {
        let xs = t.bind(self.li());
        let at = t.bind(int_ty());
        let limit = t.bind(int_ty());
        let head = t.bind(int_ty());
        let tail = t.bind(self.li());
        let bounds = t.bind(bound(self.list.length(t.v(xs)), t.v(at), t.v(limit)));
        let live = t.bind(eq(guard(t.v(at), t.v(limit)), b(false)));
        let index_live = t.bind(self.index_live(t.v(xs), t.v(at)));
        let progress = t.bind(progress(t.v(at), t.v(limit)));
        let count = t.bind(self.count(
            self.list.cons_value(t.v(head), t.v(tail)),
            t.v(at),
            t.v(limit),
        ));
        let lookup = t.bind(equality(
            self.outcome(),
            self.list.lookup(t.v(xs), t.v(at)),
            self.list.present(t.v(head)),
        ));
        let previous = t.bind(self.window(t.v(xs), inc(t.v(at)), t.v(limit), t.v(tail)));
        StepVars {
            xs,
            at,
            limit,
            head,
            tail,
            _bounds: bounds,
            live,
            index_live,
            _progress: progress,
            count,
            lookup,
            _previous: previous,
        }
    }
    fn window_family(self) -> Declaration {
        let mut t = Tel::new(Scope(0));
        let a = self.base_args(&mut t);
        let nil = Constructor {
            id: self.id(7),
            result: self.window(t.v(a.xs), t.v(a.limit), t.v(a.limit), self.list.nil_value()),
            fields: t.types,
        };
        let mut t = Tel::new(Scope(0));
        let a = self.step_args(&mut t);
        let cons = Constructor {
            id: self.id(8),
            result: self.window(
                t.v(a.xs),
                t.v(a.at),
                t.v(a.limit),
                self.list.cons_value(t.v(a.head), t.v(a.tail)),
            ),
            fields: t.types,
        };
        Declaration::Inductive(InductiveFamily {
            id: self.id(6),
            parameters: vec![],
            indices: vec![self.li(), int_ty(), int_ty(), self.li()],
            sort: 0,
            constructors: vec![nil, cons],
        })
    }
    // The result specification is independently constructed: each step
    // consumes exactly one accepted member; a reject stops at that member;
    // the empty window ends exactly at limit. No missing outcome constructor.
    fn spec_family(self) -> Declaration {
        let mut t = Tel::new(Scope(0));
        let m = t.bind(self.mode());
        let lim = t.bind(int_ty());
        let nil = Constructor {
            id: self.id(10),
            result: self.spec(
                t.v(m),
                self.list.nil_value(),
                t.v(lim),
                t.v(lim),
                self.list.present(t.v(lim)),
            ),
            fields: t.types,
        };
        let mut ctors = vec![nil];
        for accepted in [false, true] {
            let mut t = Tel::new(Scope(0));
            let m = t.bind(self.mode());
            let at = t.bind(int_ty());
            let lim = t.bind(int_ty());
            let h = t.bind(int_ty());
            let tail = t.bind(self.li());
            t.bind(eq(guard(t.v(at), t.v(lim)), b(false)));
            t.bind(eq(self.accepts(t.v(m), t.v(h)), b(accepted)));
            let result = if accepted {
                let out = t.bind(self.outcome());
                t.bind(self.spec(t.v(m), t.v(tail), inc(t.v(at)), t.v(lim), t.v(out)));
                t.v(out)
            } else {
                self.list.present(t.v(at))
            };
            ctors.push(Constructor {
                id: self.id(if accepted { 12 } else { 11 }),
                result: self.spec(
                    t.v(m),
                    self.list.cons_value(t.v(h), t.v(tail)),
                    t.v(at),
                    t.v(lim),
                    result,
                ),
                fields: t.types,
            });
        }
        Declaration::Inductive(InductiveFamily {
            id: self.id(9),
            parameters: vec![],
            indices: vec![self.mode(), self.li(), int_ty(), int_ty(), self.outcome()],
            sort: 0,
            constructors: ctors,
        })
    }
    fn select_pred(self, ok: Expr, at: Expr, next: Expr) -> Expr {
        choose(self.outcome(), ok, self.list.present(at), next)
    }
    // The actual partial lookup is selected only after the limit guard.
    fn select_lookup(self, s: Scope, mode: Expr, at: Expr, lookup: Expr, next: Expr) -> Expr {
        e(Node::Eliminate {
            family: self.list.domain.outcome,
            kind: Elimination::Case,
            motive_sort: 1,
            motive: e(Node::Lam(self.outcome(), self.outcome())),
            subject: lookup,
            branches: vec![
                self.list.missing(),
                s.lam(int_ty(), |s, h| {
                    self.select_pred(self.accepts(shift(&mode), s.v(h)), shift(&at), shift(&next))
                }),
            ],
        })
    }
    fn select_limit(self, guard: Expr, at: Expr, step: Expr) -> Expr {
        choose(self.outcome(), guard, step, self.list.present(at))
    }
    fn scan_args(self, t: &mut Tel) -> (Var, Var, Var, Var) {
        (
            t.bind(self.mode()),
            t.bind(self.li()),
            t.bind(int_ty()),
            t.bind(int_ty()),
        )
    }
    fn scan_def(self) -> Declaration {
        let mut t = Tel::new(Scope(0));
        self.scan_args(&mut t);
        let step_ty = t.finish(self.outcome(), false);
        let mut t = Tel::new(Scope(1));
        let (_, _, at, lim) = self.scan_args(&mut t);
        let nil_body = self.select_limit(guard(t.v(at), t.v(lim)), t.v(at), self.list.missing());
        let nil = t.finish(nil_body, true);
        let mut t = Tel::new(Scope(1));
        t.bind(int_ty());
        t.bind(self.li());
        let ih = t.bind(step_ty.clone());
        let (m, xs, at, lim) = self.scan_args(&mut t);
        let next = app(t.v(ih), [t.v(m), t.v(xs), inc(t.v(at)), t.v(lim)]);
        let step = self.select_lookup(
            t.scope,
            t.v(m),
            t.v(at),
            self.list.lookup(t.v(xs), t.v(at)),
            next,
        );
        let body = self.select_limit(guard(t.v(at), t.v(lim)), t.v(at), step);
        let cons = t.finish(body, true);
        Declaration::Definition {
            id: self.id(13),
            ty: e(Node::Pi(self.li(), step_ty.clone())),
            body: e(Node::Lam(
                self.li(),
                e(Node::Eliminate {
                    family: self.list.domain.list,
                    kind: Elimination::Induction,
                    motive_sort: 1,
                    motive: e(Node::Lam(self.li(), step_ty)),
                    subject: e(Node::Local(0)),
                    branches: vec![nil, cons],
                }),
            )),
        }
    }
    fn window_args(self, t: &mut Tel) -> WindowVars {
        let xs = t.bind(self.li());
        let at = t.bind(int_ty());
        let limit = t.bind(int_ty());
        let fuel = t.bind(self.li());
        let witness = t.bind(self.window(t.v(xs), t.v(at), t.v(limit), t.v(fuel)));
        WindowVars {
            xs,
            at,
            limit,
            fuel,
            witness,
        }
    }
    fn prefix_prop(self, s: Scope, m: Var, a: WindowVars) -> Expr {
        self.spec(
            s.v(m),
            s.v(a.fuel),
            s.v(a.at),
            s.v(a.limit),
            self.scan(s.v(a.fuel), s.v(m), s.v(a.xs), s.v(a.at), s.v(a.limit)),
        )
    }
    fn prefix_nil(self, s: Scope, m: Var) -> Expr {
        let mut t = Tel::new(s);
        let a = self.base_args(&mut t);
        let spec_at = |s: Scope, out| {
            self.spec(
                s.v(m),
                self.list.nil_value(),
                s.v(a.limit),
                s.v(a.limit),
                out,
            )
        };
        let proof = backwards(
            bool_ty(),
            guard(t.v(a.limit), t.v(a.limit)),
            b(true),
            t.scope.lam(bool_ty(), |s, g| {
                spec_at(
                    s,
                    self.select_limit(s.v(g), s.v(a.limit), self.list.missing()),
                )
            }),
            t.v(a.stop),
            g(self.id(10), [t.v(m), t.v(a.limit)]),
        );
        t.finish(proof, true)
    }
    fn prefix_cons(self, s: Scope, m: Var) -> Expr {
        let mut t = Tel::new(s);
        let a = self.step_args(&mut t);
        let next =
            |s: Scope| self.scan(s.v(a.tail), s.v(m), s.v(a.xs), inc(s.v(a.at)), s.v(a.limit));
        let ih = t.bind(self.spec(
            t.v(m),
            t.v(a.tail),
            inc(t.v(a.at)),
            t.v(a.limit),
            next(t.scope),
        ));
        let s = t.scope;
        let at_spec = |s: Scope, out| {
            self.spec(
                s.v(m),
                self.list.cons_value(s.v(a.head), s.v(a.tail)),
                s.v(a.at),
                s.v(a.limit),
                out,
            )
        };
        let pred = |s: Scope| self.accepts(s.v(m), s.v(a.head));
        let prem = |s: Scope, v: Expr| eq(pred(s), v);
        let predicate_proof = bool_case(
            0,
            s.lam(bool_ty(), |s, p| {
                s.pi(prem(s, s.v(p)), |s, _| {
                    at_spec(s, self.select_pred(s.v(p), s.v(a.at), next(s)))
                })
            }),
            pred(s),
            s.lam(prem(s, b(false)), |s, w| {
                g(
                    self.id(11),
                    [
                        s.v(m),
                        s.v(a.at),
                        s.v(a.limit),
                        s.v(a.head),
                        s.v(a.tail),
                        s.v(a.live),
                        s.v(w),
                    ],
                )
            }),
            s.lam(prem(s, b(true)), |s, w| {
                g(
                    self.id(12),
                    [
                        s.v(m),
                        s.v(a.at),
                        s.v(a.limit),
                        s.v(a.head),
                        s.v(a.tail),
                        s.v(a.live),
                        s.v(w),
                        next(s),
                        s.v(ih),
                    ],
                )
            }),
        );
        let at_head = app(predicate_proof, [reflexive(bool_ty(), pred(s))]);
        let lookup = |s: Scope| self.list.lookup(s.v(a.xs), s.v(a.at));
        let at_lookup = backwards(
            self.outcome(),
            lookup(s),
            self.list.present(s.v(a.head)),
            s.lam(self.outcome(), |s, r| {
                at_spec(s, self.select_lookup(s, s.v(m), s.v(a.at), s.v(r), next(s)))
            }),
            s.v(a.lookup),
            at_head,
        );
        let final_proof = backwards(
            bool_ty(),
            guard(s.v(a.at), s.v(a.limit)),
            b(false),
            s.lam(bool_ty(), |s, g| {
                at_spec(
                    s,
                    self.select_limit(
                        s.v(g),
                        s.v(a.at),
                        self.select_lookup(s, s.v(m), s.v(a.at), lookup(s), next(s)),
                    ),
                )
            }),
            s.v(a.live),
            at_lookup,
        );
        t.finish(final_proof, true)
    }
    fn prefix(self) -> Declaration {
        let term = |lambda: bool| {
            let mut t = Tel::new(Scope(0));
            let mode = t.bind(self.mode());
            let a = self.window_args(&mut t);
            let body = if !lambda {
                self.prefix_prop(t.scope, mode, a)
            } else {
                let mut m = Tel::new(t.scope);
                let a2 = self.window_args(&mut m);
                let property = self.prefix_prop(m.scope, mode, a2);
                e(Node::Eliminate {
                    family: self.id(6),
                    kind: Elimination::Induction,
                    motive_sort: 0,
                    motive: m.finish(property, true),
                    subject: t.v(a.witness),
                    branches: vec![
                        self.prefix_nil(t.scope, mode),
                        self.prefix_cons(t.scope, mode),
                    ],
                })
            };
            t.finish(body, lambda)
        };
        theorem(self.prefix_theorem(), term(false), term(true))
    }

    fn spec_defined(self) -> Declaration {
        let term = |lambda: bool| {
            let mut t = Tel::new(Scope(0));
            let m = t.bind(self.mode());
            let fuel = t.bind(self.li());
            let at = t.bind(int_ty());
            let lim = t.bind(int_ty());
            let out = t.bind(self.outcome());
            let w = t.bind(self.spec(t.v(m), t.v(fuel), t.v(at), t.v(lim), t.v(out)));
            let property = |out| eq(self.list.defined(out), b(true));
            let body = if !lambda {
                property(t.v(out))
            } else {
                let mut motive = Tel::new(t.scope);
                let m = motive.bind(self.mode());
                let f = motive.bind(self.li());
                let a = motive.bind(int_ty());
                let l = motive.bind(int_ty());
                let r = motive.bind(self.outcome());
                motive.bind(self.spec(
                    motive.v(m),
                    motive.v(f),
                    motive.v(a),
                    motive.v(l),
                    motive.v(r),
                ));
                let prop = property(motive.v(r));
                let mut nil = Tel::new(t.scope);
                nil.bind(self.mode());
                nil.bind(int_ty());
                let step = |accepted| {
                    let mut c = Tel::new(t.scope);
                    let m = c.bind(self.mode());
                    let a = c.bind(int_ty());
                    let l = c.bind(int_ty());
                    let h = c.bind(int_ty());
                    let f = c.bind(self.li());
                    c.bind(eq(guard(c.v(a), c.v(l)), b(false)));
                    c.bind(eq(self.accepts(c.v(m), c.v(h)), b(accepted)));
                    let body = if accepted {
                        let r = c.bind(self.outcome());
                        c.bind(self.spec(c.v(m), c.v(f), inc(c.v(a)), c.v(l), c.v(r)));
                        let ih = c.bind(property(c.v(r)));
                        c.v(ih)
                    } else {
                        refl(true)
                    };
                    c.finish(body, true)
                };
                e(Node::Eliminate {
                    family: self.id(9),
                    kind: Elimination::Induction,
                    motive_sort: 0,
                    motive: motive.finish(prop, true),
                    subject: t.v(w),
                    branches: vec![nil.finish(refl(true), true), step(false), step(true)],
                })
            };
            t.finish(body, lambda)
        };
        theorem(self.id(15), term(false), term(true))
    }
    fn defined(self) -> Declaration {
        let term = |lambda: bool| {
            let mut t = Tel::new(Scope(0));
            let m = t.bind(self.mode());
            let a = self.window_args(&mut t);
            let operation = self.scan(t.v(a.fuel), t.v(m), t.v(a.xs), t.v(a.at), t.v(a.limit));
            let body = if lambda {
                g(
                    self.id(15),
                    [
                        t.v(m),
                        t.v(a.fuel),
                        t.v(a.at),
                        t.v(a.limit),
                        operation,
                        g(
                            self.prefix_theorem(),
                            [
                                t.v(m),
                                t.v(a.xs),
                                t.v(a.at),
                                t.v(a.limit),
                                t.v(a.fuel),
                                t.v(a.witness),
                            ],
                        ),
                    ],
                )
            } else {
                eq(self.list.defined(operation), b(true))
            };
            t.finish(body, lambda)
        };
        theorem(self.defined_theorem(), term(false), term(true))
    }
    fn fuel_relation(self) -> Declaration {
        let term = |lambda: bool| {
            let mut t = Tel::new(Scope(0));
            let a = self.window_args(&mut t);
            let property =
                |t: &Tel, a: WindowVars| self.count(t.v(a.fuel), t.v(a.at), t.v(a.limit));
            let body = if !lambda {
                property(&t, a)
            } else {
                let mut m = Tel::new(t.scope);
                let wa = self.window_args(&mut m);
                let prop = property(&m, wa);
                let mut nil = Tel::new(t.scope);
                let a1 = self.base_args(&mut nil);
                let count = nil.v(a1.count);
                let mut cons = Tel::new(t.scope);
                let a2 = self.step_args(&mut cons);
                let count2 = cons.v(a2.count);
                e(Node::Eliminate {
                    family: self.id(6),
                    kind: Elimination::Case,
                    motive_sort: 0,
                    motive: m.finish(prop, true),
                    subject: t.v(a.witness),
                    branches: vec![nil.finish(count, true), cons.finish(count2, true)],
                })
            };
            t.finish(body, lambda)
        };
        theorem(self.fuel_theorem(), term(false), term(true))
    }
    fn selected_prop(self, xs: Expr, at: Expr, limit: Expr) -> Expr {
        eq(
            choose(
                bool_ty(),
                guard(at.clone(), limit),
                self.list.defined(self.list.lookup(xs, at)),
                b(true),
            ),
            b(true),
        )
    }
    // This proof actually consumes the qualified Representable witness and
    // existing universal lookup theorem, not native pointer equivalence.
    fn selected_lookup(self) -> Declaration {
        let term = |lambda: bool| {
            let mut t = Tel::new(Scope(0));
            let a = self.window_args(&mut t);
            let prop = |t: &Tel, a: WindowVars| {
                t.scope.pi(self.list.rep(t.v(a.xs)), |s, _| {
                    self.selected_prop(s.v(a.xs), s.v(a.at), s.v(a.limit))
                })
            };
            let body = if !lambda {
                prop(&t, a)
            } else {
                let mut m = Tel::new(t.scope);
                let wa = self.window_args(&mut m);
                let property = prop(&m, wa);
                let mut nil = Tel::new(t.scope);
                let a1 = self.base_args(&mut nil);
                nil.bind(self.list.rep(nil.v(a1.xs)));
                let s = nil.scope;
                let at_nil = backwards(
                    bool_ty(),
                    guard(s.v(a1.limit), s.v(a1.limit)),
                    b(true),
                    s.lam(bool_ty(), |s, g| {
                        eq(
                            choose(
                                bool_ty(),
                                s.v(g),
                                self.list
                                    .defined(self.list.lookup(s.v(a1.xs), s.v(a1.limit))),
                                b(true),
                            ),
                            b(true),
                        )
                    }),
                    s.v(a1.stop),
                    refl(true),
                );
                let mut cons = Tel::new(t.scope);
                let a2 = self.step_args(&mut cons);
                let rep = cons.bind(self.list.rep(cons.v(a2.xs)));
                let s = cons.scope;
                let selected = g(
                    self.list.guard_premise_theorem(),
                    [s.v(a2.xs), s.v(rep), s.v(a2.at), s.v(a2.index_live)],
                );
                let at_cons = backwards(
                    bool_ty(),
                    guard(s.v(a2.at), s.v(a2.limit)),
                    b(false),
                    s.lam(bool_ty(), |s, g| {
                        eq(
                            choose(
                                bool_ty(),
                                s.v(g),
                                self.list.defined(self.list.lookup(s.v(a2.xs), s.v(a2.at))),
                                b(true),
                            ),
                            b(true),
                        )
                    }),
                    s.v(a2.live),
                    selected,
                );
                e(Node::Eliminate {
                    family: self.id(6),
                    kind: Elimination::Case,
                    motive_sort: 0,
                    motive: m.finish(property, true),
                    subject: t.v(a.witness),
                    branches: vec![nil.finish(at_nil, true), cons.finish(at_cons, true)],
                })
            };
            t.finish(body, lambda)
        };
        theorem(self.selected_lookup_theorem(), term(false), term(true))
    }
    pub fn declarations(self) -> Vec<Declaration> {
        let mut ds = self.predicates();
        ds.extend([
            self.window_family(),
            self.spec_family(),
            self.scan_def(),
            self.prefix(),
            self.spec_defined(),
            self.defined(),
            self.fuel_relation(),
            self.selected_lookup(),
        ]);
        ds
    }
    fn list_value(self, values: &[i64]) -> Result<Expr, dependent::CheckError> {
        values
            .iter()
            .rev()
            .try_fold(self.list.nil_value(), |tail, &head| {
                let f = Expr::new(Node::Global(self.list.cons))?;
                [int_ty(), i(head), tail]
                    .into_iter()
                    .try_fold(f, |f, a| Expr::new(Node::App(f, a)))
            })
    }
    fn checked_apply(self, id: GlobalId, args: Vec<Expr>) -> Result<Expr, dependent::CheckError> {
        args.into_iter()
            .try_fold(Expr::new(Node::Global(id))?, |f, a| {
                Expr::new(Node::App(f, a))
            })
    }
    /// Construct the exact finite interval witness. The independently supplied
    /// candidate values are not normalized or compared by this builder;
    /// ordinary typed equality of each actual lookup rejects wrong lineage.
    /// Invalid signed bounds or a mismatched remaining count fail before reification.
    pub fn observation_declarations(
        self,
        owner: [u8; 32],
        window: view::LogicalWindow<'_>,
        at: i64,
        limit: i64,
        predicate: Predicate,
        observed_fuel: &[i64],
        stop: i64,
    ) -> Result<Vec<Declaration>, dependent::CheckError> {
        if at < 0
            || at > limit
            || limit > window.length()
            || u64::try_from(limit - at).ok() != Some(observed_fuel.len() as u64)
        {
            return Err(dependent::CheckError::TypeMismatch);
        }
        let id = |ordinal| GlobalId { owner, ordinal };
        let (xs, rep) = window.structural(self.list)?;
        let full = g(id(0), []);
        let mut fuel = self.list.nil_value();
        let mut witness = self.checked_apply(
            self.id(7),
            vec![full.clone(), i(limit), refl(true), refl(true), refl(true)],
        )?;
        for (j, &head) in observed_fuel.iter().enumerate().rev() {
            let index = at + i64::try_from(j).map_err(|_| dependent::CheckError::SizeLimit)?;
            witness = self.checked_apply(
                self.id(8),
                vec![
                    full.clone(),
                    i(index),
                    i(limit),
                    i(head),
                    fuel.clone(),
                    refl(true),
                    refl(false),
                    refl(false),
                    refl(true),
                    refl(true),
                    reflexive(self.outcome(), self.list.present(i(head))),
                    witness,
                ],
            )?;
            fuel = self.checked_apply(self.list.cons, vec![int_ty(), i(head), fuel])?;
        }
        let mode = self.tag(predicate);
        let a = i(at);
        let l = i(limit);
        let f = g(id(2), []);
        let w = g(id(3), []);
        let operation = self.scan(f.clone(), mode.clone(), full.clone(), a.clone(), l.clone());
        Ok(vec![
            Declaration::Definition {
                id: id(0),
                ty: self.li(),
                body: xs,
            },
            theorem(id(1), self.list.rep(full.clone()), rep),
            Declaration::Definition {
                id: id(2),
                ty: self.li(),
                body: self.list_value(observed_fuel)?,
            },
            theorem(
                id(3),
                self.window(full.clone(), a.clone(), l.clone(), f.clone()),
                witness,
            ),
            theorem(
                id(4),
                self.spec(
                    mode.clone(),
                    f.clone(),
                    a.clone(),
                    l.clone(),
                    operation.clone(),
                ),
                g(
                    self.prefix_theorem(),
                    [
                        mode.clone(),
                        full.clone(),
                        a.clone(),
                        l.clone(),
                        f.clone(),
                        w.clone(),
                    ],
                ),
            ),
            theorem(
                id(5),
                eq(self.list.defined(operation.clone()), b(true)),
                g(
                    self.defined_theorem(),
                    [
                        mode,
                        full.clone(),
                        a.clone(),
                        l.clone(),
                        f.clone(),
                        w.clone(),
                    ],
                ),
            ),
            theorem(
                id(6),
                self.count(f.clone(), a.clone(), l.clone()),
                g(
                    self.fuel_theorem(),
                    [full.clone(), a.clone(), l.clone(), f.clone(), w.clone()],
                ),
            ),
            theorem(
                id(7),
                self.selected_prop(full.clone(), a.clone(), l.clone()),
                g(
                    self.selected_lookup_theorem(),
                    [full, a, l, f, w, g(id(1), [])],
                ),
            ),
            theorem(
                id(8),
                equality(self.outcome(), operation, self.list.present(i(stop))),
                reflexive(self.outcome(), self.list.present(i(stop))),
            ),
        ])
    }
}

#[path = "held_scan_window.rs"]
mod window;
