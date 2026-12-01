//! Grammar-faithful syntax facts, independent of application semantics.
mod bounds;

pub use bounds::{Error, Limits, MAX_DEPTH, MAX_INPUT, MAX_NODES, MAX_OUTPUT, MAX_TIMEOUT_MS};

use bounds::{Deadline, Output};
use serde::Serialize;
use std::io::Write;
use std::ops::ControlFlow;
use tree_sitter::{Language as Grammar, Node, ParseOptions, ParseState, Parser, Point, Tree};

#[cfg(all(feature = "mesh-abi", not(test)))]
mod abi;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    JavaScript,
    Jsx,
    TypeScript,
    Tsx,
    Swift,
}

impl Language {
    pub fn from_code(code: i64) -> Result<Self, Error> {
        match code {
            0 => Ok(Self::JavaScript),
            1 => Ok(Self::Jsx),
            2 => Ok(Self::TypeScript),
            3 => Ok(Self::Tsx),
            4 => Ok(Self::Swift),
            _ => Err(Error::InvalidLanguage),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::JavaScript => "javascript",
            Self::Jsx => "jsx",
            Self::TypeScript => "typescript",
            Self::Tsx => "tsx",
            Self::Swift => "swift",
        }
    }

    fn grammar(self) -> Grammar {
        match self {
            Self::JavaScript | Self::Jsx => tree_sitter_javascript::LANGUAGE.into(),
            Self::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Self::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Self::Swift => tree_sitter_swift::LANGUAGE.into(),
        }
    }
}

/// A convenience vocabulary, not a semantic analysis. All original kinds
/// and field names are retained, including unclassified kinds.
fn role(kind: &str, named: bool) -> &'static str {
    if !named {
        return "token";
    }
    match kind {
        "ERROR" => "error",
        "comment" | "line_comment" | "multiline_comment" | "hash_bang_line" => "comment",
        "call_expression" | "new_expression" | "constructor_expression" => "call_like",
        "arguments" | "argument_list" | "value_arguments" | "value_argument" | "call_suffix" => {
            "arguments"
        }
        "member_expression" | "subscript_expression" | "navigation_expression" => "access",
        "import_statement" | "import_declaration" => "import",
        "export_statement" => "export",
        "function_declaration"
        | "function_expression"
        | "generator_function"
        | "generator_function_declaration"
        | "arrow_function"
        | "method_definition"
        | "lambda_literal"
        | "init_declaration"
        | "deinit_declaration" => "function",
        "lexical_declaration"
        | "variable_declaration"
        | "variable_declarator"
        | "property_declaration"
        | "class_declaration"
        | "protocol_declaration"
        | "interface_declaration"
        | "type_alias_declaration"
        | "typealias_declaration"
        | "enum_declaration"
        | "struct_declaration" => "declaration",
        "identifier"
        | "property_identifier"
        | "private_property_identifier"
        | "shorthand_property_identifier"
        | "simple_identifier"
        | "type_identifier" => "identifier",
        "string"
        | "template_string"
        | "line_string_literal"
        | "multi_line_string_literal"
        | "raw_string_literal"
        | "number"
        | "integer_literal"
        | "real_literal"
        | "true"
        | "false"
        | "boolean_literal"
        | "null"
        | "nil" => "literal",
        "template_substitution" | "interpolated_expression" | "raw_str_interpolation" => {
            "interpolation"
        }
        "jsx_element" | "jsx_self_closing_element" | "jsx_fragment" => "jsx",
        _ => "syntax",
    }
}

#[derive(Serialize)]
struct Header {
    schema: u8,
    language: &'static str,
    source_bytes: usize,
    has_error: bool,
}

#[derive(Serialize)]
struct Fact<'a> {
    // Row index in the flat nodes array is the node's implicit ID.
    parent: Option<usize>,
    field: Option<&'a str>,
    kind: &'a str,
    role: &'static str,
    start_byte: usize,
    end_byte: usize,
    named: bool,
    extra: bool,
    missing: bool,
    error: bool,
}

