//! Pinned Z3 reference adapter for the admitted, backend-neutral scalar model.
//! Keep SMT-LIB generation here; extraction does not depend on the solver.

use super::{EncodingError, Verdict};
use crate::verify_process::{self, RunError};
use mesh_diagnostics::Code;
use mesh_verify_core::scalar::{BinaryOp, DivisionOp, Model, Node, Sort, UnaryOp, Value};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::process::Command;
use std::time::{Duration, Instant};

const Z3_VERSION: &str = mesh_verify_core::adjacent_reference::SOLVER_VERSION;

pub(super) fn check(model: &Model, names: &[String]) -> Result<Verdict, EncodingError> {
    let query = Query::render(model, names)?;
    let verdict = Solver::configured()?.solve(&query)?;
    if query.partial {
        // A reference counterexample must be a real value pair, not an SMT
        // totalization of a panic or a malformed definedness report.
        if let Verdict::Falsified {
            inputs,
            actual,
            expected,
        } = &verdict
        {
            let invalid = || {
                EncodingError::new(
                    Code::LawUnverified,
                    "invalid partial scalar reference witness",
                )
            };
            let values = names
                .iter()
                .zip(&model.inputs)
                .map(|(name, sort)| {
                    let value = inputs.get(name).ok_or_else(invalid)?;
                    match sort {
                        Sort::Int => value.as_i64().map(Value::Int),
                        Sort::Bool => value.as_bool().map(Value::Bool),
                    }
                    .ok_or_else(invalid)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let (a, e) = model.evaluate(&values).map_err(|error| {
                EncodingError::new(
                    Code::LawUnverified,
                    format!("partial scalar reference witness: {error}"),
                )
            })?;
            let json = |value| match value {
                Value::Int(n) => Json::from(n),
                Value::Bool(b) => Json::from(b),
            };
            if json(a) != *actual || json(e) != *expected {
                return Err(invalid());
            }
        }
    }
    Ok(verdict)
}

/// One ordinary reference deadline covers fresh checked binding and both
/// independently derived queries. The caller supplies only a validated
/// request; no native artifact or untrusted query string is accepted.
pub(super) fn check_adjacent(
    bind: impl FnOnce() -> Result<mesh_verify_core::adjacent_reference::Request, EncodingError>,
) -> Result<mesh_verify_core::adjacent_reference::Request, EncodingError> {
    let solver = Solver::configured()?;
    solver.remaining()?;
    let request = bind()?;
    solver.prove_adjacent_queries(request.queries())?;
    Ok(request)
}

fn smt_sort(sort: Sort) -> &'static str {
    match sort {
        Sort::Int => "(_ BitVec 64)",
        Sort::Bool => "Bool",
    }
}

struct Input {
    name: String,
    sort: Sort,
}

pub(super) struct Query {
    pub(super) assertions: String,
    inputs: Vec<Input>,
    result_sort: Sort,
    partial: bool,
}

impl Query {
    pub(super) fn render(model: &Model, names: &[String]) -> Result<Self, EncodingError> {
        let validated = model.validate().map_err(|error| {
            EncodingError::new(
                Code::LawUnsupported,
                format!("invalid scalar model: {error}"),
            )
        })?;
        if names.len() != model.inputs.len() {
            return Err("scalar input names do not match the model".into());
        }
        let mut assertions = String::from("(set-logic QF_BV)\n");
        for (index, sort) in model.inputs.iter().enumerate() {
            writeln!(
                assertions,
                "(declare-const input{index} {})",
                smt_sort(*sort)
            )
            .unwrap();
        }

        // Leaf terms stay inline. Number only the operation nodes, in insertion
        // order, including unused nodes: this preserves the original query.
        let mut terms: Vec<String> = Vec::with_capacity(model.nodes.len());
        let mut next_symbol = 0;
        for (id, node) in model.nodes.iter().enumerate() {
            let expression = match *node {
                Node::Input { index } => {
                    terms.push(format!("input{index}"));
                    continue;
                }
                Node::Int(value) => {
                    terms.push(format!("#x{:016x}", value as u64));
                    continue;
                }
                Node::Bool(value) => {
                    terms.push(value.to_string());
                    continue;
                }
                Node::Unary { op, arg } => {
                    let op = match op {
                        UnaryOp::Neg => "bvneg",
                        UnaryOp::Not => "not",
                    };
                    format!("({op} {})", terms[arg as usize])
                }
                Node::Binary { op, lhs, rhs } => {
                    let op = match op {
                        BinaryOp::Eq => "=",
                        BinaryOp::NotEq => "distinct",
                        BinaryOp::And => "and",
                        BinaryOp::Or => "or",
                        BinaryOp::Add => "bvadd",
                        BinaryOp::Sub => "bvsub",
                        BinaryOp::Mul => "bvmul",
                        BinaryOp::Lt => "bvslt",
                        BinaryOp::Gt => "bvsgt",
                        BinaryOp::LtEq => "bvsle",
                        BinaryOp::GtEq => "bvsge",
                    };
                    format!("({op} {} {})", terms[lhs as usize], terms[rhs as usize])
                }
                Node::Division { op, lhs, rhs } => {
                    let op = match op {
                        DivisionOp::Quotient => "bvsdiv",
                        DivisionOp::Remainder => "bvsrem",
                    };
                    format!("({op} {} {})", terms[lhs as usize], terms[rhs as usize])
                }
                Node::Select { condition, yes, no } => format!(
                    "(ite {} {} {})",
                    terms[condition as usize], terms[yes as usize], terms[no as usize]
                ),
            };
            let symbol = format!("v{next_symbol}");
            next_symbol += 1;
            let sort = validated.sort(id as u32).expect("validated scalar node");
            writeln!(
                assertions,
                "(define-fun {symbol} () {} {expression})",
                smt_sort(sort)
            )
            .unwrap();
            terms.push(symbol);
        }

        let result_sort = validated.result_sort();
        let result_type = smt_sort(result_sort);
        writeln!(
            assertions,
            "(define-fun actual () {result_type} {})",
            terms[model.actual as usize]
        )
        .unwrap();
        writeln!(
            assertions,
            "(define-fun expected () {result_type} {})",
            terms[model.expected as usize]
        )
        .unwrap();
        let partial = model.has_division();
        if partial {
            // SMT division by zero is totalized. Never use that value as a
            // Mesh result: assert a violation whenever either root is not
            // defined, even if those arbitrary values happen to agree.
            for (id, node) in model.nodes.iter().enumerate() {
                let defined = match *node {
                    Node::Input { .. } | Node::Int(_) | Node::Bool(_) => "true".into(),
                    Node::Unary { arg, .. } => format!("d{arg}"),
                    Node::Binary { lhs, rhs, .. } => format!("(and d{lhs} d{rhs})"),
                    Node::Division { lhs, rhs, .. } => format!(
                        "(and d{lhs} d{rhs} (distinct {} #x0000000000000000))",
                        terms[rhs as usize]
                    ),
                    Node::Select { condition, yes, no } => format!(
                        "(and d{condition} (ite {} d{yes} d{no}))",
                        terms[condition as usize]
                    ),
                };
                writeln!(assertions, "(define-fun d{id} () Bool {defined})").unwrap();
            }
            writeln!(
                assertions,
                "(define-fun actual_defined () Bool d{})",
                model.actual
            )
            .unwrap();
            writeln!(
                assertions,
                "(define-fun expected_defined () Bool d{})",
                model.expected
            )
            .unwrap();
            assertions.push_str("(assert (or (not actual_defined) (not expected_defined) (distinct actual expected)))\n(check-sat)\n");
        } else {
            assertions.push_str("(assert (distinct actual expected))\n(check-sat)\n");
        }

        Ok(Self {
            assertions,
            inputs: names
                .iter()
                .cloned()
                .zip(model.inputs.iter().copied())
                .map(|(name, sort)| Input { name, sort })
                .collect(),
            result_sort,
            partial,
        })
    }

    pub(super) fn value_request(&self) -> String {
        let mut request = "(get-value (actual expected".to_string();
        if self.partial {
            request.push_str(" actual_defined expected_defined");
        }
        for index in 0..self.inputs.len() {
            write!(request, " input{index}").unwrap();
        }
        request.push_str("))\n");
        request
    }
}

pub(super) struct Solver {
    executable: OsString,
    deadline: Instant,
}

impl Solver {
    pub(super) fn configured() -> Result<Self, EncodingError> {
        let executable = std::env::var_os("MESH_VERIFY_Z3").unwrap_or_else(|| "z3".into());
        Ok(Self::new(
            executable,
            verify_process::timeout_ms(verify_process::DEFAULT_TIMEOUT_MS)
                .map_err(|reason| EncodingError::new(Code::InvalidArguments, reason))?,
        ))
    }

    pub(super) fn new(executable: OsString, timeout_ms: u32) -> Self {
        Self {
            executable,
            deadline: Instant::now() + Duration::from_millis(u64::from(timeout_ms)),
        }
    }

    fn remaining(&self) -> Result<Duration, EncodingError> {
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|duration| !duration.is_zero())
            .ok_or_else(solver_timeout)
    }

    fn check_version(&self) -> Result<(), EncodingError> {
        let version = self.run(&["--version"], "")?;
        let mut words = version.split_whitespace();
        if (words.next(), words.next(), words.next())
            != (Some("Z3"), Some("version"), Some(Z3_VERSION))
        {
            return Err(EncodingError::new(
                Code::SolverMissing,
                format!(
                    "mesh verify requires Z3 {Z3_VERSION}; found {}",
                    version.trim()
                ),
            ));
        }
        Ok(())
    }

    pub(super) fn solve(&self, query: &Query) -> Result<Verdict, EncodingError> {
        self.check_version()?;
        let status = self.run_query(query, "(get-info :reason-unknown)\n")?;
        match solver_response(&status) {
            Some(("unsat", reason)) if reason.trim() == "(:reason-unknown \"\")" => {
                Ok(Verdict::Verified)
            }
            Some(("sat", reason)) if reason.trim() == "(:reason-unknown \"\")" => {
                // The SMT-LIB get-value command is valid only after sat.
                let witness = self.run_query(query, &query.value_request())?;
                match solver_response(&witness) {
                    Some(("sat", model)) => parse_witness(query, model)
                        .map_err(|reason| EncodingError::new(Code::LawUnverified, reason)),
                    Some(("unknown", _)) => Err(EncodingError::new(
                        Code::LawUnverified,
                        "Z3 returned unknown while extracting a witness",
                    )),
                    _ => Err(EncodingError::new(
                        Code::LawUnverified,
                        "Z3 did not reproduce its satisfiable verdict for witness extraction",
                    )),
                }
            }
            Some(("unknown", reason)) => {
                let reason = reason
                    .trim()
                    .strip_prefix("(:reason-unknown \"")
                    .and_then(|reason| reason.strip_suffix("\")"))
                    .unwrap_or("reason unavailable");
                let code = if reason == "timeout" {
                    Code::SolverTimeout
                } else {
                    Code::LawUnverified
                };
                Err(EncodingError::new(
                    code,
                    format!("Z3 returned unknown ({reason})"),
                ))
            }
            _ => Err(EncodingError::new(
                Code::LawUnverified,
                "unexpected Z3 check-sat response",
            )),
        }
    }

    /// Positive mathematical reference proof, requiring both queries
    /// under one configured deadline and the exact pinned version.
    /// No native verifier, fallback, witness or stored answer participates.
    pub(super) fn prove_adjacent_queries(
        &self,
        queries: &[String; 2],
    ) -> Result<(), EncodingError> {
        self.check_version()?;
        for query in queries {
            let timeout_ms = self.remaining()?.as_millis().max(1);
            let input =
                format!("(set-option :timeout {timeout_ms})\n{query}(get-info :reason-unknown)\n");
            let response = self.run(&["-in", "-smt2"], &input)?;
            positive_response(&response)?;
            self.remaining()?;
        }
        Ok(())
    }

    fn run_query(&self, query: &Query, follow_up: &str) -> Result<String, EncodingError> {
        let timeout_ms = self.remaining()?.as_millis().max(1);
        let input = format!(
            "(set-option :timeout {timeout_ms})\n{}{follow_up}",
            query.assertions,
        );
        self.run(&["-in", "-smt2"], &input)
    }

    pub(super) fn run(&self, args: &[&str], input: &str) -> Result<String, EncodingError> {
        let output = verify_process::run(
            Command::new(&self.executable).args(args),
            input,
            self.deadline,
        )
        .map_err(|error| match error {
            RunError::Start(error) => EncodingError::new(
                Code::SolverMissing,
                executable_error(&self.executable, error),
            ),
            RunError::Io(error) => {
                EncodingError::new(Code::LawUnverified, format!("Z3 I/O: {error}"))
            }
            RunError::Timeout => solver_timeout(),
        })?;
        if !output.status.success() || !output.stderr.trim().is_empty() {
            let detail = if output.stderr.trim().is_empty() {
                &output.stdout
            } else {
                &output.stderr
            };
            let brief: String = detail.trim().chars().take(240).collect();
            return Err(EncodingError::new(
                Code::LawUnverified,
                format!("Z3 failed ({}): {brief}", output.status),
            ));
        }
        Ok(output.stdout)
    }
}

