//! Held universal proof over the existing signed partial logical-list model.
//! No runtime/view projection, source premise inference, or law admission.

use crate::dependent::{
    self, Budget, Constructor, Declaration, Elimination, Expr, GlobalId, InductiveFamily, Limits,
    Node, Primitive,
};
use crate::held_list_domain::HeldListDomain;
use crate::scalar_decision::{decide, Decision};
use std::sync::Arc;

// Syntax construction only. Bindings are identified by lexical levels so the
// fixed proof templates cannot accidentally capture a different local.
#[derive(Clone, Copy)]
struct Scope(u32);
#[derive(Clone, Copy)]
struct Var(u32);
fn e(node: Node) -> Expr {
    Expr::new(node).expect("bounded held proof template")
}
fn bool_ty() -> Expr {
    e(Node::Bool)
}
fn int_ty() -> Expr {
    e(Node::Int)
}
fn b(value: bool) -> Expr {
    e(Node::BoolLit(value))
}
fn i(value: i64) -> Expr {
    e(Node::IntLit(value as u64))
}
fn p(op: Primitive, args: Vec<Expr>) -> Expr {
    e(Node::Prim(op, args))
}
fn eq(a: Expr, b: Expr) -> Expr {
    e(Node::Eq(bool_ty(), a, b))
}
fn refl(value: bool) -> Expr {
    e(Node::Refl(bool_ty(), b(value)))
}
fn app(fun: Expr, args: impl IntoIterator<Item = Expr>) -> Expr {
    args.into_iter().fold(fun, |f, x| e(Node::App(f, x)))
}
fn g(id: GlobalId, args: impl IntoIterator<Item = Expr>) -> Expr {
    app(e(Node::Global(id)), args)
}
fn not(a: Expr) -> Expr {
    p(Primitive::BoolNot, vec![a])
}
fn and(a: Expr, b: Expr) -> Expr {
    p(Primitive::BoolAnd, vec![a, b])
}
fn or(a: Expr, b: Expr) -> Expr {
    p(Primitive::BoolOr, vec![a, b])
}
fn neg(index: Expr) -> Expr {
    p(Primitive::IntLt, vec![index, i(0)])
}
fn zero(index: Expr) -> Expr {
    p(Primitive::IntEq, vec![index, i(0)])
}
fn dec(index: Expr) -> Expr {
    p(Primitive::IntSub, vec![index, i(1)])
}
fn inc(length: Expr) -> Expr {
    p(Primitive::IntAdd, vec![length, i(1)])
}
fn bad_guard(length: Expr, index: Expr) -> Expr {
    or(neg(index.clone()), p(Primitive::IntLe, vec![length, index]))
}
fn safe(length: Expr) -> Expr {
    eq(
        and(
            p(Primitive::IntLe, vec![i(0), length.clone()]),
            p(Primitive::IntLt, vec![length, i(i64::MAX)]),
        ),
        b(true),
    )
}
fn formula(negative: Expr, is_zero: Expr, tail: Expr) -> Expr {
    and(not(negative), or(is_zero, tail))
}
impl Scope {
    fn v(self, var: Var) -> Expr {
        e(Node::Local(
            self.0
                .checked_sub(var.0 + 1)
                .expect("held variable in scope"),
        ))
    }
    fn pi(self, ty: Expr, body: impl FnOnce(Scope, Var) -> Expr) -> Expr {
        e(Node::Pi(ty, body(Scope(self.0 + 1), Var(self.0))))
    }
    fn lam(self, ty: Expr, body: impl FnOnce(Scope, Var) -> Expr) -> Expr {
        e(Node::Lam(ty, body(Scope(self.0 + 1), Var(self.0))))
    }
}
fn bool_case(sort: u8, motive: Expr, subject: Expr, no: Expr, yes: Expr) -> Expr {
    e(Node::BoolEliminate {
        motive_sort: sort,
        motive,
        subject,
        on_false: no,
        on_true: yes,
    })
}
fn transport(left: Expr, right: Expr, family: Expr, equality: Expr, evidence: Expr) -> Expr {
    e(Node::Transport(
        bool_ty(),
        left,
        right,
        family,
        equality,
        evidence,
    ))
}
fn theorem(id: GlobalId, proposition: Expr, evidence: Expr) -> Declaration {
    Declaration::Theorem {
        id,
        proposition,
        evidence,
    }
}
fn budget() -> Budget {
    Budget::new(Limits::default()).unwrap()
}

