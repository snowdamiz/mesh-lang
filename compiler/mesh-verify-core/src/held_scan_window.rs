//! Constructive arithmetic-plan to exact scan-window refinement. The plan
//! contains signed bounds and countdown evidence, never slot values or lookup
//! equalities. Universal plan existence from a single bounds proof is separate.
use super::*;
use crate::held_list_universal::bytes::HeldBytes;

#[derive(Clone, Copy)]
struct Base {
    len: Var,
    lim: Var,
    bounds: Var,
    stop: Var,
    count: Var,
}

#[derive(Clone, Copy)]
struct Step {
    len: Var,
    at: Var,
    lim: Var,
    n: Var,
    bounds: Var,
    live: Var,
    index: Var,
    progress: Var,
    count: Var,
    _tail: Var,
}

#[derive(Clone, Copy)]
struct Extend {
    xs: Var,
    rep: Var,
    at: Var,
    lim: Var,
    n: Var,
    bounds: Var,
    live: Var,
    index: Var,
    progress: Var,
    count: Var,
    tail: Var,
}

fn int_eq(a: Expr, b: Expr) -> Expr {
    equality(int_ty(), a, b)
}

fn count(n: Expr, at: Expr, lim: Expr) -> Expr {
    eq(ieq(n, sub(lim, at)), b(true))
}

fn index_live(len: Expr, at: Expr) -> Expr {
    eq(bad_guard(len, at), b(false))
}

impl HeldScan {
    pub fn interval_plan(self, length: Expr, at: Expr, limit: Expr, count: Expr) -> Expr {
        g(self.id(19), [length, at, limit, count])
    }

    pub fn window_exists(self, xs: Expr, at: Expr, limit: Expr, count: Expr) -> Expr {
        g(self.id(22), [xs, at, limit, count])
    }

    fn slot(self, outcome: Expr) -> Expr {
        g(self.id(24), [outcome])
    }

    pub fn selected_slot_theorem(self) -> GlobalId {
        self.id(26)
    }

    pub fn window_from_plan_theorem(self) -> GlobalId {
        self.id(28)
    }

    pub fn constructor_window_theorem(self) -> GlobalId {
        self.id(29)
    }

    fn plan_base(self, t: &mut Tel) -> Base {
        let len = t.bind(int_ty());
        let lim = t.bind(int_ty());
        let bounds = t.bind(bound(t.v(len), t.v(lim), t.v(lim)));
        let stop = t.bind(eq(guard(t.v(lim), t.v(lim)), b(true)));
        let count = t.bind(count(i(0), t.v(lim), t.v(lim)));
        Base {
            len,
            lim,
            bounds,
            stop,
            count,
        }
    }

    fn plan_step(self, t: &mut Tel) -> Step {
        let len = t.bind(int_ty());
        let at = t.bind(int_ty());
        let lim = t.bind(int_ty());
        let n = t.bind(int_ty());
        let bounds = t.bind(bound(t.v(len), t.v(at), t.v(lim)));
        let live = t.bind(eq(guard(t.v(at), t.v(lim)), b(false)));
        let index = t.bind(index_live(t.v(len), t.v(at)));
        let progress = t.bind(progress(t.v(at), t.v(lim)));
        let count = t.bind(count(inc(t.v(n)), t.v(at), t.v(lim)));
        let tail = t.bind(self.interval_plan(t.v(len), inc(t.v(at)), t.v(lim), t.v(n)));
        Step {
            len,
            at,
            lim,
            n,
            bounds,
            live,
            index,
            progress,
            count,
            _tail: tail,
        }
    }

