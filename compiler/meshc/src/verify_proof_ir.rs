//! Admitted, typed executable terms. The Lean spelling is a reference adapter,
//! not the identity of a local, constructor, or definition.
//!
//! This is compiler-owned extraction output, not a native proof kernel or a
//! serialized replay format. Consumers must still check types and evidence.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct DefinitionId(pub(crate) usize);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum LocalId {
    Parameter(usize),
    Generated(usize),
}

impl LocalId {
    pub(crate) fn lean(self) -> String {
        match self {
            Self::Parameter(index) => format!("_mesh_p{index}"),
            Self::Generated(index) => format!("_mesh_v{index}"),
        }
    }
}

impl std::fmt::Display for LocalId {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.lean())
    }
}

#[derive(Clone)]
pub(crate) struct ConstructorRef {
    pub(crate) family: TyCon,
    pub(crate) ordinal: usize,
    pub(crate) display_family: String,
}

impl ConstructorRef {
    pub(crate) fn lean(&self) -> String {
        format!("{}.ctor{}", self.display_family, self.ordinal)
    }
}

pub(crate) struct CheckedSource {
    pub(crate) name: String,
    // Retain source provenance; these coordinates are inspected by unit tests.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) file: Option<MirSourceId>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) start: u32,
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) end: u32,
}

pub(crate) struct Definition {
    pub(crate) native_symbol: String,
    pub(crate) signature: Ty,
    pub(crate) scope: DefinitionScope,
    pub(crate) display_name: String,
    pub(crate) checked_source: Option<CheckedSource>,
    pub(crate) rigid_parameters: Vec<String>,
    // The caller has checked correspondence of these specializations to this body.
    pub(crate) recursive_aliases: Vec<String>,
    pub(crate) rigid_kinds: Vec<ParameterKind>,
    pub(crate) params: Vec<ModelType>,
    pub(crate) result: ModelType,
    pub(crate) body: Term,
    pub(crate) decreasing_parameter: Option<usize>,
}

#[derive(Clone)]
pub(crate) struct Term {
    pub(crate) kind: TermKind,
    pub(crate) ty: ModelType,
    pub(crate) origin: Option<StructuralOrigin>,
    pub(crate) location: Option<MirSourceSpan>,
}

impl Term {
    pub(crate) fn new(kind: TermKind, ty: ModelType) -> Self {
        Self {
            kind,
            ty,
            origin: None,
            location: None,
        }
    }
}

#[derive(Clone)]
pub(crate) enum TermKind {
    Bool(bool),
    Int(i64),
    Unit,
    Local(LocalId),
    Unary(UnaryOp, Box<Term>),
    Binary(BinaryOperator, Box<Term>, Box<Term>),
    If(Box<Term>, Box<Term>, Box<Term>),
    Let(LocalId, Box<Term>, Box<Term>),
    Block(Vec<Term>),
    List(Vec<Term>),
    Concat(Box<Term>, Box<Term>),
    Tuple(Vec<Term>),
    TupleSize(Box<Term>, usize),
    TupleField(Box<Term>, usize),
    Construct(ConstructorRef, Vec<Term>),
    // Initializers in source evaluation order; fields in declaration order.
    Struct {
        constructor: ConstructorRef,
        bindings: Vec<(LocalId, Term)>,
        fields: Vec<Term>,
    },
    Field {
        object: Box<Term>,
        constructor: ConstructorRef,
        field: usize,
        arity: usize,
        local: LocalId,
    },
    Match(Box<Term>, Vec<(Pattern, Term)>),
    DependentMatch {
        subject: Box<Term>,
        index: ModelIndex,
        // Retain the extracted index parameter name as IR metadata.
        #[allow(dead_code)]
        index_parameter: String,
        branches: Vec<(IndexPattern, Pattern, Term)>,
    },
    Call {
        definition: DefinitionId,
        display: String,
        arguments: Vec<Term>,
    },
    Recur {
        display: String,
        rigid_arguments: Vec<RigidArgument>,
        arguments: Vec<Term>,
    },
    // Only a function body root in the separate typed control-flow probe.
    // Its Term type is the enclosing result, never Never or a control value.
    #[cfg(test)]
    ProbeFunctionFlow(Box<ProbeFlow>),
}

#[cfg(test)]
#[derive(Clone)]
pub(crate) enum ProbeFlow {
    Value(Term),
    Unit,
    Return(Term),
    Select(Term, Box<ProbeFlow>, Box<ProbeFlow>),
    Let(LocalId, Term, Box<ProbeFlow>),
    Block(Vec<ProbeFlow>),
}

/// Only operations admitted by the checked executable encoder. Integer
/// arithmetic is modulo 2^64; comparisons use the signed interpretation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BinaryOperator {
    Eq,
    NotEq,
    And,
    Or,
    Add,
    Sub,
    Mul,
    SignedLt,
    SignedGt,
    SignedLe,
    SignedGe,
    #[cfg(test)]
    ProbeDiv,
    #[cfg(test)]
    ProbeRem,
}

#[derive(Clone)]
pub(crate) enum RigidArgument {
    Parameter(usize, ParameterKind),
    Index(ModelIndex),
}

#[derive(Clone)]
pub(crate) enum IndexPattern {
    Ground(u128),
    Successors(LocalId, u128),
}

#[derive(Clone)]
pub(crate) struct Pattern {
    pub(crate) ty: ModelType,
    pub(crate) kind: PatternKind,
}

#[derive(Clone)]
pub(crate) enum PatternKind {
    Wildcard,
    Bind(LocalId),
    Bool(bool),
    Int(i64),
    Unit,
    Nil,
    Cons(Box<Pattern>, Box<Pattern>),
    Tuple(Vec<Pattern>),
    Constructor(ConstructorRef, Vec<Pattern>),
    Alias(LocalId, Box<Pattern>),
}

/// Type arguments are stored in the same type-then-index order as the
/// reference family; the family signature records their original positions.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum ModelArgument {
    Type(ModelType),
    Index(ModelIndex),
}

