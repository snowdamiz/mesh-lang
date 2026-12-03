//! Held constructor subset, not a general model of public ScanInput records.
//! Bytes is an independent inductive carrier of unsigned byte values. Its
//! conversion uses the existing structural List<Int> family, not a second
//! list evaluator.
use super::view::NATIVE_MAX_CAPACITY;
use super::*;

fn int_eq(a: Expr, b: Expr) -> Expr {
    e(Node::Eq(int_ty(), a, b))
}
fn int_le(a: Expr, b: Expr) -> Expr {
    p(Primitive::IntLe, vec![a, b])
}
fn byte_range(value: Expr) -> Expr {
    eq(
        and(int_le(i(0), value.clone()), int_le(value, i(255))),
        b(true),
    )
}
fn native_room(length: Expr) -> Expr {
    eq(
        and(
            int_le(i(0), length.clone()),
            p(
                Primitive::IntLt,
                vec![length, i(NATIVE_MAX_CAPACITY as i64)],
            ),
        ),
        b(true),
    )
}
fn int_transport(left: Expr, right: Expr, family: Expr, equality: Expr, evidence: Expr) -> Expr {
    e(Node::Transport(
        int_ty(),
        left,
        right,
        family,
        equality,
        evidence,
    ))
}

#[derive(Clone, Copy)]
pub struct HeldBytes {
    pub list: HeldListUniversal,
    pub owner: [u8; 32],
}

impl HeldBytes {
    fn id(self, n: u32) -> GlobalId {
        GlobalId {
            owner: self.owner,
            ordinal: n,
        }
    }
    pub fn bytes_type(self) -> Expr {
        g(self.id(0), [])
    }
    fn nil(self) -> Expr {
        g(self.id(1), [])
    }
    fn cons(self, head: Expr, range: Expr, tail: Expr) -> Expr {
        g(self.id(2), [head, range, tail])
    }
    pub fn to_list(self, raw: Expr) -> Expr {
        g(self.id(3), [raw])
    }
    pub fn length(self, raw: Expr) -> Expr {
        g(self.id(4), [raw])
    }
    pub fn convertible(self, raw: Expr) -> Expr {
        g(self.id(5), [raw])
    }
    pub fn length_theorem(self) -> GlobalId {
        self.id(8)
    }
    pub fn rep_theorem(self) -> GlobalId {
        self.id(9)
    }
    pub fn constructor_totality(self) -> GlobalId {
        self.id(10)
    }
    fn image(self, raw: Expr, list: Expr) -> Expr {
        g(self.id(11), [raw, list])
    }
    pub fn image_theorem(self) -> GlobalId {
        self.id(14)
    }

    fn raw_family(self) -> Declaration {
        Declaration::Inductive(InductiveFamily {
            id: self.id(0),
            parameters: vec![],
            indices: vec![],
            sort: 1,
            constructors: vec![
                Constructor {
                    id: self.id(1),
                    fields: vec![],
                    result: self.bytes_type(),
                },
                Constructor {
                    id: self.id(2),
                    fields: vec![int_ty(), byte_range(e(Node::Local(0))), self.bytes_type()],
                    result: self.bytes_type(),
                },
            ],
        })
    }

    // Length and conversion recurse over the same distinct typed sequence.
    // Conversion preserves each already range-checked byte as its Int word.
    fn fold(self, list: bool) -> Declaration {
        let result = if list { self.list.list_ty() } else { int_ty() };
        let branch = Scope(1).lam(int_ty(), |s, head| {
            s.lam(byte_range(s.v(head)), |s, _| {
                s.lam(self.bytes_type(), |s, _| {
                    s.lam(result.clone(), |s, tail| {
                        if list {
                            self.list.cons_value(s.v(head), s.v(tail))
                        } else {
                            inc(s.v(tail))
                        }
                    })
                })
            })
        });
        Declaration::Definition {
            id: self.id(if list { 3 } else { 4 }),
            ty: e(Node::Pi(self.bytes_type(), result.clone())),
            body: e(Node::Lam(
                self.bytes_type(),
                e(Node::Eliminate {
                    family: self.id(0),
                    kind: Elimination::Induction,
                    motive_sort: 1,
                    motive: e(Node::Lam(self.bytes_type(), result)),
                    subject: e(Node::Local(0)),
                    branches: vec![if list { self.list.nil_value() } else { i(0) }, branch],
                }),
            )),
        }
    }