    fn plan_family(self) -> Declaration {
        let mut t = Tel::new(Scope(0));
        let a = self.plan_base(&mut t);
        let nil = Constructor {
            id: self.id(20),
            result: self.interval_plan(t.v(a.len), t.v(a.lim), t.v(a.lim), i(0)),
            fields: t.types,
        };
        let mut t = Tel::new(Scope(0));
        let a = self.plan_step(&mut t);
        let cons = Constructor {
            id: self.id(21),
            result: self.interval_plan(t.v(a.len), t.v(a.at), t.v(a.lim), inc(t.v(a.n))),
            fields: t.types,
        };
        Declaration::Inductive(InductiveFamily {
            id: self.id(19),
            parameters: vec![],
            indices: vec![int_ty(), int_ty(), int_ty(), int_ty()],
            sort: 0,
            constructors: vec![nil, cons],
        })
    }

    fn exists_family(self) -> Declaration {
        // The indices are fixed parameters of this existential. Elimination
        // into Prop exposes both the actual fuel and its exact Window proof.
        let mut t = Tel::new(Scope(0));
        let xs = t.bind(self.li());
        let at = t.bind(int_ty());
        let lim = t.bind(int_ty());
        let n = t.bind(int_ty());
        let parameters = t.types.clone();
        let fuel = t.bind(self.li());
        t.bind(int_eq(self.list.length(t.v(fuel)), t.v(n)));
        t.bind(self.window(t.v(xs), t.v(at), t.v(lim), t.v(fuel)));
        Declaration::Inductive(InductiveFamily {
            id: self.id(22),
            parameters,
            indices: vec![],
            sort: 0,
            constructors: vec![Constructor {
                id: self.id(23),
                result: self.window_exists(t.v(xs), t.v(at), t.v(lim), t.v(n)),
                fields: t.types.split_off(4),
            }],
        })
    }

    fn slot_family(self) -> Declaration {
        let mut t = Tel::new(Scope(0));
        let r = t.bind(self.outcome());
        let h = t.bind(int_ty());
        t.bind(equality(self.outcome(), t.v(r), self.list.present(t.v(h))));
        Declaration::Inductive(InductiveFamily {
            id: self.id(24),
            parameters: vec![self.outcome()],
            indices: vec![],
            sort: 0,
            constructors: vec![Constructor {
                id: self.id(25),
                result: self.slot(t.v(r)),
                fields: t.types.split_off(1),
            }],
        })
    }

    fn selected_slot(self) -> Declaration {
        let prop = |s: Scope, out: Var| {
            s.pi(eq(self.list.defined(s.v(out)), b(true)), |s, _| {
                self.slot(s.v(out))
            })
        };
        let proposition = Scope(0).pi(self.outcome(), prop);
        let evidence = Scope(0).lam(self.outcome(), |s, r| {
            let missing = self.list.missing();
            let absent = s.lam(eq(self.list.defined(missing.clone()), b(true)), |s, h| {
                // Transport from the inhabited True equality to the desired
                // proposition along the impossible false=true hypothesis.
                backwards(
                    bool_ty(),
                    b(false),
                    b(true),
                    s.lam(bool_ty(), |s, flag| {
                        bool_case(
                            1,
                            e(Node::Lam(bool_ty(), e(Node::Sort(0)))),
                            s.v(flag),
                            self.slot(missing.clone()),
                            eq(b(true), b(true)),
                        )
                    }),
                    s.v(h),
                    refl(true),
                )
            });
            let present = s.lam(int_ty(), |s, head| {
                s.lam(
                    eq(self.list.defined(self.list.present(s.v(head))), b(true)),
                    |s, _| {
                        let out = self.list.present(s.v(head));
                        g(
                            self.id(25),
                            [out.clone(), s.v(head), reflexive(self.outcome(), out)],
                        )
                    },
                )
            });
            e(Node::Eliminate {
                family: self.list.domain.outcome,
                kind: Elimination::Case,
                motive_sort: 0,
                motive: s.lam(self.outcome(), prop),
                subject: s.v(r),
                branches: vec![absent, present],
            })
        });
        theorem(self.selected_slot_theorem(), proposition, evidence)
    }

