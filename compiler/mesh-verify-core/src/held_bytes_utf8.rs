//! Held UTF-8 image refinement only. The structural checker recognizes
//! canonical UTF-8 using a finite continuation-state grammar over existing
//! Bytes. StringImage is the exact encoded image of the qualified ground
//! StringValue boundary, not a new general String evaluator or scalar sort.
//! No theorem about native allocation/heap closure or Rust decoder completeness.
use super::*;

#[path = "held_utf8_string_value.rs"]
mod string_value;
pub use string_value::StringValue;

pub const INVALID_UTF8: &str = "invalid utf-8";

const ACCEPT: i64 = 0;
const NEED_1: i64 = 1;
const NEED_2: i64 = 2;
const NEED_3: i64 = 3;
const AFTER_E0: i64 = 4;
const AFTER_ED: i64 = 5;
const AFTER_F0: i64 = 6;
const AFTER_F4: i64 = 7;
const REJECT: i64 = 8;

fn in_range(value: Expr, low: i64, high: i64) -> Expr {
    and(int_le(i(low), value.clone()), int_le(value, i(high)))
}
#[derive(Clone, Copy)]
pub struct HeldUtf8 {
    pub bytes: HeldBytes,
    pub owner: [u8; 32],
}

impl HeldUtf8 {
    fn id(self, ordinal: u32) -> GlobalId {
        GlobalId {
            owner: self.owner,
            ordinal,
        }
    }
    fn raw_ty(self) -> Expr {
        self.bytes.bytes_type()
    }
    fn scan(self, raw: Expr, state: Expr) -> Expr {
        g(self.id(1), [raw, state])
    }
    pub fn valid(self, raw: Expr) -> Expr {
        self.scan(raw, self.state(ACCEPT))
    }
    fn image_ty(self) -> Expr {
        g(self.id(2), [])
    }
    fn image(self, raw: Expr, witness: Expr) -> Expr {
        g(self.id(3), [raw, witness])
    }
    pub fn result_ty(self) -> Expr {
        g(self.id(4), [])
    }
    fn ok(self, image: Expr) -> Expr {
        g(self.id(5), [image])
    }
    fn err(self, image: Expr) -> Expr {
        g(self.id(6), [image])
    }
    fn encode(self, image: Expr) -> Expr {
        g(self.id(7), [image])
    }
    fn select(self, raw: Expr, tag: Expr, witness: Expr) -> Expr {
        g(self.id(8), [raw, tag, witness])
    }
    pub fn operation(self, raw: Expr) -> Expr {
        g(self.id(9), [raw])
    }
    fn is_ok(self, result: Expr) -> Expr {
        g(self.id(10), [result])
    }
    pub fn roundtrip_theorem(self) -> GlobalId {
        self.id(11)
    }
    pub fn success_theorem(self) -> GlobalId {
        self.id(12)
    }
    pub fn failure_theorem(self) -> GlobalId {
        self.id(13)
    }
    pub fn classification_theorem(self) -> GlobalId {
        self.id(15)
    }

    pub fn operation_image_theorem(self) -> GlobalId {
        self.id(31)
    }
    fn observation_ty(self) -> Expr {
        g(self.id(26), [])
    }
    fn observation(self, valid: bool, payload: Expr) -> Expr {
        g(self.id(if valid { 27 } else { 28 }), [payload])
    }
    fn encode_result(self, result: Expr) -> Expr {
        g(self.id(29), [result])
    }
    fn expected_image(self, raw: Expr, valid: Expr) -> Expr {
        let error = self.reify(INVALID_UTF8.as_bytes()).unwrap();
        bool_case(
            1,
            e(Node::Lam(bool_ty(), self.observation_ty())),
            valid,
            self.observation(false, error),
            self.observation(true, raw),
        )
    }
    // No allocation or signed length arithmetic occurs in decode. The logical
    // theorem ranges over finite Bytes; native reification below is bounded.
    pub fn reify(self, values: &[u8]) -> Result<Expr, dependent::CheckError> {
        if values.len() as u128 > i64::MAX as u128 {
            return Err(dependent::CheckError::SizeLimit);
        }
        values
            .iter()
            .rev()
            .try_fold(self.bytes.nil(), |tail, &byte| {
                apply_checked(self.bytes.id(2), vec![i(i64::from(byte)), refl(true), tail])
            })
    }
    fn string_image(self, value: StringValue<'_>) -> Result<Expr, dependent::CheckError> {
        apply_checked(self.id(3), vec![self.reify(value.as_bytes())?, refl(true)])
    }
    fn exact_error(self) -> Expr {
        self.err(
            self.string_image(StringValue::from_str(INVALID_UTF8))
                .unwrap(),
        )
    }

