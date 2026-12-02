use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use mesh_diagnostics::Code;
use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use syn::parse::discouraged::Speculative;
use syn::parse::{Parse, ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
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

/// Consume exactly one ordinary item, statement or explicit match arm
/// on a successful fork. List entries use their parsed AST extent instead.
fn consume_prefix<T>(input: ParseStream<'_>, parse: fn(ParseStream<'_>) -> syn::Result<T>) -> bool {
    let fork = input.fork();
    if parse(&fork).is_err() {
        return false;
    }
    input.advance_to(&fork);
    true
}

type Location = (usize, usize);

/// List-entry extents come from the enclosing parsed Rust syntax, not
/// from guessing a prefix grammar. Preserve the original token walk.
#[derive(Default)]
struct Constructs {
    by_attribute: HashMap<Location, Location>,
    by_list_start: HashMap<Location, Location>,
    conflict: Option<syn::Error>,
}

fn span_key(span: Span) -> Location {
    let start = span.start();
    (start.line, start.column)
}

fn span_end(span: Span) -> Location {
    let end = span.end();
    (end.line, end.column)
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

    fn record(&mut self, attrs: &[syn::Attribute], node: &impl Spanned) {
        if attrs.is_empty() {
            return;
        }
        // Outside procedural macros, the source token stream has actual
        // joined spans. The walker checks that the end matches an original
        // token boundary in the same group before using this extent.
        let end = span_end(node.span());
        for attr in attrs {
            let span = attr.pound_token.span;
            if self
                .by_attribute
                .insert(span_key(span), end)
                .is_some_and(|previous| previous != end)
            {
                self.conflict = Some(syn::Error::new(span, "ambiguous attributed construct"));
            }
        }
    }

    // In expression lists, Syn may attach leading attributes to a child
    // (e.g. the lhs of a comparison). The enclosing list, not that child,
    // determines the full entry extent. Use original leading token spans.
    fn record_entry(&mut self, node: &impl Spanned) {
        let span = node.span();
        if self
            .by_list_start
            .insert(span_key(span), span_end(span))
            .is_some_and(|previous| previous != span_end(span))
        {
            self.conflict = Some(syn::Error::new(span, "ambiguous list entry"));
        }
    }

    fn entry_end(&self, tokens: &[TokenTree], idx: usize) -> syn::Result<Option<Location>> {
        let mut start = idx;
        // The cfg attribute need not be the entry's first attribute.
        while start >= 2
            && is_punct(&tokens[start - 2], '#')
            && matches!(&tokens[start - 1], TokenTree::Group(g) if g.delimiter() == Delimiter::Bracket)
        {
            start -= 2;
        }
        let list = self.by_list_start.get(&span_key(tokens[start].span()));
        let direct = self.by_attribute.get(&span_key(tokens[idx].span()));
        match (list, direct) {
            (Some(list), Some(direct)) if list != direct => Err(syn::Error::new(
                tokens[idx].span(),
                "conflicting cfg(test) list and node extents",
            )),
            (Some(end), _) | (_, Some(end)) => Ok(Some(*end)),
            (None, None) => Ok(None),
        }
    }

    // A complete literal Rust item, expression or statement sequence in
    // a macro group has concrete grammar too. Each parse must consume
    // the whole group, never a prefix guessed at a comma. Partial macro
    // templates can supply context only in their nested complete groups.
    fn literal_syntax(&mut self, tokens: TokenStream) {
        if !has_test_attribute(tokens.clone()) {
            return;
        }
        if let Ok(file) = syn::parse2::<syn::File>(tokens.clone()) {
            self.visit_file(&file);
        } else if let Ok(expr) = syn::parse2::<syn::Expr>(tokens.clone()) {
            self.visit_expr(&expr);
        } else if let Ok(stmts) = syn::Block::parse_within.parse2(tokens.clone()) {
            for stmt in &stmts {
                self.visit_stmt(stmt);
            }
        } else {
            for token in tokens {
                if let TokenTree::Group(group) = token {
                    self.literal_syntax(group.stream());
                }
            }
        }
    }
}

