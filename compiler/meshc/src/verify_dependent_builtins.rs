//! Experimental, versioned built-ins for dependent proof elaboration.
//! These are raw declarations, not trusted globals or a checked environment.
//! Every consuming adapter must check the entire declaration environment.

use mesh_verify_core::dependent::{
    check_environment, Budget, CheckError, Constructor, Declaration, Elimination, Expr, GlobalId,
    InductiveFamily, Limits, Node, Primitive,
};
use mesh_verify_core::{
    scalar::{Model, MODEL_VERSION},
    scalar_certificate::{BddNode, Certificate, MAX_BDD_NODES, MAX_GATE_ROOTS},
};
use std::sync::{Arc, OnceLock};

/// Reserved owner, disjoint from source declaration owners. Never reassign an
/// ordinal within this version; bump the version if a signature changes.
pub(crate) const OWNER: [u8; 32] = *b"mesh-dependent-builtins-v1\0\0\0\0\0\0";

macro_rules! ids {
    ($($name:ident = $ordinal:literal),* $(,)?) => {
        $(pub(crate) const $name: GlobalId = GlobalId { owner: OWNER, ordinal: $ordinal };)*
    };
}

ids! {
    UNIT = 0, UNIT_INTRO = 1, EMPTY = 2,
    LIST = 3, LIST_NIL = 4, LIST_CONS = 5,
    PROD = 6, PROD_MK = 7, PROD_FST = 8, PROD_SND = 9,
    SIGMA = 10, SIGMA_MK = 11, SIGMA_FST = 12, SIGMA_SND = 13,
    SUBTYPE = 14, SUBTYPE_MK = 15, SUBTYPE_VAL = 16, SUBTYPE_PROPERTY = 17,
    TRUE = 18, TRUE_INTRO = 19, FALSE = 20,
    AND = 21, AND_INTRO = 22, AND_LEFT = 23, AND_RIGHT = 24,
    OR = 25, OR_INL = 26, OR_INR = 27,
    EXISTS = 28, EXISTS_INTRO = 29,
    EQ_SYMM = 30, EQ_TRANS = 31, CONGR = 32,
    LIST_APPEND = 33, LIST_LENGTH = 34,
    NOT = 35, FALSE_ELIM = 36, EMPTY_ELIM = 37, EMPTY_ELIM_PROP = 38,
    LIST_MEM = 39, LIST_MEM_HEAD = 40, LIST_MEM_TAIL = 41,
    LIST_PAIRWISE = 42, LIST_PAIRWISE_NIL = 43, LIST_PAIRWISE_CONS = 44,
    LIST_PERM = 45, LIST_PERM_NIL = 46, LIST_PERM_CONS = 47,
    LIST_PERM_SWAP = 48, LIST_PERM_TRANS = 49, LIST_PERM_REFL = 50,
    LIST_EQ_OR_MEM_OF_MEM_CONS = 51, LIST_PAIRWISE_OF_CONS = 52,
    LIST_REL_OF_PAIRWISE_CONS = 53,
    IFF = 54, IFF_INTRO = 55, IFF_MP = 56, IFF_MPR = 57, MT = 58,
    LIST_MEM_OF_EQ = 59, LIST_MEM_CONS_CASE = 60, LIST_MEM_CONS_MAP = 61,
    LIST_MEM_SWAP = 62, LIST_PERM_MEM_IFF = 63,
    ITE_EQ_LEFT = 64, ITE_EQ_RIGHT = 65,
    INT_LE_TRANS = 66, INT_LE_OF_NOT_LE = 67, BITVEC_SLE_IFF_TO_INT_LE = 68,
}

type Result<T> = std::result::Result<T, CheckError>;

// A compact notation for closed templates and their relative de Bruijn
// locals. These helpers perform no typing or inference; construction errors
// propagate rather than silently producing an alternative term.
macro_rules! e {
    ($node:expr) => {
        Expr::new($node)?
    };
}
macro_rules! v {
    ($index:expr) => {
        e!(Node::Local($index))
    };
}
macro_rules! g {
    ($id:expr) => {
        e!(Node::Global($id))
    };
}
macro_rules! s {
    ($level:expr) => {
        e!(Node::Sort($level))
    };
}
macro_rules! call {
    ($id:expr $(, $arg:expr)* $(,)?) => {
        apply(g!($id), [$($arg),*])?
    };
}
macro_rules! pi {
    ($domain:expr, $body:expr) => {
        e!(Node::Pi($domain, $body))
    };
}
macro_rules! lam {
    ($domain:expr, $body:expr) => {
        e!(Node::Lam($domain, $body))
    };
}
macro_rules! eq {
    ($carrier:expr, $left:expr, $right:expr) => {
        e!(Node::Eq($carrier, $left, $right))
    };
}

fn apply<const N: usize>(head: Expr, args: [Expr; N]) -> Result<Expr> {
    args.into_iter()
        .try_fold(head, |f, x| Expr::new(Node::App(f, x)))
}

fn family(
    id: GlobalId,
    parameters: Vec<Expr>,
    sort: u8,
    constructors: Vec<Constructor>,
) -> Declaration {
    Declaration::Inductive(InductiveFamily {
        id,
        parameters,
        indices: vec![],
        sort,
        constructors,
    })
}

fn ctor(id: GlobalId, fields: Vec<Expr>, result: Expr) -> Constructor {
    Constructor { id, fields, result }
}

fn definition(id: GlobalId, ty: Expr, body: Expr) -> Declaration {
    Declaration::Definition { id, ty, body }
}

fn theorem(id: GlobalId, proposition: Expr, evidence: Expr) -> Declaration {
    Declaration::Theorem {
        id,
        proposition,
        evidence,
    }
}

fn eliminate(
    family: GlobalId,
    kind: Elimination,
    motive_sort: u8,
    motive: Expr,
    subject: Expr,
    branches: Vec<Expr>,
) -> Result<Expr> {
    Expr::new(Node::Eliminate {
        family,
        kind,
        motive_sort,
        motive,
        subject,
        branches,
    })
}

/// Ordered, explicitly typed declarations to prepend to a model. All type,
/// predicate, and term arguments are explicit. There is no universe inference
/// or unchecked assumption. Consumers must call core check_environment.
pub(crate) fn declarations() -> Result<Vec<Declaration>> {
    let mut ds = vec![
        family(UNIT, vec![], 1, vec![ctor(UNIT_INTRO, vec![], g!(UNIT))]),
        family(EMPTY, vec![], 1, vec![]),
        family(
            LIST,
            vec![s!(1)],
            1,
            vec![
                ctor(LIST_NIL, vec![], call!(LIST, v!(0))),
                ctor(
                    LIST_CONS,
                    vec![v!(0), call!(LIST, v!(1))],
                    call!(LIST, v!(2)),
                ),
            ],
        ),
        family(
            PROD,
            vec![s!(1), s!(1)],
            1,
            vec![ctor(PROD_MK, vec![v!(1), v!(1)], call!(PROD, v!(3), v!(2)))],
        ),
        dependent_pair(SIGMA, SIGMA_MK, 1, 1)?,
        dependent_pair(SUBTYPE, SUBTYPE_MK, 0, 1)?,
        family(TRUE, vec![], 0, vec![ctor(TRUE_INTRO, vec![], g!(TRUE))]),
        family(FALSE, vec![], 0, vec![]),
        family(
            AND,
            vec![s!(0), s!(0)],
            0,
            vec![ctor(
                AND_INTRO,
                vec![v!(1), v!(1)],
                call!(AND, v!(3), v!(2)),
            )],
        ),
        family(
            OR,
            vec![s!(0), s!(0)],
            0,
            vec![
                ctor(OR_INL, vec![v!(1)], call!(OR, v!(2), v!(1))),
                ctor(OR_INR, vec![v!(0)], call!(OR, v!(2), v!(1))),
            ],
        ),
        dependent_pair(EXISTS, EXISTS_INTRO, 0, 0)?,
    ];
    ds.extend([
        plain_projection(PROD, PROD_FST, 1, true)?,
        plain_projection(PROD, PROD_SND, 1, false)?,
        plain_projection(AND, AND_LEFT, 0, true)?,
        plain_projection(AND, AND_RIGHT, 0, false)?,
        dependent_fst(SIGMA, SIGMA_FST, 1)?,
        dependent_snd(SIGMA, SIGMA_FST, SIGMA_SND, 1)?,
        dependent_fst(SUBTYPE, SUBTYPE_VAL, 0)?,
        dependent_snd(SUBTYPE, SUBTYPE_VAL, SUBTYPE_PROPERTY, 0)?,
        eq_symm()?,
        eq_trans()?,
        congr()?,
        list_append()?,
        list_length()?,
        definition(NOT, pi!(s!(0), s!(0)), lam!(s!(0), pi!(v!(0), g!(FALSE)))),
        empty_elim(FALSE, FALSE_ELIM, 0)?,
        empty_elim(EMPTY, EMPTY_ELIM, 1)?,
        empty_elim(EMPTY, EMPTY_ELIM_PROP, 0)?,
    ]);
    Ok(ds)
}

// A : Type, B : A -> Sort(field_sort); mk(a : A, b : B a).
fn dependent_pair(
    id: GlobalId,
    mk: GlobalId,
    field_sort: u8,
    result_sort: u8,
) -> Result<Declaration> {
    Ok(family(
        id,
        vec![s!(1), pi!(v!(0), s!(field_sort))],
        result_sort,
        vec![ctor(
            mk,
            vec![v!(1), e!(Node::App(v!(1), v!(0)))],
            call!(id, v!(3), v!(2)),
        )],
    ))
}

// A, B, p : F A B; case p with mk(a,b) => a or b.
// AND has a Prop motive and PROD has a Type motive.
fn plain_projection(f: GlobalId, id: GlobalId, sort: u8, first: bool) -> Result<Declaration> {
    let ty = pi!(
        s!(sort),
        pi!(
            s!(sort),
            pi!(call!(f, v!(1), v!(0)), v!(if first { 2 } else { 1 }))
        )
    );
    let motive = lam!(call!(f, v!(2), v!(1)), v!(if first { 3 } else { 2 }));
    let branch = lam!(v!(2), lam!(v!(2), v!(if first { 1 } else { 0 })));
    let body = lam!(
        s!(sort),
        lam!(
            s!(sort),
            lam!(
                call!(f, v!(1), v!(0)),
                eliminate(f, Elimination::Case, sort, motive, v!(0), vec![branch])?
            )
        )
    );
    if sort == 0 {
        Ok(theorem(id, ty, body))
    } else {
        Ok(definition(id, ty, body))
    }
}

// A : Type, B : A -> Sort(field_sort), p : F A B. Return the first
// field. Only data families are passed here, never Exists.
fn dependent_fst(f: GlobalId, fst: GlobalId, field_sort: u8) -> Result<Declaration> {
    let ty = pi!(
        s!(1),
        pi!(
            pi!(v!(0), s!(field_sort)),
            pi!(call!(f, v!(1), v!(0)), v!(2))
        )
    );
    let motive = lam!(call!(f, v!(2), v!(1)), v!(3));
    let branch = lam!(v!(2), lam!(e!(Node::App(v!(2), v!(0))), v!(1)));
    let body = lam!(
        s!(1),
        lam!(
            pi!(v!(0), s!(field_sort)),
            lam!(
                call!(f, v!(1), v!(0)),
                eliminate(f, Elimination::Case, 1, motive, v!(0), vec![branch])?
            )
        )
    );
    Ok(definition(fst, ty, body))
}

// The motive really depends on the subject: z => B (fst A B z).
// Its constructor instance converts to B a by iota, so the second
// field has exactly the desired type without a cast.
fn dependent_snd(f: GlobalId, fst: GlobalId, snd: GlobalId, field_sort: u8) -> Result<Declaration> {
    let ty = pi!(
        s!(1),
        pi!(
            pi!(v!(0), s!(field_sort)),
            pi!(
                call!(f, v!(1), v!(0)),
                e!(Node::App(v!(1), call!(fst, v!(2), v!(1), v!(0))))
            )
        )
    );
    let motive = lam!(
        call!(f, v!(2), v!(1)),
        e!(Node::App(v!(2), call!(fst, v!(3), v!(2), v!(0))))
    );
    let branch = lam!(v!(2), lam!(e!(Node::App(v!(2), v!(0))), v!(0)));
    let body = lam!(
        s!(1),
        lam!(
            pi!(v!(0), s!(field_sort)),
            lam!(
                call!(f, v!(1), v!(0)),
                eliminate(
                    f,
                    Elimination::Case,
                    field_sort,
                    motive,
                    v!(0),
                    vec![branch]
                )?
            )
        )
    );
    if field_sort == 0 {
        Ok(theorem(snd, ty, body))
    } else {
        Ok(definition(snd, ty, body))
    }
}