    fn state_ty(self) -> Expr {
        g(self.id(16), [])
    }
    fn state(self, ordinal: i64) -> Expr {
        g(self.id(17 + ordinal as u32), [])
    }
    fn state_family(self) -> Declaration {
        Declaration::Inductive(InductiveFamily {
            id: self.id(16),
            parameters: vec![],
            indices: vec![],
            sort: 1,
            constructors: (ACCEPT..=REJECT)
                .map(|ordinal| Constructor {
                    id: self.id(17 + ordinal as u32),
                    fields: vec![],
                    result: self.state_ty(),
                })
                .collect(),
        })
    }
    fn state_case(self, result: Expr, state: Expr, branches: Vec<Expr>) -> Expr {
        e(Node::Eliminate {
            family: self.id(16),
            kind: Elimination::Case,
            motive_sort: 1,
            motive: e(Node::Lam(self.state_ty(), result)),
            subject: state,
            branches,
        })
    }
    fn choose_state(self, guard: Expr, yes: Expr, no: Expr) -> Expr {
        bool_case(1, e(Node::Lam(bool_ty(), self.state_ty())), guard, no, yes)
    }
    // End-of-input accepts only at a scalar boundary. A constructor case
    // evaluates the previous state once, rather than duplicating its reduction.
    fn transition_def(self) -> Declaration {
        let body = Scope(0).lam(self.state_ty(), |s, state| {
            s.lam(int_ty(), |s, byte| {
                let lead = [
                    (0, 0x7f, ACCEPT),
                    (0xc2, 0xdf, NEED_1),
                    (0xe0, 0xe0, AFTER_E0),
                    (0xe1, 0xec, NEED_2),
                    (0xed, 0xed, AFTER_ED),
                    (0xee, 0xef, NEED_2),
                    (0xf0, 0xf0, AFTER_F0),
                    (0xf1, 0xf3, NEED_3),
                    (0xf4, 0xf4, AFTER_F4),
                ]
                .into_iter()
                .rev()
                .fold(self.state(REJECT), |no, (lo, hi, next)| {
                    self.choose_state(in_range(s.v(byte), lo, hi), self.state(next), no)
                });
                let mut branches = vec![lead];
                branches.extend(
                    [
                        (0x80, 0xbf, ACCEPT),
                        (0x80, 0xbf, NEED_1),
                        (0x80, 0xbf, NEED_2),
                        (0xa0, 0xbf, NEED_1),
                        (0x80, 0x9f, NEED_1),
                        (0x90, 0xbf, NEED_2),
                        (0x80, 0x8f, NEED_2),
                    ]
                    .into_iter()
                    .map(|(lo, hi, next)| {
                        self.choose_state(
                            in_range(s.v(byte), lo, hi),
                            self.state(next),
                            self.state(REJECT),
                        )
                    }),
                );
                branches.push(self.state(REJECT));
                self.state_case(self.state_ty(), s.v(state), branches)
            })
        });
        Declaration::Definition {
            id: self.id(0),
            ty: e(Node::Pi(
                self.state_ty(),
                e(Node::Pi(int_ty(), self.state_ty())),
            )),
            body,
        }
    }
    fn scan_def(self) -> Declaration {
        let state_fn = e(Node::Pi(self.state_ty(), bool_ty()));
        let branch = Scope(1).lam(int_ty(), |s, head| {
            s.lam(byte_range(s.v(head)), |s, _| {
                s.lam(self.raw_ty(), |s, _| {
                    s.lam(state_fn.clone(), |s, ih| {
                        s.lam(self.state_ty(), |s, state| {
                            app(s.v(ih), [g(self.id(0), [s.v(state), s.v(head)])])
                        })
                    })
                })
            })
        });
        Declaration::Definition {
            id: self.id(1),
            ty: e(Node::Pi(self.raw_ty(), state_fn.clone())),
            body: e(Node::Lam(
                self.raw_ty(),
                e(Node::Eliminate {
                    family: self.bytes.id(0),
                    kind: Elimination::Induction,
                    motive_sort: 1,
                    motive: e(Node::Lam(self.raw_ty(), state_fn)),
                    subject: e(Node::Local(0)),
                    branches: vec![
                        Scope(0).lam(self.state_ty(), |s, state| {
                            self.state_case(
                                bool_ty(),
                                s.v(state),
                                (ACCEPT..=REJECT).map(|n| b(n == ACCEPT)).collect(),
                            )
                        }),
                        branch,
                    ],
                }),
            )),
        }
    }

