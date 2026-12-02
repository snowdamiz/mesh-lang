use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use mesh_diagnostics::Code;
use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::parse::discouraged::Speculative;
use syn::parse::{Parse, ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Meta, Token};

const LIBRARIES: &[&str] = &[
    "mesh-common",
    "mesh-lexer",
    "mesh-parser",
    "mesh-typeck",
    "mesh-codegen",
    "mesh-pkg",
    "mesh-lint",
    "mesh-fmt",
];

const UNWITNESSED: &[&str] = &[];

fn compiler() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// Each Rust file under `dir`, parsed, and whether only tests compile it:
/// the file of a module a `#[cfg(test)] mod name;` declares, or a module
/// under it.
fn rust_files(dir: &Path, visit: &mut impl FnMut(&Path, TokenStream, bool, &Constructs)) {
    let mut files = Vec::new();
    collect_rust_files(dir, &mut files);
    // A file's attribute contexts are independent of which pass is
    // inspecting it. Parse once for module discovery and the final walk.
    let files: Vec<_> = files
        .into_iter()
        .map(|(path, tokens)| {
            let constructs =
                Constructs::parse(&tokens).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            (path, tokens, constructs)
        })
        .collect();
    let mut test_modules = Vec::new();
    for (path, tokens, constructs) in &files {
        walk_tokens(
            tokens.clone(),
            false,
            constructs,
            &mut |tokens, test_only| {
                if test_only {
                    test_modules.extend(test_module_file(path, tokens));
                }
            },
        )
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    }
    for (path, tokens, constructs) in files {
        let test_only = test_modules
            .iter()
            .any(|module| path == module.with_extension("rs") || path.starts_with(module));
        visit(&path, tokens, test_only, &constructs);
    }
}

fn collect_rust_files(dir: &Path, files: &mut Vec<(PathBuf, TokenStream)>) {
    for entry in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let entry = entry.unwrap();
        let path = entry.path();
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            collect_rust_files(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let source = fs::read_to_string(&path).unwrap();
            let tokens = source
                .parse()
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            files.push((path, tokens));
        }
    }
}

/// The module `tokens` start declaring in `file`, without its extension:
/// `mod name;`, beside `lib.rs`, `main.rs` and `mod.rs` and in a directory
/// named for any other file, or a `#[path = "..."]` beside `file`.
fn test_module_file(file: &Path, tokens: &[TokenTree]) -> Option<PathBuf> {
    let dir = file.parent()?;
    match tokens {
        [TokenTree::Ident(keyword), TokenTree::Ident(name), semi, ..]
            if keyword == "mod" && is_punct(semi, ';') =>
        {
            let parent = match file.file_stem()?.to_str()? {
                "lib" | "main" | "mod" => dir.to_path_buf(),
                stem => dir.join(stem),
            };
            Some(parent.join(name.to_string()))
        }
        [hash, TokenTree::Group(attr), ..]
            if is_punct(hash, '#') && attr.delimiter() == Delimiter::Bracket =>
        {
            let Ok(Meta::NameValue(path)) = syn::parse2::<Meta>(attr.stream()) else {
                return None;
            };
            let syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(target),
                ..
            }) = path.value
            else {
                return None;
            };
            path.path
                .is_ident("path")
                .then(|| dir.join(target.value()).with_extension(""))
        }
        _ => None,
    }
}

fn is_punct(token: &TokenTree, ch: char) -> bool {
    matches!(token, TokenTree::Punct(punct) if punct.as_char() == ch)
}

fn is_cfg_test(token: &TokenTree) -> bool {
    let TokenTree::Group(attr) = token else {
        return false;
    };
    if attr.delimiter() != Delimiter::Bracket {
        return false;
    }
    matches!(syn::parse2::<Meta>(attr.stream()), Ok(Meta::List(cfg))
        if cfg.path.is_ident("cfg") && cfg.parse_args().is_ok_and(|meta| requires_test(&meta)))
}

fn requires_test(meta: &Meta) -> bool {
    match meta {
        Meta::Path(path) => path.is_ident("test"),
        Meta::List(list) => {
            let Ok(args) = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            else {
                return false;
            };
            (list.path.is_ident("all") && args.iter().any(requires_test))
                || (list.path.is_ident("any") && !args.is_empty() && args.iter().all(requires_test))
        }
        Meta::NameValue(_) => false,
    }
}