// Eq.symm A x y q : y = x. Transport x = x along q in z => z = x.
fn eq_symm() -> Result<Declaration> {
    let ty = pi!(
        s!(1),
        pi!(
            v!(0),
            pi!(
                v!(1),
                pi!(eq!(v!(2), v!(1), v!(0)), eq!(v!(3), v!(1), v!(2)))
            )
        )
    );
    let body = lam!(
        s!(1),
        lam!(
            v!(0),
            lam!(
                v!(1),
                lam!(
                    eq!(v!(2), v!(1), v!(0)),
                    e!(Node::Transport(
                        v!(3),
                        v!(2),
                        v!(1),
                        lam!(v!(3), eq!(v!(4), v!(0), v!(3))),
                        v!(0),
                        e!(Node::Refl(v!(3), v!(2)))
                    ))
                )
            )
        )
    );
    Ok(theorem(EQ_SYMM, ty, body))
}

// Eq.trans A x y z p q : x = z. Transport p along q in t => x = t.
fn eq_trans() -> Result<Declaration> {
    let ty = pi!(
        s!(1),
        pi!(
            v!(0),
            pi!(
                v!(1),
                pi!(
                    v!(2),
                    pi!(
                        eq!(v!(3), v!(2), v!(1)),
                        pi!(eq!(v!(4), v!(2), v!(1)), eq!(v!(5), v!(4), v!(2)))
                    )
                )
            )
        )
    );
    let body = lam!(
        s!(1),
        lam!(
            v!(0),
            lam!(
                v!(1),
                lam!(
                    v!(2),
                    lam!(
                        eq!(v!(3), v!(2), v!(1)),
                        lam!(
                            eq!(v!(4), v!(2), v!(1)),
                            e!(Node::Transport(
                                v!(5),
                                v!(3),
                                v!(2),
                                lam!(v!(5), eq!(v!(6), v!(5), v!(0))),
                                v!(0),
                                v!(1)
                            ))
                        )
                    )
                )
            )
        )
    );
    Ok(theorem(EQ_TRANS, ty, body))
}

// congr A B f x y q : f x = f y, via z => f x = f z.
fn congr() -> Result<Declaration> {
    let ty = pi!(
        s!(1),
        pi!(
            s!(1),
            pi!(
                pi!(v!(1), v!(1)),
                pi!(
                    v!(2),
                    pi!(
                        v!(3),
                        pi!(
                            eq!(v!(4), v!(1), v!(0)),
                            eq!(
                                v!(4),
                                e!(Node::App(v!(3), v!(2))),
                                e!(Node::App(v!(3), v!(1)))
                            )
                        )
                    )
                )
            )
        )
    );
    let body = lam!(
        s!(1),
        lam!(
            s!(1),
            lam!(
                pi!(v!(1), v!(1)),
                lam!(
                    v!(2),
                    lam!(
                        v!(3),
                        lam!(
                            eq!(v!(4), v!(1), v!(0)),
                            e!(Node::Transport(
                                v!(5),
                                v!(2),
                                v!(1),
                                lam!(
                                    v!(5),
                                    eq!(
                                        v!(5),
                                        e!(Node::App(v!(4), v!(3))),
                                        e!(Node::App(v!(4), v!(0)))
                                    )
                                ),
                                v!(0),
                                e!(Node::Refl(v!(4), e!(Node::App(v!(3), v!(2)))))
                            ))
                        )
                    )
                )
            )
        )
    );
    Ok(theorem(CONGR, ty, body))
}

// Structural recursion over xs, with fixed ys as an outer binder.
fn list_append() -> Result<Declaration> {
    let ty = pi!(
        s!(1),
        pi!(
            call!(LIST, v!(0)),
            pi!(call!(LIST, v!(1)), call!(LIST, v!(2)))
        )
    );
    let motive = lam!(call!(LIST, v!(2)), call!(LIST, v!(3)));
    let cons = lam!(
        v!(2),
        lam!(
            call!(LIST, v!(3)),
            lam!(call!(LIST, v!(4)), call!(LIST_CONS, v!(5), v!(2), v!(0)))
        )
    );
    let body = lam!(
        s!(1),
        lam!(
            call!(LIST, v!(0)),
            lam!(
                call!(LIST, v!(1)),
                eliminate(
                    LIST,
                    Elimination::Induction,
                    1,
                    motive,
                    v!(1),
                    vec![v!(0), cons]
                )?
            )
        )
    );
    Ok(definition(LIST_APPEND, ty, body))
}

fn list_length() -> Result<Declaration> {
    let ty = pi!(s!(1), pi!(call!(LIST, v!(0)), e!(Node::Nat)));
    let motive = lam!(call!(LIST, v!(1)), e!(Node::Nat));
    let cons = lam!(
        v!(1),
        lam!(
            call!(LIST, v!(2)),
            lam!(
                e!(Node::Nat),
                e!(Node::Prim(Primitive::NatSucc, vec![v!(0)]))
            )
        )
    );
    let body = lam!(
        s!(1),
        lam!(
            call!(LIST, v!(0)),
            eliminate(
                LIST,
                Elimination::Induction,
                1,
                motive,
                v!(0),
                vec![e!(Node::NatLit(0)), cons]
            )?
        )
    );
    Ok(definition(LIST_LENGTH, ty, body))
}

fn empty_elim(f: GlobalId, id: GlobalId, sort: u8) -> Result<Declaration> {
    let ty = pi!(s!(sort), pi!(g!(f), v!(1)));
    let body = lam!(
        s!(sort),
        lam!(
            g!(f),
            eliminate(
                f,
                Elimination::Case,
                sort,
                lam!(g!(f), v!(2)),
                v!(0),
                vec![]
            )?
        )
    );
    if sort == 0 {
        Ok(theorem(id, ty, body))
    } else {
        Ok(definition(id, ty, body))
    }
}

/// Optional proof-side extensions, kept separate so executable-model adapters
/// do not spend their checking budget on unrelated indexed propositions
/// and logical lemmas. The full extension requires more than the default
/// kernel budget; callers must allocate an adequate bounded shared budget.
/// Append to `declarations()` before checking any uses.
pub(crate) fn list_predicate_declarations() -> Result<Vec<Declaration>> {
    Ok(vec![
        list_mem()?,
        list_pairwise()?,
        list_perm()?,
        list_perm_refl()?,
        mem_cons_elim()?,
        pairwise_cons_elim(true)?,
        pairwise_cons_elim(false)?,
        iff_family()?,
        iff_projection(true)?,
        iff_projection(false)?,
        modus_tollens()?,
        mem_of_eq()?,
        mem_cons_case()?,
        mem_cons_map()?,
        mem_swap()?,
        perm_mem_iff()?,
        ite_eq_left()?,
        ite_eq_right()?,
        int_le_trans()?,
        int_le_of_not_le()?,
        bitvec_sle_iff_to_int_le()?,
    ])
}

// Mem A a : List A -> Prop; a is a uniform parameter.
fn list_mem() -> Result<Declaration> {
    Ok(Declaration::Inductive(InductiveFamily {
        id: LIST_MEM,
        parameters: vec![s!(1), v!(0)],
        indices: vec![call!(LIST, v!(1))],
        sort: 0,
        constructors: vec![
            // head(A,a,tail)
            ctor(
                LIST_MEM_HEAD,
                vec![call!(LIST, v!(1))],
                call!(
                    LIST_MEM,
                    v!(2),
                    v!(1),
                    call!(LIST_CONS, v!(2), v!(1), v!(0))
                ),
            ),
            // tail(A,a,b,xs,member)
            ctor(
                LIST_MEM_TAIL,
                vec![
                    v!(1),
                    call!(LIST, v!(2)),
                    call!(LIST_MEM, v!(3), v!(2), v!(0)),
                ],
                call!(
                    LIST_MEM,
                    v!(4),
                    v!(3),
                    call!(LIST_CONS, v!(4), v!(2), v!(1))
                ),
            ),
        ],
    }))
}

// Pairwise A R : List A -> Prop; R : A -> A -> Prop.
fn list_pairwise() -> Result<Declaration> {
    Ok(Declaration::Inductive(InductiveFamily {
        id: LIST_PAIRWISE,
        parameters: vec![s!(1), pi!(v!(0), pi!(v!(1), s!(0)))],
        indices: vec![call!(LIST, v!(1))],
        sort: 0,
        constructors: vec![
            ctor(
                LIST_PAIRWISE_NIL,
                vec![],
                call!(LIST_PAIRWISE, v!(1), v!(0), call!(LIST_NIL, v!(1))),
            ),
            // Fields h, t, (forall z, Mem A z t -> R h z), Pairwise A R t.
            ctor(
                LIST_PAIRWISE_CONS,
                vec![
                    v!(1),
                    call!(LIST, v!(2)),
                    pi!(
                        v!(3),
                        pi!(
                            call!(LIST_MEM, v!(4), v!(0), v!(1)),
                            apply(v!(4), [v!(3), v!(1)])?
                        )
                    ),
                    call!(LIST_PAIRWISE, v!(4), v!(3), v!(1)),
                ],
                call!(
                    LIST_PAIRWISE,
                    v!(5),
                    v!(4),
                    call!(LIST_CONS, v!(5), v!(3), v!(2))
                ),
            ),
        ],
    }))
}

// Perm A : List A -> List A -> Prop. All recursive fields are direct,
// uniform occurrences. Both transitivity premises are checked.
fn list_perm() -> Result<Declaration> {
    Ok(Declaration::Inductive(InductiveFamily {
        id: LIST_PERM,
        parameters: vec![s!(1)],
        indices: vec![call!(LIST, v!(0)), call!(LIST, v!(1))],
        sort: 0,
        constructors: vec![
            ctor(
                LIST_PERM_NIL,
                vec![],
                call!(
                    LIST_PERM,
                    v!(0),
                    call!(LIST_NIL, v!(0)),
                    call!(LIST_NIL, v!(0))
                ),
            ),
            // cons(A,h,xs,ys,q)
            ctor(
                LIST_PERM_CONS,
                vec![
                    v!(0),
                    call!(LIST, v!(1)),
                    call!(LIST, v!(2)),
                    call!(LIST_PERM, v!(3), v!(1), v!(0)),
                ],
                call!(
                    LIST_PERM,
                    v!(4),
                    call!(LIST_CONS, v!(4), v!(3), v!(2)),
                    call!(LIST_CONS, v!(4), v!(3), v!(1))
                ),
            ),
            // swap(A,x,y,t) : Perm (y::x::t) (x::y::t)
            ctor(
                LIST_PERM_SWAP,
                vec![v!(0), v!(1), call!(LIST, v!(2))],
                call!(
                    LIST_PERM,
                    v!(3),
                    call!(
                        LIST_CONS,
                        v!(3),
                        v!(1),
                        call!(LIST_CONS, v!(3), v!(2), v!(0))
                    ),
                    call!(
                        LIST_CONS,
                        v!(3),
                        v!(2),
                        call!(LIST_CONS, v!(3), v!(1), v!(0))
                    )
                ),
            ),
            // trans(A,xs,ys,zs,p,q)
            ctor(
                LIST_PERM_TRANS,
                vec![
                    call!(LIST, v!(0)),
                    call!(LIST, v!(1)),
                    call!(LIST, v!(2)),
                    call!(LIST_PERM, v!(3), v!(2), v!(1)),
                    call!(LIST_PERM, v!(4), v!(2), v!(1)),
                ],
                call!(LIST_PERM, v!(5), v!(4), v!(2)),
            ),
        ],
    }))
}