    // Native List conversion has a strictly smaller capacity domain than
    // Bytes. Each cons explicitly proves room in the native list and the
    // signed non-wrapping premise of the existing Representable family.
    // Neither proof is inferred from the Bytes type.
    fn conversion_family(self) -> Declaration {
        Declaration::Inductive(InductiveFamily {
            id: self.id(5),
            parameters: vec![],
            indices: vec![self.bytes_type()],
            sort: 0,
            constructors: vec![
                Constructor {
                    id: self.id(6),
                    fields: vec![],
                    result: self.convertible(self.nil()),
                },
                Constructor {
                    id: self.id(7),
                    fields: vec![
                        int_ty(),
                        byte_range(e(Node::Local(0))),
                        self.bytes_type(),
                        self.convertible(e(Node::Local(0))),
                        native_room(self.length(e(Node::Local(1)))),
                        safe(self.length(e(Node::Local(2)))),
                    ],
                    result: self.convertible(self.cons(
                        e(Node::Local(5)),
                        e(Node::Local(4)),
                        e(Node::Local(3)),
                    )),
                },
            ],
        })
    }

    fn length_relation(self, raw: Expr) -> Expr {
        int_eq(
            self.list.length(self.to_list(raw.clone())),
            self.length(raw),
        )
    }
    fn length_proof(self) -> Declaration {
        let root = Scope(0);
        let proposition = root.pi(self.bytes_type(), |s, raw| self.length_relation(s.v(raw)));
        let evidence = root.lam(self.bytes_type(), |s, raw| {
            let branch = s.lam(int_ty(), |s, head| {
                s.lam(byte_range(s.v(head)), |s, _| {
                    s.lam(self.bytes_type(), |s, tail| {
                        s.lam(self.length_relation(s.v(tail)), |s, ih| {
                            let left = |s: Scope| self.list.length(self.to_list(s.v(tail)));
                            let right = self.length(s.v(tail));
                            int_transport(
                                left(s),
                                right,
                                s.lam(int_ty(), |s, x| int_eq(inc(left(s)), inc(s.v(x)))),
                                s.v(ih),
                                e(Node::Refl(int_ty(), inc(left(s)))),
                            )
                        })
                    })
                })
            });
            e(Node::Eliminate {
                family: self.id(0),
                kind: Elimination::Induction,
                motive_sort: 0,
                motive: s.lam(self.bytes_type(), |s, x| self.length_relation(s.v(x))),
                subject: s.v(raw),
                branches: vec![e(Node::Refl(int_ty(), i(0))), branch],
            })
        });
        theorem(self.length_theorem(), proposition, evidence)
    }