    fn extension_args(self, t: &mut Tel) -> Extend {
        let xs = t.bind(self.li());
        let rep = t.bind(self.list.rep(t.v(xs)));
        let at = t.bind(int_ty());
        let lim = t.bind(int_ty());
        let n = t.bind(int_ty());
        let bounds = t.bind(bound(self.list.length(t.v(xs)), t.v(at), t.v(lim)));
        let live = t.bind(eq(guard(t.v(at), t.v(lim)), b(false)));
        let index = t.bind(self.index_live(t.v(xs), t.v(at)));
        let progress = t.bind(progress(t.v(at), t.v(lim)));
        let count = t.bind(count(inc(t.v(n)), t.v(at), t.v(lim)));
        let tail = t.bind(self.window_exists(t.v(xs), inc(t.v(at)), t.v(lim), t.v(n)));
        Extend {
            xs,
            rep,
            at,
            lim,
            n,
            bounds,
            live,
            index,
            progress,
            count,
            tail,
        }
    }

    fn extend_window(self) -> Declaration {
        let target = |s: Scope, a: Extend| {
            self.window_exists(s.v(a.xs), s.v(a.at), s.v(a.lim), inc(s.v(a.n)))
        };
        let mut t = Tel::new(Scope(0));
        let a = self.extension_args(&mut t);
        let prop = target(t.scope, a);
        let proposition = t.finish(prop, false);
        let mut t = Tel::new(Scope(0));
        let a = self.extension_args(&mut t);
        let s = t.scope;
        let tail_ty = self.window_exists(s.v(a.xs), inc(s.v(a.at)), s.v(a.lim), s.v(a.n));
        let mut c = Tel::new(s);
        let fuel = c.bind(self.li());
        let length = c.bind(int_eq(self.list.length(c.v(fuel)), c.v(a.n)));
        let tail = c.bind(self.window(c.v(a.xs), inc(c.v(a.at)), c.v(a.lim), c.v(fuel)));
        let lookup = |s: Scope| self.list.lookup(s.v(a.xs), s.v(a.at));
        let selected = g(
            self.selected_slot_theorem(),
            [
                lookup(c.scope),
                g(
                    self.list.guard_premise_theorem(),
                    [c.v(a.xs), c.v(a.rep), c.v(a.at), c.v(a.index)],
                ),
            ],
        );
        let mut v = Tel::new(c.scope);
        let head = v.bind(int_ty());
        let found = v.bind(equality(
            self.outcome(),
            lookup(v.scope),
            self.list.present(v.v(head)),
        ));
        let s2 = v.scope;
        let cons = self.list.cons_value(s2.v(head), s2.v(fuel));
        let tail_len = self.list.length(s2.v(fuel));
        let cons_len = e(Node::Transport(
            int_ty(),
            tail_len.clone(),
            s2.v(a.n),
            s2.lam(int_ty(), |s, n| {
                int_eq(inc(self.list.length(s.v(fuel))), inc(s.v(n)))
            }),
            s2.v(length),
            reflexive(int_ty(), inc(tail_len.clone())),
        ));
        let cons_count = backwards(
            int_ty(),
            tail_len,
            s2.v(a.n),
            s2.lam(int_ty(), |s, n| count(inc(s.v(n)), s.v(a.at), s.v(a.lim))),
            s2.v(length),
            s2.v(a.count),
        );
        let window = g(
            self.id(8),
            [
                s2.v(a.xs),
                s2.v(a.at),
                s2.v(a.lim),
                s2.v(head),
                s2.v(fuel),
                s2.v(a.bounds),
                s2.v(a.live),
                s2.v(a.index),
                s2.v(a.progress),
                cons_count,
                s2.v(found),
                s2.v(tail),
            ],
        );
        let packed = g(
            self.id(23),
            [
                s2.v(a.xs),
                s2.v(a.at),
                s2.v(a.lim),
                inc(s2.v(a.n)),
                cons,
                cons_len,
                window,
            ],
        );
        let step = e(Node::Eliminate {
            family: self.id(24),
            kind: Elimination::Case,
            motive_sort: 0,
            motive: c.scope.lam(self.slot(lookup(c.scope)), |s, _| target(s, a)),
            subject: selected,
            branches: vec![v.finish(packed, true)],
        });
        let body = e(Node::Eliminate {
            family: self.id(22),
            kind: Elimination::Case,
            motive_sort: 0,
            motive: s.lam(tail_ty, |s, _| target(s, a)),
            subject: s.v(a.tail),
            branches: vec![c.finish(step, true)],
        });
        theorem(self.id(27), proposition, t.finish(body, true))
    }