pub(super) fn solver_timeout() -> EncodingError {
    EncodingError::new(Code::SolverTimeout, "solver time budget exhausted")
}

fn solver_response(output: &str) -> Option<(&str, &str)> {
    let (status, remainder) = output.split_once('\n')?;
    Some((status.trim_end_matches('\r'), remainder))
}

fn positive_response(response: &str) -> Result<(), EncodingError> {
    match solver_response(response) {
        Some(("unsat", reason)) if reason.trim() == "(:reason-unknown \"\")" => Ok(()),
        Some(("unknown", reason)) if reason.trim() == "(:reason-unknown \"timeout\")" => {
            Err(solver_timeout())
        }
        Some(("sat", reason)) if reason.trim() == "(:reason-unknown \"\")" => {
            Err(EncodingError::new(
                Code::LawUnverified,
                "reference adjacent mathematical obligation is satisfiable",
            ))
        }
        _ => Err(EncodingError::new(
            Code::LawUnverified,
            "reference adjacent mathematical obligation was not proved unsatisfiable",
        )),
    }
}

fn executable_error(executable: &OsStr, error: std::io::Error) -> String {
    format!(
        "could not start Z3 {Z3_VERSION} at {}: {error}; set MESH_VERIFY_Z3 to its executable",
        executable.to_string_lossy(),
    )
}