    fn families(self) -> [Declaration; 2] {
        [
            Declaration::Inductive(InductiveFamily {
                id: self.id(2),
                parameters: vec![],
                indices: vec![],
                sort: 1,
                constructors: vec![Constructor {
                    id: self.id(3),
                    fields: vec![self.raw_ty(), eq(self.valid(e(Node::Local(0))), b(true))],
                    result: self.image_ty(),
                }],
            }),
            Declaration::Inductive(InductiveFamily {
                id: self.id(4),
                parameters: vec![],
                indices: vec![],
                sort: 1,
                constructors: (5..=6)
                    .map(|ordinal| Constructor {
                        id: self.id(ordinal),
                        fields: vec![self.image_ty()],
                        result: self.result_ty(),
                    })
                    .collect(),
            }),
        ]
    }
    fn encode_def(self) -> Declaration {
        Declaration::Definition {
            id: self.id(7),
            ty: e(Node::Pi(self.image_ty(), self.raw_ty())),
            body: Scope(0).lam(self.image_ty(), |s, value| {
                e(Node::Eliminate {
                    family: self.id(2),
                    kind: Elimination::Case,
                    motive_sort: 1,
                    motive: s.lam(self.image_ty(), |_, _| self.raw_ty()),
                    subject: s.v(value),
                    branches: vec![s.lam(self.raw_ty(), |s, raw| {
                        s.lam(eq(self.valid(s.v(raw)), b(true)), |s, _| s.v(raw))
                    })],
                })
            }),
        }
    }
    fn select_def(self) -> Declaration {
        let ty = Scope(0).pi(self.raw_ty(), |s, raw| {
            s.pi(bool_ty(), |s, tag| {
                e(Node::Pi(
                    eq(self.valid(s.v(raw)), s.v(tag)),
                    self.result_ty(),
                ))
            })
        });
        let body = Scope(0).lam(self.raw_ty(), |s, raw| {
            s.lam(bool_ty(), |s, tag| {
                bool_case(
                    1,
                    s.lam(bool_ty(), |s, t| {
                        e(Node::Pi(eq(self.valid(s.v(raw)), s.v(t)), self.result_ty()))
                    }),
                    s.v(tag),
                    s.lam(eq(self.valid(s.v(raw)), b(false)), |_, _| {
                        self.exact_error()
                    }),
                    s.lam(eq(self.valid(s.v(raw)), b(true)), |s, h| {
                        self.ok(self.image(s.v(raw), s.v(h)))
                    }),
                )
            })
        });
        Declaration::Definition {
            id: self.id(8),
            ty,
            body,
        }
    }
    fn operation_def(self) -> Declaration {
        Declaration::Definition {
            id: self.id(9),
            ty: e(Node::Pi(self.raw_ty(), self.result_ty())),
            body: Scope(0).lam(self.raw_ty(), |s, raw| {
                let valid = self.valid(s.v(raw));
                self.select(s.v(raw), valid.clone(), reflexive(bool_ty(), valid))
            }),
        }
    }
    fn is_ok_def(self) -> Declaration {
        Declaration::Definition {
            id: self.id(10),
            ty: e(Node::Pi(self.result_ty(), bool_ty())),
            body: Scope(0).lam(self.result_ty(), |s, result| {
                e(Node::Eliminate {
                    family: self.id(4),
                    kind: Elimination::Case,
                    motive_sort: 1,
                    motive: s.lam(self.result_ty(), |_, _| bool_ty()),
                    subject: s.v(result),
                    branches: vec![
                        e(Node::Lam(self.image_ty(), b(true))),
                        e(Node::Lam(self.image_ty(), b(false))),
                    ],
                })
            }),
        }
    }
    fn selected(self, valid: bool, body: impl Fn(Scope, Var, Var) -> Expr, lambda: bool) -> Expr {
        let mut t = Telescope::new(Scope(0));
        let raw = t.bind(self.raw_ty());
        let witness = t.bind(eq(self.valid(t.v(raw)), b(valid)));
        let result = body(t.scope, raw, witness);
        t.finish(result, lambda)
    }
    fn roundtrip(self) -> Declaration {
        theorem(
            self.roundtrip_theorem(),
            self.selected(
                true,
                |s, raw, h| {
                    equality(
                        self.raw_ty(),
                        self.encode(self.image(s.v(raw), s.v(h))),
                        s.v(raw),
                    )
                },
                false,
            ),
            self.selected(true, |s, raw, _| reflexive(self.raw_ty(), s.v(raw)), true),
        )
    }
    fn selected_result(self, valid: bool) -> Declaration {
        let expected = |s: Scope, raw: Var, h: Var| {
            if valid {
                self.ok(self.image(s.v(raw), s.v(h)))
            } else {
                self.exact_error()
            }
        };
        theorem(
            if valid {
                self.success_theorem()
            } else {
                self.failure_theorem()
            },
            self.selected(
                valid,
                |s, raw, h| {
                    equality(
                        self.result_ty(),
                        self.select(s.v(raw), b(valid), s.v(h)),
                        expected(s, raw, h),
                    )
                },
                false,
            ),
            self.selected(
                valid,
                |s, raw, h| reflexive(self.result_ty(), expected(s, raw, h)),
                true,
            ),
        )
    }
    fn selected_classification(self) -> Declaration {
        let prop = |s: Scope, raw: Var, tag: Expr| {
            s.pi(eq(self.valid(s.v(raw)), tag.clone()), |s, h| {
                let tag = shift(&tag);
                eq(self.is_ok(self.select(s.v(raw), tag.clone(), s.v(h))), tag)
            })
        };
        theorem(
            self.id(14),
            Scope(0).pi(self.raw_ty(), |s, raw| {
                s.pi(bool_ty(), |s, tag| prop(s, raw, s.v(tag)))
            }),
            Scope(0).lam(self.raw_ty(), |s, raw| {
                s.lam(bool_ty(), |s, tag| {
                    bool_case(
                        0,
                        s.lam(bool_ty(), |s, t| prop(s, raw, s.v(t))),
                        s.v(tag),
                        s.lam(eq(self.valid(s.v(raw)), b(false)), |_, _| refl(false)),
                        s.lam(eq(self.valid(s.v(raw)), b(true)), |_, _| refl(true)),
                    )
                })
            }),
        )
    }
    fn classification(self) -> Declaration {
        theorem(
            self.classification_theorem(),
            Scope(0).pi(self.raw_ty(), |s, raw| {
                eq(self.is_ok(self.operation(s.v(raw))), self.valid(s.v(raw)))
            }),
            Scope(0).lam(self.raw_ty(), |s, raw| {
                let valid = self.valid(s.v(raw));
                g(
                    self.id(14),
                    [s.v(raw), valid.clone(), reflexive(bool_ty(), valid)],
                )
            }),
        )
    }
    // Erase proof witnesses, not variants or bytes. This is a typed observation
    // of Result<String,String>, not a general Bytes/String equivalence.
    fn image_result_declarations(self) -> [Declaration; 4] {
        let family = Declaration::Inductive(InductiveFamily {
            id: self.id(26),
            parameters: vec![],
            indices: vec![],
            sort: 1,
            constructors: (27..=28)
                .map(|ordinal| Constructor {
                    id: self.id(ordinal),
                    fields: vec![self.raw_ty()],
                    result: self.observation_ty(),
                })
                .collect(),
        });
        let encode = Declaration::Definition {
            id: self.id(29),
            ty: e(Node::Pi(self.result_ty(), self.observation_ty())),
            body: Scope(0).lam(self.result_ty(), |s, result| {
                e(Node::Eliminate {
                    family: self.id(4),
                    kind: Elimination::Case,
                    motive_sort: 1,
                    motive: s.lam(self.result_ty(), |_, _| self.observation_ty()),
                    subject: s.v(result),
                    branches: [true, false]
                        .into_iter()
                        .map(|tag| {
                            s.lam(self.image_ty(), |s, value| {
                                self.observation(tag, self.encode(s.v(value)))
                            })
                        })
                        .collect(),
                })
            }),
        };
        let prop = |s: Scope, raw: Var, tag: Expr| {
            s.pi(eq(self.valid(s.v(raw)), tag.clone()), |s, h| {
                let tag = shift(&tag);
                equality(
                    self.observation_ty(),
                    self.encode_result(self.select(s.v(raw), tag.clone(), s.v(h))),
                    self.expected_image(s.v(raw), tag),
                )
            })
        };
        let selected = theorem(
            self.id(30),
            Scope(0).pi(self.raw_ty(), |s, raw| {
                s.pi(bool_ty(), |s, tag| prop(s, raw, s.v(tag)))
            }),
            Scope(0).lam(self.raw_ty(), |s, raw| {
                s.lam(bool_ty(), |s, tag| {
                    bool_case(
                        0,
                        s.lam(bool_ty(), |s, t| prop(s, raw, s.v(t))),
                        s.v(tag),
                        s.lam(eq(self.valid(s.v(raw)), b(false)), |s, _| {
                            reflexive(
                                self.observation_ty(),
                                self.expected_image(s.v(raw), b(false)),
                            )
                        }),
                        s.lam(eq(self.valid(s.v(raw)), b(true)), |s, _| {
                            reflexive(
                                self.observation_ty(),
                                self.expected_image(s.v(raw), b(true)),
                            )
                        }),
                    )
                })
            }),
        );
        let actual = theorem(
            self.operation_image_theorem(),
            Scope(0).pi(self.raw_ty(), |s, raw| {
                equality(
                    self.observation_ty(),
                    self.encode_result(self.operation(s.v(raw))),
                    self.expected_image(s.v(raw), self.valid(s.v(raw))),
                )
            }),
            Scope(0).lam(self.raw_ty(), |s, raw| {
                let valid = self.valid(s.v(raw));
                g(
                    self.id(30),
                    [s.v(raw), valid.clone(), reflexive(bool_ty(), valid)],
                )
            }),
        );
        [family, encode, selected, actual]
    }
    pub fn declarations(self) -> Vec<Declaration> {
        let mut ds = vec![
            self.bytes.raw_family(),
            self.state_family(),
            self.transition_def(),
            self.scan_def(),
        ];
        ds.extend(self.families());
        ds.extend([
            self.encode_def(),
            self.select_def(),
            self.operation_def(),
            self.is_ok_def(),
            self.roundtrip(),
            self.selected_result(true),
            self.selected_result(false),
            self.selected_classification(),
            self.classification(),
        ]);
        ds.extend(self.image_result_declarations());
        ds
    }
    /// The observed variant and payload are independently supplied; both
    /// kernels check exact equality to the structural operation. The carrier
    /// accepts only the already-qualified validated, byte-exact StringValue.
    pub fn observation_declarations(
        self,
        owner: [u8; 32],
        input: &[u8],
        observed: Result<StringValue<'_>, StringValue<'_>>,
    ) -> Result<Vec<Declaration>, dependent::CheckError> {
        let id = |ordinal| GlobalId { owner, ordinal };
        let raw = self.reify(input)?;
        let value = match observed {
            Ok(s) => self.ok(self.string_image(s)?),
            Err(s) => self.err(self.string_image(s)?),
        };
        Ok(vec![
            Declaration::Definition {
                id: id(0),
                ty: self.raw_ty(),
                body: raw,
            },
            Declaration::Definition {
                id: id(1),
                ty: self.result_ty(),
                body: value,
            },
            theorem(
                id(2),
                equality(self.result_ty(), self.operation(g(id(0), [])), g(id(1), [])),
                reflexive(self.result_ty(), g(id(1), [])),
            ),
        ])
    }
}
