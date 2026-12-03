//! Reference proof requests for an exact adjacent quotient shape.
//! No native checkpoint, BDD or certificate participates. A request is an
//! obligation, not evidence or a verification verdict. The reference runner
//! must establish *both* its mathematical queries, in order.

use crate::replay::{self, BindingTrace, ReplayError, Requirement};
use crate::scalar::{BinaryOp, DivisionOp, Model, Node, NodeId, Sort};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fmt::{self, Write as _};

pub const FORMAT: &str = "mesh-reference-adjacent-request";
pub const REQUEST_VERSION: u32 = 1;
pub const SOLVER_VERSION: &str = "4.15.7";
pub const MAX_REQUEST_BYTES: usize = 256 * 1024;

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

/// Structural dispatch only. No proof, native certificate, or source
/// authority is implied by a matching model. An invalid model is an error.
pub fn eligible(model: &Model) -> Result<bool, Error> {
    model
        .validate()
        .map_err(|error| Error::Replay(ReplayError::Model(error)))?;
    Ok(numerator_slot(model).is_some())
}

fn numerator_slot(model: &Model) -> Option<u32> {
    if model.inputs != [Sort::Int, Sort::Int] {
        return None;
    }
    [0, 1].into_iter().find(|&n| exact_shape(model, n, 1 - n))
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

/// Exact source-bound *request*, never an accepted proof artifact.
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
    original_obligation_digest: String,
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
        if bindings.frames.len() != 2 {
            return Err(Error::Ineligible);
        }
        let numerator = numerator_slot(&model).ok_or(Error::Ineligible)?;
        let queries = [product_query(), signed_query(numerator, 1 - numerator)];
        let mut hash = Sha256::new();
        hash.update(b"mesh-reference-adjacent-request-v1\0");
        hash.update(original.as_bytes());
        hash.update(source_digest);
        for query in &queries {
            hash.update((query.len() as u64).to_le_bytes());
            hash.update(query.as_bytes());
        }
        let request = Self {
            requirement,
            model,
            bindings,
            source_digest,
            queries,
            original_obligation_digest: original,
            identity: format!("{:x}", hash.finalize()),
        };
        // Every constructed request is transportable within this format's
        // independent bound, even when no transport is requested.
        request.encode()?;
        Ok(request)
    }

    pub fn queries(&self) -> &[String; 2] {
        &self.queries
    }
    pub fn identity(&self) -> &str {
        &self.identity
    }

    /// The numerator and divisor positions in the independently matched
    /// original DAG, for another typed reference renderer. No name-based
    /// or SMT-text inference is used.
    pub fn parameter_order(&self) -> [u32; 2] {
        let numerator = numerator_slot(&self.model).expect("validated reference request");
        [numerator, 1 - numerator]
    }

    /// Informational identity, not a solver result, proof, or verdict.
    pub fn report(&self) -> Result<RequestReport, Error> {
        Ok(RequestReport {
            format: FORMAT,
            request_version: REQUEST_VERSION,
            solver_version: SOLVER_VERSION,
            requirement: self.requirement.clone(),
            model_digest: self
                .model
                .digest()
                .map_err(|error| Error::Replay(ReplayError::Model(error)))?,
            source_digest: self
                .source_digest
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            original_obligation_digest: self.original_obligation_digest.clone(),
            request_digest: self.identity.clone(),
            independent_verdict: false,
        })
    }

    /// Canonical *request* transport. No solver answers, arbitrary query
    /// text, native certificate or claimed evidence are accepted on wire.
    pub fn encode(&self) -> Result<Vec<u8>, Error> {
        let wire = WireRequest {
            format: FORMAT.into(),
            request_version: REQUEST_VERSION,
            model_version: replay::MODEL_VERSION,
            semantics_version: replay::SEMANTICS_VERSION,
            solver_version: SOLVER_VERSION.into(),
            hash_algorithm: replay::HASH_ALGORITHM.into(),
            requirement: self.requirement.clone(),
            model: self.model.clone(),
            bindings: self.bindings.clone(),
            source_digest: self.source_digest,
            request_digest: self.identity.clone(),
        };
        let bytes =
            serde_json::to_vec(&wire).map_err(|error| Error::Replay(ReplayError::Json(error)))?;
        limit(&bytes)?;
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        limit(bytes)?;
        let wire: WireRequest = serde_json::from_slice(bytes)
            .map_err(|error| Error::Replay(ReplayError::Json(error)))?;
        for (field, valid) in [
            ("format", wire.format == FORMAT),
            ("request_version", wire.request_version == REQUEST_VERSION),
            ("model_version", wire.model_version == replay::MODEL_VERSION),
            (
                "semantics_version",
                wire.semantics_version == replay::SEMANTICS_VERSION,
            ),
            ("solver_version", wire.solver_version == SOLVER_VERSION),
            (
                "hash_algorithm",
                wire.hash_algorithm == replay::HASH_ALGORITHM,
            ),
        ] {
            if !valid {
                return Err(Error::Replay(ReplayError::UnsupportedHeader(field)));
            }
        }
        // Reconstruct independently; never execute request-supplied SMT.
        let request = Self::new(
            wire.requirement,
            wire.model,
            wire.bindings,
            wire.source_digest,
        )?;
        if request.identity != wire.request_digest {
            return Err(Error::Replay(ReplayError::ObligationDigestMismatch));
        }
        if request.encode()? != bytes {
            return Err(Error::Replay(ReplayError::NonCanonical));
        }
        Ok(request)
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

#[derive(Debug, Serialize)]
pub struct RequestReport {
    pub format: &'static str,
    pub request_version: u32,
    pub solver_version: &'static str,
    pub requirement: Requirement,
    pub model_digest: String,
    pub source_digest: String,
    pub original_obligation_digest: String,
    pub request_digest: String,
    pub independent_verdict: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WireRequest {
    format: String,
    request_version: u32,
    model_version: u32,
    semantics_version: u32,
    solver_version: String,
    hash_algorithm: String,
    requirement: Requirement,
    model: Model,
    bindings: BindingTrace,
    source_digest: [u8; 32],
    request_digest: String,
}

fn limit(bytes: &[u8]) -> Result<(), Error> {
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(Error::Replay(ReplayError::LimitExceeded {
            resource: "reference request bytes",
            limit: MAX_REQUEST_BYTES,
        }));
    }
    Ok(())
}