    fn plan_property(self, s: Scope, len: Var, at: Var, lim: Var, n: Var) -> Expr {
        s.pi(self.li(), |s, xs| {
            s.pi(self.list.rep(s.v(xs)), |s, _| {
                s.pi(int_eq(self.list.length(s.v(xs)), s.v(len)), |s, _| {
                    self.window_exists(s.v(xs), s.v(at), s.v(lim), s.v(n))
                })
            })
        })
    }

    fn plan_args(self, t: &mut Tel) -> (Var, Var, Var, Var, Var) {
        let len = t.bind(int_ty());
        let at = t.bind(int_ty());
        let lim = t.bind(int_ty());
        let n = t.bind(int_ty());
        let plan = t.bind(self.interval_plan(t.v(len), t.v(at), t.v(lim), t.v(n)));
        (len, at, lim, n, plan)
    }

    fn window_from_plan(self) -> Declaration {
        let mut t = Tel::new(Scope(0));
        let (len, at, lim, n, _) = self.plan_args(&mut t);
        let prop = self.plan_property(t.scope, len, at, lim, n);
        let proposition = t.finish(prop, false);
        let mut t = Tel::new(Scope(0));
        let (_, _, _, _, plan) = self.plan_args(&mut t);
        let mut m = Tel::new(t.scope);
        let (len, at, lim, n, _) = self.plan_args(&mut m);
        let prop = self.plan_property(m.scope, len, at, lim, n);
        let mut nil = Tel::new(t.scope);
        let a = self.plan_base(&mut nil);
        let xs = nil.bind(self.li());
        nil.bind(self.list.rep(nil.v(xs)));
        let same = nil.bind(int_eq(self.list.length(nil.v(xs)), nil.v(a.len)));
        let s = nil.scope;
        let bounds = backwards(
            int_ty(),
            self.list.length(s.v(xs)),
            s.v(a.len),
            s.lam(int_ty(), |s, n| bound(s.v(n), s.v(a.lim), s.v(a.lim))),
            s.v(same),
            s.v(a.bounds),
        );
        let base = g(
            self.id(23),
            [
                s.v(xs),
                s.v(a.lim),
                s.v(a.lim),
                i(0),
                self.list.nil_value(),
                reflexive(int_ty(), i(0)),
                g(
                    self.id(7),
                    [s.v(xs), s.v(a.lim), bounds, s.v(a.stop), s.v(a.count)],
                ),
            ],
        );
        let mut step = Tel::new(t.scope);
        let a = self.plan_step(&mut step);
        let ih_ty = step.scope.pi(self.li(), |s, xs| {
            s.pi(self.list.rep(s.v(xs)), |s, _| {
                s.pi(int_eq(self.list.length(s.v(xs)), s.v(a.len)), |s, _| {
                    self.window_exists(s.v(xs), inc(s.v(a.at)), s.v(a.lim), s.v(a.n))
                })
            })
        });
        let ih = step.bind(ih_ty);
        let xs = step.bind(self.li());
        let rep = step.bind(self.list.rep(step.v(xs)));
        let same = step.bind(int_eq(self.list.length(step.v(xs)), step.v(a.len)));
        let s = step.scope;
        let bounds = backwards(
            int_ty(),
            self.list.length(s.v(xs)),
            s.v(a.len),
            s.lam(int_ty(), |s, n| bound(s.v(n), s.v(a.at), s.v(a.lim))),
            s.v(same),
            s.v(a.bounds),
        );
        let index = backwards(
            int_ty(),
            self.list.length(s.v(xs)),
            s.v(a.len),
            s.lam(int_ty(), |s, n| index_live(s.v(n), s.v(a.at))),
            s.v(same),
            s.v(a.index),
        );
        let next = g(
            self.id(27),
            [
                s.v(xs),
                s.v(rep),
                s.v(a.at),
                s.v(a.lim),
                s.v(a.n),
                bounds,
                s.v(a.live),
                index,
                s.v(a.progress),
                s.v(a.count),
                app(s.v(ih), [s.v(xs), s.v(rep), s.v(same)]),
            ],
        );
        let induction = e(Node::Eliminate {
            family: self.id(19),
            kind: Elimination::Induction,
            motive_sort: 0,
            motive: m.finish(prop, true),
            subject: t.v(plan),
            branches: vec![nil.finish(base, true), step.finish(next, true)],
        });
        theorem(
            self.window_from_plan_theorem(),
            proposition,
            t.finish(induction, true),
        )
    }

