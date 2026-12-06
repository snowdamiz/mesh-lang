//! Bounded, exact polynomial keys for modular Int word reuse.
//!
//! This is a sufficient equality test, not a decision procedure for the
//! ring of polynomial functions over Z/(2^64).

use super::{reserved, CircuitError};
use crate::scalar::{BinaryOp, Node, NodeId, Sort, UnaryOp};
use mesh_common::work_control::{WorkControl, WorkStopped};
use std::collections::HashMap;

const MAX_TERMS: usize = 64;
const MAX_DEGREE: usize = 8;
pub(super) const MAX_WORK: usize = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Atom {
    Input(u32),
    Opaque(NodeId),
    Padding,
}

// Only the prefix of length degree is occupied; the rest is always Padding.
// Repeated atoms are significant (e.g. x*x is not x).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Monomial {
    degree: usize,
    atoms: [Atom; MAX_DEGREE],
}

impl Monomial {
    const ONE: Self = Self {
        degree: 0,
        atoms: [Atom::Padding; MAX_DEGREE],
    };

    fn atom(atom: Atom) -> Self {
        let mut result = Self::ONE;
        result.degree = 1;
        result.atoms[0] = atom;
        result
    }

    fn product(mut self, rhs: Self) -> Normalized<Self> {
        let degree = self.degree + rhs.degree;
        if degree > MAX_DEGREE {
            return Err(Stop::Limit);
        }
        self.atoms[self.degree..degree].copy_from_slice(&rhs.atoms[..rhs.degree]);
        self.atoms[..degree].sort_unstable();
        self.degree = degree;
        Ok(self)
    }
}

// Sorted, unique monomials with nonzero coefficients, all arithmetic modulo
// 2^64. The empty polynomial denotes zero; the empty monomial denotes one.
#[derive(Debug, PartialEq, Eq, Hash, Default)]
struct Polynomial(Vec<(Monomial, u64)>);

#[derive(Debug)]
enum Stop {
    Editor(WorkStopped),
    Limit,
    Allocation,
}

type Normalized<T> = Result<T, Stop>;

struct Budget<'a> {
    remaining: usize,
    control: &'a WorkControl<'a>,
}

fn charge(work: &mut Budget<'_>, cost: usize) -> Normalized<()> {
    work.control.charge(cost).map_err(Stop::Editor)?;
    match work.remaining.checked_sub(cost) {
        Some(left) => {
            work.remaining = left;
            Ok(())
        }
        None => {
            work.remaining = 0;
            Err(Stop::Limit)
        }
    }
}

impl Polynomial {
    fn term(monomial: Monomial, coefficient: u64, work: &mut Budget<'_>) -> Normalized<Self> {
        let mut result = Self::default();
        result.accumulate(monomial, coefficient, work)?;
        Ok(result)
    }

    fn accumulate(
        &mut self,
        monomial: Monomial,
        coefficient: u64,
        work: &mut Budget<'_>,
    ) -> Normalized<()> {
        // Charge each contribution even when it vanishes, including a bound
        // on comparisons and shifts for the sorted vector insertion/removal.
        charge(work, self.0.len() + 1)?;
        if coefficient == 0 {
            return Ok(());
        }
        match self.0.binary_search_by_key(&monomial, |&(m, _)| m) {
            Ok(i) => {
                let sum = self.0[i].1.wrapping_add(coefficient);
                if sum == 0 {
                    self.0.remove(i);
                } else {
                    self.0[i].1 = sum;
                }
            }
            Err(i) => {
                if self.0.len() == MAX_TERMS {
                    return Err(Stop::Limit);
                }
                self.0.try_reserve(1).map_err(|_| Stop::Allocation)?;
                self.0.insert(i, (monomial, coefficient));
            }
        }
        Ok(())
    }

    fn sum(&mut self, other: &Self, negate: bool, work: &mut Budget<'_>) -> Normalized<()> {
        for &(m, c) in &other.0 {
            self.accumulate(m, if negate { c.wrapping_neg() } else { c }, work)?;
        }
        Ok(())
    }

    fn multiply(lhs: &Self, rhs: &Self, work: &mut Budget<'_>) -> Normalized<Self> {
        let mut result = Self::default();
        for &(a, c) in &lhs.0 {
            for &(b, d) in &rhs.0 {
                // Fixed maximum degree bounds the cost of sorting a product.
                // A degree limit may stop even a product whose coefficient
                // would vanish; declining the optimization is always safe.
                charge(work, 1)?;
                result.accumulate(a.product(b)?, c.wrapping_mul(d), work)?;
            }
        }
        Ok(result)
    }

    fn copy(&self) -> Normalized<Self> {
        let mut terms = Vec::new();
        terms
            .try_reserve_exact(self.0.len())
            .map_err(|_| Stop::Allocation)?;
        terms.extend_from_slice(&self.0);
        Ok(Self(terms))
    }
}

pub(super) struct Normalizer<'a> {
    // A missing key means no normalization claim for that node. Do not
    // confuse a missing key with the empty (zero) polynomial.
    by_node: Vec<Option<Polynomial>>,
    // Full keys, not hash digests; hash-table iteration order is irrelevant.
    first: HashMap<Polynomial, usize>,
    work: Budget<'a>,
}