    fn representability_proof(self) -> Declaration {
        let root = Scope(0);
        let prop = root.pi(self.bytes_type(), |s, raw| {
            s.pi(self.convertible(s.v(raw)), |s, _| {
                self.list.rep(self.to_list(s.v(raw)))
            })
        });
        let evidence = root.lam(self.bytes_type(), |s, raw| {
            s.lam(self.convertible(s.v(raw)), |s, witness| {
                let branch = s.lam(int_ty(), |s, head| {
                    s.lam(byte_range(s.v(head)), |s, _| {
                        s.lam(self.bytes_type(), |s, tail| {
                            s.lam(self.convertible(s.v(tail)), |s, _| {
                                s.lam(native_room(self.length(s.v(tail))), |s, _| {
                                    s.lam(safe(self.length(s.v(tail))), |s, room| {
                                        s.lam(self.list.rep(self.to_list(s.v(tail))), |s, ih| {
                                            let left = |s: Scope| {
                                                self.list.length(self.to_list(s.v(tail)))
                                            };
                                            let right = self.length(s.v(tail));
                                            let equal = g(self.length_theorem(), [s.v(tail)]);
                                            // Transport an identity implication along the
                                            // length equation, then consume the raw room proof.
                                            let imply = int_transport(
                                                left(s),
                                                right,
                                                s.lam(int_ty(), |s, x| {
                                                    s.pi(safe(s.v(x)), |s, _| safe(left(s)))
                                                }),
                                                equal,
                                                s.lam(safe(left(s)), |s, h| s.v(h)),
                                            );
                                            let list_room = app(imply, [s.v(room)]);
                                            g(
                                                self.list.representable_cons(),
                                                [
                                                    s.v(head),
                                                    self.to_list(s.v(tail)),
                                                    s.v(ih),
                                                    list_room,
                                                ],
                                            )
                                        })
                                    })
                                })
                            })
                        })
                    })
                });
                e(Node::Eliminate {
                    family: self.id(5),
                    kind: Elimination::Induction,
                    motive_sort: 0,
                    motive: s.lam(self.bytes_type(), |s, x| {
                        s.lam(self.convertible(s.v(x)), |s, _| {
                            self.list.rep(self.to_list(s.v(x)))
                        })
                    }),
                    subject: s.v(witness),
                    branches: vec![g(self.list.representable_nil(), []), branch],
                })
            })
        });
        theorem(self.rep_theorem(), prop, evidence)
    }

    // Only this constructor subset receives the exact stored-size guard.
    // Transport the already-qualified logical-guard theorem along the
    // conversion length equality. No premise for an arbitrary record.
    fn subset_proof(self, stored: GlobalId) -> Declaration {
        let root = Scope(0);
        let result = |s: Scope, raw: Var, index: Var, size: Expr| {
            eq(
                self.list
                    .defined(g(stored, [self.to_list(s.v(raw)), s.v(index), size])),
                b(true),
            )
        };
        let proposition = root.pi(self.bytes_type(), |s, raw| {
            s.pi(self.convertible(s.v(raw)), |s, _| {
                s.pi(int_ty(), |s, index| {
                    result(s, raw, index, self.length(s.v(raw)))
                })
            })
        });
        let evidence = root.lam(self.bytes_type(), |s, raw| {
            s.lam(self.convertible(s.v(raw)), |s, witness| {
                s.lam(int_ty(), |s, index| {
                    let list = self.to_list(s.v(raw));
                    let len = self.list.length(list.clone());
                    let rep = g(self.rep_theorem(), [s.v(raw), s.v(witness)]);
                    let logical = g(
                        self.list.guarded_theorem(),
                        [list, rep, s.v(index), len.clone()],
                    );
                    int_transport(
                        len,
                        self.length(s.v(raw)),
                        s.lam(int_ty(), |s, n| result(s, raw, index, s.v(n))),
                        g(self.length_theorem(), [s.v(raw)]),
                        logical,
                    )
                })
            })
        });
        theorem(self.constructor_totality(), proposition, evidence)
    }

