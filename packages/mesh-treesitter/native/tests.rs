use super::*;
use serde_json::Value;

const FIXTURES: [(Language, &str, &str, &str); 5] = [
    (
        Language::JavaScript,
        include_str!("../fixtures/sample.js"),
        "area(width, height)",
        "program",
    ),
    (
        Language::Jsx,
        include_str!("../fixtures/sample.jsx"),
        "decorate(name)",
        "program",
    ),
    (
        Language::TypeScript,
        include_str!("../fixtures/sample.ts"),
        "normalize(`${prefix}: ${item.title}`)",
        "program",
    ),
    (
        Language::Tsx,
        include_str!("../fixtures/sample.tsx"),
        "decorate(icon, props.title)",
        "program",
    ),
    (
        Language::Swift,
        include_str!("../fixtures/sample.swift"),
        "format(\"\\(prefix): \\(item)\")",
        "source_file",
    ),
];

fn limits(input: i64, depth: i64, nodes: i64, output: i64) -> Limits {
    Limits::checked(input, depth, nodes, output, 10_000).unwrap()
}

fn document(source: &str, language: Language) -> Vec<u8> {
    parse(
        source.as_bytes(),
        language,
        limits(source.len() as i64, 128, 20_000, MAX_OUTPUT as i64),
    )
    .unwrap()
}

fn number(node: &Value, field: &str) -> usize {
    node[field].as_u64().unwrap() as usize
}

fn find_span<'a>(nodes: &'a [Value], start: usize, end: usize, role: &str) -> &'a Value {
    nodes
        .iter()
        .find(|n| {
            number(n, "start_byte") == start && number(n, "end_byte") == end && n["role"] == role
        })
        .unwrap_or_else(|| panic!("missing {role} at {start}..{end}"))
}

#[test]
fn ordinary_fixtures_have_exact_byte_spans_and_connected_preorder() {
    for (language, source, call, root_kind) in FIXTURES {
        let bytes = document(source, language);
        assert_eq!(bytes, document(source, language));
        let json: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["schema"], 1);
        assert_eq!(json["language"], language.name());
        assert_eq!(number(&json, "source_bytes"), source.len());
        assert_eq!(json["has_error"], false, "{language:?}");
        let nodes = json["nodes"].as_array().unwrap();
        assert_eq!(nodes[0]["kind"], root_kind);
        assert!(nodes[0]["parent"].is_null());
        assert!(nodes[0]["field"].is_null());
        assert_eq!(number(&nodes[0], "start_byte"), 0);
        assert_eq!(number(&nodes[0], "end_byte"), source.len());
        let mut depths = vec![1usize];
        for (i, node) in nodes.iter().enumerate() {
            let start = number(node, "start_byte");
            let end = number(node, "end_byte");
            assert!(start <= end && end <= source.len());
            assert!(!node["kind"].as_str().unwrap().is_empty());
            if i > 0 {
                let parent = number(node, "parent");
                assert!(parent < i);
                assert!(number(&nodes[parent], "start_byte") <= start);
                assert!(end <= number(&nodes[parent], "end_byte"));
                depths.push(depths[parent] + 1);
                assert!(depths[i] <= 128);
            }
            assert_eq!(node["error"], false);
            assert_eq!(node["missing"], false);
        }
        let start = source.find(call).unwrap();
        let node = find_span(nodes, start, start + call.len(), "call_like");
        assert_eq!(node["kind"], "call_expression");
        // Multibyte text precedes the call. A character-index implementation
        // would not yield this byte offset.
        assert!(source[..start].chars().count() < start);
        assert!(nodes.iter().any(|n| n["role"] == "import"));
        assert!(nodes.iter().any(|n| n["role"] == "function"));
        assert!(nodes.iter().any(|n| n["role"] == "literal"));
        assert!(nodes.iter().any(|n| n["role"] == "arguments"));
        assert!(nodes.iter().any(|n| n["role"] == "token"));
        if matches!(language, Language::Jsx | Language::Tsx) {
            assert!(nodes.iter().any(|n| n["role"] == "jsx"));
        }
        if language != Language::Swift {
            let name = call.split('(').next().unwrap();
            let callee = find_span(nodes, start, start + name.len(), "identifier");
            assert_eq!(callee["field"], "function");
        }
        // The role labels and ranges do not duplicate any source token text.
        assert!(!String::from_utf8(bytes).unwrap().contains(call));
    }
}

#[test]
fn limits_are_inclusive_and_fail_without_partial_tree() {
    let source = "const name = format(\"pear\");";
    let data = document(source, Language::JavaScript);
    let json: Value = serde_json::from_slice(&data).unwrap();
    let count = json["nodes"].as_array().unwrap().len() as i64;
    let mut depths = Vec::new();
    for node in json["nodes"].as_array().unwrap() {
        let depth = node["parent"]
            .as_u64()
            .map_or(1, |p| depths[p as usize] + 1);
        depths.push(depth);
    }
    let depth = *depths.iter().max().unwrap();
    let n = source.len() as i64;
    let size = data.len() as i64;
    let call = |a, b, c, d| parse(source.as_bytes(), Language::JavaScript, limits(a, b, c, d));
    assert_eq!(call(n, depth, count, size).unwrap(), data);
    assert_eq!(call(n - 1, depth, count, size), Err(Error::InputLimit));
    assert_eq!(call(n, depth - 1, count, size), Err(Error::DepthLimit));
    assert_eq!(call(n, depth, count - 1, size), Err(Error::NodeLimit));
    assert_eq!(call(n, depth, count, size - 1), Err(Error::OutputLimit));
    assert_eq!(call(n, depth, count, 1), Err(Error::OutputLimit));
}

#[test]
fn empty_source_and_ordinary_incomplete_edit() {
    let data = parse(b"", Language::JavaScript, limits(0, 1, 1, 4096)).unwrap();
    let json: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(json["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(json["has_error"], false);
    assert_eq!(json["source_bytes"], 0);

    let data = document("const name = ;", Language::JavaScript);
    let json: Value = serde_json::from_slice(&data).unwrap();
    assert_eq!(json["has_error"], true);
    assert!(json["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .any(|n| n["error"] == true || n["missing"] == true));
    assert_eq!(
        parse(&[0xff], Language::JavaScript, limits(1, 10, 10, 4096)),
        Err(Error::InvalidUtf8)
    );
    for code in -1..=5 {
        assert_eq!(Language::from_code(code).is_ok(), (0..=4).contains(&code));
    }
}

#[test]
fn tree_sitter_progress_callback_can_cancel_a_parse() {
    // Ordinary declarations; no time/scheduling-dependent assertion.
    let source = "const total = 2 + 3;\n".repeat(4000);
    let mut parser = Parser::new();
    parser
        .set_language(&Language::JavaScript.grammar())
        .unwrap();
    let mut callbacks = 0;
    let tree = parse_tree(&mut parser, source.as_bytes(), || {
        callbacks += 1;
        true
    });
    assert!(callbacks > 0);
    assert!(tree.is_none());
    // The production code uses a fresh parser each time.
    assert!(parse(
        b"const total = 5;",
        Language::JavaScript,
        limits(100, 32, 100, 8192)
    )
    .is_ok());
}
