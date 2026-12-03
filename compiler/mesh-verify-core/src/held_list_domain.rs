//! Held test-only declaration constructors for signed, partial List<Int> lookup.
//! This is ordinary dependent syntax, not an admission or replay schema.
//! Callers supply a checked structural list family and fresh declaration IDs.
//! A missing outcome denotes undefinedness, not a normal source result.

use crate::dependent::{
    self, Budget, CheckError, Constructor, Declaration, Elimination, Expr, GlobalId,
    InductiveFamily, Node, Primitive,
};

type Result<T> = std::result::Result<T, CheckError>;

macro_rules! e {
    ($n:expr) => {
        Expr::new($n)?
    };
}
macro_rules! v {
    ($i:expr) => {
        e!(Node::Local($i))
    };
}
macro_rules! g {
    ($id:expr) => {
        e!(Node::Global($id))
    };
}
macro_rules! pi {
    ($a:expr, $b:expr) => {
        e!(Node::Pi($a, $b))
    };
}
macro_rules! lam {
    ($a:expr, $b:expr) => {
        e!(Node::Lam($a, $b))
    };
}

fn apply(id: GlobalId, args: impl IntoIterator<Item = Expr>) -> Result<Expr> {
    args.into_iter()
        .try_fold(g!(id), |f, a| Expr::new(Node::App(f, a)))
}
fn int(n: i64) -> Result<Expr> {
    Expr::new(Node::IntLit(n as u64))
}
fn prim(op: Primitive, args: Vec<Expr>) -> Result<Expr> {
    Expr::new(Node::Prim(op, args))
}
fn eliminate(
    family: GlobalId,
    kind: Elimination,
    motive: Expr,
    subject: Expr,
    branches: Vec<Expr>,
) -> Result<Expr> {
    Expr::new(Node::Eliminate {
        family,
        kind,
        motive_sort: 1,
        motive,
        subject,
        branches,
    })
}
fn choose(ty: Expr, subject: Expr, no: Expr, yes: Expr) -> Result<Expr> {
    Expr::new(Node::BoolEliminate {
        motive_sort: 1,
        motive: lam!(e!(Node::Bool), ty),
        subject,
        on_false: no,
        on_true: yes,
    })
}

#[derive(Clone, Copy)]
pub struct HeldListDomain {
    pub list: GlobalId,
    pub outcome: GlobalId,
    pub missing: GlobalId,
    pub present: GlobalId,
    pub length: GlobalId,
    pub get: GlobalId,
}

impl HeldListDomain {
    pub fn list_type(&self) -> Result<Expr> {
        apply(self.list, [e!(Node::Int)])
    }
    pub fn outcome_type(&self, element: Expr) -> Result<Expr> {
        apply(self.outcome, [element])
    }
    pub fn missing(&self, element: Expr) -> Result<Expr> {
        apply(self.missing, [element])
    }
    pub fn present(&self, element: Expr, value: Expr) -> Result<Expr> {
        apply(self.present, [element, value])
    }
    pub fn logical_length(&self, list: Expr) -> Result<Expr> {
        apply(self.length, [list])
    }
    pub fn lookup(&self, list: Expr, index: Expr) -> Result<Expr> {
        apply(self.get, [list, index])
    }

    pub fn declarations(&self) -> Result<Vec<Declaration>> {
        let li = self.list_type()?;
        let result = self.outcome_type(e!(Node::Int))?;
        let absent = self.missing(e!(Node::Int))?;
        let lookup = pi!(e!(Node::Int), result.clone());
        let outcome = Declaration::Inductive(InductiveFamily {
            id: self.outcome,
            parameters: vec![e!(Node::Sort(1))],
            indices: vec![],
            sort: 1,
            constructors: vec![
                Constructor {
                    id: self.missing,
                    fields: vec![],
                    result: self.outcome_type(v!(0))?,
                },
                Constructor {
                    id: self.present,
                    fields: vec![v!(0)],
                    result: self.outcome_type(v!(1))?,
                },
            ],
        });
        let length = Declaration::Definition {
            id: self.length,
            ty: pi!(li.clone(), e!(Node::Int)),
            body: lam!(
                li.clone(),
                eliminate(
                    self.list,
                    Elimination::Induction,
                    lam!(li.clone(), e!(Node::Int)),
                    v!(0),
                    vec![
                        int(0)?,
                        lam!(
                            e!(Node::Int),
                            lam!(
                                li.clone(),
                                lam!(
                                    e!(Node::Int),
                                    prim(Primitive::IntAdd, vec![v!(0), int(1)?])?
                                )
                            )
                        ),
                    ]
                )?
            ),
        };
        // The cons branch binds head, tail, recursive function and index.
        // Check negativity before decrementing; positive indices recurse on
        // the structural tail, never on a native storage address.
        let step = choose(
            result.clone(),
            prim(Primitive::IntLt, vec![v!(0), int(0)?])?,
            choose(
                result.clone(),
                prim(Primitive::IntEq, vec![v!(0), int(0)?])?,
                e!(Node::App(
                    v!(1),
                    prim(Primitive::IntSub, vec![v!(0), int(1)?])?
                )),
                self.present(e!(Node::Int), v!(3))?,
            )?,
            absent.clone(),
        )?;
        let get = Declaration::Definition {
            id: self.get,
            ty: pi!(li.clone(), lookup.clone()),
            body: lam!(
                li.clone(),
                eliminate(
                    self.list,
                    Elimination::Induction,
                    lam!(li.clone(), lookup.clone()),
                    v!(0),
                    vec![
                        lam!(e!(Node::Int), absent),
                        lam!(
                            e!(Node::Int),
                            lam!(li.clone(), lam!(lookup, lam!(e!(Node::Int), step)))
                        ),
                    ]
                )?
            ),
        };
        Ok(vec![outcome, length, get])
    }