    // The exact byte-to-Int sequence relation: same head value and ordered
    // tail, with the byte proof attached to the source carrier.
    fn image_family(self) -> Declaration {
        Declaration::Inductive(InductiveFamily {
            id: self.id(11),
            parameters: vec![],
            indices: vec![self.bytes_type(), self.list.list_ty()],
            sort: 0,
            constructors: vec![
                Constructor {
                    id: self.id(12),
                    fields: vec![],
                    result: self.image(self.nil(), self.list.nil_value()),
                },
                Constructor {
                    id: self.id(13),
                    fields: vec![
                        int_ty(),
                        byte_range(e(Node::Local(0))),
                        self.bytes_type(),
                        self.list.list_ty(),
                        self.image(e(Node::Local(1)), e(Node::Local(0))),
                    ],
                    result: self.image(
                        self.cons(e(Node::Local(4)), e(Node::Local(3)), e(Node::Local(2))),
                        self.list.cons_value(e(Node::Local(4)), e(Node::Local(1))),
                    ),
                },
            ],
        })
    }
    fn image_proof(self) -> Declaration {
        let property = |raw: Expr| self.image(raw.clone(), self.to_list(raw));
        let root = Scope(0);
        let proposition = root.pi(self.bytes_type(), |s, raw| property(s.v(raw)));
        let evidence = root.lam(self.bytes_type(), |s, raw| {
            let branch = s.lam(int_ty(), |s, head| {
                s.lam(byte_range(s.v(head)), |s, range| {
                    s.lam(self.bytes_type(), |s, tail| {
                        s.lam(property(s.v(tail)), |s, ih| {
                            g(
                                self.id(13),
                                [
                                    s.v(head),
                                    s.v(range),
                                    s.v(tail),
                                    self.to_list(s.v(tail)),
                                    s.v(ih),
                                ],
                            )
                        })
                    })
                })
            });
            e(Node::Eliminate {
                family: self.id(0),
                kind: Elimination::Induction,
                motive_sort: 0,
                motive: s.lam(self.bytes_type(), |s, x| property(s.v(x))),
                subject: s.v(raw),
                branches: vec![g(self.id(12), []), branch],
            })
        });
        theorem(self.image_theorem(), proposition, evidence)
    }

    pub fn declarations(self, stored: GlobalId) -> Vec<Declaration> {
        vec![
            self.raw_family(),
            self.fold(true),
            self.fold(false),
            self.conversion_family(),
            self.length_proof(),
            self.representability_proof(),
            self.subset_proof(stored),
            self.image_family(),
            self.image_proof(),
        ]
    }

    // Finite evidence is bounded by Expr's existing syntax limits; do not
    // pretend arbitrary native Bytes can be reified or converted.
    pub fn reify(self, bytes: &[u8]) -> Result<(Expr, Expr), dependent::CheckError> {
        if bytes.len() as u64 > NATIVE_MAX_CAPACITY {
            return Err(dependent::CheckError::SizeLimit);
        }
        let apply = |id, args: Vec<Expr>| {
            args.into_iter()
                .try_fold(Expr::new(Node::Global(id))?, |f, a| {
                    Expr::new(Node::App(f, a))
                })
        };
        let mut raw = self.nil();
        let mut witness = g(self.id(6), []);
        let truth = refl(true);
        for byte in bytes.iter().rev() {
            let head = i(i64::from(*byte));
            witness = apply(
                self.id(7),
                vec![
                    head.clone(),
                    truth.clone(),
                    raw.clone(),
                    witness,
                    truth.clone(),
                    truth.clone(),
                ],
            )?;
            raw = apply(self.id(2), vec![head, truth.clone(), raw])?;
        }
        Ok((raw, witness))
    }
}