// These are concrete attributed list entries for which ordinary statement
// parsing does not establish the boundary. Use the same extent rule for
// declared types, initializer expressions, patterns, and parameters.
impl<'ast> Visit<'ast> for Constructs {
    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        for entry in &node.args {
            self.record_entry(entry);
        }
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        for entry in &node.args {
            self.record_entry(entry);
        }
        visit::visit_expr_method_call(self, node);
    }

    fn visit_expr_array(&mut self, node: &'ast syn::ExprArray) {
        for entry in &node.elems {
            self.record_entry(entry);
        }
        visit::visit_expr_array(self, node);
    }

    fn visit_expr_tuple(&mut self, node: &'ast syn::ExprTuple) {
        for entry in &node.elems {
            self.record_entry(entry);
        }
        visit::visit_expr_tuple(self, node);
    }

    fn visit_expr_closure(&mut self, node: &'ast syn::ExprClosure) {
        for entry in &node.inputs {
            self.record_entry(entry);
        }
        visit::visit_expr_closure(self, node);
    }

    fn visit_arm(&mut self, node: &'ast syn::Arm) {
        self.record(&node.attrs, node);
        visit::visit_arm(self, node);
    }

    fn visit_variant(&mut self, node: &'ast syn::Variant) {
        self.record(&node.attrs, node);
        visit::visit_variant(self, node);
    }

    fn visit_field(&mut self, node: &'ast syn::Field) {
        self.record(&node.attrs, node);
        visit::visit_field(self, node);
    }

    fn visit_field_value(&mut self, node: &'ast syn::FieldValue) {
        self.record(&node.attrs, node);
        visit::visit_field_value(self, node);
    }

    fn visit_field_pat(&mut self, node: &'ast syn::FieldPat) {
        self.record(&node.attrs, node);
        visit::visit_field_pat(self, node);
    }

    fn visit_pat_type(&mut self, node: &'ast syn::PatType) {
        self.record(&node.attrs, node);
        visit::visit_pat_type(self, node);
    }

    fn visit_receiver(&mut self, node: &'ast syn::Receiver) {
        self.record(&node.attrs, node);
        visit::visit_receiver(self, node);
    }

    fn visit_bare_fn_arg(&mut self, node: &'ast syn::BareFnArg) {
        self.record(&node.attrs, node);
        visit::visit_bare_fn_arg(self, node);
    }

    fn visit_variadic(&mut self, node: &'ast syn::Variadic) {
        self.record(&node.attrs, node);
        visit::visit_variadic(self, node);
    }

    fn visit_bare_variadic(&mut self, node: &'ast syn::BareVariadic) {
        self.record(&node.attrs, node);
        visit::visit_bare_variadic(self, node);
    }

    fn visit_type_param(&mut self, node: &'ast syn::TypeParam) {
        self.record(&node.attrs, node);
        visit::visit_type_param(self, node);
    }

    fn visit_const_param(&mut self, node: &'ast syn::ConstParam) {
        self.record(&node.attrs, node);
        visit::visit_const_param(self, node);
    }

    fn visit_lifetime_param(&mut self, node: &'ast syn::LifetimeParam) {
        self.record(&node.attrs, node);
        visit::visit_lifetime_param(self, node);
    }

    fn visit_pat_rest(&mut self, node: &'ast syn::PatRest) {
        self.record(&node.attrs, node);
        visit::visit_pat_rest(self, node);
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        self.literal_syntax(node.tokens.clone());
        visit::visit_macro(self, node);
    }
}