fn list_perm_refl() -> Result<Declaration> {
    let ty = pi!(
        s!(1),
        pi!(call!(LIST, v!(0)), call!(LIST_PERM, v!(1), v!(0), v!(0)))
    );
    let motive = lam!(call!(LIST, v!(1)), call!(LIST_PERM, v!(2), v!(0), v!(0)));
    let branch = lam!(
        v!(1),
        lam!(
            call!(LIST, v!(2)),
            lam!(
                call!(LIST_PERM, v!(3), v!(0), v!(0)),
                call!(LIST_PERM_CONS, v!(4), v!(2), v!(1), v!(1), v!(0))
            )
        )
    );
    let body = lam!(
        s!(1),
        lam!(
            call!(LIST, v!(0)),
            eliminate(
                LIST,
                Elimination::Induction,
                0,
                motive,
                v!(0),
                vec![call!(LIST_PERM_NIL, v!(1)), branch]
            )?
        )
    );
    Ok(theorem(LIST_PERM_REFL, ty, body))
}

// Mem A a (h::t) -> (a=h) ∨ Mem A a t. The motive defines a
// proposition for *every* list index, including the empty one. Thus the
// case proof does not rely on an unchecked impossibility or injectivity.
fn mem_cons_elim() -> Result<Declaration> {
    let domain = call!(
        LIST_MEM,
        v!(3),
        v!(2),
        call!(LIST_CONS, v!(3), v!(1), v!(0))
    );
    let ty = pi!(
        s!(1),
        pi!(
            v!(0),
            pi!(
                v!(1),
                pi!(
                    call!(LIST, v!(2)),
                    pi!(
                        domain.clone(),
                        call!(
                            OR,
                            eq!(v!(4), v!(3), v!(2)),
                            call!(LIST_MEM, v!(4), v!(3), v!(1))
                        )
                    )
                )
            )
        )
    );
    let motive = lam!(
        call!(LIST, v!(4)),
        lam!(
            call!(LIST_MEM, v!(5), v!(4), v!(0)),
            eliminate(
                LIST,
                Elimination::Case,
                1,
                lam!(call!(LIST, v!(6)), s!(0)),
                v!(1),
                vec![
                    g!(FALSE),
                    lam!(
                        v!(6),
                        lam!(
                            call!(LIST, v!(7)),
                            call!(
                                OR,
                                eq!(v!(8), v!(7), v!(1)),
                                call!(LIST_MEM, v!(8), v!(7), v!(0))
                            )
                        )
                    )
                ]
            )?
        )
    );
    let head = lam!(
        call!(LIST, v!(4)),
        call!(
            OR_INL,
            eq!(v!(5), v!(4), v!(4)),
            call!(LIST_MEM, v!(5), v!(4), v!(0)),
            e!(Node::Refl(v!(5), v!(4)))
        )
    );
    let tail = lam!(
        v!(4),
        lam!(
            call!(LIST, v!(5)),
            lam!(
                call!(LIST_MEM, v!(6), v!(5), v!(0)),
                call!(
                    OR_INR,
                    eq!(v!(7), v!(6), v!(2)),
                    call!(LIST_MEM, v!(7), v!(6), v!(1)),
                    v!(0)
                )
            )
        )
    );
    let body = lam!(
        s!(1),
        lam!(
            v!(0),
            lam!(
                v!(1),
                lam!(
                    call!(LIST, v!(2)),
                    lam!(
                        domain,
                        eliminate(
                            LIST_MEM,
                            Elimination::Case,
                            0,
                            motive,
                            v!(0),
                            vec![head, tail]
                        )?
                    )
                )
            )
        )
    );
    Ok(theorem(LIST_EQ_OR_MEM_OF_MEM_CONS, ty, body))
}

// For Pairwise A R (h::t), recover either Pairwise A R t or
// forall z, Mem A z t -> R h z. Again the motive is total over all indices;
// on the nil constructor its result is True.
fn pairwise_cons_elim(tail: bool) -> Result<Declaration> {
    let rel = pi!(v!(0), pi!(v!(1), s!(0)));
    let domain = call!(
        LIST_PAIRWISE,
        v!(3),
        v!(2),
        call!(LIST_CONS, v!(3), v!(1), v!(0))
    );
    let result = if tail {
        call!(LIST_PAIRWISE, v!(4), v!(3), v!(1))
    } else {
        pi!(
            v!(4),
            pi!(
                call!(LIST_MEM, v!(5), v!(0), v!(2)),
                apply(v!(5), [v!(4), v!(1)])?
            )
        )
    };
    let ty = pi!(
        s!(1),
        pi!(
            rel.clone(),
            pi!(v!(1), pi!(call!(LIST, v!(2)), pi!(domain.clone(), result)))
        )
    );
    let cons_result = if tail {
        call!(LIST_PAIRWISE, v!(8), v!(7), v!(0))
    } else {
        pi!(
            v!(8),
            pi!(
                call!(LIST_MEM, v!(9), v!(0), v!(1)),
                apply(v!(9), [v!(3), v!(1)])?
            )
        )
    };
    let motive = lam!(
        call!(LIST, v!(4)),
        lam!(
            call!(LIST_PAIRWISE, v!(5), v!(4), v!(0)),
            eliminate(
                LIST,
                Elimination::Case,
                1,
                lam!(call!(LIST, v!(6)), s!(0)),
                v!(1),
                vec![g!(TRUE), lam!(v!(6), lam!(call!(LIST, v!(7)), cons_result))]
            )?
        )
    );
    let cons = lam!(
        v!(4),
        lam!(
            call!(LIST, v!(5)),
            lam!(
                pi!(
                    v!(6),
                    pi!(
                        call!(LIST_MEM, v!(7), v!(0), v!(1)),
                        apply(v!(7), [v!(3), v!(1)])?
                    )
                ),
                lam!(
                    call!(LIST_PAIRWISE, v!(7), v!(6), v!(1)),
                    v!(if tail { 0 } else { 1 })
                )
            )
        )
    );
    let body = lam!(
        s!(1),
        lam!(
            rel,
            lam!(
                v!(1),
                lam!(
                    call!(LIST, v!(2)),
                    lam!(
                        domain,
                        eliminate(
                            LIST_PAIRWISE,
                            Elimination::Case,
                            0,
                            motive,
                            v!(0),
                            vec![g!(TRUE_INTRO), cons]
                        )?
                    )
                )
            )
        )
    );
    Ok(theorem(
        if tail {
            LIST_PAIRWISE_OF_CONS
        } else {
            LIST_REL_OF_PAIRWISE_CONS
        },
        ty,
        body,
    ))
}

// Iff holds exactly two implications. Projection returns an implication,
// so partially applied mp/mpr are usable as ordinary functions.
fn iff_family() -> Result<Declaration> {
    Ok(family(
        IFF,
        vec![s!(0), s!(0)],
        0,
        vec![ctor(
            IFF_INTRO,
            vec![pi!(v!(1), v!(1)), pi!(v!(1), v!(3))],
            call!(IFF, v!(3), v!(2)),
        )],
    ))
}

fn iff_projection(forward: bool) -> Result<Declaration> {
    // In a scope ending in P, Q, h, return P -> Q or Q -> P.
    let result = pi!(
        v!(if forward { 2 } else { 1 }),
        v!(if forward { 2 } else { 3 })
    );
    let ty = pi!(s!(0), pi!(s!(0), pi!(call!(IFF, v!(1), v!(0)), result)));
    let branch = lam!(
        pi!(v!(2), v!(2)),
        lam!(pi!(v!(2), v!(4)), v!(if forward { 1 } else { 0 }))
    );
    let motive = lam!(
        call!(IFF, v!(2), v!(1)),
        pi!(
            v!(if forward { 3 } else { 2 }),
            v!(if forward { 3 } else { 4 })
        )
    );
    let body = lam!(
        s!(0),
        lam!(
            s!(0),
            lam!(
                call!(IFF, v!(1), v!(0)),
                eliminate(IFF, Elimination::Case, 0, motive, v!(0), vec![branch])?
            )
        )
    );
    Ok(theorem(if forward { IFF_MP } else { IFF_MPR }, ty, body))
}

fn modus_tollens() -> Result<Declaration> {
    // P, Q, f : P -> Q, nq : Not Q, p : P |- nq (f p)
    let ty = pi!(
        s!(0),
        pi!(
            s!(0),
            pi!(pi!(v!(1), v!(1)), pi!(call!(NOT, v!(1)), call!(NOT, v!(3))))
        )
    );
    let body = lam!(
        s!(0),
        lam!(
            s!(0),
            lam!(
                pi!(v!(1), v!(1)),
                lam!(
                    call!(NOT, v!(1)),
                    lam!(v!(3), apply(v!(1), [apply(v!(2), [v!(0)])?])?)
                )
            )
        )
    );
    Ok(theorem(MT, ty, body))
}

macro_rules! list {
    ($a:expr) => {
        call!(LIST, $a)
    };
}
macro_rules! cons {
    ($a:expr, $h:expr, $t:expr) => {
        call!(LIST_CONS, $a, $h, $t)
    };
}
macro_rules! mem {
    ($a:expr, $x:expr, $xs:expr) => {
        call!(LIST_MEM, $a, $x, $xs)
    };
}

// A, a, h, t, e : a = h. Transport head membership along e.
fn mem_of_eq() -> Result<Declaration> {
    let ty = pi!(
        s!(1),
        pi!(
            v!(0),
            pi!(
                v!(1),
                pi!(
                    list!(v!(2)),
                    pi!(
                        eq!(v!(3), v!(2), v!(1)),
                        mem!(v!(4), v!(3), cons!(v!(4), v!(2), v!(1)))
                    )
                )
            )
        )
    );
    let body = lam!(
        s!(1),
        lam!(
            v!(0),
            lam!(
                v!(1),
                lam!(
                    list!(v!(2)),
                    lam!(
                        eq!(v!(3), v!(2), v!(1)),
                        e!(Node::Transport(
                            v!(4),
                            v!(3),
                            v!(2),
                            lam!(v!(4), mem!(v!(5), v!(4), cons!(v!(5), v!(0), v!(2)))),
                            v!(0),
                            call!(LIST_MEM_HEAD, v!(4), v!(3), v!(1))
                        ))
                    )
                )
            )
        )
    );
    Ok(theorem(LIST_MEM_OF_EQ, ty, body))
}

// A, a, h, t, P, on_head : a=h -> P, on_tail : Mem a t -> P,
// member : Mem a (h::t). Eliminate the already checked inversion's Or.
fn mem_cons_case() -> Result<Declaration> {
    let hd = pi!(eq!(v!(4), v!(3), v!(2)), v!(1));
    let tl = pi!(mem!(v!(5), v!(4), v!(2)), v!(2));
    let member = mem!(v!(6), v!(5), cons!(v!(6), v!(4), v!(3)));
    let ty = pi!(
        s!(1),
        pi!(
            v!(0),
            pi!(
                v!(1),
                pi!(
                    list!(v!(2)),
                    pi!(
                        s!(0),
                        pi!(hd.clone(), pi!(tl.clone(), pi!(member.clone(), v!(3))))
                    )
                )
            )
        )
    );
    // scope: A a h t P on_head on_tail member
    let motive = lam!(
        call!(OR, eq!(v!(7), v!(6), v!(5)), mem!(v!(7), v!(6), v!(4))),
        v!(4)
    );
    let head = lam!(eq!(v!(7), v!(6), v!(5)), apply(v!(3), [v!(0)])?);
    let tail = lam!(mem!(v!(7), v!(6), v!(4)), apply(v!(2), [v!(0)])?);
    let split = call!(
        LIST_EQ_OR_MEM_OF_MEM_CONS,
        v!(7),
        v!(6),
        v!(5),
        v!(4),
        v!(0)
    );
    let body = lam!(
        s!(1),
        lam!(
            v!(0),
            lam!(
                v!(1),
                lam!(
                    list!(v!(2)),
                    lam!(
                        s!(0),
                        lam!(
                            hd,
                            lam!(
                                tl,
                                lam!(
                                    member,
                                    eliminate(
                                        OR,
                                        Elimination::Case,
                                        0,
                                        motive,
                                        split,
                                        vec![head, tail]
                                    )?
                                )
                            )
                        )
                    )
                )
            )
        )
    );
    Ok(theorem(LIST_MEM_CONS_CASE, ty, body))
}