/// Consume exactly one attributed Rust construct on a successful fork.
/// List entries must end at a comma or the end of their enclosing group:
/// e.g. a variant parser accepting the name of a named field is not enough.
fn consume_prefix<T>(
    input: ParseStream<'_>,
    parse: fn(ParseStream<'_>) -> syn::Result<T>,
    list_entry: bool,
) -> bool {
    let fork = input.fork();
    if parse(&fork).is_err() || (list_entry && !fork.is_empty() && !fork.peek(Token![,])) {
        return false;
    }
    input.advance_to(&fork);
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Construct {
    Arm,
    Variant,
    NamedField,
    UnnamedField,
    FieldValue,
}

/// Attribute locations come from the enclosing parsed Rust syntax, not
/// from guessing whether the following tokens look like a type or an
/// expression. Preserve the token walk (including opaque macro tokens).
#[derive(Default)]
struct Constructs {
    by_attribute: HashMap<(usize, usize), Construct>,
    conflict: Option<syn::Error>,
}

fn span_key(span: Span) -> (usize, usize) {
    let start = span.start();
    (start.line, start.column)
}

// Do not build an AST index when there is no outer test-only attribute
// that can require a construct split. The token walk still scans all files.
fn has_test_attribute(stream: TokenStream) -> bool {
    let mut tokens = stream.into_iter().peekable();
    while let Some(token) = tokens.next() {
        if is_punct(&token, '#') && tokens.peek().is_some_and(is_cfg_test) {
            return true;
        }
        if let TokenTree::Group(group) = token {
            if has_test_attribute(group.stream()) {
                return true;
            }
        }
    }
    false
}

impl Constructs {
    fn parse(stream: &TokenStream) -> syn::Result<Self> {
        let mut constructs = Self::default();
        if has_test_attribute(stream.clone()) {
            constructs.visit_file(&syn::parse2::<syn::File>(stream.clone())?);
            if let Some(error) = constructs.conflict.take() {
                return Err(error);
            }
        }
        Ok(constructs)
    }

    fn record(&mut self, attrs: &[syn::Attribute], construct: Construct) {
        for attr in attrs {
            let span = attr.pound_token.span;
            if self
                .by_attribute
                .insert(span_key(span), construct)
                .is_some_and(|previous| previous != construct)
            {
                self.conflict = Some(syn::Error::new(span, "ambiguous attributed construct"));
            }
        }
    }
}

impl<'ast> Visit<'ast> for Constructs {
    fn visit_arm(&mut self, node: &'ast syn::Arm) {
        self.record(&node.attrs, Construct::Arm);
        visit::visit_arm(self, node);
    }

    fn visit_variant(&mut self, node: &'ast syn::Variant) {
        self.record(&node.attrs, Construct::Variant);
        visit::visit_variant(self, node);
    }

    fn visit_field(&mut self, node: &'ast syn::Field) {
        let construct = if node.ident.is_some() {
            Construct::NamedField
        } else {
            Construct::UnnamedField
        };
        self.record(&node.attrs, construct);
        visit::visit_field(self, node);
    }

    fn visit_field_value(&mut self, node: &'ast syn::FieldValue) {
        self.record(&node.attrs, Construct::FieldValue);
        visit::visit_field_value(self, node);
    }
}

fn split_test_construct(
    input: ParseStream<'_>,
    construct: Option<Construct>,
) -> syn::Result<TokenStream> {
    // A list entry's parser is chosen from its actual AST node. A comma
    // alone is not a sufficient boundary: it may be a generic type comma
    // where an expression parser accepts a shorter comparison.
    let parsed = match construct {
        Some(Construct::Arm) => consume_prefix(input, syn::Arm::parse, false),
        Some(Construct::Variant) => consume_prefix(input, syn::Variant::parse, true),
        Some(Construct::NamedField) => consume_prefix(input, syn::Field::parse_named, true),
        Some(Construct::UnnamedField) => consume_prefix(input, syn::Field::parse_unnamed, true),
        Some(Construct::FieldValue) => consume_prefix(input, syn::FieldValue::parse, true),
        // Ordinary items/statements and unambiguous fat-arrow arms inside
        // opaque macro groups retain their original prefix handling.
        // Never guess a field or variant grammar without enclosing context.
        None => {
            consume_prefix(input, syn::Arm::parse, false)
                || consume_prefix(input, syn::Item::parse, false)
                || consume_prefix(input, syn::Stmt::parse, false)
        }
    };
    if parsed {
        input.parse()
    } else {
        Err(input.error("expected cfg(test) construct in its Rust syntactic context"))
    }
}

fn walk(
    stream: TokenStream,
    test_only: bool,
    visit: &mut impl FnMut(&[TokenTree], bool),
) -> syn::Result<()> {
    let constructs = if test_only {
        Constructs::default()
    } else {
        Constructs::parse(&stream)?
    };
    walk_tokens(stream, test_only, &constructs, visit)
}

fn walk_tokens(
    stream: TokenStream,
    mut test_only: bool,
    constructs: &Constructs,
    visit: &mut impl FnMut(&[TokenTree], bool),
) -> syn::Result<()> {
    let mut tokens: Vec<_> = stream.into_iter().collect();
    let mut idx = 0;
    while let Some(token) = tokens.get(idx) {
        let tail = &tokens[idx..];
        if !test_only && is_punct(token, '#') {
            if tail.get(1).is_some_and(is_cfg_test) {
                let rest: TokenStream = tail[2..].iter().cloned().collect();
                let construct = constructs
                    .by_attribute
                    .get(&span_key(token.span()))
                    .copied();
                let rest: Vec<_> =
                    (|input: ParseStream<'_>| split_test_construct(input, construct))
                        .parse2(rest)?
                        .into_iter()
                        .collect();
                let end = tail.len() - rest.len();
                walk_tokens(
                    tail[2..end].iter().cloned().collect(),
                    true,
                    constructs,
                    visit,
                )?;
                tokens = rest;
                idx = 0;
                continue;
            }
            if tail.get(1).is_some_and(|t| is_punct(t, '!')) && tail.get(2).is_some_and(is_cfg_test)
            {
                test_only = true;
            }
        }
        visit(tail, test_only);
        if let TokenTree::Group(group) = token {
            walk_tokens(group.stream(), test_only, constructs, visit)?;
        }
        idx += 1;
    }
    Ok(())
}

fn diagnostic_crates() -> impl Iterator<Item = PathBuf> {
    fs::read_dir(compiler())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name != "mesh-diagnostics")
                && path.join("src").is_dir()
        })
}

