//! Held foundation for ordinary, live List<Int> construction and logical views.
//! Never dereferences a native pointer or claims a layout is well formed from
//! a type. The checked written prefix supplied by a construction is a premise.

use super::*;

/// Exact bound of native alloc_list's owned capacity in the reviewed runtime.
/// The source-bound control also pins the owning implementation.
pub const NATIVE_MAX_CAPACITY: u64 = (1 << 31) - 1;

/// A window into the initialized prefix of an owned backing buffer. This is
/// not the parent's own logical length (append may write beyond that length).
/// The backing's liveness, initialization and Int slot identity are external
/// premises; a raw pointer is not a way to create this type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogicalWindow<'a> {
    written: &'a [i64],
    capacity: u64,
    offset: u64,
    length: u64,
}

impl<'a> LogicalWindow<'a> {
    pub fn checked(written: &'a [i64], capacity: u64, offset: u64, length: u64) -> Option<Self> {
        let written_len = u64::try_from(written.len()).ok()?;
        if capacity > NATIVE_MAX_CAPACITY
            || written_len > capacity
            || offset > written_len
            || length > written_len - offset
        {
            return None;
        }
        Some(Self {
            written,
            capacity,
            offset,
            length,
        })
    }

    pub fn owned(values: &'a [i64]) -> Option<Self> {
        let length = u64::try_from(values.len()).ok()?;
        Self::checked(values, length, 0, length)
    }

    pub fn offset(self) -> u64 {
        self.offset
    }
    pub fn length(self) -> i64 {
        self.length as i64
    }
    pub fn values(self) -> &'a [i64] {
        &self.written[self.offset as usize..(self.offset + self.length) as usize]
    }

    // Native drop flattens a view with offset+skip. Its clamp is signed before
    // conversion to unsigned. The end of the window remains unchanged.
    pub fn drop(self, count: i64) -> Self {
        let skip = (count.max(0) as u64).min(self.length);
        Self::checked(
            self.written,
            self.capacity,
            self.offset + skip,
            self.length - skip,
        )
        .expect("checked subwindow")
    }

    pub fn tail(self) -> Option<Self> {
        (self.length != 0).then(|| self.drop(1))
    }

    // Native take COPIES, so the new logical backing starts at zero, even
    // when the operand was a view. Borrowing the immutable contents models
    // that copy only as values; no pointer alias or GC assertion is made.
    pub fn take(self, count: i64) -> Self {
        let length = (count.max(0) as u64).min(self.length);
        Self::owned(&self.values()[..length as usize]).expect("checked prefix")
    }

    /// Reify the exact selected sequence, not the entire written prefix.
    /// This bounded held term constructor does not reify arbitrary native
    /// pointers nor extend the core syntax/resource limits.
    pub fn structural(
        self,
        proof: HeldListUniversal,
    ) -> Result<(Expr, Expr), dependent::CheckError> {
        let global = |id| Expr::new(Node::Global(id));
        let apply = |id, args: Vec<Expr>| {
            args.into_iter()
                .try_fold(global(id)?, |f, a| Expr::new(Node::App(f, a)))
        };
        let mut list = apply(proof.nil, vec![int_ty()])?;
        let mut representable = global(proof.representable_nil())?;
        let safe = refl(true);
        for &value in self.values().iter().rev() {
            let head = i(value);
            representable = apply(
                proof.representable_cons(),
                vec![head.clone(), list.clone(), representable, safe.clone()],
            )?;
            list = apply(proof.cons, vec![int_ty(), head, list])?;
        }
        Ok((list, representable))
    }
}

fn nonnegative(x: Expr) -> Expr {
    p(Primitive::IntLe, vec![i(0), x])
}
fn le(x: Expr, y: Expr) -> Expr {
    p(Primitive::IntLe, vec![x, y])
}
fn lt(x: Expr, y: Expr) -> Expr {
    p(Primitive::IntLt, vec![x, y])
}
fn add(x: Expr, y: Expr) -> Expr {
    p(Primitive::IntAdd, vec![x, y])
}
fn sub(x: Expr, y: Expr) -> Expr {
    p(Primitive::IntSub, vec![x, y])
}
fn ieq(x: Expr, y: Expr) -> Expr {
    p(Primitive::IntEq, vec![x, y])
}