// A, a, h, xs, ys, f : Mem a xs -> Mem a ys,
// p : Mem a (h::xs) |- Mem a (h::ys).
fn mem_cons_map() -> Result<Declaration> {
    let f = pi!(mem!(v!(4), v!(3), v!(1)), mem!(v!(5), v!(4), v!(1)));
    let p = mem!(v!(5), v!(4), cons!(v!(5), v!(3), v!(2)));
    let ty = pi!(
        s!(1),
        pi!(
            v!(0),
            pi!(
                v!(1),
                pi!(
                    list!(v!(2)),
                    pi!(
                        list!(v!(3)),
                        pi!(
                            f.clone(),
                            pi!(p.clone(), mem!(v!(6), v!(5), cons!(v!(6), v!(4), v!(2))))
                        )
                    )
                )
            )
        )
    );
    // scope: A a h xs ys f p
    let head = lam!(
        eq!(v!(6), v!(5), v!(4)),
        call!(LIST_MEM_OF_EQ, v!(7), v!(6), v!(5), v!(3), v!(0))
    );
    let tail = lam!(
        mem!(v!(6), v!(5), v!(3)),
        call!(
            LIST_MEM_TAIL,
            v!(7),
            v!(6),
            v!(5),
            v!(3),
            apply(v!(2), [v!(0)])?
        )
    );
    let body = lam!(
        s!(1),
        lam!(
            v!(0),
            lam!(
                v!(1),
                lam!(
                    list!(v!(2)),
                    lam!(
                        list!(v!(3)),
                        lam!(
                            f,
                            lam!(
                                p,
                                call!(
                                    LIST_MEM_CONS_CASE,
                                    v!(6),
                                    v!(5),
                                    v!(4),
                                    v!(3),
                                    mem!(v!(6), v!(5), cons!(v!(6), v!(4), v!(2))),
                                    head,
                                    tail,
                                    v!(0)
                                )
                            )
                        )
                    )
                )
            )
        )
    );
    Ok(theorem(LIST_MEM_CONS_MAP, ty, body))
}

// A, a, h, k, t, p : Mem a (h::k::t) |- Mem a (k::h::t).
fn mem_swap() -> Result<Declaration> {
    let p = mem!(
        v!(4),
        v!(3),
        cons!(v!(4), v!(2), cons!(v!(4), v!(1), v!(0)))
    );
    let ty = pi!(
        s!(1),
        pi!(
            v!(0),
            pi!(
                v!(1),
                pi!(
                    v!(2),
                    pi!(
                        list!(v!(3)),
                        pi!(
                            p.clone(),
                            mem!(
                                v!(5),
                                v!(4),
                                cons!(v!(5), v!(2), cons!(v!(5), v!(3), v!(1)))
                            )
                        )
                    )
                )
            )
        )
    );
    // scope: A a h k t p. Head membership at h moves one position right.
    let head = lam!(
        eq!(v!(5), v!(4), v!(3)),
        call!(
            LIST_MEM_TAIL,
            v!(6),
            v!(5),
            v!(3),
            cons!(v!(6), v!(4), v!(2)),
            call!(LIST_MEM_OF_EQ, v!(6), v!(5), v!(4), v!(2), v!(0))
        )
    );
    // For tail membership at k::t, split again: membership at k becomes
    // head, membership at t gets lifted twice.
    let tail = lam!(
        mem!(v!(5), v!(4), cons!(v!(5), v!(2), v!(1))),
        call!(
            LIST_MEM_CONS_CASE,
            v!(6),
            v!(5),
            v!(3),
            v!(2),
            mem!(
                v!(6),
                v!(5),
                cons!(v!(6), v!(3), cons!(v!(6), v!(4), v!(2)))
            ),
            lam!(
                eq!(v!(6), v!(5), v!(3)),
                call!(
                    LIST_MEM_OF_EQ,
                    v!(7),
                    v!(6),
                    v!(4),
                    cons!(v!(7), v!(5), v!(3)),
                    v!(0)
                )
            ),
            lam!(
                mem!(v!(6), v!(5), v!(2)),
                call!(
                    LIST_MEM_TAIL,
                    v!(7),
                    v!(6),
                    v!(4),
                    cons!(v!(7), v!(5), v!(3)),
                    call!(LIST_MEM_TAIL, v!(7), v!(6), v!(5), v!(3), v!(0))
                )
            ),
            v!(0)
        )
    );
    let body = lam!(
        s!(1),
        lam!(
            v!(0),
            lam!(
                v!(1),
                lam!(
                    v!(2),
                    lam!(
                        list!(v!(3)),
                        lam!(
                            p,
                            call!(
                                LIST_MEM_CONS_CASE,
                                v!(5),
                                v!(4),
                                v!(3),
                                cons!(v!(5), v!(2), v!(1)),
                                mem!(
                                    v!(5),
                                    v!(4),
                                    cons!(v!(5), v!(2), cons!(v!(5), v!(3), v!(1)))
                                ),
                                head,
                                tail,
                                v!(0)
                            )
                        )
                    )
                )
            )
        )
    );
    Ok(theorem(LIST_MEM_SWAP, ty, body))
}

macro_rules! perm {
    ($a:expr, $xs:expr, $ys:expr) => {
        call!(LIST_PERM, $a, $xs, $ys)
    };
}
macro_rules! mem_iff {
    ($a:expr, $x:expr, $xs:expr, $ys:expr) => {
        call!(IFF, mem!($a, $x, $xs), mem!($a, $x, $ys))
    };
}

// Induct on the permutation evidence, keeping the queried element fixed.
// Explicit argument order: A, xs, ys, p : Perm A xs ys, a : A.
fn perm_mem_iff() -> Result<Declaration> {
    let p = perm!(v!(2), v!(1), v!(0));
    let ty = pi!(
        s!(1),
        pi!(
            list!(v!(0)),
            pi!(
                list!(v!(1)),
                pi!(p.clone(), pi!(v!(3), mem_iff!(v!(4), v!(0), v!(3), v!(2))))
            )
        )
    );
    // Ambient scope: A xs ys p a. Motive ranges over both list indices
    // and the permutation witness, not just the original endpoints.
    let motive = lam!(
        list!(v!(4)),
        lam!(
            list!(v!(5)),
            lam!(
                perm!(v!(6), v!(1), v!(0)),
                mem_iff!(v!(7), v!(3), v!(2), v!(1))
            )
        )
    );
    let nil_mem = mem!(v!(4), v!(0), call!(LIST_NIL, v!(4)));
    let nil_branch = call!(
        IFF_INTRO,
        nil_mem.clone(),
        nil_mem.clone(),
        lam!(nil_mem.clone(), v!(0)),
        lam!(nil_mem, v!(0))
    );
    // Cons fields h l r q, followed by the IH. Scope A xs ys p a h l r q ih.
    let cons_branch = lam!(
        v!(4),
        lam!(
            list!(v!(5)),
            lam!(
                list!(v!(6)),
                lam!(
                    perm!(v!(7), v!(1), v!(0)),
                    lam!(
                        mem_iff!(v!(8), v!(4), v!(2), v!(1)),
                        call!(
                            IFF_INTRO,
                            mem!(v!(9), v!(5), cons!(v!(9), v!(4), v!(3))),
                            mem!(v!(9), v!(5), cons!(v!(9), v!(4), v!(2))),
                            call!(
                                LIST_MEM_CONS_MAP,
                                v!(9),
                                v!(5),
                                v!(4),
                                v!(3),
                                v!(2),
                                call!(
                                    IFF_MP,
                                    mem!(v!(9), v!(5), v!(3)),
                                    mem!(v!(9), v!(5), v!(2)),
                                    v!(0)
                                )
                            ),
                            call!(
                                LIST_MEM_CONS_MAP,
                                v!(9),
                                v!(5),
                                v!(4),
                                v!(2),
                                v!(3),
                                call!(
                                    IFF_MPR,
                                    mem!(v!(9), v!(5), v!(3)),
                                    mem!(v!(9), v!(5), v!(2)),
                                    v!(0)
                                )
                            )
                        )
                    )
                )
            )
        )
    );
    // Swap fields x y t: Perm (y::x::t) (x::y::t).
    // Scope A xs ys p a x y t.
    let swap_branch = lam!(
        v!(4),
        lam!(
            v!(5),
            lam!(
                list!(v!(6)),
                call!(
                    IFF_INTRO,
                    mem!(
                        v!(7),
                        v!(3),
                        cons!(v!(7), v!(1), cons!(v!(7), v!(2), v!(0)))
                    ),
                    mem!(
                        v!(7),
                        v!(3),
                        cons!(v!(7), v!(2), cons!(v!(7), v!(1), v!(0)))
                    ),
                    call!(LIST_MEM_SWAP, v!(7), v!(3), v!(1), v!(2), v!(0)),
                    call!(LIST_MEM_SWAP, v!(7), v!(3), v!(2), v!(1), v!(0))
                )
            )
        )
    );
    // Trans fields l m r q1 q2 followed by ih1 ih2. Compose implications
    // in opposite orders. Scope A xs ys p a l m r q1 q2 ih1 ih2.
    let trans_branch = lam!(
        list!(v!(4)),
        lam!(
            list!(v!(5)),
            lam!(
                list!(v!(6)),
                lam!(
                    perm!(v!(7), v!(2), v!(1)),
                    lam!(
                        perm!(v!(8), v!(2), v!(1)),
                        lam!(
                            mem_iff!(v!(9), v!(5), v!(4), v!(3)),
                            lam!(
                                mem_iff!(v!(10), v!(6), v!(4), v!(3)),
                                call!(
                                    IFF_INTRO,
                                    mem!(v!(11), v!(7), v!(6)),
                                    mem!(v!(11), v!(7), v!(4)),
                                    lam!(
                                        mem!(v!(11), v!(7), v!(6)),
                                        call!(
                                            IFF_MP,
                                            mem!(v!(12), v!(8), v!(6)),
                                            mem!(v!(12), v!(8), v!(5)),
                                            v!(1),
                                            call!(
                                                IFF_MP,
                                                mem!(v!(12), v!(8), v!(7)),
                                                mem!(v!(12), v!(8), v!(6)),
                                                v!(2),
                                                v!(0)
                                            )
                                        )
                                    ),
                                    lam!(
                                        mem!(v!(11), v!(7), v!(4)),
                                        call!(
                                            IFF_MPR,
                                            mem!(v!(12), v!(8), v!(7)),
                                            mem!(v!(12), v!(8), v!(6)),
                                            v!(2),
                                            call!(
                                                IFF_MPR,
                                                mem!(v!(12), v!(8), v!(6)),
                                                mem!(v!(12), v!(8), v!(5)),
                                                v!(1),
                                                v!(0)
                                            )
                                        )
                                    )
                                )
                            )
                        )
                    )
                )
            )
        )
    );
    let body = lam!(
        s!(1),
        lam!(
            list!(v!(0)),
            lam!(
                list!(v!(1)),
                lam!(
                    p,
                    lam!(
                        v!(3),
                        eliminate(
                            LIST_PERM,
                            Elimination::Induction,
                            0,
                            motive,
                            v!(1),
                            vec![nil_branch, cons_branch, swap_branch, trans_branch]
                        )?
                    )
                )
            )
        )
    );
    Ok(theorem(LIST_PERM_MEM_IFF, ty, body))
}

// Exact same Bool-eliminator syntax as executable conditionals, with a
// constant Type motive. Branches are explicitly true/false values.
fn bool_ite(carrier_index: u32, b: Expr, yes: Expr, no: Expr) -> Result<Expr> {
    Ok(e!(Node::BoolEliminate {
        motive_sort: 1,
        motive: lam!(e!(Node::Bool), v!(carrier_index + 1)),
        subject: b,
        on_false: no,
        on_true: yes
    }))
}

