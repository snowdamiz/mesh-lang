//! The finite scalar proof rule. Translation is part of the trusted kernel;
//! certificate production/search is deliberately absent from this module.
use super::*;
use crate::scalar::{self, BinaryOp, Model, Node as ScalarNode, NodeId, Sort, UnaryOp};
use crate::scalar_circuit;

// Reserve the full fixed circuit and BDD fuel, plus the polynomial
// normalizer's fixed work ceiling. The checker has no shared-fuel API.
// Translation, model validation and linear-size checking/accounting are
// charged separately. This is intentionally conservative, not elapsed time.
pub const SCALAR_PROOF_CHECK_COST: u64 = scalar_circuit::MAX_BUILD_STEPS as u64
    + scalar_certificate::MAX_CHECK_STEPS as u64
    + scalar_circuit::MAX_POLYNOMIAL_WORK as u64;

fn certificate_error(error: scalar_certificate::CertificateError) -> CheckError {
    use scalar_certificate::CertificateError as Cert;
    use scalar_circuit::CircuitError as Circuit;
    match error {
        Cert::LimitExceeded {
            resource: "checking steps",
            ..
        }
        | Cert::Circuit(Circuit::LimitExceeded {
            resource: "build steps",
            ..
        }) => CheckError::StepLimit,
        Cert::LimitExceeded {
            resource: "Shannon traversal depth",
            ..
        } => CheckError::DepthLimit,
        Cert::LimitExceeded { .. }
        | Cert::Circuit(
            Circuit::LimitExceeded { .. }
            | Circuit::Model(scalar::ModelError::LimitExceeded { .. }),
        ) => CheckError::SizeLimit,
        Cert::Allocation | Cert::Circuit(Circuit::Allocation) => CheckError::Allocation,
        _ => CheckError::InvalidScalarCertificate,
    }
}

impl CheckedEnv {
    /// Reconstruct the exact typed obligation for a closed proposition. This
    /// is only a model for an untrusted evidence producer, not a proof verdict.
    pub fn scalar_obligation(
        &self,
        proposition: &Expr,
        budget: &mut Budget,
    ) -> Result<scalar::Model, CheckError> {
        Kernel { env: self, budget }.scalar_obligation(proposition, 0)
    }
}

impl Kernel<'_> {
    fn scalar_obligation(&mut self, proposition: &Expr, depth: usize) -> Result<Model, CheckError> {
        // Check in EMPTY context, even when evidence is used under a binder.
        // Check before reduction so discarded subexpressions cannot hide
        // missing declarations, free variables or ill-typed terms.
        if self.sort_of(proposition, &mut Vec::new(), depth + 1)? != 0 {
            return Err(CheckError::ExpectedProposition);
        }
        let normalized = self.normalize(proposition, depth + 1)?;
        let mut translator = Translator {
            env: self.env,
            budget: self.budget,
            inputs: Vec::new(),
            nodes: Vec::new(),
            binders: Vec::new(),
            input_bits: 0,
        };
        let actual = translator.proposition(&normalized, true, depth + 1)?;
        let expected = translator.push(ScalarNode::Bool(true), depth)?;
        let model = Model {
            inputs: translator.inputs,
            nodes: translator.nodes,
            actual,
            expected,
        };
        self.budget
            .charge((model.nodes.len() + model.inputs.len()) as u64)?;
        let valid = model.validate().map_err(|error| match error {
            scalar::ModelError::LimitExceeded { .. } => CheckError::SizeLimit,
            _ => CheckError::UnsupportedScalarProposition,
        })?;
        if valid.result_sort() != Sort::Bool {
            return Err(CheckError::UnsupportedScalarProposition);
        }
        Ok(model)
    }

    pub(super) fn check_scalar_proof(
        &mut self,
        proposition: &Expr,
        certificate: &scalar_certificate::Certificate,
        depth: usize,
    ) -> Result<(), CheckError> {
        let model = self.scalar_obligation(proposition, depth + 1)?;
        // Charge before replay, including unsuccessful replay. Reserve the
        // worst-case internal fuel on every invocation, not merely per Arc.
        self.budget.charge(SCALAR_PROOF_CHECK_COST)?;
        self.budget.charge(
            (certificate.nodes.len()
                + certificate.gate_roots.len()
                + model.nodes.len()
                + 64 * model.inputs.len()) as u64,
        )?;
        scalar_certificate::check_for_profile(
            &model,
            certificate,
            scalar_circuit::CircuitProfile::V2,
        )
        .map_err(certificate_error)
    }
}