/// The native range arithmetic is checked independently of the structural
/// list proof: offset and length lie within native capacity bound, their sum is at
/// most that bound, and 0 <= k <= length. Dropping k leaves the same end; taking k gives a bounded
/// copied length; if k<length the absolute slot is strictly below that end.
/// Since actual end <= written <= capacity is a construction premise, the
/// resulting slot also lies in the initialized prefix. k==length is allowed
/// for an empty subwindow, not for a read.
pub fn window_arithmetic(id: GlobalId) -> Result<Declaration, String> {
    let bounded = |n: Expr| and(nonnegative(n.clone()), le(n, i(NATIVE_MAX_CAPACITY as i64)));
    let proposition = Scope(0).pi(int_ty(), |s, offset| {
        s.pi(int_ty(), |s, length| {
            s.pi(int_ty(), |s, skip| {
                let o = s.v(offset);
                let len = s.v(length);
                let k = s.v(skip);
                let premise = and(
                    and(bounded(o.clone()), bounded(len.clone())),
                    and(
                        le(add(o, len.clone()), i(NATIVE_MAX_CAPACITY as i64)),
                        and(nonnegative(k.clone()), le(k, len)),
                    ),
                );
                s.pi(eq(premise, b(true)), |s, _| {
                    let o = s.v(offset);
                    let len = s.v(length);
                    let k = s.v(skip);
                    let next = add(o.clone(), k.clone());
                    let end = add(o.clone(), len.clone());
                    let remaining = sub(len.clone(), k.clone());
                    let drop = and(
                        and(le(o, next.clone()), le(next.clone(), end.clone())),
                        and(
                            and(
                                nonnegative(remaining.clone()),
                                le(remaining.clone(), len.clone()),
                            ),
                            ieq(add(next.clone(), remaining), end.clone()),
                        ),
                    );
                    let read = or(not(lt(k, len)), lt(next, end));
                    eq(and(drop, read), b(true))
                })
            })
        })
    });
    scalar_theorem(id, proposition)
}