pub(super) fn parse_witness(query: &Query, model: &str) -> Result<Verdict, String> {
    let tokens = model.replace('(', " ( ").replace(')', " ) ");
    let tokens: Vec<_> = tokens.split_whitespace().collect();
    let invalid = || "invalid or incomplete Z3 witness".to_string();
    let ["(", entries @ .., ")"] = tokens.as_slice() else {
        return Err(invalid());
    };
    let mut pairs = BTreeMap::new();
    let chunks = entries.chunks_exact(4);
    if !chunks.remainder().is_empty()
        || chunks.len() != query.inputs.len() + if query.partial { 4 } else { 2 }
    {
        return Err(invalid());
    }
    for pair in chunks {
        let ["(", name, value, ")"] = pair else {
            return Err(invalid());
        };
        if pairs.insert(*name, *value).is_some() {
            return Err(invalid());
        }
    }

    let mut get = |name: &str, sort| {
        pairs
            .remove(name)
            .and_then(|value| parse_scalar(value, sort))
            .ok_or_else(invalid)
    };
    if query.partial {
        let actual_defined = get("actual_defined", Sort::Bool)?;
        let expected_defined = get("expected_defined", Sort::Bool)?;
        if actual_defined != Json::Bool(true) || expected_defined != Json::Bool(true) {
            return Err("integer division or remainder may be undefined (zero divisor)".into());
        }
    }
    let actual = get("actual", query.result_sort)?;
    let expected = get("expected", query.result_sort)?;
    if actual == expected {
        return Err("Z3 witness gives equal actual and expected results".into());
    }

    let mut inputs = BTreeMap::new();
    for (index, input) in query.inputs.iter().enumerate() {
        inputs.insert(
            input.name.to_string(),
            get(&format!("input{index}"), input.sort)?,
        );
    }
    Ok(Verdict::Falsified {
        inputs,
        expected,
        actual,
    })
}