impl<'a> Normalizer<'a> {
    pub(super) fn new(nodes: usize, control: &'a WorkControl<'a>) -> Result<Self, CircuitError> {
        Ok(Self {
            by_node: reserved(nodes)?,
            first: HashMap::new(),
            work: Budget {
                remaining: MAX_WORK,
                control,
            },
        })
    }

    fn polynomial(&mut self, node: &Node, id: usize) -> Normalized<Polynomial> {
        let previous = |id: NodeId| self.by_node[id as usize].as_ref().ok_or(Stop::Limit);
        charge(&mut self.work, 1)?;
        match *node {
            Node::Input { index } => {
                Polynomial::term(Monomial::atom(Atom::Input(index)), 1, &mut self.work)
            }
            Node::Int(value) => Polynomial::term(Monomial::ONE, value as u64, &mut self.work),
            Node::Unary {
                op: UnaryOp::Neg,
                arg,
            } => {
                let mut result = Polynomial::default();
                result.sum(previous(arg)?, true, &mut self.work)?;
                Ok(result)
            }
            Node::Binary {
                op: BinaryOp::Add | BinaryOp::Sub,
                lhs,
                rhs,
            } => {
                let mut result = Polynomial::default();
                result.sum(previous(lhs)?, false, &mut self.work)?;
                result.sum(
                    previous(rhs)?,
                    matches!(
                        node,
                        Node::Binary {
                            op: BinaryOp::Sub,
                            ..
                        }
                    ),
                    &mut self.work,
                )?;
                Ok(result)
            }
            Node::Binary {
                op: BinaryOp::Mul,
                lhs,
                rhs,
            } => Polynomial::multiply(previous(lhs)?, previous(rhs)?, &mut self.work),
            // The validated Int sort excludes Bool operators. In particular,
            // each Int select is an opaque atom identified by its own node.
            // Different selects never become equal merely by normalization.
            _ => Polynomial::term(
                Monomial::atom(Atom::Opaque(id as NodeId)),
                1,
                &mut self.work,
            ),
        }
    }

    /// Observe the next validated node, returning only an earlier node whose
    /// full canonical polynomial is identical. Limit failures discard the
    /// entire candidate, and the caller performs ordinary bit-blasting.
    pub(super) fn observe(
        &mut self,
        node: &Node,
        sort: Sort,
    ) -> Result<Option<usize>, CircuitError> {
        let id = self.by_node.len();
        let result = if sort == Sort::Int {
            self.polynomial(node, id).and_then(|poly| {
                // Charge full key processing (including storing a copy).
                charge(&mut self.work, 1 + poly.0.len())?;
                let earlier = self.first.get(&poly).copied();
                if earlier.is_none() {
                    self.first.try_reserve(1).map_err(|_| Stop::Allocation)?;
                    self.first.insert(poly.copy()?, id);
                }
                Ok((poly, earlier))
            })
        } else {
            Err(Stop::Limit)
        };
        match result {
            Ok((poly, earlier)) => {
                self.by_node.push(Some(poly));
                Ok(earlier)
            }
            Err(Stop::Limit) => {
                self.by_node.push(None);
                Ok(None)
            }
            Err(Stop::Allocation) => Err(CircuitError::Allocation),
            Err(Stop::Editor(stop)) => Err(CircuitError::Stopped(stop)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cooperative_editor_stop_does_not_fall_back_to_plain_translation() {
        use std::sync::atomic::AtomicBool;
        use std::time::{Duration, Instant};
        let cancelled = AtomicBool::new(false);
        let control = WorkControl::editor(&cancelled, Instant::now() + Duration::from_secs(60), 1);
        let mut normalizer = Normalizer::new(1, &control).unwrap();
        // The literal's polynomial observation spends one unit entering
        // the normalizer and stops before accumulating the first term.
        assert!(matches!(
            normalizer.observe(&Node::Int(1), Sort::Int),
            Err(CircuitError::Stopped(WorkStopped::Allowance))
        ));
    }

    #[test]
    fn term_degree_and_work_limits_are_conservative() {
        let control = WorkControl::cli();
        let mut work = Budget {
            remaining: MAX_WORK,
            control: &control,
        };
        let mut poly = Polynomial::default();
        for i in 0..MAX_TERMS {
            poly.accumulate(Monomial::atom(Atom::Input(i as u32)), 1, &mut work)
                .unwrap();
        }
        assert!(matches!(
            poly.accumulate(Monomial::atom(Atom::Input(MAX_TERMS as u32)), 1, &mut work),
            Err(Stop::Limit)
        ));
        let atom = Monomial::atom(Atom::Input(0));
        let mut power = atom;
        for _ in 1..MAX_DEGREE {
            power = power.product(atom).unwrap();
        }
        assert!(matches!(power.product(atom), Err(Stop::Limit)));
        assert!(matches!(
            Polynomial::multiply(
                &poly,
                &poly,
                &mut Budget {
                    remaining: 1,
                    control: &control
                }
            ),
            Err(Stop::Limit)
        ));

        // A spent work budget must not accidentally return an equality key,
        // even for a repeat input. Nor may a failed node become a zero key.
        let mut normalizer = Normalizer::new(4, &control).unwrap();
        let input = Node::Input { index: 0 };
        assert_eq!(normalizer.observe(&input, Sort::Int).unwrap(), None);
        normalizer.work.remaining = 0;
        assert_eq!(normalizer.observe(&input, Sort::Int).unwrap(), None);
        assert!(normalizer.by_node[1].is_none());
        assert_eq!(normalizer.first.len(), 1);
    }
}