struct Translator<'a> {
    env: &'a CheckedEnv,
    budget: &'a mut Budget,
    inputs: Vec<Sort>,
    nodes: Vec<ScalarNode>,
    // None is an implication hypothesis. There is no scalar value for proofs.
    binders: Vec<Option<(Sort, NodeId)>>,
    input_bits: usize,
}

impl Translator<'_> {
    fn push(&mut self, node: ScalarNode, depth: usize) -> Result<NodeId, CheckError> {
        self.budget.tick(depth)?;
        if self.nodes.len() >= scalar::MAX_NODES {
            return Err(CheckError::SizeLimit);
        }
        let id = self.nodes.len() as NodeId;
        self.nodes.push(node);
        Ok(id)
    }

    fn scalar_sort(expr: &Expr) -> Option<Sort> {
        match expr.node() {
            Node::Bool => Some(Sort::Bool),
            Node::Int => Some(Sort::Int),
            _ => None,
        }
    }

    fn proposition(
        &mut self,
        expr: &Expr,
        allow_quantifier: bool,
        depth: usize,
    ) -> Result<NodeId, CheckError> {
        self.budget.tick(depth)?;
        match expr.node() {
            Node::Pi(domain, body) => {
                if let Some(sort) = Self::scalar_sort(domain) {
                    // Quantifiers may only be lifted through consequents.
                    // Lifting a universal out of an antecedent is unsound.
                    if !allow_quantifier {
                        return Err(CheckError::UnsupportedScalarProposition);
                    }
                    self.input_bits += if sort == Sort::Int { 64 } else { 1 };
                    if self.inputs.len() >= scalar::MAX_INPUTS
                        || self.input_bits > scalar_circuit::MAX_INPUT_BITS
                    {
                        return Err(CheckError::SizeLimit);
                    }
                    let index = self.inputs.len() as u32;
                    self.inputs.push(sort);
                    let input = self.push(ScalarNode::Input { index }, depth)?;
                    self.binders.push(Some((sort, input)));
                    let result = self.proposition(body, true, depth + 1);
                    self.binders.pop();
                    result
                } else {
                    // A -> B becomes not(A) or B. A must itself be a supported
                    // quantifier-free proposition, not an arbitrary domain.
                    let premise = self.proposition(domain, false, depth + 1)?;
                    self.binders.push(None);
                    let conclusion = self.proposition(body, allow_quantifier, depth + 1);
                    self.binders.pop();
                    let rhs = conclusion?;
                    let lhs = self.push(
                        ScalarNode::Unary {
                            op: UnaryOp::Not,
                            arg: premise,
                        },
                        depth,
                    )?;
                    self.push(
                        ScalarNode::Binary {
                            op: BinaryOp::Or,
                            lhs,
                            rhs,
                        },
                        depth,
                    )
                }
            }
            Node::Eq(carrier, a, b) => {
                let sort =
                    Self::scalar_sort(carrier).ok_or(CheckError::UnsupportedScalarProposition)?;
                let lhs = self.value(a, sort, depth + 1)?;
                let rhs = self.value(b, sort, depth + 1)?;
                self.push(
                    ScalarNode::Binary {
                        op: BinaryOp::Eq,
                        lhs,
                        rhs,
                    },
                    depth,
                )
            }
            Node::Global(id)
                if self
                    .env
                    .families
                    .get(id)
                    .is_some_and(|f| f.is_scalar_false()) =>
            {
                self.push(ScalarNode::Bool(false), depth)
            }
            _ => Err(CheckError::UnsupportedScalarProposition),
        }
    }

    fn value(&mut self, expr: &Expr, sort: Sort, depth: usize) -> Result<NodeId, CheckError> {
        self.budget.tick(depth)?;
        match expr.node() {
            Node::Local(index) => {
                let index = *index as usize;
                let slot = index
                    .checked_add(1)
                    .and_then(|n| self.binders.len().checked_sub(n))
                    .and_then(|n| self.binders.get(n));
                match slot {
                    Some(Some((actual, id))) if *actual == sort => Ok(*id),
                    _ => Err(CheckError::UnsupportedScalarProposition),
                }
            }
            Node::BoolLit(b) if sort == Sort::Bool => self.push(ScalarNode::Bool(*b), depth),
            Node::IntLit(i) if sort == Sort::Int => self.push(ScalarNode::Int(*i as i64), depth),
            Node::Prim(op, args) => {
                use Primitive::*;
                let (input, output, arity) = op.signature();
                let sort_of = |node| match node {
                    Node::Bool => Ok(Sort::Bool),
                    Node::Int => Ok(Sort::Int),
                    _ => Err(CheckError::UnsupportedScalarProposition),
                };
                let input = sort_of(input)?;
                if sort_of(output)? != sort || args.len() != arity {
                    return Err(CheckError::UnsupportedScalarProposition);
                }
                let node = match (op, args.as_slice()) {
                    (BoolNot | IntNeg, [arg]) => ScalarNode::Unary {
                        op: if *op == BoolNot {
                            UnaryOp::Not
                        } else {
                            UnaryOp::Neg
                        },
                        arg: self.value(arg, input, depth + 1)?,
                    },
                    (
                        BoolAnd | BoolOr | BoolEq | IntEq | IntAdd | IntSub | IntMul | IntLt
                        | IntLe,
                        [a, b],
                    ) => {
                        let op = match op {
                            BoolAnd => BinaryOp::And,
                            BoolOr => BinaryOp::Or,
                            BoolEq | IntEq => BinaryOp::Eq,
                            IntAdd => BinaryOp::Add,
                            IntSub => BinaryOp::Sub,
                            IntMul => BinaryOp::Mul,
                            IntLt => BinaryOp::Lt,
                            IntLe => BinaryOp::LtEq,
                            _ => return Err(CheckError::UnsupportedScalarProposition),
                        };
                        ScalarNode::Binary {
                            op,
                            lhs: self.value(a, input, depth + 1)?,
                            rhs: self.value(b, input, depth + 1)?,
                        }
                    }
                    _ => return Err(CheckError::UnsupportedScalarProposition),
                };
                self.push(node, depth)
            }
            _ => Err(CheckError::UnsupportedScalarProposition),
        }
    }
}