pub(super) fn parse_scalar(value: &str, sort: Sort) -> Option<Json> {
    match sort {
        Sort::Bool => value.parse::<bool>().ok().map(Json::from),
        Sort::Int => {
            let (radix, digits) = if let Some(hex) = value.strip_prefix("#x") {
                if hex.len() != 16 || !hex.bytes().all(|digit| digit.is_ascii_hexdigit()) {
                    return None;
                }
                (16, hex)
            } else {
                let bits = value.strip_prefix("#b")?;
                if bits.len() != 64 || !bits.bytes().all(|digit| matches!(digit, b'0' | b'1')) {
                    return None;
                }
                (2, bits)
            };
            let bits = u64::from_str_radix(digits, radix).ok()?;
            Some(Json::from(bits as i64))
        }
    }
}

#[cfg(test)]
mod adjacent_response_tests {
    use super::*;

    #[test]
    fn adjacent_positive_reference_requires_exact_unsat_and_one_live_deadline() {
        assert!(positive_response("unsat\n(:reason-unknown \"\")\n").is_ok());
        for response in [
            "sat\n(:reason-unknown \"\")\n",
            "unknown\n(:reason-unknown \"incomplete\")\n",
            "unsat\n(:reason-unknown \"\")\nsat\n",
            "unsat\n",
        ] {
            assert_eq!(
                positive_response(response).unwrap_err().code,
                Code::LawUnverified
            );
        }
        assert_eq!(
            positive_response("unknown\n(:reason-unknown \"timeout\")\n"),
            Err(solver_timeout())
        );
        let absent = tempfile::tempdir().unwrap();
        let solver = Solver::new(absent.path().join("missing-z3").into_os_string(), 0);
        assert_eq!(
            solver.prove_adjacent_queries(&[String::new(), String::new()]),
            Err(solver_timeout())
        );
    }
}