#[derive(Clone, Copy)]
pub struct HeldListUniversal {
    pub domain: HeldListDomain,
    pub nil: GlobalId,
    pub cons: GlobalId,
    pub owner: [u8; 32],
}
impl HeldListUniversal {
    fn id(self, ordinal: u32) -> GlobalId {
        GlobalId {
            owner: self.owner,
            ordinal,
        }
    }
    pub fn representable(self) -> GlobalId {
        self.id(0)
    }
    pub fn representable_nil(self) -> GlobalId {
        self.id(1)
    }
    pub fn representable_cons(self) -> GlobalId {
        self.id(2)
    }
    pub fn lookup_theorem(self) -> GlobalId {
        self.id(7)
    }
    pub fn guard_premise_theorem(self) -> GlobalId {
        self.id(8)
    }
    pub fn guarded_theorem(self) -> GlobalId {
        self.id(10)
    }

    /// A synthetic held theorem target only, never an authentic source law.
    /// The versioned replay checker separately compares the regenerated full
    /// declarations and the caller's opaque checked-source identity.
    pub fn held_requirement(
        self,
        package: &str,
        module: &str,
        site: &str,
    ) -> crate::dependent_replay::DependentRequirement {
        use sha2::{Digest, Sha256};
        const STATEMENT: &str =
            "forall xs:List<Int>, rep:Representable(xs), index:Int, size:Int. defined(guarded(xs,index,size)) = true";
        crate::dependent_replay::DependentRequirement {
            theorem: self.guarded_theorem(),
            requirement: crate::replay::Requirement {
                package: package.into(),
                module: module.into(),
                function: format!("{site}_held_logical_definedness"),
                arity: 4,
                signature: STATEMENT.into(),
                access: "theorem".into(),
                requirement_digest: format!("{:x}", Sha256::digest(STATEMENT.as_bytes())),
            },
        }
    }
    fn list_ty(self) -> Expr {
        self.domain.list_type().unwrap()
    }
    fn outcome_ty(self) -> Expr {
        self.domain.outcome_type(int_ty()).unwrap()
    }
    fn nil_value(self) -> Expr {
        g(self.nil, [int_ty()])
    }
    fn cons_value(self, head: Expr, tail: Expr) -> Expr {
        g(self.cons, [int_ty(), head, tail])
    }
    fn length(self, list: Expr) -> Expr {
        self.domain.logical_length(list).unwrap()
    }
    fn lookup(self, list: Expr, index: Expr) -> Expr {
        self.domain.lookup(list, index).unwrap()
    }
    fn defined(self, outcome: Expr) -> Expr {
        self.domain.defined(outcome).unwrap()
    }
    fn missing(self) -> Expr {
        self.domain.missing(int_ty()).unwrap()
    }
    fn present(self, value: Expr) -> Expr {
        self.domain.present(int_ty(), value).unwrap()
    }
    fn choose(self, guard: Expr, no: Expr, yes: Expr) -> Expr {
        bool_case(
            1,
            Scope(0).lam(bool_ty(), |_, _| self.outcome_ty()),
            guard,
            no,
            yes,
        )
    }
    pub fn rep(self, list: Expr) -> Expr {
        g(self.representable(), [list])
    }
    fn ok(self, list: Expr, index: Expr) -> Expr {
        not(bad_guard(self.length(list), index))
    }
    fn relation(self, list: Expr, index: Expr) -> Expr {
        eq(
            self.defined(self.lookup(list.clone(), index.clone())),
            self.ok(list, index),
        )
    }
    fn induction_property(self, s: Scope, list: Var) -> Expr {
        s.pi(int_ty(), |s, index| self.relation(s.v(list), s.v(index)))
    }

    // Rep(xs) is constructive: each cons requires a representable tail AND
    // explicit room to add one in signed Int, not an assumed length equality.
    fn representability(self) -> Declaration {
        Declaration::Inductive(InductiveFamily {
            id: self.representable(),
            parameters: vec![],
            indices: vec![self.list_ty()],
            sort: 0,
            constructors: vec![
                Constructor {
                    id: self.representable_nil(),
                    fields: vec![],
                    result: self.rep(self.nil_value()),
                },
                Constructor {
                    id: self.representable_cons(),
                    fields: vec![
                        int_ty(),
                        self.list_ty(),
                        self.rep(e(Node::Local(0))),
                        safe(self.length(e(Node::Local(1)))),
                    ],
                    result: self.rep(self.cons_value(e(Node::Local(3)), e(Node::Local(2)))),
                },
            ],
        })
    }