fn scalar_theorem(id: GlobalId, proposition: Expr) -> Result<Declaration, String> {
    let env = dependent::check_environment(&[], &mut budget()).map_err(|e| format!("{e:?}"))?;
    let model = env
        .scalar_obligation(&proposition, &mut budget())
        .map_err(|e| format!("{e:?}"))?;
    let Decision::Equivalent(cert) = decide(&model).map_err(|e| format!("{e:?}"))? else {
        return Err("invalid native window arithmetic".into());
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

/// LLVM's inline get uses unsigned ULT rather than the runtime's explicit
/// sign check. Toggling the sign bit (wrapping add MIN) maps unsigned
/// bit-pattern order to signed order. Prove their *bounds decisions* match
/// for signed-representable native lengths, not that any pointer is valid.
pub fn inline_bounds(id: GlobalId) -> Result<Declaration, String> {
    let proposition = Scope(0).pi(int_ty(), |s, length| {
        s.pi(int_ty(), |s, index| {
            let bound = s.v(length);
            let premise = and(
                nonnegative(bound.clone()),
                le(bound, i(NATIVE_MAX_CAPACITY as i64)),
            );
            s.pi(eq(premise, b(true)), |s, _| {
                let len = s.v(length);
                let idx = s.v(index);
                let unsigned = lt(add(idx.clone(), i(i64::MIN)), add(len.clone(), i(i64::MIN)));
                eq(unsigned, and(nonnegative(idx.clone()), lt(idx, len)))
            })
        })
    });
    scalar_theorem(id, proposition)
}

impl LogicalWindow<'_> {
    /// Bind an independently supplied observation to the exact structural
    /// sequence using ordinary dependent declarations. A missing observation
    /// means an observed out-of-range panic, never a substitute Int.
    ///
    /// Requires the previously qualified universal declarations in scope.
    /// No native pointers, observations or certificate are trusted by the
    /// dependent kernels: wrong observed length/word must fail checking.
    pub fn observation_declarations(
        self,
        proof: HeldListUniversal,
        owner: [u8; 32],
        observed_length: i64,
        observations: &[(i64, Option<i64>)],
    ) -> Result<Vec<Declaration>, dependent::CheckError> {
        // Bound this held reifier by the existing kernel's syntax limit.
        if observations.len() > dependent::MAX_DECLARATIONS / 2 {
            return Err(dependent::CheckError::SizeLimit);
        }
        let id = |ordinal| GlobalId { owner, ordinal };
        let (list, witness) = self.structural(proof)?;
        let backing = Self::owned(self.written)
            .ok_or(dependent::CheckError::SizeLimit)?
            .structural(proof)?
            .0;
        let view = g(id(0), []);
        let rep = g(id(1), []);
        let backing_value = g(id(4), []);
        let offset = g(id(5), []);
        let capacity = g(id(6), []);
        let length = g(id(7), []);
        let written_length = proof.length(backing_value.clone());
        let mut declarations = vec![
            Declaration::Definition {
                id: id(0),
                ty: proof.list_ty(),
                body: list,
            },
            theorem(id(1), proof.rep(view.clone()), witness),
            theorem(
                id(2),
                e(Node::Eq(
                    int_ty(),
                    proof.length(view.clone()),
                    i(observed_length),
                )),
                e(Node::Refl(int_ty(), i(observed_length))),
            ),
            // Instantiate the qualified universal theorem for ALL signed
            // indices of this precise reified logical view.
            theorem(
                id(3),
                Scope(0).pi(int_ty(), |s, index| {
                    proof.relation(view.clone(), s.v(index))
                }),
                g(proof.lookup_theorem(), [view.clone(), rep]),
            ),
            Declaration::Definition {
                id: id(4),
                ty: proof.list_ty(),
                body: backing,
            },
            Declaration::Definition {
                id: id(5),
                ty: int_ty(),
                body: i(self.offset as i64),
            },
            Declaration::Definition {
                id: id(6),
                ty: int_ty(),
                body: i(self.capacity as i64),
            },
            Declaration::Definition {
                id: id(7),
                ty: int_ty(),
                body: i(self.length as i64),
            },
            theorem(
                id(8),
                eq(
                    and(
                        and(
                            and(nonnegative(offset.clone()), nonnegative(length.clone())),
                            ieq(length.clone(), proof.length(view.clone())),
                        ),
                        and(
                            le(add(offset.clone(), length), written_length.clone()),
                            and(
                                le(written_length, capacity.clone()),
                                le(capacity, i(NATIVE_MAX_CAPACITY as i64)),
                            ),
                        ),
                    ),
                    b(true),
                ),
                refl(true),
            ),
        ];
        // Prove every element of this finite reification is the corresponding
        // absolute slot of its exact initialized backing. This is not a
        // universal theorem about arbitrary heap objects.
        for (index, &value) in self.values().iter().enumerate() {
            declarations.push(theorem(
                id(9 + index as u32),
                e(Node::Eq(
                    proof.outcome_ty(),
                    proof.lookup(view.clone(), i(index as i64)),
                    proof.lookup(backing_value.clone(), add(offset.clone(), i(index as i64))),
                )),
                e(Node::Refl(proof.outcome_ty(), proof.present(i(value)))),
            ));
        }
        let first_observation = 9 + self.length as u32;
        for (ordinal, (index, observed)) in observations.iter().enumerate() {
            let actual = proof.lookup(view.clone(), i(*index));
            let expected = match observed {
                Some(value) => proof.present(i(*value)),
                None => proof.missing(),
            };
            declarations.push(theorem(
                id(first_observation + ordinal as u32),
                e(Node::Eq(proof.outcome_ty(), actual, expected.clone())),
                e(Node::Refl(proof.outcome_ty(), expected)),
            ));
        }
        Ok(declarations)
    }
}