impl ModelArgument {
    pub(crate) fn lean(&self) -> String {
        match self {
            Self::Type(ty) => ty.lean(),
            Self::Index(index) => index.lean(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum IndexBinder {
    Parameter(usize),
    Arm(LocalId),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ModelIndex {
    Ground(u128),
    Bound {
        binder: IndexBinder,
        successors: u128,
    },
}

impl ModelIndex {
    pub(crate) fn lean(self) -> String {
        match self {
            Self::Ground(value) => value.to_string(),
            Self::Bound { binder, successors } => {
                let mut value = match binder {
                    IndexBinder::Parameter(position) => index_symbol(position),
                    IndexBinder::Arm(local) => local.lean(),
                };
                for _ in 0..successors {
                    value = format!("(Nat.succ {value})");
                }
                value
            }
        }
    }
}

/// A checked nominal family, with constructor signatures in native tag order.
/// Name and indexed origin identify the uniquely resolved checked owner in the
/// current project; the printed name is irrelevant to semantic binding.
pub(crate) struct FamilyDefinition {
    pub(crate) name: String,
    pub(crate) origin: Option<String>,
    pub(crate) kind: NominalKind,
    pub(crate) display_family: String,
    pub(crate) parameters: Vec<String>,
    pub(crate) index_positions: Vec<usize>,
    pub(crate) constructors: Vec<FamilyConstructor>,
}

pub(crate) struct FamilyConstructor {
    pub(crate) name: String,
    pub(crate) index_parameters: Vec<String>,
    pub(crate) fields: Vec<(Option<String>, ModelType)>,
    // For an ordinary family the result is the containing family applied to
    // all its type parameters. Indexed families record the exact result.
    pub(crate) indexed_result: Option<ModelType>,
}

impl FamilyDefinition {
    pub(crate) fn lean(&self) -> String {
        let family = &self.display_family;
        let types = self.parameters.len() - self.index_positions.len();
        let mut output = format!("inductive {family}");
        let mut result = family.clone();
        for index in 0..types {
            let parameter = parameter_symbol(index);
            write!(output, " ({parameter} : Type)").unwrap();
            write!(result, " {parameter}").unwrap();
        }
        if !self.index_positions.is_empty() {
            output.push_str(" : ");
            for _ in &self.index_positions {
                output.push_str("Nat → ");
            }
            output.push_str("Type");
        }
        output.push_str(" where\n");
        for (index, ctor) in self.constructors.iter().enumerate() {
            write!(output, "  | ctor{index} : ").unwrap();
            for index in 0..ctor.index_parameters.len() {
                write!(output, "{{{} : Nat}} → ", index_symbol(index)).unwrap();
            }
            for (_, field) in &ctor.fields {
                write!(output, "{} → ", field.lean()).unwrap();
            }
            if let Some(indexed) = &ctor.indexed_result {
                writeln!(output, "{}", indexed.lean()).unwrap();
            } else {
                writeln!(output, "{result}").unwrap();
            }
        }
        if self
            .index_positions
            .first()
            .is_some_and(|&first| first < types)
        {
            write!(output, "\nabbrev {family}_source").unwrap();
            let mut types = 0;
            let mut indices = 0;
            for position in 0..self.parameters.len() {
                if self.index_positions.contains(&position) {
                    write!(output, " ({} : Nat)", index_symbol(indices)).unwrap();
                    indices += 1;
                } else {
                    write!(output, " ({} : Type)", parameter_symbol(types)).unwrap();
                    types += 1;
                }
            }
            write!(output, " : Type := {result}").unwrap();
            for index in 0..indices {
                write!(output, " {}", index_symbol(index)).unwrap();
            }
            output.push('\n');
        }
        output.push('\n');
        output
    }
}

// Reference printer. Preserve the spelling (including parentheses and
// evaluation-order lets) used by the original checked-MIR encoder.

fn application(mut symbol: String, fields: impl IntoIterator<Item = String>) -> String {
    let mut has_fields = false;
    for field in fields {
        has_fields = true;
        write!(symbol, " ({field})").unwrap();
    }
    if has_fields {
        format!("({symbol})")
    } else {
        symbol
    }
}

fn constructor_application(
    ty: &ModelType,
    constructor: &ConstructorRef,
    fields: &[Term],
) -> String {
    let ModelType::Nominal(ty) = ty else {
        unreachable!("admitted constructor must have a nominal result")
    };
    let symbol = constructor.lean();
    if ty.head.indexed_origin.is_some() {
        let value = application(symbol, fields.iter().map(Term::lean));
        return format!("({value} : {})", ty.lean());
    }
    if ty.model_arguments.is_empty() {
        return application(symbol, fields.iter().map(Term::lean));
    }
    application(
        format!("@{symbol}"),
        ty.model_arguments
            .iter()
            .map(ModelArgument::lean)
            .chain(fields.iter().map(Term::lean)),
    )
}

impl Definition {
    pub(crate) fn lean(&self) -> String {
        let mut output = format!("def {}", self.display_name);
        for (index, kind) in self.rigid_kinds.iter().enumerate() {
            let (symbol, kind) = match kind {
                ParameterKind::Type => (parameter_symbol(index), "Type"),
                ParameterKind::Nat => (index_symbol(index), "Nat"),
            };
            write!(output, " ({symbol} : {kind})").unwrap();
        }
        for (index, ty) in self.params.iter().enumerate() {
            write!(output, " ({} : {})", LocalId::Parameter(index), ty.lean()).unwrap();
        }
        writeln!(
            output,
            " : {} :=\n  {}",
            self.result.lean(),
            self.body.lean()
        )
        .unwrap();
        if let Some(index) = self.decreasing_parameter {
            writeln!(output, "termination_by structural _mesh_p{index}").unwrap();
        }
        output.push('\n');
        output
    }
}

impl Term {
    pub(crate) fn lean(&self) -> String {
        use TermKind::*;
        match &self.kind {
            #[cfg(test)]
            ProbeFunctionFlow(_) => panic!("checked flow probe has no reference rendering"),
            Bool(value) => value.to_string(),
            Int(value) => format!("{}#64", *value as u64),
            Unit => "()".into(),
            Local(id) => id.lean(),
            Unary(op, operand) => {
                let operator = match op {
                    UnaryOp::Neg => "-",
                    UnaryOp::Not => "!",
                };
                format!("({operator}{})", operand.lean())
            }
            Binary(op, left, right) => {
                let (l, r) = (left.lean(), right.lean());
                match op {
                    // BitVec BEq depends on Classical.choice and Quot.sound.
                    // Constructive DecidableEq has the same native semantics.
                    BinaryOperator::Eq if left.ty == ModelType::Int => {
                        format!("(decide ({l} = {r}))")
                    }
                    BinaryOperator::NotEq if left.ty == ModelType::Int => {
                        format!("(!decide ({l} = {r}))")
                    }
                    BinaryOperator::Eq => format!("({l} == {r})"),
                    BinaryOperator::NotEq => format!("(!({l} == {r}))"),
                    BinaryOperator::And => format!("({l} && {r})"),
                    BinaryOperator::Or => format!("({l} || {r})"),
                    BinaryOperator::Add => format!("({l} + {r})"),
                    BinaryOperator::Sub => format!("({l} - {r})"),
                    BinaryOperator::Mul => format!("({l} * {r})"),
                    BinaryOperator::SignedLt => format!("(BitVec.slt {l} {r})"),
                    BinaryOperator::SignedGt => format!("(BitVec.slt {r} {l})"),
                    BinaryOperator::SignedLe => format!("(BitVec.sle {l} {r})"),
                    BinaryOperator::SignedGe => format!("(BitVec.sle {r} {l})"),
                    #[cfg(test)]
                    BinaryOperator::ProbeDiv | BinaryOperator::ProbeRem => {
                        panic!("guarded contextual probe has no reference rendering")
                    }
                }
            }
            If(cond, yes, no) => format!(
                "(if {} then {} else {})",
                cond.lean(),
                yes.lean(),
                no.lean()
            ),
            Let(local, value, body) => {
                format!("(let {local} := {}; {})", value.lean(), body.lean())
            }
            Block(steps) => {
                let (last, discarded) = steps.split_last().expect("nonempty block");
                let mut output = String::from("(");
                for step in discarded {
                    write!(output, "let _ := {}; ", step.lean()).unwrap();
                }
                write!(output, "{})", last.lean()).unwrap();
                output
            }
            List(elements) if elements.is_empty() => format!("([] : {})", self.ty.lean()),
            List(elements) => format!(
                "[{}]",
                elements
                    .iter()
                    .map(Term::lean)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Concat(left, right) => format!("({} ++ {})", left.lean(), right.lean()),
            Tuple(elements) => format!(
                "({})",
                elements
                    .iter()
                    .map(Term::lean)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            TupleSize(tuple, size) => format!("(let _ := {}; {size}#64)", tuple.lean()),
            TupleField(tuple, index) => {
                let ModelType::Tuple(fields) = &tuple.ty else {
                    unreachable!("admitted tuple field")
                };
                let tail = ".2".repeat(*index);
                let select = if index + 1 == fields.len() { "" } else { ".1" };
                format!("({}){tail}{select}", tuple.lean())
            }
            Construct(constructor, fields) => {
                constructor_application(&self.ty, constructor, fields)
            }
            Struct {
                constructor,
                bindings,
                fields,
            } => {
                let mut output = String::from("(");
                for (local, field) in bindings {
                    write!(output, "let {local} := {}; ", field.lean()).unwrap();
                }
                write!(
                    output,
                    "{})",
                    constructor_application(&self.ty, constructor, fields)
                )
                .unwrap();
                output
            }
            Field {
                object,
                constructor,
                field,
                arity,
                local,
            } => {
                let mut fields = vec!["_".to_owned(); *arity];
                fields[*field] = local.lean();
                let pattern = application(constructor.lean(), fields);
                format!("(match {} with | {pattern} => {local})", object.lean())
            }
            Match(subject, branches) => {
                let mut output = format!("(match {} with", subject.lean());
                for (pattern, body) in branches {
                    write!(output, " | {} => {}", pattern.lean(), body.lean()).unwrap();
                }
                output.push(')');
                output
            }
            DependentMatch {
                subject,
                index,
                branches,
                ..
            } => {
                let index = index.lean();
                let motive = format!(
                    "({index} : Nat) → {} → {}",
                    subject.ty.lean(),
                    self.ty.lean()
                );
                let mut output = format!(
                    "(match (motive := {motive}) {index}, {} with",
                    subject.lean()
                );
                for (index_pattern, pattern, body) in branches {
                    write!(
                        output,
                        " | {}, {} => {}",
                        index_pattern.lean(),
                        pattern.lean(),
                        body.lean()
                    )
                    .unwrap();
                }
                output.push(')');
                output
            }
            Call {
                display, arguments, ..
            } => application(display.clone(), arguments.iter().map(Term::lean)),
            Recur {
                display,
                rigid_arguments,
                arguments,
            } => {
                let arguments = rigid_arguments
                    .iter()
                    .map(RigidArgument::lean)
                    .chain(arguments.iter().map(Term::lean))
                    .collect::<Vec<_>>();
                format!("({display} {})", arguments.join(" "))
            }
        }
    }
}

impl RigidArgument {
    fn lean(&self) -> String {
        match self {
            Self::Parameter(index, ParameterKind::Type) => parameter_symbol(*index),
            Self::Parameter(index, ParameterKind::Nat) => index_symbol(*index),
            Self::Index(index) => index.lean(),
        }
    }
}

impl IndexPattern {
    fn lean(&self) -> String {
        match self {
            Self::Ground(value) => value.to_string(),
            Self::Successors(local, successors) => {
                let mut output = local.lean();
                for _ in 0..*successors {
                    output = format!("(Nat.succ {output})");
                }
                output
            }
        }
    }
}

impl Pattern {
    fn lean(&self) -> String {
        use PatternKind::*;
        match &self.kind {
            Wildcard => "_".into(),
            Bind(local) => local.lean(),
            Bool(value) => value.to_string(),
            Int(value) => format!("{}#64", *value as u64),
            Unit => "()".into(),
            Nil => "[]".into(),
            Cons(head, tail) => format!("({} :: {})", head.lean(), tail.lean()),
            Tuple(fields) => format!(
                "({})",
                fields
                    .iter()
                    .map(Pattern::lean)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Constructor(constructor, fields) => {
                application(constructor.lean(), fields.iter().map(Pattern::lean))
            }
            Alias(local, pattern) => format!("{local}@({})", pattern.lean()),
        }
    }
}

// Versioned executable-model encoding. This is deliberately not an artifact
// decoder or a checker. The current extraction has session-local binding IDs
// and incomplete stable source-owner keys; see proof-model-identity.md.
const IDENTITY_DOMAIN: &[u8] = b"mesh-executable-proof-model-v1\0";
const MAX_IDENTITY_BYTES: usize = 16 * 1024 * 1024;
const MAX_IDENTITY_DEPTH: usize = 128;
const MAX_IDENTITY_NODES: usize = 200_000;
const MAX_IDENTITY_LOCALS: usize = 1024;

type IdentityResult<T> = Result<T, EncodingError>;

/// Canonical bytes of the ordered admitted environment and ordered requested
/// definition references. All references are structural, not Lean names.
/// Only call on successful extraction, not a partially admitted session.
pub(crate) fn canonical_model_bytes(
    families: &[FamilyDefinition],
    definitions: &[Definition],
    roots: &[DefinitionId],
) -> IdentityResult<Vec<u8>> {
    canonical_model_bytes_in_domain(families, definitions, roots, IDENTITY_DOMAIN)
}

#[cfg(test)]
const PROBE_DOMAIN: &[u8] = b"mesh-contextual-definedness-probe-v1\0";
#[cfg(test)]
const FLOW_PROBE_DOMAIN: &[u8] = b"mesh-contextual-checked-flow-probe-v1\0";
#[cfg(test)]
const TUPLE_FLOW_PROBE_DOMAIN: &[u8] = b"mesh-contextual-tuple-flow-probe-v1\0";
#[cfg(test)]
const SUM_FLOW_PROBE_DOMAIN: &[u8] = b"mesh-contextual-sum-flow-probe-v1\0";

#[cfg(test)]
pub(super) fn sum_flow_probe_model_digest(
    families: &[FamilyDefinition],
    definitions: &[Definition],
    roots: &[DefinitionId],
) -> IdentityResult<[u8; 32]> {
    use sha2::{Digest, Sha256};
    Ok(Sha256::digest(canonical_model_bytes_in_domain(
        families,
        definitions,
        roots,
        SUM_FLOW_PROBE_DOMAIN,
    )?)
    .into())
}

#[cfg(test)]
pub(super) fn tuple_flow_probe_model_digest(
    families: &[FamilyDefinition],
    definitions: &[Definition],
    roots: &[DefinitionId],
) -> IdentityResult<[u8; 32]> {
    use sha2::{Digest, Sha256};
    Ok(Sha256::digest(canonical_model_bytes_in_domain(
        families,
        definitions,
        roots,
        TUPLE_FLOW_PROBE_DOMAIN,
    )?)
    .into())
}

#[cfg(test)]
pub(super) fn flow_probe_model_digest(
    families: &[FamilyDefinition],
    definitions: &[Definition],
    roots: &[DefinitionId],
) -> IdentityResult<[u8; 32]> {
    use sha2::{Digest, Sha256};
    Ok(Sha256::digest(canonical_model_bytes_in_domain(
        families,
        definitions,
        roots,
        FLOW_PROBE_DOMAIN,
    )?)
    .into())
}

#[cfg(test)]
pub(super) fn probe_model_digest(
    families: &[FamilyDefinition],
    definitions: &[Definition],
    roots: &[DefinitionId],
) -> IdentityResult<[u8; 32]> {
    use sha2::{Digest, Sha256};
    Ok(Sha256::digest(canonical_model_bytes_in_domain(
        families,
        definitions,
        roots,
        PROBE_DOMAIN,
    )?)
    .into())
}

fn canonical_model_bytes_in_domain(
    families: &[FamilyDefinition],
    definitions: &[Definition],
    roots: &[DefinitionId],
    domain: &[u8],
) -> IdentityResult<Vec<u8>> {
    let mut encoder = IdentityEncoder {
        #[cfg(test)]
        probe: domain == PROBE_DOMAIN
            || domain == FLOW_PROBE_DOMAIN
            || domain == TUPLE_FLOW_PROBE_DOMAIN
            || domain == SUM_FLOW_PROBE_DOMAIN,
        #[cfg(test)]
        flow_probe: domain == FLOW_PROBE_DOMAIN
            || domain == TUPLE_FLOW_PROBE_DOMAIN
            || domain == SUM_FLOW_PROBE_DOMAIN,
        bytes: Vec::new(),
        remaining: MAX_IDENTITY_NODES,
        families: BTreeMap::new(),
        available_families: 0,
    };
    encoder.raw(domain)?;
    encoder.count(families.len())?;
    let mut name_bytes = 0usize;
    for (id, family) in families.iter().enumerate() {
        name_bytes = name_bytes
            .checked_add(family.name.len())
            .filter(|&total| total <= MAX_IDENTITY_BYTES)
            .ok_or("executable model identity family name budget exhausted")?;
        if encoder
            .families
            .insert(family.name.as_str(), (id, family))
            .is_some()
        {
            return Err("duplicate executable model family identity".into());
        }
    }
    for family in families {
        // A family may reference itself and earlier families.
        encoder.available_families += 1;
        encoder.family(family)?;
    }
    encoder.count(definitions.len())?;
    for (id, definition) in definitions.iter().enumerate() {
        encoder.definition(id, definition)?;
    }
    encoder.count(roots.len())?;
    for root in roots {
        if root.0 >= definitions.len() {
            return Err("unresolved executable model root".into());
        }
        encoder.number(root.0)?;
    }
    Ok(encoder.bytes)
}

pub(crate) fn canonical_model_digest(
    families: &[FamilyDefinition],
    definitions: &[Definition],
    roots: &[DefinitionId],
) -> IdentityResult<[u8; 32]> {
    use sha2::{Digest, Sha256};
    Ok(Sha256::digest(canonical_model_bytes(families, definitions, roots)?).into())
}

struct IdentityEncoder<'a> {
    #[cfg(test)]
    probe: bool,
    #[cfg(test)]
    flow_probe: bool,
    bytes: Vec<u8>,
    remaining: usize,
    families: BTreeMap<&'a str, (usize, &'a FamilyDefinition)>,
    available_families: usize,
}

// Lexical binders are encoded by position, rather than extraction's IDs.
// Index arm locals and term locals occupy distinct roles.
#[derive(Default)]
struct IdentityScope {
    type_parameters: usize,
    index_parameters: usize,
    rigid_kinds: Option<Vec<ParameterKind>>,
    locals: Vec<(LocalId, bool)>,
    definition: usize,
    parameters: usize,
    decreasing: Option<usize>,
}

impl IdentityScope {
    fn kind(&self, position: usize, kind: ParameterKind) -> IdentityResult<()> {
        let valid = match &self.rigid_kinds {
            Some(kinds) => kinds.get(position) == Some(&kind),
            None => {
                position
                    < match kind {
                        ParameterKind::Type => self.type_parameters,
                        ParameterKind::Nat => self.index_parameters,
                    }
            }
        };
        if valid {
            Ok(())
        } else {
            Err("unbound executable model rigid parameter".into())
        }
    }

    fn bind(&mut self, local: LocalId, index: bool) -> IdentityResult<()> {
        if self.locals.len() >= MAX_IDENTITY_LOCALS {
            return Err("executable model identity local budget exhausted".into());
        }
        if !matches!(local, LocalId::Generated(_)) || self.locals.iter().any(|(id, _)| *id == local)
        {
            return Err("duplicate or invalid executable model local binder".into());
        }
        self.locals.push((local, index));
        Ok(())
    }
}

impl IdentityEncoder<'_> {
    fn raw(&mut self, bytes: &[u8]) -> IdentityResult<()> {
        if bytes.len() > MAX_IDENTITY_BYTES - self.bytes.len() {
            return Err("executable model identity byte budget exhausted".into());
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    fn tag(&mut self, tag: u8) -> IdentityResult<()> {
        self.raw(&[tag])
    }

    fn number(&mut self, value: usize) -> IdentityResult<()> {
        self.raw(&(value as u64).to_le_bytes())
    }

    fn count(&mut self, count: usize) -> IdentityResult<()> {
        self.remaining = self
            .remaining
            .checked_sub(count)
            .ok_or("executable model identity node budget exhausted")?;
        self.number(count)
    }

    fn node(&mut self, depth: usize) -> IdentityResult<()> {
        if depth >= MAX_IDENTITY_DEPTH {
            return Err("executable model identity depth exceeded".into());
        }
        self.remaining = self
            .remaining
            .checked_sub(1)
            .ok_or("executable model identity node budget exhausted")?;
        Ok(())
    }

    fn string(&mut self, value: &str) -> IdentityResult<()> {
        self.number(value.len())?;
        self.raw(value.as_bytes())
    }

    fn optional_string(&mut self, value: Option<&str>) -> IdentityResult<()> {
        self.tag(u8::from(value.is_some()))?;
        if let Some(value) = value {
            self.string(value)?;
        }
        Ok(())
    }

    fn nominal_kind(&mut self, kind: NominalKind) -> IdentityResult<()> {
        self.tag(match kind {
            NominalKind::Struct => 0,
            NominalKind::Sum => 1,
        })
    }

    fn parameter_kind(&mut self, kind: ParameterKind) -> IdentityResult<()> {
        self.tag(match kind {
            ParameterKind::Type => 0,
            ParameterKind::Nat => 1,
        })
    }

    fn family_ref(&mut self, head: &TyCon) -> IdentityResult<&FamilyDefinition> {
        let &(id, family) = self
            .families
            .get(head.name.as_str())
            .ok_or("unresolved executable model family")?;
        if id >= self.available_families
            || family.origin.as_deref() != head.indexed_origin.as_deref().map(String::as_str)
        {
            return Err("invalid executable model family reference".into());
        }
        self.number(id)?;
        Ok(family)
    }

    fn constructor(&mut self, constructor: &ConstructorRef) -> IdentityResult<()> {
        let family = self.family_ref(&constructor.family)?;
        if constructor.ordinal >= family.constructors.len() {
            return Err("invalid executable model constructor ordinal".into());
        }
        self.number(constructor.ordinal)
    }

    fn local(&mut self, local: LocalId, index: bool, scope: &IdentityScope) -> IdentityResult<()> {
        match local {
            LocalId::Parameter(position) if !index && position < scope.parameters => {
                self.tag(0)?;
                self.number(position)
            }
            LocalId::Generated(_) => {
                let position = scope
                    .locals
                    .iter()
                    .rev()
                    .position(|entry| *entry == (local, index))
                    .ok_or("unbound executable model local")?;
                self.tag(1)?;
                self.number(position)
            }
            _ => Err("invalid executable model local reference".into()),
        }
    }

    fn index(&mut self, index: ModelIndex, scope: &IdentityScope) -> IdentityResult<()> {
        match index {
            ModelIndex::Ground(value) => {
                self.tag(0)?;
                self.raw(&value.to_le_bytes())
            }
            ModelIndex::Bound { binder, successors } => {
                self.tag(1)?;
                match binder {
                    IndexBinder::Parameter(position) => {
                        scope.kind(position, ParameterKind::Nat)?;
                        self.tag(0)?;
                        self.number(position)?;
                    }
                    IndexBinder::Arm(local) => {
                        self.tag(1)?;
                        self.local(local, true, scope)?;
                    }
                }
                self.raw(&successors.to_le_bytes())
            }
        }
    }

    fn ty(&mut self, ty: &ModelType, scope: &IdentityScope, depth: usize) -> IdentityResult<()> {
        self.node(depth)?;
        match ty {
            ModelType::Bool => self.tag(0),
            ModelType::Int => self.tag(1),
            ModelType::Unit => self.tag(2),
            ModelType::Parameter { index, .. } => {
                scope.kind(*index, ParameterKind::Type)?;
                self.tag(3)?;
                self.number(*index)
            }
            ModelType::List(element) => {
                self.tag(4)?;
                self.ty(element, scope, depth + 1)
            }
            ModelType::Tuple(fields) => {
                self.tag(5)?;
                self.count(fields.len())?;
                for field in fields {
                    self.ty(field, scope, depth + 1)?;
                }
                Ok(())
            }
            ModelType::Nominal(nominal) => {
                self.tag(6)?;
                let family = self.family_ref(&nominal.head)?;
                let types = family.parameters.len() - family.index_positions.len();
                if nominal.kind != family.kind
                    || nominal.model_arguments.len() != family.parameters.len()
                    || !nominal
                        .model_arguments
                        .iter()
                        .enumerate()
                        .all(|(i, arg)| matches!(arg, ModelArgument::Type(_)) == (i < types))
                {
                    return Err("invalid executable model nominal arguments".into());
                }
                self.count(nominal.model_arguments.len())?;
                for argument in &nominal.model_arguments {
                    match argument {
                        ModelArgument::Type(ty) => {
                            self.tag(0)?;
                            self.ty(ty, scope, depth + 1)?;
                        }
                        ModelArgument::Index(index) => {
                            self.tag(1)?;
                            self.index(*index, scope)?;
                        }
                    }
                }
                Ok(())
            }
        }
    }

    fn family(&mut self, family: &FamilyDefinition) -> IdentityResult<()> {
        self.string(&family.name)?;
        self.optional_string(family.origin.as_deref())?;
        self.nominal_kind(family.kind)?;
        self.count(family.parameters.len())?;
        self.count(family.index_positions.len())?;
        let mut prior = None;
        for &position in &family.index_positions {
            if position >= family.parameters.len() || prior.is_some_and(|p| p >= position) {
                return Err("invalid executable model family index positions".into());
            }
            self.number(position)?;
            prior = Some(position);
        }
        self.count(family.constructors.len())?;
        for ctor in &family.constructors {
            self.string(&ctor.name)?;
            self.count(ctor.index_parameters.len())?;
            let scope = IdentityScope {
                type_parameters: family.parameters.len() - family.index_positions.len(),
                index_parameters: ctor.index_parameters.len(),
                ..Default::default()
            };
            self.count(ctor.fields.len())?;
            for (name, ty) in &ctor.fields {
                self.optional_string(name.as_deref())?;
                self.ty(ty, &scope, 0)?;
            }
            self.tag(u8::from(ctor.indexed_result.is_some()))?;
            if let Some(result) = &ctor.indexed_result {
                self.ty(result, &scope, 0)?;
            }
        }
        Ok(())
    }

    fn checked_signature(
        &mut self,
        ty: &Ty,
        rigid_names: &[String],
        scope: &IdentityScope,
        depth: usize,
    ) -> IdentityResult<()> {
        self.node(depth)?;
        match ty {
            Ty::Con(head) => {
                if head.indexed_origin.is_none() {
                    if let Some(position) = rigid_names.iter().position(|name| name == &head.name) {
                        scope.kind(position, ParameterKind::Type)?;
                        self.tag(0)?;
                        return self.number(position);
                    }
                    if head.name.starts_with('\0') {
                        return Err("unbound executable model checked signature parameter".into());
                    }
                }
                self.tag(1)?;
                self.string(&head.name)?;
                self.optional_string(head.indexed_origin.as_deref().map(String::as_str))
            }
            Ty::Nat(index) => {
                self.tag(2)?;
                let index = match IndexForm::read(index)? {
                    IndexForm::Ground(value) => ModelIndex::Ground(value),
                    IndexForm::Rigid(name, successors) => {
                        let position = rigid_names
                            .iter()
                            .position(|param| param == name)
                            .ok_or("unbound executable model checked signature index")?;
                        ModelIndex::Bound {
                            binder: IndexBinder::Parameter(position),
                            successors,
                        }
                    }
                };
                self.index(index, scope)
            }
            Ty::Fun(params, result) => {
                self.tag(3)?;
                self.count(params.len())?;
                for param in params {
                    self.checked_signature(param, rigid_names, scope, depth + 1)?;
                }
                self.checked_signature(result, rigid_names, scope, depth + 1)
            }
            Ty::App(head, args) => {
                self.tag(4)?;
                self.checked_signature(head, rigid_names, scope, depth + 1)?;
                self.count(args.len())?;
                for arg in args {
                    self.checked_signature(arg, rigid_names, scope, depth + 1)?;
                }
                Ok(())
            }
            Ty::Tuple(fields) => {
                self.tag(5)?;
                self.count(fields.len())?;
                for field in fields {
                    self.checked_signature(field, rigid_names, scope, depth + 1)?;
                }
                Ok(())
            }
            Ty::Var(_) | Ty::Never => Err("unsupported executable model checked signature".into()),
        }
    }

    fn definition(&mut self, id: usize, definition: &Definition) -> IdentityResult<()> {
        self.tag(match definition.scope {
            DefinitionScope::Project => 0,
            DefinitionScope::StandaloneLaw => 1,
            DefinitionScope::Parametric => 2,
        })?;
        // Native linker symbol is the checked extraction binding, NOT a Lean
        // display name. Synthetic standalone laws are identified by their role.
        if definition.scope != DefinitionScope::StandaloneLaw {
            self.string(&definition.native_symbol)?;
            self.optional_string(
                definition
                    .checked_source
                    .as_ref()
                    .map(|source| source.name.as_str()),
            )?;
        }
        if definition.rigid_parameters.len() != definition.rigid_kinds.len()
            || definition.rigid_parameters.len() > MAX_IDENTITY_LOCALS
        {
            return Err("invalid executable model rigid parameter telescope".into());
        }
        self.count(definition.rigid_kinds.len())?;
        for &kind in &definition.rigid_kinds {
            self.parameter_kind(kind)?;
        }
        self.count(definition.recursive_aliases.len())?;
        let mut prior = None;
        for alias in &definition.recursive_aliases {
            if prior.is_some_and(|p: &str| p >= alias.as_str()) {
                return Err("noncanonical executable model recursive aliases".into());
            }
            self.string(alias)?;
            prior = Some(alias.as_str());
        }
        if definition
            .decreasing_parameter
            .is_some_and(|i| i >= definition.params.len())
        {
            return Err("invalid executable model decreasing parameter".into());
        }
        self.tag(u8::from(definition.decreasing_parameter.is_some()))?;
        if let Some(position) = definition.decreasing_parameter {
            self.number(position)?;
        }
        let mut scope = IdentityScope {
            rigid_kinds: Some(definition.rigid_kinds.clone()),
            definition: id,
            parameters: definition.params.len(),
            decreasing: definition.decreasing_parameter,
            ..Default::default()
        };
        self.checked_signature(
            &definition.signature,
            &definition.rigid_parameters,
            &scope,
            0,
        )?;
        self.count(definition.params.len())?;
        for ty in &definition.params {
            self.ty(ty, &scope, 0)?;
        }
        self.ty(&definition.result, &scope, 0)?;
        self.term(&definition.body, &mut scope, 0)
    }

    fn pattern(
        &mut self,
        pattern: &Pattern,
        scope: &mut IdentityScope,
        depth: usize,
    ) -> IdentityResult<()> {
        self.node(depth)?;
        self.ty(&pattern.ty, scope, depth + 1)?;
        use PatternKind::*;
        match &pattern.kind {
            Wildcard => self.tag(0)?,
            Bind(local) => {
                self.tag(1)?;
                scope.bind(*local, false)?;
            }
            Bool(value) => {
                self.tag(2)?;
                self.tag(u8::from(*value))?;
            }
            Int(value) => {
                self.tag(3)?;
                self.raw(&value.to_le_bytes())?;
            }
            Unit => self.tag(4)?,
            Nil => self.tag(5)?,
            Cons(head, tail) => {
                self.tag(6)?;
                self.pattern(head, scope, depth + 1)?;
                self.pattern(tail, scope, depth + 1)?;
            }
            Tuple(fields) | Constructor(_, fields) => {
                if let Constructor(constructor, _) = &pattern.kind {
                    self.tag(8)?;
                    self.constructor(constructor)?;
                } else {
                    self.tag(7)?;
                }
                self.count(fields.len())?;
                for field in fields {
                    self.pattern(field, scope, depth + 1)?;
                }
            }
            Alias(local, pattern) => {
                self.tag(9)?;
                scope.bind(*local, false)?;
                self.pattern(pattern, scope, depth + 1)?;
            }
        }
        Ok(())
    }

    fn term(&mut self, term: &Term, scope: &mut IdentityScope, depth: usize) -> IdentityResult<()> {
        // A debug build can reserve tens of KiB per term frame, so even the
        // structural depth limit is too high for recursive term encoding.
        // Borrowed continuations preserve the original preorder and lexical
        // scope changes without keeping a Rust stack frame per term. Sequence
        // tails are visited one at a time, keeping pending work O(depth).
        enum Work<'a> {
            Term(&'a Term, usize),
            Terms(&'a [Term], usize),
            Sequence(&'a [Term], usize),
            Bindings(&'a [(LocalId, Term)], usize),
            Branches(&'a [(Pattern, Term)], usize),
            DependentBranches(&'a [(IndexPattern, Pattern, Term)], usize),
            Bind(LocalId),
            Restore(usize),
            Number(usize),
            Count(usize),
            Index(ModelIndex),
            Field(&'a ConstructorRef, usize, usize),
            #[cfg(test)]
            Flow(&'a ProbeFlow, usize),
            #[cfg(test)]
            FlowSequence(&'a [ProbeFlow], usize),
        }
        let mut pending = vec![Work::Term(term, depth)];
        while let Some(work) = pending.pop() {
            let (term, depth) = match work {
                Work::Term(term, depth) => (term, depth),
                #[cfg(test)]
                Work::Flow(flow, depth) => {
                    self.node(depth)?;
                    let child = depth + 1;
                    match flow {
                        ProbeFlow::Value(value) => {
                            self.tag(0)?;
                            pending.push(Work::Term(value, child));
                        }
                        ProbeFlow::Unit => self.tag(1)?,
                        ProbeFlow::Return(value) => {
                            self.tag(2)?;
                            pending.push(Work::Term(value, child));
                        }
                        ProbeFlow::Select(cond, yes, no) => {
                            self.tag(3)?;
                            pending.push(Work::Flow(no, child));
                            pending.push(Work::Flow(yes, child));
                            pending.push(Work::Term(cond, child));
                        }
                        ProbeFlow::Let(local, value, body) => {
                            self.tag(4)?;
                            pending.push(Work::Restore(scope.locals.len()));
                            pending.push(Work::Flow(body, child));
                            pending.push(Work::Bind(*local));
                            pending.push(Work::Term(value, child));
                        }
                        ProbeFlow::Block(steps) => {
                            self.tag(5)?;
                            self.count(steps.len())?;
                            pending.push(Work::FlowSequence(steps, child));
                        }
                    }
                    continue;
                }
                #[cfg(test)]
                Work::FlowSequence(steps, depth) => {
                    if let Some((step, rest)) = steps.split_first() {
                        pending.push(Work::FlowSequence(rest, depth));
                        pending.push(Work::Flow(step, depth));
                    }
                    continue;
                }
                Work::Terms(terms, depth) => {
                    self.count(terms.len())?;
                    pending.push(Work::Sequence(terms, depth));
                    continue;
                }
                Work::Sequence(terms, depth) => {
                    if let Some((term, rest)) = terms.split_first() {
                        pending.push(Work::Sequence(rest, depth));
                        pending.push(Work::Term(term, depth));
                    }
                    continue;
                }
                Work::Bindings(bindings, depth) => {
                    if let Some(((local, value), rest)) = bindings.split_first() {
                        pending.push(Work::Bindings(rest, depth));
                        pending.push(Work::Bind(*local));
                        pending.push(Work::Term(value, depth));
                    }
                    continue;
                }
                Work::Branches(branches, depth) => {
                    if let Some(((pattern, body), rest)) = branches.split_first() {
                        let start = scope.locals.len();
                        self.pattern(pattern, scope, depth)?;
                        pending.push(Work::Branches(rest, depth));
                        pending.push(Work::Restore(start));
                        pending.push(Work::Term(body, depth));
                    }
                    continue;
                }
                Work::DependentBranches(branches, depth) => {
                    if let Some(((index, pattern, body), rest)) = branches.split_first() {
                        let start = scope.locals.len();
                        match index {
                            IndexPattern::Ground(value) => {
                                self.tag(0)?;
                                self.raw(&value.to_le_bytes())?;
                            }
                            IndexPattern::Successors(local, successors) => {
                                self.tag(1)?;
                                self.raw(&successors.to_le_bytes())?;
                                scope.bind(*local, true)?;
                            }
                        }
                        self.pattern(pattern, scope, depth)?;
                        pending.push(Work::DependentBranches(rest, depth));
                        pending.push(Work::Restore(start));
                        pending.push(Work::Term(body, depth));
                    }
                    continue;
                }
                Work::Bind(local) => {
                    scope.bind(local, false)?;
                    continue;
                }
                Work::Restore(start) => {
                    scope.locals.truncate(start);
                    continue;
                }
                Work::Number(value) => {
                    self.number(value)?;
                    continue;
                }
                Work::Count(count) => {
                    self.count(count)?;
                    continue;
                }
                Work::Index(index) => {
                    self.index(index, scope)?;
                    continue;
                }
                Work::Field(constructor, field, arity) => {
                    self.constructor(constructor)?;
                    self.number(field)?;
                    self.number(arity)?;
                    continue;
                }
            };
            self.node(depth)?;
            let child = depth + 1;
            self.ty(&term.ty, scope, child)?;
            match term.origin {
                None => self.tag(0)?,
                Some(StructuralOrigin::Parameter(i)) => {
                    self.tag(1)?;
                    self.number(i)?;
                }
                Some(StructuralOrigin::Smaller(i)) => {
                    self.tag(2)?;
                    self.number(i)?;
                }
            }
            use TermKind::*;
            match &term.kind {
                #[cfg(test)]
                ProbeFunctionFlow(flow) => {
                    if !self.flow_probe || depth != 0 {
                        return Err(
                            "checked flow probe has no ordinary executable model identity".into(),
                        );
                    }
                    self.tag(21)?;
                    pending.push(Work::Flow(flow, child));
                }
                Bool(value) => {
                    self.tag(0)?;
                    self.tag(u8::from(*value))?;
                }
                Int(value) => {
                    self.tag(1)?;
                    self.raw(&value.to_le_bytes())?;
                }
                Unit => self.tag(2)?,
                Local(local) => {
                    self.tag(3)?;
                    self.local(*local, false, scope)?;
                }
                Unary(op, operand) => {
                    self.tag(4)?;
                    self.tag(match op {
                        UnaryOp::Neg => 0,
                        UnaryOp::Not => 1,
                    })?;
                    pending.push(Work::Term(operand, child));
                }
                Binary(op, left, right) => {
                    self.tag(5)?;
                    self.tag(match op {
                        BinaryOperator::Eq => 0,
                        BinaryOperator::NotEq => 1,
                        BinaryOperator::And => 2,
                        BinaryOperator::Or => 3,
                        BinaryOperator::Add => 4,
                        BinaryOperator::Sub => 5,
                        BinaryOperator::Mul => 6,
                        BinaryOperator::SignedLt => 7,
                        BinaryOperator::SignedGt => 8,
                        BinaryOperator::SignedLe => 9,
                        BinaryOperator::SignedGe => 10,
                        #[cfg(test)]
                        BinaryOperator::ProbeDiv if self.probe => 11,
                        #[cfg(test)]
                        BinaryOperator::ProbeRem if self.probe => 12,
                        #[cfg(test)]
                        BinaryOperator::ProbeDiv | BinaryOperator::ProbeRem => {
                            return Err(
                                "guarded contextual probe has no executable model identity".into(),
                            );
                        }
                    })?;
                    pending.push(Work::Term(right, child));
                    pending.push(Work::Term(left, child));
                }
                If(cond, yes, no) => {
                    self.tag(6)?;
                    pending.push(Work::Term(no, child));
                    pending.push(Work::Term(yes, child));
                    pending.push(Work::Term(cond, child));
                }
                Let(local, value, body) => {
                    self.tag(7)?;
                    pending.push(Work::Restore(scope.locals.len()));
                    pending.push(Work::Term(body, child));
                    pending.push(Work::Bind(*local));
                    pending.push(Work::Term(value, child));
                }
                Block(terms) => {
                    self.tag(8)?;
                    pending.push(Work::Terms(terms, child));
                }
                List(terms) => {
                    self.tag(9)?;
                    pending.push(Work::Terms(terms, child));
                }
                Concat(a, b) => {
                    self.tag(10)?;
                    pending.push(Work::Term(b, child));
                    pending.push(Work::Term(a, child));
                }
                Tuple(terms) => {
                    self.tag(11)?;
                    pending.push(Work::Terms(terms, child));
                }
                TupleSize(tuple, position) | TupleField(tuple, position) => {
                    self.tag(if matches!(&term.kind, TupleSize(..)) {
                        12
                    } else {
                        13
                    })?;
                    pending.push(Work::Number(*position));
                    pending.push(Work::Term(tuple, child));
                }
                Construct(constructor, fields) => {
                    self.tag(14)?;
                    self.constructor(constructor)?;
                    pending.push(Work::Terms(fields, child));
                }
                Struct {
                    constructor,
                    bindings,
                    fields,
                } => {
                    self.tag(15)?;
                    self.constructor(constructor)?;
                    self.count(bindings.len())?;
                    pending.push(Work::Restore(scope.locals.len()));
                    pending.push(Work::Terms(fields, child));
                    pending.push(Work::Bindings(bindings, child));
                }
                Field {
                    object,
                    constructor,
                    field,
                    arity,
                    ..
                } => {
                    self.tag(16)?;
                    pending.push(Work::Field(constructor, *field, *arity));
                    pending.push(Work::Term(object, child));
                }
                Match(subject, branches) => {
                    self.tag(17)?;
                    pending.push(Work::Branches(branches, child));
                    pending.push(Work::Count(branches.len()));
                    pending.push(Work::Term(subject, child));
                }
                DependentMatch {
                    subject,
                    index,
                    branches,
                    ..
                } => {
                    self.tag(18)?;
                    pending.push(Work::DependentBranches(branches, child));
                    pending.push(Work::Count(branches.len()));
                    pending.push(Work::Index(*index));
                    pending.push(Work::Term(subject, child));
                }
                Call {
                    definition,
                    arguments,
                    ..
                } => {
                    if definition.0 >= scope.definition {
                        return Err("unresolved or forward executable model call".into());
                    }
                    self.tag(19)?;
                    self.number(definition.0)?;
                    pending.push(Work::Terms(arguments, child));
                }
                Recur {
                    rigid_arguments,
                    arguments,
                    ..
                } => {
                    if scope.decreasing.is_none() {
                        return Err(
                            "executable model recursion without decreasing parameter".into()
                        );
                    }
                    let kinds = scope.rigid_kinds.as_ref().expect("definition scope");
                    if arguments.len() != scope.parameters
                        || rigid_arguments.len() != kinds.len()
                        || rigid_arguments
                            .iter()
                            .zip(kinds)
                            .any(|(arg, kind)| match arg {
                                RigidArgument::Parameter(_, argument_kind) => argument_kind != kind,
                                RigidArgument::Index(_) => *kind != ParameterKind::Nat,
                            })
                    {
                        return Err("invalid executable model recursive call arguments".into());
                    }
                    self.tag(20)?;
                    self.count(rigid_arguments.len())?;
                    for argument in rigid_arguments {
                        match argument {
                            RigidArgument::Parameter(position, kind) => {
                                scope.kind(*position, *kind)?;
                                self.tag(0)?;
                                self.parameter_kind(*kind)?;
                                self.number(*position)?;
                            }
                            RigidArgument::Index(index) => {
                                self.tag(1)?;
                                self.index(*index, scope)?;
                            }
                        }
                    }
                    pending.push(Work::Terms(arguments, child));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;

    fn int(value: i64) -> Term {
        Term::new(TermKind::Int(value), ModelType::Int)
    }

    fn definition(name: &str, body: Term) -> Definition {
        Definition {
            native_symbol: name.into(),
            signature: Ty::Fun(vec![], Box::new(Ty::Con(TyCon::new("Int")))),
            scope: DefinitionScope::Project,
            display_name: "display".into(),
            checked_source: Some(CheckedSource {
                name: name.into(),
                file: Some(MirSourceId(1)),
                start: 10,
                end: 20,
            }),
            rigid_parameters: vec![],
            recursive_aliases: vec![],
            rigid_kinds: vec![],
            params: vec![],
            result: ModelType::Int,
            body,
            decreasing_parameter: None,
        }
    }

    #[test]
    fn executable_identity_versioned_and_alpha_invariant() {
        let empty = canonical_model_digest(&[], &[], &[]).unwrap();
        assert_eq!(
            empty
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>(),
            "9d62c7b83559d9b70ebaba5f3d2ec1d3af1ed8c6b5dbf1ad9cee32c20e5f752d"
        );
        let local = |id| {
            Term::new(
                TermKind::Let(
                    LocalId::Generated(id),
                    Box::new(int(42)),
                    Box::new(Term::new(
                        TermKind::Local(LocalId::Generated(id)),
                        ModelType::Int,
                    )),
                ),
                ModelType::Int,
            )
        };
        let a = definition("value", local(0));
        let mut b = definition("value", local(777));
        b.display_name = "not Lean".into();
        let source = b.checked_source.as_mut().unwrap();
        source.file = Some(MirSourceId(99));
        source.start = 100;
        source.end = 200;
        let roots = &[DefinitionId(0)];
        let digest = canonical_model_digest(&[], &[a], roots).unwrap();
        assert_eq!(digest, canonical_model_digest(&[], &[b], roots).unwrap());
        assert_ne!(
            digest,
            canonical_model_digest(&[], &[definition("value", int(42))], roots).unwrap()
        );
        assert_ne!(
            digest,
            canonical_model_digest(&[], &[definition("other", local(0))], roots).unwrap()
        );
    }

    #[test]
    fn executable_identity_binds_ordered_definition_references() {
        let call = |id, display: &str| {
            Term::new(
                TermKind::Call {
                    definition: DefinitionId(id),
                    display: display.into(),
                    arguments: vec![],
                },
                ModelType::Int,
            )
        };
        let mut definitions = vec![
            definition("first", int(1)),
            definition("second", int(1)),
            definition("caller", call(0, "irrelevant")),
        ];
        let roots = [DefinitionId(2), DefinitionId(1)];
        let before = canonical_model_digest(&[], &definitions, &roots).unwrap();
        definitions[2].body = call(0, "changed display");
        assert_eq!(
            before,
            canonical_model_digest(&[], &definitions, &roots).unwrap()
        );
        definitions[2].body = call(1, "irrelevant");
        assert_ne!(
            before,
            canonical_model_digest(&[], &definitions, &roots).unwrap()
        );
        definitions[2].body = call(0, "irrelevant");
        assert_ne!(
            before,
            canonical_model_digest(&[], &definitions, &[roots[1], roots[0]]).unwrap()
        );
        definitions[0].body = int(2);
        assert_ne!(
            before,
            canonical_model_digest(&[], &definitions, &roots).unwrap()
        );
        definitions[2].body = call(2, "self");
        assert!(canonical_model_digest(&[], &definitions, &roots).is_err());
        assert!(canonical_model_digest(&[], &definitions[..2], &roots).is_err());
    }

    #[test]
    fn executable_identity_binds_family_constructor_and_exact_index() {
        let mut head = TyCon::new("Vec");
        head.indexed_origin = Some(std::sync::Arc::new("Module".into()));
        let indexed = |index| {
            ModelType::Nominal(NominalType {
                head: head.clone(),
                arguments: vec![],
                model_arguments: vec![
                    ModelArgument::Type(ModelType::Int),
                    ModelArgument::Index(index),
                ],
                abi_name: "irrelevant ABI".into(),
                kind: NominalKind::Sum,
                family: "irrelevant Lean".into(),
                key: "irrelevant cache".into(),
            })
        };
        let family = FamilyDefinition {
            name: head.name.clone(),
            origin: Some("Module".into()),
            kind: NominalKind::Sum,
            display_family: "display".into(),
            parameters: vec!["n".into(), "T".into()],
            index_positions: vec![0],
            constructors: ["Left", "Right"]
                .into_iter()
                .map(|name| FamilyConstructor {
                    name: name.into(),
                    index_parameters: vec![],
                    fields: vec![],
                    indexed_result: Some(indexed(ModelIndex::Ground(0))),
                })
                .collect(),
        };
        let construct = |ordinal, index| {
            Term::new(
                TermKind::Construct(
                    ConstructorRef {
                        family: head.clone(),
                        ordinal,
                        display_family: "display".into(),
                    },
                    vec![],
                ),
                indexed(ModelIndex::Ground(index)),
            )
        };
        let mut def = definition("target", construct(0, 0));
        def.result = indexed(ModelIndex::Ground(0));
        let mut families = vec![family];
        let root = [DefinitionId(0)];
        let mut definitions = vec![def];
        let before = canonical_model_digest(&families, &definitions, &root).unwrap();
        families[0].display_family = "changed".into();
        families[0].parameters = vec!["renamed_n".into(), "renamed_T".into()];
        if let TermKind::Construct(constructor, _) = &mut definitions[0].body.kind {
            constructor.display_family = "another display".into();
            constructor.family.display_prefix = Some("Alias".into());
        } else {
            panic!("expected constructor");
        }
        assert_eq!(
            before,
            canonical_model_digest(&families, &definitions, &root).unwrap()
        );
        definitions[0].body = construct(1, 0);
        assert_ne!(
            before,
            canonical_model_digest(&families, &definitions, &root).unwrap()
        );
        definitions[0].body = construct(0, 1);
        assert_ne!(
            before,
            canonical_model_digest(&families, &definitions, &root).unwrap()
        );
        definitions[0].body = construct(0, 0);
        families[0].constructors.swap(0, 1);
        assert_ne!(
            before,
            canonical_model_digest(&families, &definitions, &root).unwrap()
        );
        families[0].origin = Some("DifferentModule".into());
        assert!(canonical_model_digest(&families, &definitions, &root).is_err());
    }

    #[test]
    fn executable_identity_rejects_unbound_and_bounded_inputs() {
        let roots = [DefinitionId(0)];
        let unbound = Term::new(TermKind::Local(LocalId::Generated(1)), ModelType::Int);
        assert!(canonical_model_digest(&[], &[definition("target", unbound)], &roots).is_err());
        let mut oversized = definition("target", int(0));
        oversized.native_symbol = "x".repeat(MAX_IDENTITY_BYTES);
        let error = canonical_model_digest(&[], &[oversized], &roots).unwrap_err();
        assert!(error.reason.contains("byte budget"));
        let roots = vec![DefinitionId(0); MAX_IDENTITY_NODES + 1];
        let error =
            canonical_model_digest(&[], &[definition("target", int(0))], &roots).unwrap_err();
        assert!(error.reason.contains("node budget"));
    }

    #[test]
    fn executable_identity_term_depth_boundary() {
        let roots = [DefinitionId(0)];
        let mut deep = int(0);
        // The leaf's type uses one additional level.
        for _ in 0..MAX_IDENTITY_DEPTH - 2 {
            deep = Term::new(
                TermKind::Unary(UnaryOp::Neg, Box::new(deep)),
                ModelType::Int,
            );
        }
        let mut def = definition("target", deep);
        assert!(canonical_model_digest(&[], std::slice::from_ref(&def), &roots).is_ok());
        def.body = Term::new(
            TermKind::Unary(UnaryOp::Neg, Box::new(def.body)),
            ModelType::Int,
        );
        let error = canonical_model_digest(&[], std::slice::from_ref(&def), &roots).unwrap_err();
        assert!(error.reason.contains("depth"));

        // A borrowed identity walk must also reject much deeper malformed
        // terms. Dismantle this synthetic fixture iteratively: the ordinary
        // derived drop glue for the caller's owned tree is recursive.
        for _ in 0..4096 {
            def.body = Term::new(
                TermKind::Unary(UnaryOp::Neg, Box::new(def.body)),
                ModelType::Int,
            );
        }
        let result = canonical_model_digest(&[], std::slice::from_ref(&def), &roots);
        let mut term = def.body;
        while let TermKind::Unary(_, child) = term.kind {
            term = *child;
        }
        assert!(result.unwrap_err().reason.contains("depth"));
    }

    #[test]
    fn executable_identity_other_depth_boundaries() {
        let roots = [DefinitionId(0)];
        let mut def = definition("target", int(0));
        for _ in 0..MAX_IDENTITY_DEPTH - 1 {
            def.result = ModelType::List(Box::new(def.result));
        }
        assert!(canonical_model_digest(&[], std::slice::from_ref(&def), &roots).is_ok());
        def.result = ModelType::List(Box::new(def.result));
        assert!(
            canonical_model_digest(&[], std::slice::from_ref(&def), &roots)
                .unwrap_err()
                .reason
                .contains("depth")
        );
        def.result = ModelType::Int;
        for _ in 0..MAX_IDENTITY_DEPTH - 2 {
            def.signature = Ty::Tuple(vec![def.signature]);
        }
        assert!(canonical_model_digest(&[], std::slice::from_ref(&def), &roots).is_ok());
        def.signature = Ty::Tuple(vec![def.signature]);
        assert!(
            canonical_model_digest(&[], std::slice::from_ref(&def), &roots)
                .unwrap_err()
                .reason
                .contains("depth")
        );

        let mut def = definition("target", int(0));
        let mut pattern = Pattern {
            ty: ModelType::Int,
            kind: PatternKind::Wildcard,
        };
        for index in 0..MAX_IDENTITY_DEPTH - 3 {
            pattern = Pattern {
                ty: ModelType::Int,
                kind: PatternKind::Alias(LocalId::Generated(index), Box::new(pattern)),
            };
        }
        def.body = Term::new(
            TermKind::Match(Box::new(int(0)), vec![(pattern, int(1))]),
            ModelType::Int,
        );
        assert!(canonical_model_digest(&[], std::slice::from_ref(&def), &roots).is_ok());
        let TermKind::Match(_, branches) = &mut def.body.kind else {
            unreachable!()
        };
        let pattern = &mut branches[0].0;
        let inner = std::mem::replace(
            pattern,
            Pattern {
                ty: ModelType::Int,
                kind: PatternKind::Wildcard,
            },
        );
        pattern.kind = PatternKind::Alias(LocalId::Generated(MAX_IDENTITY_DEPTH), Box::new(inner));
        assert!(
            canonical_model_digest(&[], std::slice::from_ref(&def), &roots)
                .unwrap_err()
                .reason
                .contains("depth")
        );
    }
}