    fn scalar(self, id: GlobalId, proposition: Expr) -> Result<Declaration, String> {
        let env = dependent::check_environment(&[], &mut budget()).map_err(|e| format!("{e:?}"))?;
        let model = env
            .scalar_obligation(&proposition, &mut budget())
            .map_err(|e| format!("{e:?}"))?;
        let Decision::Equivalent(cert) = decide(&model).map_err(|e| format!("{e:?}"))? else {
            return Err("held signed lemma is not valid".into());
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
    fn scalar_lemmas(self) -> Result<Vec<Declaration>, String> {
        let root = Scope(0);
        let base = root.pi(int_ty(), |s, index| {
            eq(b(false), not(bad_guard(i(0), s.v(index))))
        });
        let step = root.pi(int_ty(), |s, n| {
            s.pi(int_ty(), |s, index| {
                s.pi(safe(s.v(n)), |s, _| {
                    let idx = s.v(index);
                    let len = s.v(n);
                    eq(
                        formula(
                            neg(idx.clone()),
                            zero(idx.clone()),
                            not(bad_guard(len.clone(), dec(idx.clone()))),
                        ),
                        not(bad_guard(inc(len), idx)),
                    )
                })
            })
        });
        Ok(vec![
            self.scalar(self.id(3), base)?,
            self.scalar(self.id(4), step)?,
        ])
    }

    fn transitivity(self) -> Declaration {
        let root = Scope(0);
        let prop = root.pi(bool_ty(), |s, a| {
            s.pi(bool_ty(), |s, bv| {
                s.pi(bool_ty(), |s, c| {
                    s.pi(eq(s.v(a), s.v(bv)), |s, _| {
                        s.pi(eq(s.v(bv), s.v(c)), |s, _| eq(s.v(a), s.v(c)))
                    })
                })
            })
        });
        let proof = root.lam(bool_ty(), |s, a| {
            s.lam(bool_ty(), |s, bv| {
                s.lam(bool_ty(), |s, c| {
                    s.lam(eq(s.v(a), s.v(bv)), |s, ab| {
                        s.lam(eq(s.v(bv), s.v(c)), |s, bc| {
                            transport(
                                s.v(bv),
                                s.v(c),
                                s.lam(bool_ty(), |s, x| eq(s.v(a), s.v(x))),
                                s.v(bc),
                                s.v(ab),
                            )
                        })
                    })
                })
            })
        });
        theorem(self.id(5), prop, proof)
    }

    fn selected_value(self, negative: Expr, is_zero: Expr, outcome: Expr, head: Expr) -> Expr {
        self.choose(
            negative,
            self.choose(is_zero, outcome, self.present(head)),
            self.missing(),
        )
    }
    fn selected_prop(self, negative: Expr, is_zero: Expr, outcome: Expr, head: Expr) -> Expr {
        eq(
            self.defined(self.selected_value(
                negative.clone(),
                is_zero.clone(),
                outcome.clone(),
                head,
            )),
            formula(negative, is_zero, self.defined(outcome)),
        )
    }
    fn outcome_branch(
        self,
        s: Scope,
        negative: Var,
        is_zero: Var,
        head: Var,
        value: Option<Var>,
    ) -> Expr {
        let outcome = |s: Scope| match value {
            Some(v) => self.present(s.v(v)),
            None => self.missing(),
        };
        let motive = s.lam(bool_ty(), |s, n| {
            self.selected_prop(s.v(n), s.v(is_zero), outcome(s), s.v(head))
        });
        let branch = |n: bool| {
            bool_case(
                0,
                s.lam(bool_ty(), |s, z| {
                    self.selected_prop(b(n), s.v(z), outcome(s), s.v(head))
                }),
                s.v(is_zero),
                refl(!n && value.is_some()),
                refl(!n),
            )
        };
        bool_case(0, motive, s.v(negative), branch(false), branch(true))
    }
    fn conditional_lemma(self) -> Declaration {
        let root = Scope(0);
        let proposition = root.pi(bool_ty(), |s, n| {
            s.pi(bool_ty(), |s, z| {
                s.pi(self.outcome_ty(), |s, r| {
                    s.pi(int_ty(), |s, h| {
                        self.selected_prop(s.v(n), s.v(z), s.v(r), s.v(h))
                    })
                })
            })
        });
        let evidence = root.lam(bool_ty(), |s, n| {
            s.lam(bool_ty(), |s, z| {
                s.lam(self.outcome_ty(), |s, r| {
                    s.lam(int_ty(), |s, h| {
                        e(Node::Eliminate {
                            family: self.domain.outcome,
                            kind: Elimination::Case,
                            motive_sort: 0,
                            motive: s.lam(self.outcome_ty(), |s, rr| {
                                self.selected_prop(s.v(n), s.v(z), s.v(rr), s.v(h))
                            }),
                            subject: s.v(r),
                            branches: vec![
                                self.outcome_branch(s, n, z, h, None),
                                s.lam(int_ty(), |s, v| self.outcome_branch(s, n, z, h, Some(v))),
                            ],
                        })
                    })
                })
            })
        });
        theorem(self.id(6), proposition, evidence)
    }

    fn proof_by_representable(self) -> Declaration {
        let root = Scope(0);
        let proposition = root.pi(self.list_ty(), |s, xs| {
            s.pi(self.rep(s.v(xs)), |s, _| self.induction_property(s, xs))
        });
        let evidence = root.lam(self.list_ty(), |s, xs| {
            s.lam(self.rep(s.v(xs)), |s, rep| {
                let motive = s.lam(self.list_ty(), |s, list| {
                    s.lam(self.rep(s.v(list)), |s, _| self.induction_property(s, list))
                });
                let cons_branch = s.lam(int_ty(), |s, head| {
                    s.lam(self.list_ty(), |s, tail| {
                        s.lam(self.rep(s.v(tail)), |s, _| {
                            s.lam(safe(self.length(s.v(tail))), |s, safe_tail| {
                                s.lam(self.induction_property(s, tail), |s, ih| {
                                    s.lam(int_ty(), |s, index| {
                                        let list = |s: Scope| self.cons_value(s.v(head), s.v(tail));
                                        let tail_result =
                                            |s: Scope| self.lookup(s.v(tail), dec(s.v(index)));
                                        let left = |s: Scope| {
                                            self.defined(self.lookup(list(s), s.v(index)))
                                        };
                                        let middle = |s: Scope| {
                                            formula(
                                                neg(s.v(index)),
                                                zero(s.v(index)),
                                                self.ok(s.v(tail), dec(s.v(index))),
                                            )
                                        };
                                        let first = g(
                                            self.id(6),
                                            [
                                                neg(s.v(index)),
                                                zero(s.v(index)),
                                                tail_result(s),
                                                s.v(head),
                                            ],
                                        );
                                        let rewritten = transport(
                                            self.defined(tail_result(s)),
                                            self.ok(s.v(tail), dec(s.v(index))),
                                            s.lam(bool_ty(), |s, x| {
                                                eq(
                                                    left(s),
                                                    formula(
                                                        neg(s.v(index)),
                                                        zero(s.v(index)),
                                                        s.v(x),
                                                    ),
                                                )
                                            }),
                                            app(s.v(ih), [dec(s.v(index))]),
                                            first,
                                        );
                                        let scalar = g(
                                            self.id(4),
                                            [self.length(s.v(tail)), s.v(index), s.v(safe_tail)],
                                        );
                                        g(
                                            self.id(5),
                                            [
                                                left(s),
                                                middle(s),
                                                self.ok(list(s), s.v(index)),
                                                rewritten,
                                                scalar,
                                            ],
                                        )
                                    })
                                })
                            })
                        })
                    })
                });
                e(Node::Eliminate {
                    family: self.representable(),
                    kind: Elimination::Induction,
                    motive_sort: 0,
                    motive,
                    subject: s.v(rep),
                    branches: vec![e(Node::Global(self.id(3))), cons_branch],
                })
            })
        });
        theorem(self.lookup_theorem(), proposition, evidence)
    }

    fn guard_premise(self) -> Declaration {
        let root = Scope(0);
        let premise = |s: Scope, xs: Var, index: Var| {
            eq(bad_guard(self.length(s.v(xs)), s.v(index)), b(false))
        };
        let left = |s: Scope, xs: Var, index: Var| self.defined(self.lookup(s.v(xs), s.v(index)));
        let proposition = root.pi(self.list_ty(), |s, xs| {
            s.pi(self.rep(s.v(xs)), |s, _| {
                s.pi(int_ty(), |s, index| {
                    s.pi(premise(s, xs, index), |s, _| {
                        eq(left(s, xs, index), b(true))
                    })
                })
            })
        });
        let evidence = root.lam(self.list_ty(), |s, xs| {
            s.lam(self.rep(s.v(xs)), |s, rep| {
                s.lam(int_ty(), |s, index| {
                    s.lam(premise(s, xs, index), |s, h| {
                        transport(
                            bad_guard(self.length(s.v(xs)), s.v(index)),
                            b(false),
                            s.lam(bool_ty(), |s, x| eq(left(s, xs, index), not(s.v(x)))),
                            s.v(h),
                            g(self.lookup_theorem(), [s.v(xs), s.v(rep), s.v(index)]),
                        )
                    })
                })
            })
        });
        theorem(self.guard_premise_theorem(), proposition, evidence)
    }

    fn selected_guard_lemma(self, fallback: i64) -> Declaration {
        let root = Scope(0);
        let premise = |s: Scope, guard: Var, r: Var| eq(self.defined(s.v(r)), not(s.v(guard)));
        let result = |s: Scope, guard: Var, r: Var| {
            eq(
                self.defined(self.choose(s.v(guard), s.v(r), self.present(i(fallback)))),
                b(true),
            )
        };
        let proposition = root.pi(bool_ty(), |s, guard| {
            s.pi(self.outcome_ty(), |s, r| {
                s.pi(premise(s, guard, r), |s, _| result(s, guard, r))
            })
        });
        let evidence = root.lam(bool_ty(), |s, guard| {
            s.lam(self.outcome_ty(), |s, r| {
                bool_case(
                    0,
                    s.lam(bool_ty(), |s, g| {
                        s.pi(premise(s, g, r), |s, _| result(s, g, r))
                    }),
                    s.v(guard),
                    s.lam(eq(self.defined(s.v(r)), b(true)), |s, h| s.v(h)),
                    s.lam(eq(self.defined(s.v(r)), b(false)), |_, _| refl(true)),
                )
            })
        });
        theorem(self.id(9), proposition, evidence)
    }

    fn guarded(self, operation: GlobalId, fallback: i64) -> Vec<Declaration> {
        let root = Scope(0);
        let proposition = root.pi(self.list_ty(), |s, xs| {
            s.pi(self.rep(s.v(xs)), |s, _| {
                s.pi(int_ty(), |s, index| {
                    s.pi(int_ty(), |s, size| {
                        eq(
                            self.defined(g(operation, [s.v(xs), s.v(index), s.v(size)])),
                            b(true),
                        )
                    })
                })
            })
        });
        let evidence = root.lam(self.list_ty(), |s, xs| {
            s.lam(self.rep(s.v(xs)), |s, rep| {
                s.lam(int_ty(), |s, index| {
                    s.lam(int_ty(), |s, _| {
                        g(
                            self.id(9),
                            [
                                bad_guard(self.length(s.v(xs)), s.v(index)),
                                self.lookup(s.v(xs), s.v(index)),
                                g(self.lookup_theorem(), [s.v(xs), s.v(rep), s.v(index)]),
                            ],
                        )
                    })
                })
            })
        });
        vec![
            self.selected_guard_lemma(fallback),
            theorem(self.guarded_theorem(), proposition, evidence),
        ]
    }

    /// Append after the actual structural list and held partial domain/guarded
    /// operation definitions. Both kernels must check the resulting syntax.
    pub fn declarations(
        self,
        guarded_operation: GlobalId,
        fallback: i64,
    ) -> Result<Vec<Declaration>, String> {
        let mut ds = vec![self.representability()];
        ds.extend(self.scalar_lemmas()?);
        ds.extend([
            self.transitivity(),
            self.conditional_lemma(),
            self.proof_by_representable(),
            self.guard_premise(),
        ]);
        ds.extend(self.guarded(guarded_operation, fallback));
        Ok(ds)
    }
}

#[path = "held_list_view.rs"]
pub mod view;

#[path = "held_bytes_construction.rs"]
pub mod bytes;

#[path = "held_scan_while.rs"]
pub mod scan;