fn split_test_construct(input: ParseStream<'_>) -> syn::Result<TokenStream> {
    // Ordinary items/statements and explicit fat-arrow arms inside opaque
    // macro groups retain their prefix handling. No ambiguous field parse.
    if consume_prefix(input, syn::Arm::parse)
        || consume_prefix(input, syn::Item::parse)
        || consume_prefix(input, syn::Stmt::parse)
    {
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
                let end = if let Some(end) = constructs.entry_end(&tokens, idx)? {
                    // The AST extent must end on one original token in this
                    // group. Never consume a prefix based on a generic comma.
                    tail[2..]
                        .iter()
                        .position(|next| span_end(next.span()) == end)
                        .map(|last| last + 3)
                        .ok_or_else(|| syn::Error::new(token.span(), "invalid cfg(test) extent"))?
                } else {
                    let rest: TokenStream = tail[2..].iter().cloned().collect();
                    let rest = split_test_construct.parse2(rest)?;
                    tail.len() - rest.into_iter().count()
                };
                walk_tokens(
                    tail[2..end].iter().cloned().collect(),
                    true,
                    constructs,
                    visit,
                )?;
                tokens = tail[end..].to_vec();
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

#[test]
fn cfg_test_function_parameters_preserve_adjacent_parameters() {
    assert_cfg_scope(
        r#"
        fn free(
            before: [u8; Code::Before as usize],
            #[cfg(test)] x: [u8; Code::Test as usize],
            after: [u8; Code::Live as usize],
        ) {}
        impl Named {
            fn method(&self,
                #[cfg(test)] x: Pair<u8, [u8; Code::TestMethod as usize]>,
                after: [u8; Code::LiveMethod as usize],
            ) {}
        }
        "#,
        &["Before", "Live", "LiveMethod"],
        &["Test", "TestMethod"],
    );
}

#[test]
fn cfg_test_struct_pattern_fields_preserve_adjacent_patterns() {
    assert_cfg_scope(
        r#"
        fn choose(x: Named) {
            match x {
                Named {
                    before: Code::Before,
                    #[cfg(test)] only: Code::Test | Code::TestAlt,
                    after: Code::Live,
                    #[cfg(test)] ref shorthand,
                    ..
                } => Code::LiveBody,
            }
        }
        "#,
        &["Before", "Live", "LiveBody"],
        &["Test", "TestAlt"],
    );
}

#[test]
fn cfg_test_type_parameters_and_bare_function_parameters() {
    assert_cfg_scope(
        r#"
        struct Generic<
            #[cfg(test)] T = Pair<u8, [u8; Code::TestType as usize]>,
            U = [u8; Code::LiveType as usize],
            #[cfg(test)] V = [u8; Code::TestLast as usize]
        > { live: [u8; Code::LiveField as usize] }
        type F = fn(
            #[cfg(test)] x: [u8; Code::TestBare as usize],
            y: [u8; Code::LiveBare as usize],
        );
        "#,
        &["LiveType", "LiveField", "LiveBare"],
        &["TestType", "TestLast", "TestBare"],
    );
}

#[test]
fn cfg_test_literal_macro_item_fields_preserve_adjacent_fields() {
    assert_cfg_scope(
        r#"
        macro_rules! example {
            () => {
                struct Named {
                    #[cfg(test)] only: Pair<u8, [u8; Code::TestStruct as usize]>,
                    after: [u8; Code::LiveStruct as usize],
                }
                enum Choice {
                    Named {
                        #[cfg(test)] only: [u8; Code::TestEnum as usize],
                        after: [u8; Code::LiveEnum as usize],
                    },
                    Live([u8; Code::LiveVariant as usize]),
                }
            };
        }
        "#,
        &["LiveStruct", "LiveEnum", "LiveVariant"],
        &["TestStruct", "TestEnum"],
    );
}

#[test]
fn cfg_test_expression_list_entries_preserve_adjacent_expressions() {
    assert_cfg_scope(
        r#"
        fn f() {
            callee(Code::BeforeCall, #[cfg(test)] Code::TestCall, Code::LiveCall);
            let array = [Code::BeforeArray, #[cfg(test)] Code::TestArray, Code::LiveArray];
            let tuple = (Code::BeforeTuple, #[cfg(test)] Code::TestTuple, Code::LiveTuple);
            receiver.method(Code::BeforeMethod,
                #[allow(unused)]
                #[cfg(test)] Code::TestLeft < Code::TestRight,
                Code::LiveMethod);
            callee(#[cfg(test)] make::<Pair<u8, [u8; Code::TestGeneric as usize]>>(), Code::LiveGeneric);
        }
        "#,
        &[
            "BeforeCall",
            "LiveCall",
            "BeforeArray",
            "LiveArray",
            "BeforeTuple",
            "LiveTuple",
            "BeforeMethod",
            "LiveMethod",
            "LiveGeneric",
        ],
        &[
            "TestCall",
            "TestArray",
            "TestTuple",
            "TestLeft",
            "TestRight",
            "TestGeneric",
        ],
    );
}

#[test]
fn cfg_test_untyped_closure_parameters_preserve_adjacent_patterns() {
    assert_cfg_scope(
        r#"
        fn f() {
            let closure = |#[cfg(test)] (x, y), z| Code::Live;
            let closure = |#[cfg(test)] Named { field: Code::TestPattern }, z| Code::LiveBody;
            let closure = |x, #[cfg(test)] y: [u8; Code::TestTyped as usize], z| Code::LiveTyped;
        }
        "#,
        &["Live", "LiveBody", "LiveTyped"],
        &["TestPattern", "TestTyped"],
    );
}

#[test]
fn cfg_test_literal_macro_expressions_preserve_adjacent_entries() {
    assert_cfg_scope(
        r#"
        macro_rules! array {
            () => { [#[cfg(test)] Code::TestArray, Code::LiveArray] };
        }
        macro_rules! tuple {
            () => { (#[cfg(test)] Code::TestTuple, Code::LiveTuple) };
        }
        macro_rules! call {
            () => { callee(#[cfg(test)] Code::TestCall, Code::LiveCall) };
        }
        macro_rules! block {
            () => {{ callee(#[cfg(test)] Code::TestBlock, Code::LiveBlock); }};
        }
        macro_rules! statements {
            () => {
                let x = [#[cfg(test)] Code::TestStmt, Code::LiveStmt];
                Code::LiveAfter;
            };
        }
        fn f() { let _ = array!(); }
        "#,
        &[
            "LiveArray",
            "LiveTuple",
            "LiveCall",
            "LiveBlock",
            "LiveStmt",
            "LiveAfter",
        ],
        &[
            "TestArray",
            "TestTuple",
            "TestCall",
            "TestBlock",
            "TestStmt",
        ],
    );
}

#[test]
fn cfg_test_partial_macro_field_template_is_not_guessed() {
    let source = r#"
        macro_rules! incomplete {
            ($ty:ty) => { #[cfg(test)] only: $ty, after: Code::Live };
        }
    "#;
    syn::parse_file(source).expect("valid macro declaration");
    let error = walk(source.parse().unwrap(), false, &mut |_, _| {}).unwrap_err();
    assert!(error.to_string().contains("expected cfg(test) construct"));
}