impl<'a> Fact<'a> {
    fn of(node: Node<'a>, parent: Option<usize>, field: Option<&'a str>) -> Self {
        let kind = node.kind();
        let named = node.is_named();
        Self {
            parent,
            field,
            kind,
            role: role(kind, named),
            start_byte: node.start_byte(),
            end_byte: node.end_byte(),
            named,
            extra: node.is_extra(),
            missing: node.is_missing(),
            error: node.is_error(),
        }
    }
}

fn encode_error(e: serde_json::Error) -> Error {
    if e.is_io() {
        Error::OutputLimit
    } else {
        Error::NativeFailure
    }
}

/// The same cancellation hook is exercised by the focused grammar test.
fn parse_tree(
    parser: &mut Parser,
    source: &[u8],
    mut expired: impl FnMut() -> bool,
) -> Option<Tree> {
    let mut progress = |_: &ParseState| {
        if expired() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    };
    let mut input = |offset: usize, _: Point| source.get(offset..).unwrap_or_default();
    parser.parse_with_options(
        &mut input,
        None,
        Some(ParseOptions::new().progress_callback(&mut progress)),
    )
}

/// Parse a single UTF-8 source file. Syntax errors produce a complete recovery
/// tree, but exceeding any limit returns no tree. Neither text nor paths are
/// copied into the facts. Retain source independently to interpret spans.
pub fn parse(source: &[u8], language: Language, limits: Limits) -> Result<Vec<u8>, Error> {
    let deadline = Deadline::new(limits.timeout);
    limits.check_input(source.len())?;
    std::str::from_utf8(source).map_err(|_| Error::InvalidUtf8)?;
    deadline.check()?;

    let mut parser = Parser::new();
    parser
        .set_language(&language.grammar())
        .map_err(|_| Error::Grammar)?;
    let tree = parse_tree(&mut parser, source, || deadline.expired());
    deadline.check()?;
    let tree = tree.ok_or(Error::NativeFailure)?;
    let root = tree.root_node();

    // Serialize the fixed header and the facts into the same capped writer;
    // there is no per-file intermediate array or nested JSON recursion.
    let mut output = Output::new(limits.output);
    serde_json::to_writer(
        &mut output,
        &Header {
            schema: 1,
            language: language.name(),
            source_bytes: source.len(),
            has_error: root.has_error(),
        },
    )
    .map_err(encode_error)?;
    // The serialized header is a JSON object. Add one field before its closing
    // brace, without dropping any data from a failed write.
    output.open_nodes()?;

    let mut cursor = root.walk();
    let mut parents: Vec<usize> = Vec::new();
    let mut index = 0;
    loop {
        deadline.check()?;
        limits.check_node(parents.len() + 1, index)?;
        let node = cursor.node();
        let fact = Fact::of(node, parents.last().copied(), cursor.field_name());
        if fact.start_byte > fact.end_byte || fact.end_byte > source.len() {
            return Err(Error::NativeFailure);
        }
        if index != 0 {
            output.write_all(b",").map_err(|_| Error::OutputLimit)?;
        }
        serde_json::to_writer(&mut output, &fact).map_err(encode_error)?;
        index += 1;

        if cursor.goto_first_child() {
            // Refuse before growing the explicit stack beyond the depth limit.
            limits.check_node(parents.len() + 2, index)?;
            parents.push(index - 1);
            continue;
        }
        // Move to the next sibling, or ascend until one is available. Never
        // use indexed child lookup or recurse on a source-controlled depth.
        loop {
            deadline.check()?;
            if parents.is_empty() {
                output.write_all(b"]}").map_err(|_| Error::OutputLimit)?;
                deadline.check()?;
                return Ok(output.finish());
            }
            if cursor.goto_next_sibling() {
                break;
            }
            if !cursor.goto_parent() {
                return Err(Error::NativeFailure);
            }
            parents.pop();
        }
    }
}

#[cfg(test)]
mod tests;