    fn constructor_window(self, bytes: HeldBytes) -> Declaration {
        let term = |lambda| {
            let mut t = Tel::new(Scope(0));
            let raw = t.bind(bytes.bytes_type());
            let convertible = t.bind(bytes.convertible(t.v(raw)));
            let at = t.bind(int_ty());
            let lim = t.bind(int_ty());
            let n = t.bind(int_ty());
            let plan =
                t.bind(self.interval_plan(bytes.length(t.v(raw)), t.v(at), t.v(lim), t.v(n)));
            let xs = bytes.to_list(t.v(raw));
            let result = if lambda {
                g(
                    self.window_from_plan_theorem(),
                    [
                        bytes.length(t.v(raw)),
                        t.v(at),
                        t.v(lim),
                        t.v(n),
                        t.v(plan),
                        xs,
                        g(bytes.rep_theorem(), [t.v(raw), t.v(convertible)]),
                        g(bytes.length_theorem(), [t.v(raw)]),
                    ],
                )
            } else {
                self.window_exists(xs, t.v(at), t.v(lim), t.v(n))
            };
            t.finish(result, lambda)
        };
        theorem(self.constructor_window_theorem(), term(false), term(true))
    }

    // This result only concerns a selected interval. It does not choose the
    // start of hex_end or model that caller's eager byte or final fallback.
    pub fn hex_prefix_exists(self, xs: Expr, at: Expr, lim: Expr, n: Expr) -> Expr {
        g(self.id(30), [xs, at, lim, n])
    }

    pub fn constructor_hex_prefix_theorem(self) -> GlobalId {
        self.id(32)
    }

    fn hex_prefix_family(self) -> Declaration {
        let mut t = Tel::new(Scope(0));
        let xs = t.bind(self.li());
        let at = t.bind(int_ty());
        let lim = t.bind(int_ty());
        let n = t.bind(int_ty());
        let parameters = t.types.clone();
        let fuel = t.bind(self.li());
        t.bind(int_eq(self.list.length(t.v(fuel)), t.v(n)));
        t.bind(self.window(t.v(xs), t.v(at), t.v(lim), t.v(fuel)));
        let operation = |t: &Tel| {
            self.scan(
                t.v(fuel),
                self.tag(Predicate::HexDigit),
                t.v(xs),
                t.v(at),
                t.v(lim),
            )
        };
        t.bind(self.spec(
            self.tag(Predicate::HexDigit),
            t.v(fuel),
            t.v(at),
            t.v(lim),
            operation(&t),
        ));
        t.bind(eq(self.list.defined(operation(&t)), b(true)));
        Declaration::Inductive(InductiveFamily {
            id: self.id(30),
            parameters,
            indices: vec![],
            sort: 0,
            constructors: vec![Constructor {
                id: self.id(31),
                result: self.hex_prefix_exists(t.v(xs), t.v(at), t.v(lim), t.v(n)),
                fields: t.types.split_off(4),
            }],
        })
    }

