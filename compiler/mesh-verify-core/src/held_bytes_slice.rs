//! Held Bytes.slice refinement. Its error identity is the one literal emitted
//! by this operation, not a general String or Result admission.
use super::*;

pub const BOUNDS_ERROR: &str = "byte slice out of bounds";

fn sub(a: Expr, b: Expr) -> Expr {
    p(Primitive::IntSub, vec![a, b])
}
fn add(a: Expr, b: Expr) -> Expr {
    p(Primitive::IntAdd, vec![a, b])
}
fn nonpositive(n: Expr) -> Expr {
    int_le(n, i(0))
}
fn valid(length: Expr, start: Expr, count: Expr) -> Expr {
    and(
        and(not(neg(start.clone())), not(neg(count.clone()))),
        and(
            int_le(start.clone(), length.clone()),
            int_le(count, sub(length, start)),
        ),
    )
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
fn typed_transport(ty: Expr, a: Expr, b: Expr, motive: Expr, proof: Expr, at_a: Expr) -> Expr {
    e(Node::Transport(ty, a, b, motive, proof, at_a))
}
fn backwards(ty: Expr, a: Expr, b: Expr, motive: Expr, proof: Expr, at_b: Expr) -> Expr {
    let reverse = typed_transport(
        ty.clone(),
        a.clone(),
        b.clone(),
        e(Node::Lam(
            ty.clone(),
            equality(shift(&ty), e(Node::Local(0)), shift(&a)),
        )),
        proof,
        reflexive(ty.clone(), a.clone()),
    );
    typed_transport(ty, b, a, motive, reverse, at_b)
}
fn congr(source: Expr, target: Expr, a: Expr, b: Expr, f: Expr, proof: Expr) -> Expr {
    let fa = app(f.clone(), [a.clone()]);
    typed_transport(
        source.clone(),
        a,
        b,
        e(Node::Lam(
            source,
            equality(
                shift(&target),
                shift(&fa),
                app(shift(&f), [e(Node::Local(0))]),
            ),
        )),
        proof,
        reflexive(target, fa),
    )
}
fn trans(ty: Expr, a: Expr, b: Expr, c: Expr, ab: Expr, bc: Expr) -> Expr {
    typed_transport(
        ty.clone(),
        b,
        c,
        e(Node::Lam(
            ty.clone(),
            equality(shift(&ty), shift(&a), e(Node::Local(0))),
        )),
        bc,
        ab,
    )
}

// Explicit lexical-level syntax builder for the longer dependent telescopes.
// It constructs the existing Pi/Lam terms, not a new judgment.
struct Telescope {
    scope: Scope,
    types: Vec<Expr>,
}
impl Telescope {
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
    fn v(&self, var: Var) -> Expr {
        self.scope.v(var)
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

#[derive(Clone, Copy)]
struct SplitArgs {
    raw: Var,
    n: Var,
    prefix: Var,
    suffix: Var,
    witness: Var,
}
#[derive(Clone, Copy)]
struct SuccessArgs {
    raw: Var,
    start: Var,
    count: Var,
    prefix: Var,
    tail: Var,
    part: Var,
    rest: Var,
    first: Var,
    second: Var,
    guard: Var,
}

#[derive(Clone, Copy)]
pub struct HeldSlice {
    pub bytes: HeldBytes,
    pub owner: [u8; 32],
}
impl HeldSlice {
    fn id(self, n: u32) -> GlobalId {
        GlobalId {
            owner: self.owner,
            ordinal: n,
        }
    }
    fn raw_ty(self) -> Expr {
        self.bytes.bytes_type()
    }
    fn error_ty(self) -> Expr {
        g(self.id(0), [])
    }
    fn bounds(self) -> Expr {
        g(self.id(1), [])
    }
    pub fn result_ty(self) -> Expr {
        g(self.id(2), [])
    }
    pub fn ok(self, value: Expr) -> Expr {
        g(self.id(3), [value])
    }
    pub fn err(self) -> Expr {
        g(self.id(4), [self.bounds()])
    }
    fn take(self, raw: Expr, n: Expr) -> Expr {
        g(self.id(5), [raw, n])
    }
    fn drop(self, raw: Expr, n: Expr) -> Expr {
        g(self.id(6), [raw, n])
    }
    fn split(self, raw: Expr, n: Expr, prefix: Expr, suffix: Expr) -> Expr {
        g(self.id(7), [raw, n, prefix, suffix])
    }
    pub fn operation(self, raw: Expr, start: Expr, count: Expr) -> Expr {
        g(self.id(14), [raw, start, count])
    }
    fn is_ok(self, outcome: Expr) -> Expr {
        g(self.id(15), [outcome])
    }
    pub fn definedness_theorem(self) -> GlobalId {
        self.id(17)
    }
    pub fn failure_theorem(self) -> GlobalId {
        self.id(18)
    }
    pub fn success_theorem(self) -> GlobalId {
        self.id(19)
    }
    pub fn length_theorem(self) -> GlobalId {
        self.id(20)
    }
    pub fn representable(self, raw: Expr) -> Expr {
        g(self.id(21), [raw])
    }
    fn guard(self, raw: Expr, start: Expr, count: Expr) -> Expr {
        valid(self.bytes.length(raw), start, count)
    }

    fn result_families(self) -> Vec<Declaration> {
        vec![
            Declaration::Inductive(InductiveFamily {
                id: self.id(0),
                parameters: vec![],
                indices: vec![],
                sort: 1,
                constructors: vec![Constructor {
                    id: self.id(1),
                    fields: vec![],
                    result: self.error_ty(),
                }],
            }),
            Declaration::Inductive(InductiveFamily {
                id: self.id(2),
                parameters: vec![],
                indices: vec![],
                sort: 1,
                constructors: vec![
                    Constructor {
                        id: self.id(3),
                        fields: vec![self.raw_ty()],
                        result: self.result_ty(),
                    },
                    Constructor {
                        id: self.id(4),
                        fields: vec![self.error_ty()],
                        result: self.result_ty(),
                    },
                ],
            }),
        ]
    }

    // Internal structural folds. Clamping is never an externally returned
    // default: the public held operation selects Err before exposing a fold.
    fn fold(self, taking: bool) -> Declaration {
        let result = e(Node::Pi(int_ty(), self.raw_ty()));
        let branch = Scope(1).lam(int_ty(), |s, h| {
            s.lam(byte_range(s.v(h)), |s, r| {
                s.lam(self.raw_ty(), |s, tail| {
                    s.lam(result.clone(), |s, ih| {
                        s.lam(int_ty(), |s, n| {
                            let recursive = app(s.v(ih), [dec(s.v(n))]);
                            let yes = if taking {
                                self.bytes.nil()
                            } else {
                                self.bytes.cons(s.v(h), s.v(r), s.v(tail))
                            };
                            let no = if taking {
                                self.bytes.cons(s.v(h), s.v(r), recursive)
                            } else {
                                recursive
                            };
                            self.choose(self.raw_ty(), nonpositive(s.v(n)), no, yes)
                        })
                    })
                })
            })
        });
        Declaration::Definition {
            id: self.id(if taking { 5 } else { 6 }),
            ty: e(Node::Pi(self.raw_ty(), result.clone())),
            body: e(Node::Lam(
                self.raw_ty(),
                e(Node::Eliminate {
                    family: self.bytes.id(0),
                    kind: Elimination::Induction,
                    motive_sort: 1,
                    motive: e(Node::Lam(self.raw_ty(), result)),
                    subject: e(Node::Local(0)),
                    branches: vec![e(Node::Lam(int_ty(), self.bytes.nil())), branch],
                }),
            )),
        }
    }
    fn choose(self, ty: Expr, guard: Expr, no: Expr, yes: Expr) -> Expr {
        bool_case(1, e(Node::Lam(bool_ty(), shift(&ty))), guard, no, yes)
    }
    fn part(self, taking: bool, raw: Expr, n: Expr) -> Expr {
        if taking {
            self.take(raw, n)
        } else {
            self.drop(raw, n)
        }
    }
    fn split_family(self) -> Declaration {
        Declaration::Inductive(InductiveFamily {
            id: self.id(7),
            parameters: vec![],
            indices: vec![self.raw_ty(), int_ty(), self.raw_ty(), self.raw_ty()],
            sort: 0,
            constructors: vec![
                Constructor {
                    id: self.id(8),
                    fields: vec![self.raw_ty()],
                    result: self.split(
                        e(Node::Local(0)),
                        i(0),
                        self.bytes.nil(),
                        e(Node::Local(0)),
                    ),
                },
                Constructor {
                    id: self.id(9),
                    fields: vec![
                        int_ty(),
                        byte_range(e(Node::Local(0))),
                        self.raw_ty(),
                        int_ty(),
                        self.raw_ty(),
                        self.raw_ty(),
                        self.split(
                            e(Node::Local(3)),
                            e(Node::Local(2)),
                            e(Node::Local(1)),
                            e(Node::Local(0)),
                        ),
                        safe(e(Node::Local(3))),
                        eq(nonpositive(inc(e(Node::Local(4)))), b(false)),
                        int_eq(dec(inc(e(Node::Local(5)))), e(Node::Local(5))),
                    ],
                    result: self.split(
                        self.bytes
                            .cons(e(Node::Local(9)), e(Node::Local(8)), e(Node::Local(7))),
                        inc(e(Node::Local(6))),
                        self.bytes
                            .cons(e(Node::Local(9)), e(Node::Local(8)), e(Node::Local(5))),
                        e(Node::Local(4)),
                    ),
                },
            ],
        })
    }
    fn zero_proof(self, taking: bool) -> Declaration {
        let prop = |raw: Expr| {
            equality(
                self.raw_ty(),
                self.part(taking, raw.clone(), i(0)),
                if taking { self.bytes.nil() } else { raw },
            )
        };
        let proposition = Scope(0).pi(self.raw_ty(), |s, raw| prop(s.v(raw)));
        let evidence = Scope(0).lam(self.raw_ty(), |s, raw| {
            let branch = s.lam(int_ty(), |s, h| {
                s.lam(byte_range(s.v(h)), |s, r| {
                    s.lam(self.raw_ty(), |s, t| {
                        reflexive(
                            self.raw_ty(),
                            if taking {
                                self.bytes.nil()
                            } else {
                                self.bytes.cons(s.v(h), s.v(r), s.v(t))
                            },
                        )
                    })
                })
            });
            e(Node::Eliminate {
                family: self.bytes.id(0),
                kind: Elimination::Case,
                motive_sort: 0,
                motive: s.lam(self.raw_ty(), |s, x| prop(s.v(x))),
                subject: s.v(raw),
                branches: vec![reflexive(self.raw_ty(), self.bytes.nil()), branch],
            })
        });
        theorem(self.id(if taking { 12 } else { 13 }), proposition, evidence)
    }
    fn split_prop(self, taking: bool, raw: Expr, n: Expr, prefix: Expr, suffix: Expr) -> Expr {
        equality(
            self.raw_ty(),
            self.part(taking, raw, n),
            if taking { prefix } else { suffix },
        )
    }
    fn split_property(
        self,
        s: Scope,
        raw: Var,
        n: Var,
        prefix: Var,
        suffix: Var,
        kind: u8,
    ) -> Expr {
        if kind == 2 {
            int_eq(self.bytes.length(s.v(prefix)), s.v(n))
        } else {
            self.split_prop(kind == 0, s.v(raw), s.v(n), s.v(prefix), s.v(suffix))
        }
    }
    fn split_args(self, telescope: &mut Telescope) -> SplitArgs {
        let raw = telescope.bind(self.raw_ty());
        let n = telescope.bind(int_ty());
        let prefix = telescope.bind(self.raw_ty());
        let suffix = telescope.bind(self.raw_ty());
        let witness = telescope.bind(self.split(
            telescope.v(raw),
            telescope.v(n),
            telescope.v(prefix),
            telescope.v(suffix),
        ));
        SplitArgs {
            raw,
            n,
            prefix,
            suffix,
            witness,
        }
    }
    fn split_body(self, t: &Telescope, a: SplitArgs, kind: u8) -> Expr {
        self.split_property(t.scope, a.raw, a.n, a.prefix, a.suffix, kind)
    }
    fn split_step(self, scope: Scope, kind: u8) -> Expr {
        let mut t = Telescope::new(scope);
        let h = t.bind(int_ty());
        let range = t.bind(byte_range(t.v(h)));
        let tail = t.bind(self.raw_ty());
        let k = t.bind(int_ty());
        let a = t.bind(self.raw_ty());
        let b_ = t.bind(self.raw_ty());
        t.bind(self.split(t.v(tail), t.v(k), t.v(a), t.v(b_)));
        t.bind(safe(t.v(k)));
        let positive = t.bind(eq(nonpositive(inc(t.v(k))), b(false)));
        let decrement = t.bind(int_eq(dec(inc(t.v(k))), t.v(k)));
        let ih = t.bind(self.split_property(t.scope, tail, k, a, b_, kind));
        let s = t.scope;
        let body = if kind == 2 {
            congr(
                int_ty(),
                int_ty(),
                self.bytes.length(s.v(a)),
                s.v(k),
                s.lam(int_ty(), |s, x| inc(s.v(x))),
                s.v(ih),
            )
        } else {
            let taking = kind == 0;
            let extend = |s: Scope, value: Expr| {
                if taking {
                    self.bytes.cons(s.v(h), s.v(range), value)
                } else {
                    value
                }
            };
            let result = |s: Scope| extend(s, if taking { s.v(a) } else { s.v(b_) });
            let current = self.part(taking, s.v(tail), s.v(k));
            let at_k = if taking {
                congr(
                    self.raw_ty(),
                    self.raw_ty(),
                    current,
                    s.v(a),
                    s.lam(self.raw_ty(), |s, x| extend(s, s.v(x))),
                    s.v(ih),
                )
            } else {
                s.v(ih)
            };
            let at_dec = backwards(
                int_ty(),
                dec(inc(s.v(k))),
                s.v(k),
                s.lam(int_ty(), |s, x| {
                    equality(
                        self.raw_ty(),
                        extend(s, self.part(taking, s.v(tail), s.v(x))),
                        result(s),
                    )
                }),
                s.v(decrement),
                at_k,
            );
            let guard = nonpositive(inc(s.v(k)));
            backwards(
                bool_ty(),
                guard,
                b(false),
                s.lam(bool_ty(), |s, g| {
                    let yes = if taking {
                        self.bytes.nil()
                    } else {
                        self.bytes.cons(s.v(h), s.v(range), s.v(tail))
                    };
                    let no = extend(s, self.part(taking, s.v(tail), dec(inc(s.v(k)))));
                    equality(
                        self.raw_ty(),
                        self.choose(self.raw_ty(), s.v(g), no, yes),
                        result(s),
                    )
                }),
                s.v(positive),
                at_dec,
            )
        };
        t.finish(body, true)
    }
    fn split_proof(self, kind: u8) -> Declaration {
        let mut t = Telescope::new(Scope(0));
        let args = self.split_args(&mut t);
        let body = self.split_body(&t, args, kind);
        let proposition = t.finish(body, false);
        let mut t = Telescope::new(Scope(0));
        let args = self.split_args(&mut t);
        let mut m = Telescope::new(t.scope);
        let motive_args = self.split_args(&mut m);
        let body = self.split_body(&m, motive_args, kind);
        let motive = m.finish(body, true);
        let base = t.scope.lam(self.raw_ty(), |s, r| {
            if kind == 2 {
                reflexive(int_ty(), i(0))
            } else {
                g(self.id(if kind == 0 { 12 } else { 13 }), [s.v(r)])
            }
        });
        let step = self.split_step(t.scope, kind);
        let evidence_body = e(Node::Eliminate {
            family: self.id(7),
            kind: Elimination::Induction,
            motive_sort: 0,
            motive,
            subject: t.v(args.witness),
            branches: vec![base, step],
        });
        let evidence = t.finish(evidence_body, true);
        theorem(
            self.id(if kind == 2 { 20 } else { 10 + kind as u32 }),
            proposition,
            evidence,
        )
    }

    // Signed representability of legitimate Bytes is independent of List's
    // much smaller native capacity. Native lifetime/allocation is external.
    fn representable_family(self) -> Declaration {
        Declaration::Inductive(InductiveFamily {
            id: self.id(21),
            parameters: vec![],
            indices: vec![self.raw_ty()],
            sort: 0,
            constructors: vec![
                Constructor {
                    id: self.id(22),
                    fields: vec![],
                    result: self.representable(self.bytes.nil()),
                },
                Constructor {
                    id: self.id(23),
                    fields: vec![
                        int_ty(),
                        byte_range(e(Node::Local(0))),
                        self.raw_ty(),
                        self.representable(e(Node::Local(0))),
                        safe(self.bytes.length(e(Node::Local(1)))),
                        eq(not(neg(inc(self.bytes.length(e(Node::Local(2)))))), b(true)),
                    ],
                    result: self.representable(self.bytes.cons(
                        e(Node::Local(5)),
                        e(Node::Local(4)),
                        e(Node::Local(3)),
                    )),
                },
            ],
        })
    }
    fn nonnegative_length(self) -> Declaration {
        let property = |raw: Expr| eq(not(neg(self.bytes.length(raw))), b(true));
        let root = Scope(0);
        let proposition = root.pi(self.raw_ty(), |s, raw| {
            s.pi(self.representable(s.v(raw)), |s, _| property(s.v(raw)))
        });
        let evidence = root.lam(self.raw_ty(), |s, raw| {
            s.lam(self.representable(s.v(raw)), |s, rep| {
                let motive = s.lam(self.raw_ty(), |s, x| {
                    s.lam(self.representable(s.v(x)), |s, _| property(s.v(x)))
                });
                let mut t = Telescope::new(s);
                let h = t.bind(int_ty());
                t.bind(byte_range(t.v(h)));
                let tail = t.bind(self.raw_ty());
                t.bind(self.representable(t.v(tail)));
                t.bind(safe(self.bytes.length(t.v(tail))));
                let bound = t.bind(eq(not(neg(inc(self.bytes.length(t.v(tail))))), b(true)));
                let branch = t.v(bound);
                let branch = t.finish(branch, true);
                e(Node::Eliminate {
                    family: self.id(21),
                    kind: Elimination::Case,
                    motive_sort: 0,
                    motive,
                    subject: s.v(rep),
                    branches: vec![refl(true), branch],
                })
            })
        });
        theorem(self.id(24), proposition, evidence)
    }
    fn operation_def(self) -> Declaration {
        let ty = Scope(0).pi(self.raw_ty(), |s, _| {
            s.pi(int_ty(), |s, _| s.pi(int_ty(), |_, _| self.result_ty()))
        });
        let body = Scope(0).lam(self.raw_ty(), |s, r| {
            s.lam(int_ty(), |s, a| {
                s.lam(int_ty(), |s, n| {
                    self.choose(
                        self.result_ty(),
                        self.guard(s.v(r), s.v(a), s.v(n)),
                        self.err(),
                        self.ok(self.take(self.drop(s.v(r), s.v(a)), s.v(n))),
                    )
                })
            })
        });
        Declaration::Definition {
            id: self.id(14),
            ty,
            body,
        }
    }
    fn defined_def(self) -> Declaration {
        Declaration::Definition {
            id: self.id(15),
            ty: e(Node::Pi(self.result_ty(), bool_ty())),
            body: e(Node::Lam(
                self.result_ty(),
                e(Node::Eliminate {
                    family: self.id(2),
                    kind: Elimination::Case,
                    motive_sort: 1,
                    motive: e(Node::Lam(self.result_ty(), bool_ty())),
                    subject: e(Node::Local(0)),
                    branches: vec![
                        e(Node::Lam(self.raw_ty(), b(true))),
                        e(Node::Lam(self.error_ty(), b(false))),
                    ],
                }),
            )),
        }
    }
    fn selected_lemma(self) -> Declaration {
        let prop = |guard: Expr, value: Expr| {
            eq(
                self.is_ok(self.choose(
                    self.result_ty(),
                    guard.clone(),
                    self.err(),
                    self.ok(value),
                )),
                guard,
            )
        };
        let proposition = Scope(0).pi(bool_ty(), |s, g| {
            s.pi(self.raw_ty(), |s, x| prop(s.v(g), s.v(x)))
        });
        let evidence = Scope(0).lam(bool_ty(), |s, g| {
            s.lam(self.raw_ty(), |s, x| {
                bool_case(
                    0,
                    s.lam(bool_ty(), |s, b| prop(s.v(b), s.v(x))),
                    s.v(g),
                    refl(false),
                    refl(true),
                )
            })
        });
        theorem(self.id(16), proposition, evidence)
    }
    fn classification(self) -> Declaration {
        let proposition = Scope(0).pi(self.raw_ty(), |s, r| {
            s.pi(self.representable(s.v(r)), |s, _| {
                s.pi(int_ty(), |s, a| {
                    s.pi(int_ty(), |s, n| {
                        eq(
                            self.is_ok(self.operation(s.v(r), s.v(a), s.v(n))),
                            self.guard(s.v(r), s.v(a), s.v(n)),
                        )
                    })
                })
            })
        });
        let evidence = Scope(0).lam(self.raw_ty(), |s, r| {
            s.lam(self.representable(s.v(r)), |s, _| {
                s.lam(int_ty(), |s, a| {
                    s.lam(int_ty(), |s, n| {
                        g(
                            self.id(16),
                            [
                                self.guard(s.v(r), s.v(a), s.v(n)),
                                self.take(self.drop(s.v(r), s.v(a)), s.v(n)),
                            ],
                        )
                    })
                })
            })
        });
        theorem(self.definedness_theorem(), proposition, evidence)
    }
    fn failure(self) -> Declaration {
        let proposition = Scope(0).pi(self.raw_ty(), |s, r| {
            s.pi(self.representable(s.v(r)), |s, _| {
                s.pi(int_ty(), |s, a| {
                    s.pi(int_ty(), |s, n| {
                        s.pi(eq(self.guard(s.v(r), s.v(a), s.v(n)), b(false)), |s, _| {
                            equality(
                                self.result_ty(),
                                self.operation(s.v(r), s.v(a), s.v(n)),
                                self.err(),
                            )
                        })
                    })
                })
            })
        });
        let evidence = Scope(0).lam(self.raw_ty(), |s, r| {
            s.lam(self.representable(s.v(r)), |s, _| {
                s.lam(int_ty(), |s, a| {
                    s.lam(int_ty(), |s, n| {
                        s.lam(eq(self.guard(s.v(r), s.v(a), s.v(n)), b(false)), |s, h| {
                            backwards(
                                bool_ty(),
                                self.guard(s.v(r), s.v(a), s.v(n)),
                                b(false),
                                s.lam(bool_ty(), |s, g| {
                                    equality(
                                        self.result_ty(),
                                        self.choose(
                                            self.result_ty(),
                                            s.v(g),
                                            self.err(),
                                            self.ok(self.take(self.drop(s.v(r), s.v(a)), s.v(n))),
                                        ),
                                        self.err(),
                                    )
                                }),
                                s.v(h),
                                reflexive(self.result_ty(), self.err()),
                            )
                        })
                    })
                })
            })
        });
        theorem(self.failure_theorem(), proposition, evidence)
    }
    // The successful payload is uniquely described by the two structural
    // prefix witnesses: discard start, then copy count. No pointer identity.
    fn success_args(self, t: &mut Telescope) -> SuccessArgs {
        let raw = t.bind(self.raw_ty());
        t.bind(self.representable(t.v(raw)));
        let start = t.bind(int_ty());
        let count = t.bind(int_ty());
        let prefix = t.bind(self.raw_ty());
        let tail = t.bind(self.raw_ty());
        let part = t.bind(self.raw_ty());
        let rest = t.bind(self.raw_ty());
        let first = t.bind(self.split(t.v(raw), t.v(start), t.v(prefix), t.v(tail)));
        let second = t.bind(self.split(t.v(tail), t.v(count), t.v(part), t.v(rest)));
        let guard = t.bind(eq(self.guard(t.v(raw), t.v(start), t.v(count)), b(true)));
        SuccessArgs {
            raw,
            start,
            count,
            prefix,
            tail,
            part,
            rest,
            first,
            second,
            guard,
        }
    }
    fn success(self) -> Declaration {
        let mut t = Telescope::new(Scope(0));
        let a = self.success_args(&mut t);
        let prop = equality(
            self.result_ty(),
            self.operation(t.v(a.raw), t.v(a.start), t.v(a.count)),
            self.ok(t.v(a.part)),
        );
        let proposition = t.finish(prop, false);
        let mut t = Telescope::new(Scope(0));
        let a = self.success_args(&mut t);
        let s = t.scope;
        let dropped = |s: Scope| self.drop(s.v(a.raw), s.v(a.start));
        let payload = |s: Scope| self.take(dropped(s), s.v(a.count));
        let first = g(
            self.id(11),
            [
                s.v(a.raw),
                s.v(a.start),
                s.v(a.prefix),
                s.v(a.tail),
                s.v(a.first),
            ],
        );
        let through = congr(
            self.raw_ty(),
            self.raw_ty(),
            dropped(s),
            s.v(a.tail),
            s.lam(self.raw_ty(), |s, x| self.take(s.v(x), s.v(a.count))),
            first,
        );
        let last = g(
            self.id(10),
            [
                s.v(a.tail),
                s.v(a.count),
                s.v(a.part),
                s.v(a.rest),
                s.v(a.second),
            ],
        );
        let exact = trans(
            self.raw_ty(),
            payload(s),
            self.take(s.v(a.tail), s.v(a.count)),
            s.v(a.part),
            through,
            last,
        );
        let at_true = congr(
            self.raw_ty(),
            self.result_ty(),
            payload(s),
            s.v(a.part),
            s.lam(self.raw_ty(), |s, x| self.ok(s.v(x))),
            exact,
        );
        let body = backwards(
            bool_ty(),
            self.guard(s.v(a.raw), s.v(a.start), s.v(a.count)),
            b(true),
            s.lam(bool_ty(), |s, g| {
                equality(
                    self.result_ty(),
                    self.choose(self.result_ty(), s.v(g), self.err(), self.ok(payload(s))),
                    self.ok(s.v(a.part)),
                )
            }),
            s.v(a.guard),
            at_true,
        );
        let evidence = t.finish(body, true);
        theorem(self.success_theorem(), proposition, evidence)
    }
    pub fn declarations(self) -> Vec<Declaration> {
        let mut ds = self.result_families();
        ds.extend([
            self.fold(true),
            self.fold(false),
            self.split_family(),
            self.zero_proof(true),
            self.zero_proof(false),
            self.split_proof(0),
            self.split_proof(1),
            self.split_proof(2),
            self.representable_family(),
            self.nonnegative_length(),
            self.operation_def(),
            self.defined_def(),
            self.selected_lemma(),
            self.classification(),
            self.failure(),
            self.success(),
        ]);
        ds
    }
}

fn unsigned_le(a: Expr, b: Expr) -> Expr {
    int_le(add(a, i(i64::MIN)), add(b, i(i64::MIN)))
}
fn scalar_theorem(id: GlobalId, proposition: Expr) -> Result<Declaration, String> {
    let env = dependent::check_environment(&[], &mut budget()).map_err(|e| format!("{e:?}"))?;
    let model = env
        .scalar_obligation(&proposition, &mut budget())
        .map_err(|e| format!("{e:?}"))?;
    let Decision::Equivalent(cert) = decide(&model).map_err(|e| format!("{e:?}"))? else {
        return Err("invalid slice arithmetic".into());
    };
    Ok(theorem(
        id,
        proposition.clone(),
        e(Node::ScalarProof {
            proposition,
            certificate: Arc::new(cert),
        }),
    ))
}

/// Native checked_add works on u64 after rejecting negative signed inputs.
/// Nonnegative i64 operands cannot overflow u64; the bias maps u64 order
/// to signed order. The successful result also has a non-wrapping signed
/// endpoint under the explicit signed length premise. No List cap assumed.
pub fn native_bounds_arithmetic(id: GlobalId) -> Result<Declaration, String> {
    let proposition = Scope(0).pi(int_ty(), |s, len| {
        s.pi(int_ty(), |s, start| {
            s.pi(int_ty(), |s, count| {
                s.pi(eq(not(neg(s.v(len))), b(true)), |s, _| {
                    let l = s.v(len);
                    let a = s.v(start);
                    let c = s.v(count);
                    let sum = add(a.clone(), c.clone());
                    let nonnegative = and(not(neg(a.clone())), not(neg(c.clone())));
                    let no_unsigned_wrap = and(
                        unsigned_le(a.clone(), sum.clone()),
                        unsigned_le(c.clone(), sum.clone()),
                    );
                    let native = and(
                        nonnegative.clone(),
                        and(
                            no_unsigned_wrap.clone(),
                            unsigned_le(sum.clone(), l.clone()),
                        ),
                    );
                    let safe = valid(l.clone(), a, c);
                    let same = p(Primitive::BoolEq, vec![native, safe.clone()]);
                    eq(
                        and(
                            same,
                            and(
                                or(not(nonnegative), no_unsigned_wrap),
                                or(not(safe), and(not(neg(sum.clone())), int_le(sum, l))),
                            ),
                        ),
                        b(true),
                    )
                })
            })
        })
    });
    scalar_theorem(id, proposition)
}
pub fn split_step_arithmetic(id: GlobalId) -> Result<Declaration, String> {
    let prop = Scope(0).pi(int_ty(), |s, n| {
        s.pi(safe(s.v(n)), |s, _| {
            let n = s.v(n);
            eq(
                and(
                    and(not(nonpositive(inc(n.clone()))), not(neg(inc(n.clone())))),
                    p(Primitive::IntEq, vec![dec(inc(n.clone())), n]),
                ),
                b(true),
            )
        })
    });
    scalar_theorem(id, prop)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliceObservation<'a> {
    Ok(&'a [u8]),
    BoundsError,
}
impl<'a> SliceObservation<'a> {
    pub fn checked_error(message: &str) -> Option<Self> {
        (message == BOUNDS_ERROR).then_some(Self::BoundsError)
    }
}

fn apply_checked(id: GlobalId, args: Vec<Expr>) -> Result<Expr, dependent::CheckError> {
    args.into_iter()
        .try_fold(Expr::new(Node::Global(id))?, |f, a| {
            Expr::new(Node::App(f, a))
        })
}

impl HeldSlice {
    /// Reify the existing distinct Bytes, not a converted List. No native
    /// List capacity premise here. The core syntax limits remain in force.
    fn reify(self, values: &[u8]) -> Result<(Expr, Expr), dependent::CheckError> {
        if values.len() as u128 > i64::MAX as u128 {
            return Err(dependent::CheckError::SizeLimit);
        }
        let mut raw = self.bytes.nil();
        let mut rep = g(self.id(22), []);
        let truth = refl(true);
        for &byte in values.iter().rev() {
            let h = i(i64::from(byte));
            rep = apply_checked(
                self.id(23),
                vec![
                    h.clone(),
                    truth.clone(),
                    raw.clone(),
                    rep,
                    truth.clone(),
                    truth.clone(),
                ],
            )?;
            raw = apply_checked(self.bytes.id(2), vec![h, truth.clone(), raw])?;
        }
        Ok((raw, rep))
    }

    fn reify_split(
        self,
        values: &[u8],
        n: usize,
    ) -> Result<(Expr, Expr, Expr), dependent::CheckError> {
        let Some((prefix, suffix)) = values.split_at_checked(n) else {
            return Err(dependent::CheckError::TypeMismatch);
        };
        let (suffix, _) = self.reify(suffix)?;
        let mut raw = suffix.clone();
        let mut pre = self.bytes.nil();
        let mut proof = apply_checked(self.id(8), vec![suffix.clone()])?;
        let truth = refl(true);
        for (k, &byte) in prefix.iter().rev().enumerate() {
            let h = i(i64::from(byte));
            let n = i(k as i64);
            proof = apply_checked(
                self.id(9),
                vec![
                    h.clone(),
                    truth.clone(),
                    raw.clone(),
                    n.clone(),
                    pre.clone(),
                    suffix.clone(),
                    proof,
                    truth.clone(),
                    refl(false),
                    reflexive(int_ty(), n),
                ],
            )?;
            pre = apply_checked(self.bytes.id(2), vec![h.clone(), truth.clone(), pre])?;
            raw = apply_checked(self.bytes.id(2), vec![h, truth.clone(), raw])?;
        }
        Ok((pre, suffix, proof))
    }

    /// Regenerate proof terms from the exact input sequence and signed request.
    /// Observed Result is independent data; a wrong variant or payload cannot
    /// typecheck as the actual operation's value.
    pub fn observation_declarations(
        self,
        owner: [u8; 32],
        values: &[u8],
        start: i64,
        count: i64,
        observed: SliceObservation<'_>,
    ) -> Result<Vec<Declaration>, dependent::CheckError> {
        let id = |ordinal| GlobalId { owner, ordinal };
        let (raw, rep) = self.reify(values)?;
        let raw_value = g(id(0), []);
        let rep_value = g(id(1), []);
        let request_start = i(start);
        let request_count = i(count);
        let operation = self.operation(
            raw_value.clone(),
            request_start.clone(),
            request_count.clone(),
        );
        let observed_value = match observed {
            SliceObservation::Ok(bytes) => self.ok(self.reify(bytes)?.0),
            SliceObservation::BoundsError => self.err(),
        };
        let mut ds = vec![
            Declaration::Definition {
                id: id(0),
                ty: self.raw_ty(),
                body: raw,
            },
            theorem(id(1), self.representable(raw_value.clone()), rep),
            Declaration::Definition {
                id: id(2),
                ty: self.result_ty(),
                body: observed_value,
            },
            theorem(
                id(3),
                eq(
                    self.is_ok(operation.clone()),
                    self.guard(
                        raw_value.clone(),
                        request_start.clone(),
                        request_count.clone(),
                    ),
                ),
                g(
                    self.definedness_theorem(),
                    [
                        raw_value.clone(),
                        rep_value.clone(),
                        request_start.clone(),
                        request_count.clone(),
                    ],
                ),
            ),
        ];
        ds.push(theorem(
            id(6),
            eq(not(neg(self.bytes.length(raw_value.clone()))), b(true)),
            g(self.id(24), [raw_value.clone(), rep_value.clone()]),
        ));
        let interval = usize::try_from(start)
            .ok()
            .zip(usize::try_from(count).ok())
            .and_then(|(a, n)| {
                a.checked_add(n)
                    .filter(|end| *end <= values.len())
                    .map(|_| (a, n))
            });
        let evidence = if let Some((a, n)) = interval {
            let (prefix, tail, w1) = self.reify_split(values, a)?;
            let (part, rest, w2) = self.reify_split(&values[a..], n)?;
            let length = g(
                self.length_theorem(),
                [
                    tail.clone(),
                    request_count.clone(),
                    part.clone(),
                    rest.clone(),
                    w2.clone(),
                ],
            );
            ds.push(theorem(
                id(5),
                int_eq(self.bytes.length(part.clone()), request_count.clone()),
                length,
            ));
            g(
                self.success_theorem(),
                [
                    raw_value,
                    rep_value,
                    request_start,
                    request_count,
                    prefix,
                    tail,
                    part,
                    rest,
                    w1,
                    w2,
                    refl(true),
                ],
            )
        } else {
            g(
                self.failure_theorem(),
                [
                    raw_value,
                    rep_value,
                    request_start,
                    request_count,
                    refl(false),
                ],
            )
        };
        ds.push(theorem(
            id(4),
            equality(self.result_ty(), operation, g(id(2), [])),
            evidence,
        ));
        Ok(ds)
    }
}

#[path = "held_bytes_utf8.rs"]
pub mod utf8;