fn code_variant(tokens: &[TokenTree]) -> Option<String> {
    match tokens {
        [TokenTree::Ident(ty), colon, colon2, TokenTree::Ident(variant), ..]
            if ty == "Code" && is_punct(colon, ':') && is_punct(colon2, ':') =>
        {
            Some(variant.to_string())
        }
        _ => None,
    }
}

/// A write to the process's own stdout or stderr that `tokens` start: a
/// print macro, a `write!`/`writeln!` to `stdout()` or `stderr()`, or a
/// call of either. Its name and line.
fn print_site(tokens: &[TokenTree]) -> Option<(String, usize)> {
    match tokens {
        [TokenTree::Ident(name), bang, ..]
            if ["println", "eprintln", "print", "eprint"]
                .iter()
                .any(|mac| name == mac)
                && is_punct(bang, '!') =>
        {
            Some((format!("{name}!"), name.span().start().line))
        }
        [TokenTree::Ident(name), TokenTree::Group(args), ..]
            if (name == "stdout" || name == "stderr")
                && args.delimiter() == Delimiter::Parenthesis
                && args.stream().is_empty() =>
        {
            Some((format!("{name}()"), name.span().start().line))
        }
        _ => None,
    }
}

#[test]
fn libraries_do_not_print() {
    let mut sites = Vec::new();
    for name in LIBRARIES {
        rust_files(
            &compiler().join(name).join("src"),
            &mut |path, tokens, test_file, constructs| {
                walk_tokens(tokens, test_file, constructs, &mut |tokens, test_only| {
                    if test_only {
                        return;
                    }
                    if let Some((name, line)) = print_site(tokens) {
                        sites.push(format!("{}:{line}: {name}", path.display()));
                    }
                })
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            },
        );
    }
    sites.sort();
    assert!(
        sites.is_empty(),
        "Library print macros:\n{}",
        sites.join("\n")
    );
}

#[test]
fn every_active_code_has_an_emitter() {
    let mut emitted = HashSet::new();
    for krate in diagnostic_crates() {
        rust_files(
            &krate.join("src"),
            &mut |path, tokens, test_file, constructs| {
                walk_tokens(tokens, test_file, constructs, &mut |tokens, test_only| {
                if test_only {
                    return;
                }
                if let Some(variant) = code_variant(tokens) {
                    emitted.insert(variant);
                }
                // This constructor reports I0001. Its definition lives in
                // mesh-diagnostics, so only its callers count as emitters.
                if matches!(tokens, [TokenTree::Ident(ty), colon, colon2, TokenTree::Ident(method), TokenTree::Group(args), ..]
                    if ty == "Diagnostic" && is_punct(colon, ':') && is_punct(colon2, ':')
                        && method == "internal" && args.delimiter() == Delimiter::Parenthesis)
                {
                    emitted.insert(format!("{:?}", Code::InternalCompilerError));
                }
            })
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            },
        );
    }
    let missing: Vec<_> = Code::all()
        .filter(|code| !emitted.contains(&format!("{code:?}")))
        .map(|code| format!("{} ({code:?})", code.id()))
        .collect();
    assert!(
        missing.is_empty(),
        "Codes without a production emitter: {missing:?}"
    );
}

