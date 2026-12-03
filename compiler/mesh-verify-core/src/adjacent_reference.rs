//! Held reference proof requests for an exact adjacent quotient shape.
//! No native checkpoint, BDD or certificate participates. A request is an
//! obligation, not evidence or a verification verdict. The reference runner
//! must establish *both* its mathematical queries, in order.

use crate::replay::{self, BindingTrace, ReplayError, Requirement};
use crate::scalar::{BinaryOp, DivisionOp, Model, Node, NodeId, Sort};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt::{self, Write as _};

#[derive(Debug)]
pub enum Error {
    Replay(ReplayError),
    Ineligible,
    ProjectMismatch,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Replay(error) => error.fmt(f),
            Self::Ineligible => write!(f, "reference adjacent exact arithmetic shape refused"),
            Self::ProjectMismatch => {
                write!(f, "reference adjacent checked project identity changed")
            }
        }
    }
}
impl std::error::Error for Error {}

/// An independent, small structural grammar. It does not use the native
/// checkpoint's plan, canonicalization, rewrite, or certificate. Every
/// original node must be accounted for by one of the two exact roots.
enum Expr {
    Input(u32),
    Int(i64),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    Division(DivisionOp, Box<Expr>, Box<Expr>),
    Select(Box<Expr>, Box<Expr>, Box<Expr>),
}
impl Expr {
    fn matches(&self, model: &Model, id: NodeId, visited: &mut BTreeSet<NodeId>) -> bool {
        visited.insert(id);
        match (self, model.nodes.get(id as usize)) {
            (Self::Input(a), Some(Node::Input { index })) => a == index,
            (Self::Int(a), Some(Node::Int(b))) => a == b,
            (
                Self::Binary(op, lhs, rhs),
                Some(Node::Binary {
                    op: actual,
                    lhs: l,
                    rhs: r,
                }),
            ) => op == actual && lhs.matches(model, *l, visited) && rhs.matches(model, *r, visited),
            (
                Self::Division(op, lhs, rhs),
                Some(Node::Division {
                    op: actual,
                    lhs: l,
                    rhs: r,
                }),
            ) => op == actual && lhs.matches(model, *l, visited) && rhs.matches(model, *r, visited),
            (Self::Select(c, y, n), Some(Node::Select { condition, yes, no })) => {
                c.matches(model, *condition, visited)
                    && y.matches(model, *yes, visited)
                    && n.matches(model, *no, visited)
            }
            _ => false,
        }
    }
}
fn binary(op: BinaryOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Binary(op, Box::new(lhs), Box::new(rhs))
}
fn division(op: DivisionOp, lhs: Expr, rhs: Expr) -> Expr {
    Expr::Division(op, Box::new(lhs), Box::new(rhs))
}
fn select(condition: Expr, yes: Expr, no: Expr) -> Expr {
    Expr::Select(Box::new(condition), Box::new(yes), Box::new(no))
}

fn exact_shape(model: &Model, numerator: u32, divisor: u32) -> bool {
    use BinaryOp::*;
    use DivisionOp::*;
    use Expr::{Input, Int};
    let n = || Input(numerator);
    let d = || Input(divisor);
    let guard = || binary(Or, binary(LtEq, n(), Int(0)), binary(LtEq, d(), Int(0)));
    let quotient = || division(Quotient, n(), d());
    let remainder = || division(Remainder, n(), d());
    let actual = select(
        guard(),
        Int(0),
        binary(
            Add,
            Int(1),
            division(Quotient, binary(Sub, n(), Int(1)), d()),
        ),
    );
    let expected = select(
        guard(),
        Int(0),
        select(
            binary(Eq, remainder(), Int(0)),
            quotient(),
            binary(Add, quotient(), Int(1)),
        ),
    );
    let mut visited = BTreeSet::new();
    actual.matches(model, model.actual, &mut visited)
        && expected.matches(model, model.expected, &mut visited)
        && visited.len() == model.nodes.len()
}

// Exact implications of w=q*d, v=p*d and d>=1. The first reference
// query proves their conjunction for all REAL q,p,d; the same text is
// instantiated at integer values in the second query. Integer steps are
// explicitly expressed as <= q-1 or <= q-2, never inferred over Reals.
const PRODUCT_BOUNDS: &str = "(and\n\
  (=> (<= (+ q 1) p) (<= (+ w d) v))\n\
  (=> (<= (+ p 1) q) (<= (+ v d) w))\n\
  (=> (<= (+ p 2) q) (<= (+ v d d) w))\n\
  (=> (= p q) (= v w))\n\
  (=> (<= q (- 1)) (<= w (- d)))\n\
  (=> (<= p (- 1)) (<= v (- d)))\n\
  (=> (<= 0 q) (<= q w))\n\
  (=> (<= 0 p) (<= p v)))";