    fn constructor_hex_prefix(self, bytes: HeldBytes) -> Declaration {
        let term = |lambda| {
            let mut t = Tel::new(Scope(0));
            let raw = t.bind(bytes.bytes_type());
            let convertible = t.bind(bytes.convertible(t.v(raw)));
            let at = t.bind(int_ty());
            let lim = t.bind(int_ty());
            let n = t.bind(int_ty());
            let plan =
                t.bind(self.interval_plan(bytes.length(t.v(raw)), t.v(at), t.v(lim), t.v(n)));
            let xs = |s: Scope| bytes.to_list(s.v(raw));
            let target = |s: Scope| self.hex_prefix_exists(xs(s), s.v(at), s.v(lim), s.v(n));
            let s = t.scope;
            let result = if lambda {
                let witnessed = g(
                    self.constructor_window_theorem(),
                    [
                        s.v(raw),
                        s.v(convertible),
                        s.v(at),
                        s.v(lim),
                        s.v(n),
                        s.v(plan),
                    ],
                );
                let mut branch = Tel::new(s);
                let fuel = branch.bind(self.li());
                let length = branch.bind(int_eq(self.list.length(branch.v(fuel)), branch.v(n)));
                let witness = branch.bind(self.window(
                    xs(branch.scope),
                    branch.v(at),
                    branch.v(lim),
                    branch.v(fuel),
                ));
                let r = branch.scope;
                let args = [
                    self.tag(Predicate::HexDigit),
                    xs(r),
                    r.v(at),
                    r.v(lim),
                    r.v(fuel),
                    r.v(witness),
                ];
                let result = g(
                    self.id(31),
                    [
                        xs(r),
                        r.v(at),
                        r.v(lim),
                        r.v(n),
                        r.v(fuel),
                        r.v(length),
                        r.v(witness),
                        g(self.prefix_theorem(), args.clone()),
                        g(self.defined_theorem(), args),
                    ],
                );
                e(Node::Eliminate {
                    family: self.id(22),
                    kind: Elimination::Case,
                    motive_sort: 0,
                    motive: s.lam(
                        self.window_exists(xs(s), s.v(at), s.v(lim), s.v(n)),
                        |s, _| target(s),
                    ),
                    subject: witnessed,
                    branches: vec![branch.finish(result, true)],
                })
            } else {
                target(s)
            };
            t.finish(result, lambda)
        };
        theorem(
            self.constructor_hex_prefix_theorem(),
            term(false),
            term(true),
        )
    }

    /// Append to the existing qualified scan and legitimate Bytes constructor
    /// declarations. No additional scalar certificate requests.
    pub fn constructive_window_declarations(self, bytes: HeldBytes) -> Vec<Declaration> {
        vec![
            self.plan_family(),
            self.exists_family(),
            self.slot_family(),
            self.selected_slot(),
            self.extend_window(),
            self.window_from_plan(),
            self.constructor_window(bytes),
            self.hex_prefix_family(),
            self.constructor_hex_prefix(bytes),
        ]
    }

    /// Build a checked arithmetic plan for closed bounds only. No list data
    /// or observations are inputs; the kernels check all arithmetic fields.
    /// Bounded by the existing expression-size/depth limits, not a universal
    /// proof that a symbolic inequality yields such a plan.
    pub fn closed_interval_plan(
        self,
        length: i64,
        at: i64,
        limit: i64,
    ) -> Result<Expr, dependent::CheckError> {
        if at < 0 || at > limit || limit > length {
            return Err(dependent::CheckError::TypeMismatch);
        }
        let mut plan = self.checked_apply(
            self.id(20),
            vec![i(length), i(limit), refl(true), refl(true), refl(true)],
        )?;
        for index in (at..limit).rev() {
            plan = self.checked_apply(
                self.id(21),
                vec![
                    i(length),
                    i(index),
                    i(limit),
                    i(limit - index - 1),
                    refl(true),
                    refl(false),
                    refl(false),
                    refl(true),
                    refl(true),
                    plan,
                ],
            )?;
        }
        Ok(plan)
    }
}
