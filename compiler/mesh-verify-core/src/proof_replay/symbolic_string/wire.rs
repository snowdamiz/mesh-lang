//! Private Serde adapters for this wire domain only. The remote derives
//! describe the existing AST directly; they construct its nodes, not another
//! term language, and the compiler checks their fields against the AST.
//! Generic Serde on the core types still rejects symbolic String syntax.

use crate::{
    ground_literal::{GroundStringEquality, StringLiteral, StringValue},
    proof::{Declaration, DeclarationId, Evidence, Proposition, Sort, Term},
    scalar::{BinaryOp, UnaryOp},
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::super::SemanticDeclaration;

#[derive(Serialize, Deserialize)]
#[serde(remote = "Sort", deny_unknown_fields)]
enum SortDef {
    Bool,
    Int,
    Nat,
    String,
}

mod literal {
    use super::*;
    use serde::de::{Error, Visitor};
    use std::fmt;

    pub(super) fn serialize<S: Serializer>(
        value: &StringLiteral,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let value = StringValue::from_utf8(value.bytes()).map_err(serde::ser::Error::custom)?;
        serializer.serialize_str(value.as_str())
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<StringLiteral, D::Error> {
        struct Literal;
        impl<'de> Visitor<'de> for Literal {
            type Value = StringLiteral;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a bounded UTF-8 String literal")
            }

            fn visit_str<E: Error>(self, value: &str) -> Result<Self::Value, E> {
                // Serde JSON checks Unicode validity; the literal constructor
                // checks the byte limit before allocating its owned storage.
                StringLiteral::from_bytes(value.as_bytes())
                    .map_err(|_| E::custom("String literal byte limit exceeded"))
            }
        }
        deserializer.deserialize_str(Literal)
    }
}

// Box adapters recurse through the remote derive, not the legacy derive.
macro_rules! boxed {
    ($module:ident, $ast:ident, $wire:ident) => {
        mod $module {
            use super::*;

            pub(super) fn serialize<S: Serializer>(
                value: &$ast,
                serializer: S,
            ) -> Result<S::Ok, S::Error> {
                $wire::serialize(value, serializer)
            }

            pub(super) fn deserialize<'de, D: Deserializer<'de>>(
                deserializer: D,
            ) -> Result<Box<$ast>, D::Error> {
                $wire::deserialize(deserializer).map(Box::new)
            }
        }
    };
}
boxed!(term_box, Term, TermDef);
boxed!(proposition_box, Proposition, PropositionDef);
boxed!(evidence_box, Evidence, EvidenceDef);

#[derive(Serialize, Deserialize)]
#[serde(remote = "Term", deny_unknown_fields)]
enum TermDef {
    Bool(bool),
    Int(i64),
    Nat(u64),
    Var(u32),
    Definition(DeclarationId),
    If(
        #[serde(with = "term_box")] Box<Term>,
        #[serde(with = "term_box")] Box<Term>,
        #[serde(with = "term_box")] Box<Term>,
    ),
    Unary(UnaryOp, #[serde(with = "term_box")] Box<Term>),
    Binary(
        BinaryOp,
        #[serde(with = "term_box")] Box<Term>,
        #[serde(with = "term_box")] Box<Term>,
    ),
    StringLiteral(#[serde(with = "literal")] StringLiteral),
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Proposition", deny_unknown_fields)]
enum PropositionDef {
    True,
    False,
    Equal(
        #[serde(with = "TermDef")] Term,
        #[serde(with = "TermDef")] Term,
    ),
    Forall(
        #[serde(with = "SortDef")] Sort,
        #[serde(with = "proposition_box")] Box<Proposition>,
    ),
    Exists(
        #[serde(with = "SortDef")] Sort,
        #[serde(with = "proposition_box")] Box<Proposition>,
    ),
    Implies(
        #[serde(with = "proposition_box")] Box<Proposition>,
        #[serde(with = "proposition_box")] Box<Proposition>,
    ),
    And(
        #[serde(with = "proposition_box")] Box<Proposition>,
        #[serde(with = "proposition_box")] Box<Proposition>,
    ),
    Or(
        #[serde(with = "proposition_box")] Box<Proposition>,
        #[serde(with = "proposition_box")] Box<Proposition>,
    ),
    #[serde(skip)]
    GroundStringEqual(GroundStringEquality),
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Evidence", deny_unknown_fields)]
enum EvidenceDef {
    Truth,
    Refl,
    Assumption(u32),
    Theorem(DeclarationId),
    ForallIntro(#[serde(with = "evidence_box")] Box<Evidence>),
    ImpliesIntro(#[serde(with = "evidence_box")] Box<Evidence>),
    AndIntro(
        #[serde(with = "evidence_box")] Box<Evidence>,
        #[serde(with = "evidence_box")] Box<Evidence>,
    ),
    OrLeft(#[serde(with = "evidence_box")] Box<Evidence>),
    OrRight(#[serde(with = "evidence_box")] Box<Evidence>),
    ExistsIntro {
        #[serde(with = "TermDef")]
        witness: Term,
        #[serde(with = "evidence_box")]
        evidence: Box<Evidence>,
    },
    Apply {
        #[serde(with = "PropositionDef")]
        premise: Proposition,
        #[serde(with = "evidence_box")]
        implication: Box<Evidence>,
        #[serde(with = "evidence_box")]
        argument: Box<Evidence>,
    },
    Instantiate {
        #[serde(with = "SortDef")]
        sort: Sort,
        #[serde(with = "PropositionDef")]
        body: Proposition,
        #[serde(with = "evidence_box")]
        universal: Box<Evidence>,
        #[serde(with = "TermDef")]
        witness: Term,
    },
    AndLeft {
        #[serde(with = "PropositionDef")]
        right: Proposition,
        #[serde(with = "evidence_box")]
        conjunction: Box<Evidence>,
    },
    AndRight {
        #[serde(with = "PropositionDef")]
        left: Proposition,
        #[serde(with = "evidence_box")]
        conjunction: Box<Evidence>,
    },
    OrElim {
        #[serde(with = "PropositionDef")]
        left: Proposition,
        #[serde(with = "PropositionDef")]
        right: Proposition,
        #[serde(with = "evidence_box")]
        disjunction: Box<Evidence>,
        #[serde(with = "evidence_box")]
        left_case: Box<Evidence>,
        #[serde(with = "evidence_box")]
        right_case: Box<Evidence>,
    },
    FalseElim(#[serde(with = "evidence_box")] Box<Evidence>),
    Transport {
        #[serde(with = "SortDef")]
        sort: Sort,
        #[serde(with = "TermDef")]
        from: Term,
        #[serde(with = "TermDef")]
        to: Term,
        #[serde(with = "PropositionDef")]
        predicate: Proposition,
        #[serde(with = "evidence_box")]
        equality: Box<Evidence>,
        #[serde(with = "evidence_box")]
        evidence: Box<Evidence>,
    },
    BoolCases {
        variable: u32,
        #[serde(with = "evidence_box")]
        on_false: Box<Evidence>,
        #[serde(with = "evidence_box")]
        on_true: Box<Evidence>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Declaration", deny_unknown_fields)]
enum DeclarationDef {
    Definition {
        id: DeclarationId,
        #[serde(with = "SortDef")]
        sort: Sort,
        #[serde(with = "TermDef")]
        body: Term,
    },
    Theorem {
        id: DeclarationId,
        #[serde(with = "PropositionDef")]
        proposition: Proposition,
        #[serde(with = "EvidenceDef")]
        evidence: Evidence,
    },
}

pub(super) mod declarations {
    use super::*;

    #[derive(Serialize)]
    #[serde(transparent)]
    struct Borrowed<'a>(#[serde(with = "DeclarationDef")] &'a Declaration);

    #[derive(Deserialize)]
    #[serde(transparent)]
    struct Owned(#[serde(with = "DeclarationDef")] Declaration);

    pub(in super::super) fn serialize<S: Serializer>(
        values: &[Declaration],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(values.iter().map(Borrowed))
    }

    pub(in super::super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Declaration>, D::Error> {
        Vec::<Owned>::deserialize(deserializer)
            .map(|values| values.into_iter().map(|value| value.0).collect())
    }
}

// Use the same semantic projection as legacy replay. Only its encoding is
// domain-specific; no proof annotation can become part of the model identity.
#[derive(Serialize)]
#[serde(remote = "SemanticDeclaration")]
enum SemanticDef<'a> {
    Definition {
        id: DeclarationId,
        #[serde(with = "SortDef")]
        sort: Sort,
        #[serde(serialize_with = "TermDef::serialize")]
        body: &'a Term,
    },
    Theorem {
        id: DeclarationId,
        #[serde(serialize_with = "PropositionDef::serialize")]
        proposition: &'a Proposition,
    },
}

#[derive(Serialize)]
#[serde(transparent)]
pub(super) struct Semantic<'a>(#[serde(with = "SemanticDef")] SemanticDeclaration<'a>);

impl<'a> From<&'a Declaration> for Semantic<'a> {
    fn from(declaration: &'a Declaration) -> Self {
        Self(SemanticDeclaration::from(declaration))
    }
}