    pub fn defined(&self, value: Expr) -> Result<Expr> {
        eliminate(
            self.outcome,
            Elimination::Case,
            lam!(self.outcome_type(e!(Node::Int))?, e!(Node::Bool)),
            value,
            vec![
                e!(Node::BoolLit(false)),
                lam!(e!(Node::Int), e!(Node::BoolLit(true))),
            ],
        )
    }

    /// This signed length relation needs the future representable-length
    /// premise for arbitrary inputs; the held tests use bounded closed lists.
    pub fn index_domain(&self, list: Expr, index: Expr) -> Result<Expr> {
        prim(
            Primitive::BoolAnd,
            vec![
                prim(Primitive::IntLe, vec![int(0)?, index.clone()])?,
                prim(Primitive::IntLt, vec![index, self.logical_length(list)?])?,
            ],
        )
    }

    /// Explicit success elimination preserves eager failure even when the
    /// first value is ignored. Shift open continuation terms under the binder.
    pub fn required_then(&self, first: Expr, second: Expr, budget: &mut Budget) -> Result<Expr> {
        let ty = self.outcome_type(e!(Node::Int))?;
        eliminate(
            self.outcome,
            Elimination::Case,
            lam!(ty.clone(), ty),
            first,
            vec![
                self.missing(e!(Node::Int))?,
                lam!(e!(Node::Int), dependent::shift(&second, 1, 0, budget)?),
            ],
        )
    }

    /// Defined guard and selected branch only; an undefined guard is missing.
    pub fn selected(&self, guard: Expr, yes: Expr, no: Expr, budget: &mut Budget) -> Result<Expr> {
        let ty = self.outcome_type(e!(Node::Int))?;
        eliminate(
            self.outcome,
            Elimination::Case,
            lam!(self.outcome_type(e!(Node::Bool))?, ty.clone()),
            guard,
            vec![
                self.missing(e!(Node::Int))?,
                lam!(
                    e!(Node::Bool),
                    choose(
                        ty,
                        v!(0),
                        dependent::shift(&no, 1, 0, budget)?,
                        dependent::shift(&yes, 1, 0, budget)?
                    )?
                ),
            ],
        )
    }
}

/// Exact execution shape to be established by a checked source adapter.
/// This enum is not itself evidence of that correspondence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldListCondition {
    LogicalLength,
    StoredSize,
    Eager,
}

/// Open functions over (projected logical List<Int>, signed index, stored size).
/// Stored size is independent; no source record or premise is constructed.
pub struct HeldListRefinement {
    pub operation: Declaration,
    pub obligation: Declaration,
}

impl HeldListDomain {
    pub fn refinement(
        &self,
        condition: HeldListCondition,
        fallback: i64,
        operation: GlobalId,
        obligation: GlobalId,
        budget: &mut Budget,
    ) -> Result<HeldListRefinement> {
        let list_ty = self.list_type()?;
        let outcome_ty = self.outcome_type(e!(Node::Int))?;
        let list = v!(2);
        let index = v!(1);
        let size = v!(0);
        let lookup = self.lookup(list.clone(), index.clone())?;
        let normal = self.present(e!(Node::Int), int(fallback)?)?;
        let required = self.index_domain(list.clone(), index.clone())?;
        let (result, definedness) = match condition {
            HeldListCondition::Eager => (self.required_then(lookup, normal, budget)?, required),
            HeldListCondition::LogicalLength | HeldListCondition::StoredSize => {
                let upper = if condition == HeldListCondition::LogicalLength {
                    self.logical_length(list)?
                } else {
                    size
                };
                let guard = prim(
                    Primitive::BoolOr,
                    vec![
                        prim(Primitive::IntLt, vec![index.clone(), int(0)?])?,
                        prim(Primitive::IntLe, vec![upper, index])?,
                    ],
                )?;
                let result = self.selected(
                    self.present(e!(Node::Bool), guard.clone())?,
                    normal,
                    lookup,
                    budget,
                )?;
                let definedness = choose(e!(Node::Bool), guard, required, e!(Node::BoolLit(true)))?;
                (result, definedness)
            }
        };
        let bind = |body: Expr, lambda: bool| -> Result<Expr> {
            [list_ty.clone(), e!(Node::Int), e!(Node::Int)]
                .into_iter()
                .rev()
                .try_fold(body, |body, ty| {
                    Expr::new(if lambda {
                        Node::Lam(ty, body)
                    } else {
                        Node::Pi(ty, body)
                    })
                })
        };
        Ok(HeldListRefinement {
            operation: Declaration::Definition {
                id: operation,
                ty: bind(outcome_ty, false)?,
                body: bind(result, true)?,
            },
            obligation: Declaration::Definition {
                id: obligation,
                ty: bind(e!(Node::Bool), false)?,
                body: bind(definedness, true)?,
            },
        })
    }
}