#[test]
fn every_active_code_has_a_witness() {
    let active_ids: HashSet<_> = Code::all().map(Code::id).collect();
    let mut witnessed_ids = HashSet::new();
    let mut witnessed_variants = HashSet::new();
    for krate in diagnostic_crates() {
        for (dir, test_only) in [("src", false), ("tests", true)] {
            let dir = krate.join(dir);
            if !dir.is_dir() {
                continue;
            }
            rust_files(&dir, &mut |path, tokens, test_file, constructs| {
                walk_tokens(
                    tokens,
                    test_only || test_file,
                    constructs,
                    &mut |tokens, test_only| {
                        if !test_only {
                            return;
                        }
                        if let Some(variant) = code_variant(tokens) {
                            witnessed_variants.insert(variant);
                        }
                        if let TokenTree::Literal(literal) = &tokens[0] {
                            for word in literal
                                .to_string()
                                .split(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_')
                            {
                                if let Some(&id) = active_ids.get(word) {
                                    witnessed_ids.insert(id);
                                }
                            }
                        }
                    },
                )
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            });
        }
    }
    let missing: Vec<_> = Code::all()
        .filter(|code| {
            code.info().example.is_none()
                && !witnessed_ids.contains(code.id())
                && !witnessed_variants.contains(&format!("{code:?}"))
        })
        .map(Code::id)
        .collect();
    assert_eq!(
        missing, UNWITNESSED,
        "UNWITNESSED must match the active codes without examples or test references"
    );
}

/// A module only tests compile is test code wherever its file is: one a
/// `#[cfg(test)] mod name;` or a `#[cfg(test)] #[path = ".."]` declares,
/// and the modules under it.
#[test]
fn out_of_line_test_modules_are_test_code() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("emitters-test-modules");
    let _ = fs::remove_dir_all(&root);
    let files = [
        (
            "lib.rs",
            "#[cfg(test)]\nmod helpers;\n#[cfg(test)]\n#[path = \"store_tests.rs\"]\nmod store_tests;\nmod live;\n",
        ),
        ("helpers.rs", "mod nested;\n"),
        ("helpers/nested.rs", "fn f() { println!(\"t\"); }\n"),
        ("store_tests.rs", "fn f() { eprintln!(\"t\"); }\n"),
        ("live.rs", "fn f() { std::io::stderr(); }\n"),
    ];
    for (path, text) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    let mut seen = Vec::new();
    let mut sites = Vec::new();
    rust_files(&root, &mut |path, tokens, test_file, constructs| {
        let name = path.strip_prefix(&root).unwrap().display().to_string();
        seen.push((name.clone(), test_file));
        walk_tokens(tokens, test_file, constructs, &mut |tokens, test_only| {
            if let Some((site, _)) = print_site(tokens).filter(|_| !test_only) {
                sites.push(format!("{name}: {site}"));
            }
        })
        .unwrap();
    });
    fs::remove_dir_all(&root).unwrap();
    seen.sort();
    assert_eq!(
        seen,
        [
            ("helpers.rs".to_string(), true),
            ("helpers/nested.rs".to_string(), true),
            ("lib.rs".to_string(), false),
            ("live.rs".to_string(), false),
            ("store_tests.rs".to_string(), true),
        ]
    );
    assert_eq!(sites, ["live.rs: stderr()"]);
}

fn assert_cfg_scope(source: &str, production: &[&str], tests: &[&str]) {
    // These are Rust grammar controls, not arbitrary token sequences.
    syn::parse_file(source).expect("valid Rust fixture");
    let mut actual = [Vec::new(), Vec::new()];
    walk(source.parse().unwrap(), false, &mut |tokens, test_only| {
        if let Some(variant) = code_variant(tokens) {
            actual[usize::from(test_only)].push(variant);
        }
    })
    .unwrap();
    for (found, expected) in actual.iter_mut().zip([production, tests]) {
        found.sort();
        let mut expected = expected.to_vec();
        expected.sort();
        assert_eq!(*found, expected);
    }
}