fn product_query() -> String {
    format!(
        "(set-logic QF_NRA)\n\
         (declare-const d Real)\n(declare-const q Real)\n(declare-const p Real)\n\
         (define-fun w () Real (* q d))\n(define-fun v () Real (* p d))\n\
         (assert (<= 1 d))\n(assert (not {PRODUCT_BOUNDS}))\n(check-sat)\n"
    )
}

fn signed_query(numerator: u32, divisor: u32) -> String {
    // On the exact selected positive arm, signed truncating division
    // coincides with Euclidean division: n=q*d+r, n-1=p*d+s, with
    // 0<=r,s<d. We overapproximate those products ONLY with independently
    // checked PRODUCT_BOUNDS and decomposition. No quotient adjacency,
    // result equality, nonoverflow or positive-input premise is assumed.
    // On the other arm no division is evaluated.
    let mut query = String::from(
        "(set-logic QF_LIA)\n\
         (declare-const arg0 Int)\n(declare-const arg1 Int)\n",
    );
    writeln!(query, "(define-fun n () Int arg{numerator})").unwrap();
    writeln!(query, "(define-fun d () Int arg{divisor})").unwrap();
    query.push_str(
        "(define-fun signed ((x Int)) Bool (and (<= (- 9223372036854775808) x) (<= x 9223372036854775807)))\n\
         (assert (and (signed arg0) (signed arg1)))\n\
         (define-fun inactive () Bool (or (<= n 0) (<= d 0)))\n\
         (declare-const q Int)\n(declare-const r Int)\n\
         (declare-const p Int)\n(declare-const s Int)\n\
         (declare-const w Int)\n(declare-const v Int)\n\
         (assert (=> (not inactive) (and\n\
           (= n (+ w r)) (= (- n 1) (+ v s))\n\
           (<= 0 r) (< r d) (<= 0 s) (< s d)\n",
    );
    writeln!(query, "  {PRODUCT_BOUNDS})))").unwrap();
    query.push_str(
        "(define-fun actual () Int (ite inactive 0 (+ 1 p)))\n\
         (define-fun expected () Int (ite inactive 0 (ite (= r 0) q (+ q 1))))\n\
         (define-fun actual_defined () Bool (or inactive (and\n\
           (< 0 d) (<= 0 (- n 1)) (signed (- n 1))\n\
           (<= 0 p) (signed p) (signed (+ 1 p)))))\n\
         (define-fun expected_defined () Bool (or inactive (and\n\
           (< 0 n) (< 0 d) (<= 0 q) (signed q) (signed r)\n\
           (or (= r 0) (signed (+ q 1))))))\n\
         (assert (or (not actual_defined) (not expected_defined)\n\
           (distinct actual expected)\n\
           (and (not inactive) (distinct p (ite (= r 0) (- q 1) q)))))\n\
         (check-sat)\n",
    );
    query
}

/// Exact source-bound *request*, not a wire artifact or accepted proof.
/// Only a checked project can supply source authority; the hash does not
/// authenticate a producer-provided digest. Fresh replay must rebind and
/// run both reference queries again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    requirement: Requirement,
    model: Model,
    bindings: BindingTrace,
    source_digest: [u8; 32],
    queries: [String; 2],
    identity: String,
}
impl Request {
    pub fn new(
        requirement: Requirement,
        model: Model,
        bindings: BindingTrace,
        source_digest: [u8; 32],
    ) -> Result<Self, Error> {
        let original = replay::obligation_digest(&requirement, &model, Some(&bindings))
            .map_err(Error::Replay)?;
        if bindings.frames.len() != 2 || model.inputs != [Sort::Int, Sort::Int] {
            return Err(Error::Ineligible);
        }
        let numerator = [0, 1]
            .into_iter()
            .find(|&n| exact_shape(&model, n, 1 - n))
            .ok_or(Error::Ineligible)?;
        let queries = [product_query(), signed_query(numerator, 1 - numerator)];
        let mut hash = Sha256::new();
        hash.update(b"mesh-reference-adjacent-request-v1\0");
        hash.update(original.as_bytes());
        hash.update(source_digest);
        for query in &queries {
            hash.update((query.len() as u64).to_le_bytes());
            hash.update(query.as_bytes());
        }
        Ok(Self {
            requirement,
            model,
            bindings,
            source_digest,
            queries,
            identity: format!("{:x}", hash.finalize()),
        })
    }

    pub fn queries(&self) -> &[String; 2] {
        &self.queries
    }
    pub fn identity(&self) -> &str {
        &self.identity
    }

    /// Require fully fresh checked binding and generated queries. No prior
    /// success or detached answer is reusable as proof of the fresh request.
    pub fn check_fresh(&self, fresh: &Self) -> Result<(), Error> {
        if self != fresh {
            return Err(Error::ProjectMismatch);
        }
        Ok(())
    }
}