fn ite_eq_left() -> Result<Declaration> {
    // A, b, x, y, chosen : b=true. Transport reflexivity from true to b.
    let boolean = e!(Node::Bool);
    let yes = e!(Node::BoolLit(true));
    let h = eq!(boolean.clone(), v!(2), yes.clone());
    let ty = pi!(
        s!(1),
        pi!(
            boolean.clone(),
            pi!(
                v!(1),
                pi!(
                    v!(2),
                    pi!(
                        h.clone(),
                        eq!(v!(4), bool_ite(4, v!(3), v!(2), v!(1))?, v!(2))
                    )
                )
            )
        )
    );
    let body = lam!(
        s!(1),
        lam!(
            boolean.clone(),
            lam!(
                v!(1),
                lam!(
                    v!(2),
                    lam!(
                        h,
                        e!(Node::Transport(
                            boolean.clone(),
                            yes.clone(),
                            v!(3),
                            lam!(
                                boolean.clone(),
                                eq!(v!(5), bool_ite(5, v!(0), v!(3), v!(2))?, v!(3))
                            ),
                            call!(EQ_SYMM, boolean, v!(3), yes, v!(0)),
                            e!(Node::Refl(v!(4), v!(2)))
                        ))
                    )
                )
            )
        )
    );
    Ok(theorem(ITE_EQ_LEFT, ty, body))
}

fn ite_eq_right() -> Result<Declaration> {
    // A, b, x, y, skipped : Not(b=true). Split on b; the true branch
    // contradicts reflexivity, while the false branch reduces to refl.
    let boolean = e!(Node::Bool);
    let yes = e!(Node::BoolLit(true));
    let h = call!(NOT, eq!(boolean.clone(), v!(2), yes.clone()));
    let ty = pi!(
        s!(1),
        pi!(
            boolean.clone(),
            pi!(
                v!(1),
                pi!(
                    v!(2),
                    pi!(
                        h.clone(),
                        eq!(v!(4), bool_ite(4, v!(3), v!(2), v!(1))?, v!(1))
                    )
                )
            )
        )
    );
    let motive = lam!(
        boolean.clone(),
        pi!(
            call!(NOT, eq!(boolean.clone(), v!(0), yes.clone())),
            eq!(v!(5), bool_ite(5, v!(1), v!(3), v!(2))?, v!(2))
        )
    );
    let on_false = lam!(
        call!(
            NOT,
            eq!(boolean.clone(), e!(Node::BoolLit(false)), yes.clone())
        ),
        e!(Node::Refl(v!(4), v!(1)))
    );
    let on_true = lam!(
        call!(NOT, eq!(boolean.clone(), yes.clone(), yes.clone())),
        call!(
            FALSE_ELIM,
            eq!(v!(4), v!(2), v!(1)),
            apply(v!(0), [e!(Node::Refl(boolean.clone(), yes))])?
        )
    );
    // Eliminate before introducing the condition proof so it can vary
    // with the scrutinee in the motive.
    let body = lam!(
        s!(1),
        lam!(
            boolean.clone(),
            lam!(
                v!(1),
                lam!(
                    v!(2),
                    e!(Node::BoolEliminate {
                        motive_sort: 0,
                        motive,
                        subject: v!(2),
                        on_false,
                        on_true
                    })
                )
            )
        )
    );
    Ok(theorem(ITE_EQ_RIGHT, ty, body))
}

// Mesh's surface Int is a signed 64-bit word, including at the boundary
// of wrapping arithmetic. Both order names must use this exact predicate.
fn int_le(a: Expr, b: Expr, result: bool) -> Result<Expr> {
    Ok(eq!(
        e!(Node::Bool),
        e!(Node::Prim(Primitive::IntLe, vec![a, b])),
        e!(Node::BoolLit(result))
    ))
}

// Private, repository-owned evidence transport, not a public evidence format.
// Eight magic/version bytes, then five little-endian u32 fields: evidence
// version, model version, model byte length, BDD node count, gate root count.
// The small model is canonical JSON; the large certificate is a packed
// sequence of (var, low, high) u32 triples followed by u32 gate roots.
// There is no padding, optional field, compression or trailing data.
// Dependent profile V2 embeds scalar V2 evidence, independent of standalone issuance.
const LIBRARY_SCALAR_EVIDENCE_VERSION: u32 = 2;
const LIBRARY_SCALAR_MAGIC: &[u8; 8] = b"MESHSB01";
const LIBRARY_SCALAR_HEADER_BYTES: usize = 28;
const MAX_LIBRARY_SCALAR_BYTES: usize = 4 * 1024 * 1024;
const MAX_LIBRARY_MODEL_BYTES: usize = 4 * 1024;
const INT_LE_TRANS_BYTES: &[u8] = include_bytes!("verify_dependent_int_le_trans.bin");
const INT_LE_REVERSAL_BYTES: &[u8] = include_bytes!("verify_dependent_int_le_reversal.bin");

struct StoredScalarEvidence {
    model: Model,
    certificate: Certificate,
}

struct LoadedScalarEvidence {
    model: Model,
    certificate: Arc<Certificate>,
}

// Cache only decoded data, not checked environments or proof verdicts.
// Every declaration check still reconstructs and verifies the ScalarProof.
static INT_LE_TRANS_EVIDENCE: OnceLock<Result<LoadedScalarEvidence>> = OnceLock::new();
static INT_LE_REVERSAL_EVIDENCE: OnceLock<Result<LoadedScalarEvidence>> = OnceLock::new();

// Called only on exact four-byte fields after the enclosing header or
// certificate section has been length-checked.
fn scalar_word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().expect("four-byte scalar evidence field"))
}

fn decode_scalar_evidence(bytes: &[u8]) -> Result<StoredScalarEvidence> {
    if bytes.len() > MAX_LIBRARY_SCALAR_BYTES {
        return Err(CheckError::SizeLimit);
    }
    let invalid = CheckError::InvalidScalarCertificate;
    let header = bytes
        .get(..LIBRARY_SCALAR_HEADER_BYTES)
        .ok_or_else(|| invalid.clone())?;
    if &header[..8] != LIBRARY_SCALAR_MAGIC
        || scalar_word(&header[8..12]) != LIBRARY_SCALAR_EVIDENCE_VERSION
        || scalar_word(&header[12..16]) != MODEL_VERSION
    {
        return Err(invalid);
    }

    let model_len = scalar_word(&header[16..20]) as usize;
    let node_count = scalar_word(&header[20..24]) as usize;
    let root_count = scalar_word(&header[24..28]) as usize;
    if model_len > MAX_LIBRARY_MODEL_BYTES
        || node_count > MAX_BDD_NODES
        || root_count > MAX_GATE_ROOTS
    {
        return Err(CheckError::SizeLimit);
    }
    // These bounded counts keep the arithmetic within usize even on 32-bit
    // platforms. Validate the exact length before parsing or allocating.
    let model_end = LIBRARY_SCALAR_HEADER_BYTES + model_len;
    let nodes_end = model_end + 12 * node_count;
    if bytes.len() != nodes_end + 4 * root_count {
        return Err(invalid);
    }

    let model_bytes = &bytes[LIBRARY_SCALAR_HEADER_BYTES..model_end];
    let model: Model = serde_json::from_slice(model_bytes).map_err(|_| invalid.clone())?;
    if serde_json::to_vec(&model).map_err(|_| invalid.clone())? != model_bytes {
        return Err(invalid);
    }

    let mut nodes = Vec::new();
    nodes
        .try_reserve_exact(node_count)
        .map_err(|_| CheckError::Allocation)?;
    for record in bytes[model_end..nodes_end].chunks_exact(12) {
        nodes.push(BddNode {
            var: scalar_word(&record[..4]),
            low: scalar_word(&record[4..8]),
            high: scalar_word(&record[8..12]),
        });
    }
    let mut gate_roots = Vec::new();
    gate_roots
        .try_reserve_exact(root_count)
        .map_err(|_| CheckError::Allocation)?;
    for record in bytes[nodes_end..].chunks_exact(4) {
        gate_roots.push(scalar_word(record));
    }
    // Fixed-width little-endian words and the exact length give the
    // certificate a unique encoding without reserializing it. Its validity
    // remains solely the responsibility of the full scalar kernel check.
    Ok(StoredScalarEvidence {
        model,
        certificate: Certificate { nodes, gate_roots },
    })
}

fn scalar_obligation(proposition: &Expr) -> Result<Model> {
    let mut budget = Budget::new(Limits::default())?;
    let env = check_environment(&[], &mut budget)?;
    env.scalar_obligation(proposition, &mut budget)
}

fn scalar_evidence(
    proposition: Expr,
    bytes: &[u8],
    cache: &OnceLock<Result<LoadedScalarEvidence>>,
) -> Result<Expr> {
    let evidence = cache
        .get_or_init(|| {
            let stored = decode_scalar_evidence(bytes)?;
            Ok(LoadedScalarEvidence {
                model: stored.model,
                certificate: Arc::new(stored.certificate),
            })
        })
        .as_ref()
        .map_err(Clone::clone)?;
    // Fail closed if the finite obligation changes, even when an old
    // BDD would happen to be a valid proof of the new one.
    if scalar_obligation(&proposition)? != evidence.model {
        return Err(CheckError::InvalidScalarCertificate);
    }
    Expr::new(Node::ScalarProof {
        proposition,
        certificate: evidence.certificate.clone(),
    })
}

// (a b c : Int) -> a <= b -> b <= c -> a <= c.
fn int_le_trans_proposition() -> Result<Expr> {
    Ok(pi!(
        e!(Node::Int),
        pi!(
            e!(Node::Int),
            pi!(
                e!(Node::Int),
                pi!(
                    int_le(v!(2), v!(1), true)?,
                    pi!(int_le(v!(2), v!(1), true)?, int_le(v!(4), v!(2), true)?)
                )
            )
        )
    ))
}

fn int_le_trans() -> Result<Declaration> {
    let proposition = int_le_trans_proposition()?;
    let evidence = scalar_evidence(
        proposition.clone(),
        INT_LE_TRANS_BYTES,
        &INT_LE_TRANS_EVIDENCE,
    )?;
    Ok(theorem(INT_LE_TRANS, proposition, evidence))
}

// Not(Eq Bool b true) -> Eq Bool b false. This is ordinary Bool
// elimination and uses the checked Not and False eliminator, not a scalar
// axiom interpreting an arbitrary global as logical negation.
fn not_true_to_false(b: Expr) -> Result<Expr> {
    let boolean = e!(Node::Bool);
    let yes = e!(Node::BoolLit(true));
    let no = e!(Node::BoolLit(false));
    let motive = lam!(
        boolean.clone(),
        pi!(
            call!(NOT, eq!(boolean.clone(), v!(0), yes.clone())),
            eq!(boolean.clone(), v!(1), no.clone())
        )
    );
    let on_false = lam!(
        call!(NOT, eq!(boolean.clone(), no.clone(), yes.clone())),
        e!(Node::Refl(boolean.clone(), no.clone()))
    );
    let on_true = lam!(
        call!(NOT, eq!(boolean.clone(), yes.clone(), yes.clone())),
        call!(
            FALSE_ELIM,
            eq!(boolean.clone(), yes.clone(), no),
            e!(Node::App(v!(0), e!(Node::Refl(boolean, yes))))
        )
    );
    Expr::new(Node::BoolEliminate {
        motive_sort: 0,
        motive,
        subject: b,
        on_false,
        on_true,
    })
}

// (a b : Int) -> Not(a <= b) -> b <= a.
// First certify the finite scalar implication over a false comparison.
// Then use dependent Bool elimination to turn the actual Not hypothesis
// into the scalar lemma's equality-to-false premise.
fn int_le_reversal_proposition() -> Result<Expr> {
    Ok(pi!(
        e!(Node::Int),
        pi!(
            e!(Node::Int),
            pi!(int_le(v!(1), v!(0), false)?, int_le(v!(1), v!(2), true)?)
        )
    ))
}

fn int_le_of_not_le() -> Result<Declaration> {
    let scalar_evidence = scalar_evidence(
        int_le_reversal_proposition()?,
        INT_LE_REVERSAL_BYTES,
        &INT_LE_REVERSAL_EVIDENCE,
    )?;
    let proposition = pi!(
        e!(Node::Int),
        pi!(
            e!(Node::Int),
            pi!(
                call!(NOT, int_le(v!(1), v!(0), true)?),
                int_le(v!(1), v!(2), true)?
            )
        )
    );
    let evidence = lam!(
        e!(Node::Int),
        lam!(
            e!(Node::Int),
            lam!(
                call!(NOT, int_le(v!(1), v!(0), true)?),
                apply(
                    scalar_evidence,
                    [
                        v!(2),
                        v!(1),
                        e!(Node::App(
                            not_true_to_false(e!(Node::Prim(
                                Primitive::IntLe,
                                vec![v!(2), v!(1)]
                            )))?,
                            v!(0)
                        ))
                    ]
                )?
            )
        )
    );
    Ok(theorem(INT_LE_OF_NOT_LE, proposition, evidence))
}