// Test the error boundary directly as well as the end-to-end reconstruction
// limit regression. Recoverable allocation failure is not deterministic to
// trigger with real allocations.
#[cfg(test)]
mod tests {
    use super::*;
    use scalar_certificate::CertificateError as Cert;
    use scalar_circuit::CircuitError as Circuit;

    #[test]
    fn scalar_checker_resource_causes_remain_distinct() {
        for (error, expected) in [
            (
                Cert::LimitExceeded {
                    resource: "checking steps",
                    limit: scalar_certificate::MAX_CHECK_STEPS,
                },
                CheckError::StepLimit,
            ),
            (
                Cert::Circuit(Circuit::LimitExceeded {
                    resource: "build steps",
                    limit: scalar_circuit::MAX_BUILD_STEPS,
                }),
                CheckError::StepLimit,
            ),
            (
                Cert::LimitExceeded {
                    resource: "Shannon traversal depth",
                    limit: 1,
                },
                CheckError::DepthLimit,
            ),
            (
                Cert::LimitExceeded {
                    resource: "BDD nodes",
                    limit: scalar_certificate::MAX_BDD_NODES,
                },
                CheckError::SizeLimit,
            ),
            (Cert::Allocation, CheckError::Allocation),
            (Cert::Circuit(Circuit::Allocation), CheckError::Allocation),
            (Cert::Disagreement, CheckError::InvalidScalarCertificate),
            (
                Cert::Circuit(Circuit::InvalidTranslation),
                CheckError::InvalidScalarCertificate,
            ),
        ] {
            assert_eq!(certificate_error(error), expected);
        }
    }
}