#[test]
fn cfg_test_match_arms_stop_at_adjacent_production_arms() {
    assert_cfg_scope(
        r#"
        fn choose(x: i32) -> Code {
            match x {
                0 => Code::Before,
                #[cfg(test)]
                1 | 2 if x > 0 => { Code::TestBlock }
                #[cfg(not(test))]
                3 => Code::AfterBlock,
                #[cfg(all(test, feature = "extra"))]
                4 => Code::TestExpr,
                #[cfg(any(test, feature = "extra"))]
                5 => Code::Either,
                _ => Code::AfterExpr,
            }
        }
        "#,
        &["Before", "AfterBlock", "Either", "AfterExpr"],
        &["TestBlock", "TestExpr"],
    );
}

#[test]
fn cfg_test_enum_variants_stop_at_adjacent_production_variants() {
    assert_cfg_scope(
        r#"
        enum Choice {
            Before([u8; Code::Before as usize]),
            #[cfg(test)]
            Only,
            #[cfg(test)]
            TestTuple([u8; Code::TestTuple as usize]),
            #[cfg(test)]
            TestNamed { n: [u8; Code::TestNamed as usize] },
            #[cfg(not(test))]
            After([u8; Code::After as usize]),
        }
        #[repr(isize)]
        enum Discriminant {
            Before = Code::BeforeDiscriminant as isize,
            #[cfg(test)]
            Test = Code::TestDiscriminant as isize,
            After = Code::AfterDiscriminant as isize,
        }
        "#,
        &["Before", "After", "BeforeDiscriminant", "AfterDiscriminant"],
        &["TestTuple", "TestNamed", "TestDiscriminant"],
    );
}

#[test]
fn cfg_test_declared_fields_stop_at_adjacent_production_fields() {
    assert_cfg_scope(
        r#"
        struct Named {
            before: [u8; Code::BeforeNamed as usize],
            #[cfg(test)]
            pub only: [u8; Code::TestNamed as usize],
            #[cfg(any(test, feature = "extra"))]
            either: [u8; Code::Either as usize],
            after: [u8; Code::AfterNamed as usize],
        }
        struct Tuple(
            [u8; Code::BeforeTuple as usize],
            #[cfg(test)]
            pub [u8; Code::TestTuple as usize],
            [u8; Code::AfterTuple as usize],
        );
        "#,
        &[
            "BeforeNamed",
            "Either",
            "AfterNamed",
            "BeforeTuple",
            "AfterTuple",
        ],
        &["TestNamed", "TestTuple"],
    );
}

#[test]
fn cfg_test_initializer_fields_stop_at_adjacent_production_fields() {
    assert_cfg_scope(
        r#"
        fn create() -> Named {
            Named {
                before: Code::Before,
                #[cfg(test)]
                only: if true { Code::TestThen } else { Code::TestElse },
                #[cfg(test)]
                flag: false,
                #[cfg(not(test))]
                after: Code::After,
                last: Code::Last,
            }
        }
        "#,
        &["Before", "After", "Last"],
        &["TestThen", "TestElse"],
    );
}

#[test]
fn cfg_test_generic_struct_field_owns_entire_declared_type() {
    assert_cfg_scope(
        r#"
        struct Named {
            before: [u8; Code::Before as usize],
            #[cfg(test)]
            only: Pair<u8, [u8; Code::Test as usize]>,
            after: [u8; Code::Live as usize],
        }
        "#,
        &["Before", "Live"],
        &["Test"],
    );
}

#[test]
fn cfg_test_generic_enum_field_owns_entire_declared_type() {
    assert_cfg_scope(
        r#"
        enum Choice {
            Named {
                before: [u8; Code::Before as usize],
                #[cfg(test)]
                only: Pair<u8, [u8; Code::Test as usize]>,
                after: [u8; Code::LiveField as usize],
            },
            Live([u8; Code::LiveVariant as usize]),
        }
        "#,
        &["Before", "LiveField", "LiveVariant"],
        &["Test"],
    );
}

#[test]
fn cfg_test_comparison_initializer_uses_expression_grammar() {
    assert_cfg_scope(
        r#"
        fn create() -> Named {
            Named {
                before: Code::Before,
                #[cfg(test)]
                only: Code::TestLeft < Code::TestRight,
                #[cfg(not(test))]
                after: Code::LiveLeft > Code::LiveRight,
                last: Code::Last,
            }
        }
        "#,
        &["Before", "LiveLeft", "LiveRight", "Last"],
        &["TestLeft", "TestRight"],
    );
}

#[test]
fn cfg_test_opaque_macro_tokens_remain_visible() {
    assert_cfg_scope(
        r#"
        macro_rules! example {
            () => {
                Code::Before;
                #[cfg(test)]
                fn helper() {
                    Code::Test;
                }
                Code::After;
            };
        }
        "#,
        &["Before", "After"],
        &["Test"],
    );
}