impl HeldBytes {
    /// Finite construction evidence. 'text' is legitimate UTF-8 supplied
    /// to the constructor; raw/list/size/length come from independently
    /// obtained observations. A String is not itself modeled here.
    pub fn observation_declarations(
        self,
        owner: [u8; 32],
        stored: GlobalId,
        text: &str,
        raw_observed: &[u8],
        list_observed: &[i64],
        size_observed: i64,
        list_length_observed: i64,
    ) -> Result<Vec<Declaration>, dependent::CheckError> {
        let id = |ordinal| GlobalId { owner, ordinal };
        let (input, _) = self.reify(text.as_bytes())?;
        let (raw, conversion) = self.reify(raw_observed)?;
        let (list, _) = super::view::LogicalWindow::owned(list_observed)
            .ok_or(dependent::CheckError::SizeLimit)?
            .structural(self.list)?;
        let input_value = g(id(0), []);
        let raw_value = g(id(1), []);
        let view = g(id(3), []);
        let size = g(id(4), []);
        let conv = g(id(2), []);
        let eq_of = |ty: Expr, a: Expr, b: Expr| e(Node::Eq(ty, a, b));
        let refl_of = |ty: Expr, x: Expr| e(Node::Refl(ty, x));
        let declarations = vec![
            Declaration::Definition {
                id: id(0),
                ty: self.bytes_type(),
                body: input,
            },
            Declaration::Definition {
                id: id(1),
                ty: self.bytes_type(),
                body: raw,
            },
            theorem(id(2), self.convertible(raw_value.clone()), conversion),
            Declaration::Definition {
                id: id(3),
                ty: self.list.list_ty(),
                body: list,
            },
            Declaration::Definition {
                id: id(4),
                ty: int_ty(),
                body: i(size_observed),
            },
            theorem(
                id(5),
                eq_of(self.bytes_type(), input_value, raw_value.clone()),
                refl_of(self.bytes_type(), raw_value.clone()),
            ),
            theorem(
                id(6),
                eq_of(
                    self.list.list_ty(),
                    self.to_list(raw_value.clone()),
                    view.clone(),
                ),
                refl_of(self.list.list_ty(), view.clone()),
            ),
            theorem(
                id(7),
                int_eq(self.length(raw_value.clone()), size.clone()),
                refl_of(int_ty(), size.clone()),
            ),
            theorem(
                id(8),
                int_eq(self.list.length(view.clone()), i(list_length_observed)),
                refl_of(int_ty(), i(list_length_observed)),
            ),
            theorem(
                id(9),
                self.list.rep(view.clone()),
                g(self.rep_theorem(), [raw_value.clone(), conv.clone()]),
            ),
            theorem(
                id(10),
                Scope(0).pi(int_ty(), |s, index| {
                    eq(
                        self.list
                            .defined(g(stored, [view.clone(), s.v(index), size.clone()])),
                        b(true),
                    )
                }),
                Scope(0).lam(int_ty(), |s, index| {
                    g(
                        self.constructor_totality(),
                        [raw_value.clone(), conv.clone(), s.v(index)],
                    )
                }),
            ),
        ];
        Ok(declarations)
    }

    /// Core syntax control: construct only a range-checked byte; callers
    /// deliberately supplying a false proof will be rejected by the kernels.
    pub fn cons_with_range(self, head: Expr, range: Expr, tail: Expr) -> Expr {
        self.cons(head, range, tail)
    }
    pub fn empty(self) -> Expr {
        self.nil()
    }
}

/// This independent arithmetic certificate proves the native builder room
/// premise implies signed room and a valid post-push length. It is separate
/// from the two-scalar-certificate structural/replay environment.
pub fn builder_prefix_arithmetic(id: GlobalId) -> Result<Declaration, String> {
    let proposition = Scope(0).pi(int_ty(), |s, n| {
        s.pi(native_room(s.v(n)), |s, _| {
            let len = s.v(n);
            let next = inc(len.clone());
            eq(
                and(
                    and(
                        int_le(i(0), len.clone()),
                        p(Primitive::IntLt, vec![len, i(i64::MAX)]),
                    ),
                    and(
                        int_le(i(0), next.clone()),
                        int_le(next.clone(), i(NATIVE_MAX_CAPACITY as i64)),
                    ),
                ),
                b(true),
            )
        })
    });
    let env = dependent::check_environment(&[], &mut budget()).map_err(|e| format!("{e:?}"))?;
    let model = env
        .scalar_obligation(&proposition, &mut budget())
        .map_err(|e| format!("{e:?}"))?;
    let Decision::Equivalent(cert) = decide(&model).map_err(|e| format!("{e:?}"))? else {
        return Err("invalid builder prefix arithmetic".into());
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

#[path = "held_bytes_slice.rs"]
pub mod slice;