// The Lean compatibility spelling names two presentations of the same
// signed-word order in Mesh. There is no unbounded Int or toInt conversion
// in this surface; both sides are literally the very same proposition.
fn bitvec_sle_iff_to_int_le() -> Result<Declaration> {
    let p = int_le(v!(1), v!(0), true)?;
    let proposition = pi!(
        e!(Node::Int),
        pi!(e!(Node::Int), call!(IFF, p.clone(), p.clone()))
    );
    let identity = lam!(p.clone(), v!(0));
    let evidence = lam!(
        e!(Node::Int),
        lam!(
            e!(Node::Int),
            call!(IFF_INTRO, p.clone(), p, identity.clone(), identity)
        )
    );
    Ok(theorem(BITVEC_SLE_IFF_TO_INT_LE, proposition, evidence))
}

#[cfg(test)]
mod tests {
    use super::*;
    use mesh_verify_core::dependent::CheckedEnv;

    // Use exactly the same proposition constructors as the built-in bodies.
    struct SignedScalarFixture {
        file: &'static str,
        bytes: &'static [u8],
        proposition: fn() -> Result<Expr>,
    }

    const SIGNED_SCALAR_FIXTURES: [SignedScalarFixture; 2] = [
        SignedScalarFixture {
            file: "verify_dependent_int_le_trans.bin",
            bytes: INT_LE_TRANS_BYTES,
            proposition: int_le_trans_proposition,
        },
        SignedScalarFixture {
            file: "verify_dependent_int_le_reversal.bin",
            bytes: INT_LE_REVERSAL_BYTES,
            proposition: int_le_reversal_proposition,
        },
    ];

    // The search table may contain nodes that no final gate root needs.
    // Retain every gate root and its transitive children, renumbering in
    // original topological order. This is producer-side only: the kernel
    // still rechecks all retained nodes and all gates.
    fn compact_certificate(certificate: Certificate) -> Certificate {
        let mut live = vec![false; certificate.nodes.len() + 2];
        for &root in &certificate.gate_roots {
            live[root as usize] = true;
        }
        for (i, node) in certificate.nodes.iter().enumerate().rev() {
            if live[i + 2] {
                live[node.low as usize] = true;
                live[node.high as usize] = true;
            }
        }
        let mut remap = vec![0; live.len()];
        remap[1] = 1;
        let mut nodes = Vec::new();
        for (i, mut node) in certificate.nodes.into_iter().enumerate() {
            if live[i + 2] {
                remap[i + 2] = nodes.len() as u32 + 2;
                node.low = remap[node.low as usize];
                node.high = remap[node.high as usize];
                nodes.push(node);
            }
        }
        Certificate {
            nodes,
            gate_roots: certificate
                .gate_roots
                .iter()
                .map(|&root| remap[root as usize])
                .collect(),
        }
    }

    fn check_stored_scalar_proof(proposition: Expr, stored: &StoredScalarEvidence) -> Result<()> {
        assert_eq!(scalar_obligation(&proposition)?, stored.model);
        let evidence = e!(Node::ScalarProof {
            proposition: proposition.clone(),
            certificate: Arc::new(stored.certificate.clone()),
        });
        let mut budget = proof_budget()?;
        let env = check_environment(&[], &mut budget)?;
        env.check_proof(&proposition, &evidence, &mut budget)?;
        Ok(())
    }

    fn encode_scalar_evidence(stored: &StoredScalarEvidence) -> Vec<u8> {
        let model = serde_json::to_vec(&stored.model).unwrap();
        let certificate = &stored.certificate;
        assert!(model.len() <= MAX_LIBRARY_MODEL_BYTES);
        assert!(certificate.nodes.len() <= MAX_BDD_NODES);
        assert!(certificate.gate_roots.len() <= MAX_GATE_ROOTS);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(LIBRARY_SCALAR_MAGIC);
        for word in [
            LIBRARY_SCALAR_EVIDENCE_VERSION,
            MODEL_VERSION,
            model.len() as u32,
            certificate.nodes.len() as u32,
            certificate.gate_roots.len() as u32,
        ] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        bytes.extend_from_slice(&model);
        for node in &certificate.nodes {
            for word in [node.var, node.low, node.high] {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
        for root in &certificate.gate_roots {
            bytes.extend_from_slice(&root.to_le_bytes());
        }
        assert!(bytes.len() <= MAX_LIBRARY_SCALAR_BYTES);
        bytes
    }

    fn generate_scalar_fixture(fixture: &SignedScalarFixture) -> Result<Vec<u8>> {
        use mesh_verify_core::scalar_decision::{self, Decision};

        let proposition = (fixture.proposition)()?;
        let model = scalar_obligation(&proposition)?;
        let Decision::Equivalent(certificate) = scalar_decision::decide_for_profile(
            &model,
            mesh_verify_core::scalar_circuit::CircuitProfile::V2,
        )
        .map_err(|_| CheckError::InvalidScalarCertificate)?
        else {
            return Err(CheckError::InvalidScalarCertificate);
        };
        let stored = StoredScalarEvidence {
            model,
            certificate: compact_certificate(certificate),
        };
        check_stored_scalar_proof(proposition, &stored)?;
        Ok(encode_scalar_evidence(&stored))
    }

    #[test]
    fn signed_scalar_fixtures_match_current_obligations_and_search() -> Result<()> {
        for fixture in &SIGNED_SCALAR_FIXTURES {
            let stored = decode_scalar_evidence(fixture.bytes)?;
            check_stored_scalar_proof((fixture.proposition)()?, &stored)?;
            assert!(fixture.bytes == encode_scalar_evidence(&stored));
            assert!(
                fixture.bytes == generate_scalar_fixture(fixture)?,
                "{} differs from current canonical evidence; see dependent-builtins.md",
                fixture.file
            );
        }
        Ok(())
    }

    #[test]
    #[ignore = "maintainer-only: rewrites checked-in evidence files"]
    fn regenerate_signed_scalar_certificates() -> Result<()> {
        // Validate both regenerated obligations before replacing either file.
        let generated = SIGNED_SCALAR_FIXTURES
            .iter()
            .map(generate_scalar_fixture)
            .collect::<Result<Vec<_>>>()?;
        for (fixture, bytes) in SIGNED_SCALAR_FIXTURES.iter().zip(generated) {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src")
                .join(fixture.file);
            std::fs::write(path, bytes).unwrap();
        }
        Ok(())
    }

    #[test]
    fn signed_scalar_loader_rejects_stale_and_malformed_data() -> Result<()> {
        for (offset, wrong_version) in [
            (0, 0), // magic/transport version
            (8, LIBRARY_SCALAR_EVIDENCE_VERSION - 1),
            (12, MODEL_VERSION - 1),
        ] {
            let mut stale = INT_LE_REVERSAL_BYTES.to_vec();
            stale[offset..offset + 4].copy_from_slice(&wrong_version.to_le_bytes());
            assert!(matches!(
                decode_scalar_evidence(&stale),
                Err(CheckError::InvalidScalarCertificate)
            ));
        }
        let mut trailing = INT_LE_REVERSAL_BYTES.to_vec();
        trailing.push(0);
        for malformed in [
            trailing.as_slice(),
            &INT_LE_REVERSAL_BYTES[..INT_LE_REVERSAL_BYTES.len() - 1],
            &INT_LE_REVERSAL_BYTES[..LIBRARY_SCALAR_HEADER_BYTES - 1],
            &INT_LE_REVERSAL_BYTES[1..],
        ] {
            assert!(matches!(
                decode_scalar_evidence(malformed),
                Err(CheckError::InvalidScalarCertificate)
            ));
        }
        for (offset, oversized) in [
            (16, MAX_LIBRARY_MODEL_BYTES + 1),
            (20, MAX_BDD_NODES + 1),
            (24, MAX_GATE_ROOTS + 1),
        ] {
            let mut malformed = INT_LE_REVERSAL_BYTES.to_vec();
            malformed[offset..offset + 4].copy_from_slice(&(oversized as u32).to_le_bytes());
            assert!(matches!(
                decode_scalar_evidence(&malformed),
                Err(CheckError::SizeLimit)
            ));
        }
        assert!(matches!(
            decode_scalar_evidence(&vec![0; MAX_LIBRARY_SCALAR_BYTES + 1]),
            Err(CheckError::SizeLimit)
        ));

        // Correct total length is not enough: the small model must still
        // use its exact canonical JSON encoding.
        let mut noncanonical = INT_LE_REVERSAL_BYTES.to_vec();
        let model_len = scalar_word(&noncanonical[16..20]);
        noncanonical.insert(LIBRARY_SCALAR_HEADER_BYTES, b' ');
        noncanonical[16..20].copy_from_slice(&(model_len + 1).to_le_bytes());
        assert!(matches!(
            decode_scalar_evidence(&noncanonical),
            Err(CheckError::InvalidScalarCertificate)
        ));

        // No cache entry, even one with a valid certificate for the wrong
        // obligation, can establish a changed proposition.
        assert!(matches!(
            scalar_evidence(
                int_le_trans_proposition()?,
                INT_LE_REVERSAL_BYTES,
                &OnceLock::new()
            ),
            Err(CheckError::InvalidScalarCertificate)
        ));

        // A matching model and canonical transport are not a verdict.
        // Tamper with a gate root, load it successfully, and require the
        // kernel to reject the resulting ScalarProof on every check.
        let mut stored = decode_scalar_evidence(INT_LE_REVERSAL_BYTES)?;
        stored.certificate.gate_roots[0] ^= 1;
        let corrupt = encode_scalar_evidence(&stored);
        let proposition = int_le_reversal_proposition()?;
        let cache = OnceLock::new();
        for _ in 0..2 {
            let evidence = scalar_evidence(proposition.clone(), &corrupt, &cache)?;
            let mut budget = proof_budget()?;
            let env = check_environment(&[], &mut budget)?;
            assert!(matches!(
                env.check_proof(&proposition, &evidence, &mut budget),
                Err(CheckError::InvalidScalarCertificate)
            ));
        }
        Ok(())
    }

    fn budget() -> Budget {
        Budget::new(Limits::default()).unwrap()
    }

    #[test]
    fn complete_builtin_environment_checks() -> Result<()> {
        let ds = declarations()?;
        let mut b = budget();
        let _ = check_environment(&ds, &mut b)?;
        assert!(b.remaining() > 0);
        Ok(())
    }

    #[test]
    fn proof_side_list_families_check() -> Result<()> {
        let mut b = proof_budget()?;
        let env = extended_env(&mut b)?;
        let nat = e!(Node::Nat);
        let a = e!(Node::NatLit(3));
        let nil = call!(LIST_NIL, nat.clone());
        let xs = call!(LIST_CONS, nat.clone(), a.clone(), nil.clone());
        let mem = call!(LIST_MEM_HEAD, nat.clone(), a.clone(), nil.clone());
        env.check_proof(
            &call!(LIST_MEM, nat.clone(), a.clone(), xs.clone()),
            &mem,
            &mut b,
        )?;
        let perm = call!(LIST_PERM_REFL, nat.clone(), xs.clone());
        env.check_proof(
            &call!(LIST_PERM, nat.clone(), xs.clone(), xs.clone()),
            &perm,
            &mut b,
        )?;
        let relation = lam!(nat.clone(), lam!(nat.clone(), g!(TRUE)));
        let ordered_nil = call!(LIST_PAIRWISE_NIL, nat.clone(), relation.clone());
        let lower = lam!(
            nat.clone(),
            lam!(
                call!(LIST_MEM, nat.clone(), v!(0), nil.clone()),
                g!(TRUE_INTRO)
            )
        );
        let pw = call!(
            LIST_PAIRWISE_CONS,
            nat.clone(),
            relation.clone(),
            a,
            nil,
            lower,
            ordered_nil
        );
        env.check_proof(
            &call!(LIST_PAIRWISE, nat.clone(), relation.clone(), xs.clone()),
            &pw,
            &mut b,
        )?;
        let a = e!(Node::NatLit(3));
        let nil = call!(LIST_NIL, nat.clone());
        let tail_proof = call!(
            LIST_PAIRWISE_OF_CONS,
            nat.clone(),
            relation.clone(),
            a.clone(),
            nil.clone(),
            pw.clone()
        );
        env.check_proof(
            &call!(LIST_PAIRWISE, nat.clone(), relation.clone(), nil.clone()),
            &tail_proof,
            &mut b,
        )?;
        let member_type = call!(LIST_MEM, nat.clone(), v!(0), nil.clone());
        let relation_on_tail = pi!(nat.clone(), pi!(member_type, g!(TRUE)));
        env.check_proof(
            &relation_on_tail,
            &call!(
                LIST_REL_OF_PAIRWISE_CONS,
                nat.clone(),
                relation,
                a.clone(),
                nil.clone(),
                pw
            ),
            &mut b,
        )?;
        let decomposition = call!(
            LIST_EQ_OR_MEM_OF_MEM_CONS,
            nat.clone(),
            a.clone(),
            a.clone(),
            nil.clone(),
            mem.clone()
        );
        env.check_proof(
            &call!(
                OR,
                eq!(nat.clone(), a.clone(), a.clone()),
                call!(LIST_MEM, nat.clone(), a.clone(), nil.clone())
            ),
            &decomposition,
            &mut b,
        )?;
        let b_value = e!(Node::NatLit(7));
        let second = call!(LIST_CONS, nat.clone(), b_value.clone(), nil.clone());
        let left = call!(LIST_CONS, nat.clone(), b_value.clone(), xs.clone());
        let right = call!(LIST_CONS, nat.clone(), a.clone(), second);
        let swap = call!(LIST_PERM_SWAP, nat.clone(), a.clone(), b_value, nil.clone());
        env.check_proof(
            &call!(LIST_PERM, nat.clone(), left.clone(), right.clone()),
            &swap,
            &mut b,
        )?;
        assert!(env
            .check_proof(&call!(LIST_PERM, nat.clone(), right, left), &swap, &mut b)
            .is_err());
        assert!(env
            .check_proof(&call!(LIST_MEM, nat, a, nil), &mem, &mut b)
            .is_err());
        Ok(())
    }

    fn converts(env: &CheckedEnv, actual: Expr, expected: Expr, b: &mut Budget) -> Result<()> {
        let actual = env.infer(&actual, b)?;
        let expected = env.infer(&expected, b)?;
        assert!(actual.convertible(&expected, b)?);
        Ok(())
    }

    #[test]
    fn append_length_and_product_reduce() -> Result<()> {
        let mut b = budget();
        let env = check_environment(&declarations()?, &mut b)?;
        let nat = e!(Node::Nat);
        let boolean = e!(Node::Bool);
        let zero = e!(Node::NatLit(0));
        let one = e!(Node::NatLit(1));
        let nil = call!(LIST_NIL, nat.clone());
        let a = call!(LIST_CONS, nat.clone(), zero.clone(), nil.clone());
        let b_list = call!(LIST_CONS, nat.clone(), one.clone(), nil);
        let ab = call!(LIST_APPEND, nat.clone(), a, b_list.clone());
        converts(
            &env,
            ab.clone(),
            call!(LIST_CONS, nat.clone(), zero.clone(), b_list),
            &mut b,
        )?;
        converts(
            &env,
            call!(LIST_LENGTH, nat.clone(), ab),
            e!(Node::NatLit(2)),
            &mut b,
        )?;
        let yes = e!(Node::BoolLit(true));
        let p = call!(
            PROD_MK,
            nat.clone(),
            boolean.clone(),
            one.clone(),
            yes.clone()
        );
        converts(
            &env,
            call!(PROD_FST, nat.clone(), boolean.clone(), p.clone()),
            one,
            &mut b,
        )?;
        converts(&env, call!(PROD_SND, nat, boolean, p), yes, &mut b)?;
        Ok(())
    }

    #[test]
    fn equality_theorems_check_applied_signatures() -> Result<()> {
        let mut b = budget();
        let env = check_environment(&declarations()?, &mut b)?;
        let nat = e!(Node::Nat);
        let zero = e!(Node::NatLit(0));
        let refl = e!(Node::Refl(nat.clone(), zero.clone()));
        let plus_zero = e!(Node::Prim(
            Primitive::NatAdd,
            vec![zero.clone(), zero.clone()]
        ));
        let symm = call!(
            EQ_SYMM,
            nat.clone(),
            zero.clone(),
            plus_zero.clone(),
            refl.clone()
        );
        env.check_proof(
            &eq!(nat.clone(), plus_zero.clone(), zero.clone()),
            &symm,
            &mut b,
        )?;
        let trans = call!(
            EQ_TRANS,
            nat.clone(),
            zero.clone(),
            plus_zero,
            zero.clone(),
            refl.clone(),
            symm
        );
        env.check_proof(
            &eq!(nat.clone(), zero.clone(), zero.clone()),
            &trans,
            &mut b,
        )?;
        let succ = lam!(nat.clone(), e!(Node::Prim(Primitive::NatSucc, vec![v!(0)])));
        let cong = call!(
            CONGR,
            nat.clone(),
            nat.clone(),
            succ,
            zero.clone(),
            zero,
            refl
        );
        let one = e!(Node::NatLit(1));
        env.check_proof(&eq!(nat.clone(), one.clone(), one.clone()), &cong, &mut b)?;
        let zero = e!(Node::NatLit(0));
        let false_eq = call!(
            EQ_SYMM,
            nat.clone(),
            zero.clone(),
            one,
            e!(Node::Refl(nat, zero))
        );
        assert!(env.infer(&false_eq, &mut b).is_err());
        Ok(())
    }

    #[test]
    fn dependent_pair_projections_and_exists() -> Result<()> {
        let mut b = budget();
        let env = check_environment(&declarations()?, &mut b)?;
        let nat = e!(Node::Nat);
        let zero = e!(Node::NatLit(0));
        let predicate = lam!(nat.clone(), eq!(nat.clone(), v!(0), zero.clone()));
        // A genuinely dependent data type: the fibre is a subtype of Nat
        // containing precisely the chosen first component.
        let fibre = lam!(
            nat.clone(),
            call!(
                SUBTYPE,
                nat.clone(),
                lam!(nat.clone(), eq!(nat.clone(), v!(0), v!(1)))
            )
        );
        let refl = e!(Node::Refl(nat.clone(), zero.clone()));
        let witness = call!(
            SUBTYPE_MK,
            nat.clone(),
            predicate.clone(),
            zero.clone(),
            refl.clone()
        );
        let pair = call!(
            SIGMA_MK,
            nat.clone(),
            fibre.clone(),
            zero.clone(),
            witness.clone()
        );
        converts(
            &env,
            call!(SIGMA_FST, nat.clone(), fibre.clone(), pair.clone()),
            zero.clone(),
            &mut b,
        )?;
        converts(
            &env,
            call!(SIGMA_SND, nat.clone(), fibre, pair),
            witness.clone(),
            &mut b,
        )?;
        converts(
            &env,
            call!(SUBTYPE_VAL, nat.clone(), predicate.clone(), witness.clone()),
            zero.clone(),
            &mut b,
        )?;
        env.check_proof(
            &eq!(nat.clone(), zero.clone(), zero.clone()),
            &call!(SUBTYPE_PROPERTY, nat.clone(), predicate.clone(), witness),
            &mut b,
        )?;
        env.check_proof(
            &call!(EXISTS, nat.clone(), predicate.clone()),
            &call!(EXISTS_INTRO, nat, predicate, zero, refl),
            &mut b,
        )?;
        Ok(())
    }

    #[test]
    fn logical_constructors_and_rejection() -> Result<()> {
        let mut b = budget();
        let ds = declarations()?;
        let env = check_environment(&ds, &mut b)?;
        let p = g!(TRUE);
        let q = eq!(e!(Node::Nat), e!(Node::NatLit(0)), e!(Node::NatLit(0)));
        let proof_q = e!(Node::Refl(e!(Node::Nat), e!(Node::NatLit(0))));
        let and = call!(
            AND_INTRO,
            p.clone(),
            q.clone(),
            g!(TRUE_INTRO),
            proof_q.clone()
        );
        env.check_proof(
            &p,
            &call!(AND_LEFT, p.clone(), q.clone(), and.clone()),
            &mut b,
        )?;
        env.check_proof(&q, &call!(AND_RIGHT, p.clone(), q.clone(), and), &mut b)?;
        env.check_proof(
            &call!(OR, p.clone(), q.clone()),
            &call!(OR_INR, p.clone(), q, proof_q),
            &mut b,
        )?;
        assert!(env
            .check_proof(&g!(FALSE), &g!(TRUE_INTRO), &mut b)
            .is_err());
        assert!(env.infer(&call!(LIST, g!(TRUE)), &mut b).is_err());
        assert!(env
            .infer(&call!(FALSE_ELIM, e!(Node::Nat)), &mut b)
            .is_err());

        let mut duplicate = ds.clone();
        duplicate.push(ds[0].clone());
        assert!(matches!(check_environment(&duplicate, &mut budget()),
            Err(CheckError::InDeclaration(_, cause)) if matches!(*cause, CheckError::DuplicateGlobal(_))));
        Ok(())
    }

    fn extended_env(b: &mut Budget) -> Result<CheckedEnv> {
        let mut ds = declarations()?;
        ds.extend(list_predicate_declarations()?);
        check_environment(&ds, b)
    }

    fn proof_budget() -> Result<Budget> {
        Budget::new(Limits {
            steps: 2 * mesh_verify_core::dependent::SCALAR_PROOF_CHECK_COST + 2_000_000,
            ..Limits::default()
        })
    }

    fn nat_list(values: &[u64]) -> Result<Expr> {
        let nat = e!(Node::Nat);
        let mut xs = call!(LIST_NIL, nat.clone());
        for &h in values.iter().rev() {
            xs = cons!(nat.clone(), e!(Node::NatLit(h)), xs);
        }
        Ok(xs)
    }

    // Build actual indexed witnesses, not assumptions about membership.
    fn nat_member(values: &[u64], position: usize) -> Result<Expr> {
        let nat = e!(Node::Nat);
        let a = e!(Node::NatLit(values[position]));
        let mut p = call!(
            LIST_MEM_HEAD,
            nat.clone(),
            a.clone(),
            nat_list(&values[position + 1..])?
        );
        for j in (0..position).rev() {
            p = call!(
                LIST_MEM_TAIL,
                nat.clone(),
                a.clone(),
                e!(Node::NatLit(values[j])),
                nat_list(&values[j + 1..])?,
                p
            );
        }
        Ok(p)
    }

    #[test]
    fn permutation_membership_in_both_directions() -> Result<()> {
        let mut b = proof_budget()?;
        let env = extended_env(&mut b)?;
        let nat = e!(Node::Nat);
        let nil = nat_list(&[])?;
        let n = e!(Node::NatLit(7));
        let empty = call!(LIST_PERM_NIL, nat.clone());
        env.check_proof(
            &mem_iff!(nat.clone(), n.clone(), nil.clone(), nil.clone()),
            &call!(
                LIST_PERM_MEM_IFF,
                nat.clone(),
                nil.clone(),
                nil.clone(),
                empty,
                n.clone()
            ),
            &mut b,
        )?;
        let xs = [7, 3, 11];
        let ys = [3, 7, 11];
        let zs = [3, 11, 7];
        let swap = call!(
            LIST_PERM_SWAP,
            nat.clone(),
            e!(Node::NatLit(3)),
            n.clone(),
            nat_list(&[11])?
        );
        let tail_swap = call!(
            LIST_PERM_SWAP,
            nat.clone(),
            e!(Node::NatLit(11)),
            n.clone(),
            nil
        );
        let cons_perm = call!(
            LIST_PERM_CONS,
            nat.clone(),
            e!(Node::NatLit(3)),
            nat_list(&[7, 11])?,
            nat_list(&[11, 7])?,
            tail_swap
        );
        let trans = call!(
            LIST_PERM_TRANS,
            nat.clone(),
            nat_list(&xs)?,
            nat_list(&ys)?,
            nat_list(&zs)?,
            swap.clone(),
            cons_perm.clone()
        );
        for (left, right, proof) in [
            (&xs, &ys, swap.clone()),
            (&ys, &zs, cons_perm),
            (&xs, &zs, trans),
        ] {
            for (i, &value) in left.iter().enumerate() {
                let j = right.iter().position(|&v| v == value).unwrap();
                let a = e!(Node::NatLit(value));
                let l = nat_list(left)?;
                let r = nat_list(right)?;
                let p = mem!(nat.clone(), a.clone(), l.clone());
                let q = mem!(nat.clone(), a.clone(), r.clone());
                let iff = call!(LIST_PERM_MEM_IFF, nat.clone(), l, r, proof.clone(), a);
                env.check_proof(&call!(IFF, p.clone(), q.clone()), &iff, &mut b)?;
                env.check_proof(
                    &q,
                    &call!(
                        IFF_MP,
                        p.clone(),
                        q.clone(),
                        iff.clone(),
                        nat_member(left, i)?
                    ),
                    &mut b,
                )?;
                env.check_proof(
                    &p,
                    &call!(
                        IFF_MPR,
                        p.clone(),
                        q.clone(),
                        iff.clone(),
                        nat_member(right, j)?
                    ),
                    &mut b,
                )?;
                assert!(env
                    .infer(
                        &call!(IFF_MP, p, q, iff, nat_member(left, (i + 1) % left.len())?),
                        &mut b
                    )
                    .is_err());
            }
        }
        // A correct swap is not evidence for its reversed endpoints.
        assert!(env
            .infer(
                &call!(
                    LIST_PERM_MEM_IFF,
                    nat,
                    nat_list(&ys)?,
                    nat_list(&xs)?,
                    swap,
                    n
                ),
                &mut b
            )
            .is_err());
        assert!(b.remaining() > 0);
        Ok(())
    }

    #[test]
    fn iff_and_mt_check_with_distinct_propositions() -> Result<()> {
        let mut b = proof_budget()?;
        let env = extended_env(&mut b)?;
        let nat = e!(Node::Nat);
        let one = e!(Node::NatLit(1));
        let p = g!(TRUE);
        let q = eq!(nat.clone(), one.clone(), one.clone());
        let proof_q = e!(Node::Refl(nat, one));
        let iff = call!(
            IFF_INTRO,
            p.clone(),
            q.clone(),
            lam!(p.clone(), proof_q.clone()),
            lam!(q.clone(), g!(TRUE_INTRO))
        );
        env.check_proof(
            &q,
            &call!(IFF_MP, p.clone(), q.clone(), iff.clone(), g!(TRUE_INTRO)),
            &mut b,
        )?;
        env.check_proof(
            &p,
            &call!(IFF_MPR, p.clone(), q.clone(), iff.clone(), proof_q.clone()),
            &mut b,
        )?;
        assert!(env
            .infer(
                &call!(IFF_MPR, p.clone(), q.clone(), iff, g!(TRUE_INTRO)),
                &mut b
            )
            .is_err());
        // Abstract over the negation of P: mt consumes a partially applied
        // Iff.mpr : Q -> P, then derives Not Q.
        let iff = call!(
            IFF_INTRO,
            p.clone(),
            q.clone(),
            lam!(p.clone(), proof_q),
            lam!(q.clone(), g!(TRUE_INTRO))
        );
        let mpr = call!(IFF_MPR, p.clone(), q.clone(), iff);
        env.check_proof(
            &pi!(call!(NOT, p.clone()), call!(NOT, q.clone())),
            &call!(MT, q.clone(), p.clone(), mpr.clone()),
            &mut b,
        )?;
        assert!(env.infer(&call!(MT, p, q, mpr), &mut b).is_err());
        Ok(())
    }

    #[test]
    fn bool_conditional_equalities_require_correct_evidence() -> Result<()> {
        let mut b = proof_budget()?;
        let env = extended_env(&mut b)?;
        let boolean = e!(Node::Bool);
        let yes = e!(Node::BoolLit(true));
        let no = e!(Node::BoolLit(false));
        let nat = e!(Node::Nat);
        let x = e!(Node::NatLit(7));
        let y = e!(Node::NatLit(11));
        let chosen = e!(Node::Refl(boolean.clone(), yes.clone()));
        // Derive false != true by transporting True.intro from false
        // to true in the family that selects True/False, respectively.
        let skipped = lam!(
            eq!(boolean.clone(), no.clone(), yes.clone()),
            e!(Node::Transport(
                boolean.clone(),
                no.clone(),
                yes.clone(),
                lam!(
                    boolean.clone(),
                    e!(Node::BoolEliminate {
                        motive_sort: 1,
                        motive: lam!(boolean.clone(), s!(0)),
                        subject: v!(0),
                        on_false: g!(TRUE),
                        on_true: g!(FALSE)
                    })
                ),
                v!(0),
                g!(TRUE_INTRO)
            ))
        );
        let left = call!(
            ITE_EQ_LEFT,
            nat.clone(),
            yes.clone(),
            x.clone(),
            y.clone(),
            chosen.clone()
        );
        let right = call!(
            ITE_EQ_RIGHT,
            nat.clone(),
            no.clone(),
            x.clone(),
            y.clone(),
            skipped.clone()
        );
        env.check_proof(&eq!(nat.clone(), x.clone(), x.clone()), &left, &mut b)?;
        env.check_proof(&eq!(nat.clone(), y.clone(), y.clone()), &right, &mut b)?;
        assert!(env
            .check_proof(&eq!(nat.clone(), x.clone(), y.clone()), &left, &mut b)
            .is_err());
        assert!(env
            .infer(
                &call!(
                    ITE_EQ_LEFT,
                    nat.clone(),
                    no.clone(),
                    x.clone(),
                    y.clone(),
                    chosen
                ),
                &mut b
            )
            .is_err());
        assert!(env
            .infer(&call!(ITE_EQ_RIGHT, nat, yes, x, y, skipped), &mut b)
            .is_err());
        Ok(())
    }

    #[test]
    fn signed_order_compatibility_at_machine_boundaries() -> Result<()> {
        let mut budget = proof_budget()?;
        let env = extended_env(&mut budget)?;
        let min = e!(Node::IntLit(i64::MIN as u64));
        let middle = e!(Node::IntLit(0));
        let max = e!(Node::IntLit(i64::MAX as u64));
        let boolean = e!(Node::Bool);
        let yes = e!(Node::BoolLit(true));
        let no = e!(Node::BoolLit(false));
        let truth = e!(Node::Refl(boolean.clone(), yes.clone()));

        let ab = int_le(min.clone(), middle.clone(), true)?;
        let bc = int_le(middle.clone(), max.clone(), true)?;
        let ac = int_le(min.clone(), max.clone(), true)?;
        let bridge = |a, b| apply(Expr::new(Node::Global(BITVEC_SLE_IFF_TO_INT_LE))?, [a, b]);
        let ab_bridge = bridge(min.clone(), middle.clone())?;
        let bc_bridge = bridge(middle.clone(), max.clone())?;
        let ac_bridge = bridge(min.clone(), max.clone())?;
        let trans = call!(
            INT_LE_TRANS,
            min.clone(),
            middle.clone(),
            max.clone(),
            call!(IFF_MP, ab.clone(), ab, ab_bridge, truth.clone()),
            call!(IFF_MP, bc.clone(), bc, bc_bridge, truth.clone())
        );
        env.check_proof(
            &ac,
            &call!(
                IFF_MPR,
                ac.clone(),
                ac.clone(),
                ac_bridge.clone(),
                trans.clone()
            ),
            &mut budget,
        )?;
        assert!(env
            .check_proof(
                &int_le(max.clone(), min.clone(), true)?,
                &trans,
                &mut budget
            )
            .is_err());
        assert!(env
            .infer(
                &call!(
                    INT_LE_TRANS,
                    max.clone(),
                    middle.clone(),
                    min.clone(),
                    truth.clone(),
                    truth.clone()
                ),
                &mut budget,
            )
            .is_err());

        // max <= min evaluates to false, so its asserted truth implies an
        // inhabitant of False by transport from True in a varying Bool family.
        let skipped = lam!(
            eq!(boolean.clone(), no.clone(), yes.clone()),
            e!(Node::Transport(
                boolean.clone(),
                no,
                yes.clone(),
                lam!(
                    boolean.clone(),
                    e!(Node::BoolEliminate {
                        motive_sort: 1,
                        motive: lam!(boolean.clone(), s!(0)),
                        subject: v!(0),
                        on_false: g!(TRUE),
                        on_true: g!(FALSE)
                    })
                ),
                v!(0),
                g!(TRUE_INTRO)
            ))
        );
        let ca = int_le(max.clone(), min.clone(), true)?;
        let ca_bridge = bridge(max.clone(), min.clone())?;
        let reverse = call!(
            INT_LE_OF_NOT_LE,
            max.clone(),
            min.clone(),
            call!(
                MT,
                ca.clone(),
                ca.clone(),
                call!(IFF_MPR, ca.clone(), ca.clone(), ca_bridge),
                skipped.clone()
            )
        );
        env.check_proof(
            &ac,
            &call!(IFF_MPR, ac.clone(), ac.clone(), ac_bridge, reverse),
            &mut budget,
        )?;
        assert!(env
            .infer(
                &call!(INT_LE_OF_NOT_LE, min.clone(), max.clone(), skipped),
                &mut budget
            )
            .is_err());
        // The compatibility Iff must use the identical ordered proposition,
        // not the reverse comparison or a different primitive.
        assert!(env
            .check_proof(&call!(IFF, ac, ca), &bridge(min, max)?, &mut budget,)
            .is_err());
        assert!(budget.remaining() > 0);
        Ok(())
    }

    #[test]
    fn signed_transitivity_certificate_cannot_prove_a_reversed_conclusion() -> Result<()> {
        let Declaration::Theorem { id, evidence, .. } = int_le_trans()? else {
            unreachable!()
        };
        let Node::ScalarProof { certificate, .. } = evidence.node() else {
            unreachable!()
        };
        let reversed = pi!(
            e!(Node::Int),
            pi!(
                e!(Node::Int),
                pi!(
                    e!(Node::Int),
                    pi!(
                        int_le(v!(2), v!(1), true)?,
                        pi!(int_le(v!(2), v!(1), true)?, int_le(v!(2), v!(4), true)?)
                    )
                )
            )
        );
        let forged = theorem(
            id,
            reversed.clone(),
            e!(Node::ScalarProof {
                proposition: reversed,
                certificate: certificate.clone()
            }),
        );
        let mut budget = proof_budget()?;
        assert!(matches!(
            check_environment(&[forged], &mut budget),
            Err(CheckError::InDeclaration(id, cause))
                if id == INT_LE_TRANS && matches!(*cause, CheckError::InvalidScalarCertificate)
        ));
        Ok(())
    }

    #[test]
    fn extended_library_fails_closed_when_budget_is_insufficient() -> Result<()> {
        let mut b = Budget::new(Limits {
            steps: 10_000,
            ..Limits::default()
        })?;
        assert!(
            matches!(extended_env(&mut b), Err(CheckError::InDeclaration(_, cause)) if matches!(*cause, CheckError::StepLimit))
        );
        Ok(())
    }

    #[test]
    fn permutation_membership_declaration_rejects_unproved_body() -> Result<()> {
        let mut ds = declarations()?;
        ds.extend(list_predicate_declarations()?);
        let declaration = ds
            .iter_mut()
            .find(|d| matches!(d, Declaration::Theorem { id, .. } if *id == LIST_PERM_MEM_IFF))
            .expect("membership theorem present");
        if let Declaration::Theorem { evidence, .. } = declaration {
            *evidence = g!(TRUE_INTRO);
        }
        let mut b = proof_budget()?;
        assert!(
            matches!(check_environment(&ds, &mut b), Err(CheckError::InDeclaration(id, cause)) if id == LIST_PERM_MEM_IFF && matches!(*cause, CheckError::TypeMismatch))
        );
        assert!(b.remaining() > 0);
        Ok(())
    }
}
