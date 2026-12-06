//! The language server over JSON-RPC, as an editor drives it: every request
//! and notification it answers, through an in-memory connection.

mod common;

use common::Client;
use serde_json::{json, Value};
use std::fs;
use std::time::Duration;
use tower_lsp::lsp_types::Url;

const URI: &str = "file:///project/main.mpl";

fn at(line: u32, character: u32) -> Value {
    json!({"textDocument": {"uri": URI}, "position": {"line": line, "character": character}})
}

struct Project {
    _dir: tempfile::TempDir,
    main: Url,
    util: Url,
}

impl Project {
    fn new(main: &str, util: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::write(
            root.join("mesh.toml"),
            "[package]\nname = \"project\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::write(root.join("main.mpl"), main).unwrap();
        fs::write(root.join("util.mpl"), util).unwrap();
        Self {
            _dir: dir,
            main: Url::from_file_path(root.join("main.mpl")).unwrap(),
            util: Url::from_file_path(root.join("util.mpl")).unwrap(),
        }
    }
}

async fn initialized_client() -> Client {
    let mut client = Client::start();
    client
        .request("initialize", json!({"capabilities": {}}))
        .await;
    client.notify("initialized", json!({})).await;
    client
}

async fn open(client: &mut Client, uri: &str, version: i32, text: &str) {
    client
        .notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": "mesh", "version": version, "text": text}}),
        )
        .await;
}

async fn change(client: &mut Client, uri: &str, version: i32, text: &str) {
    client
        .notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": text}]}),
        )
        .await;
}

async fn published(client: &mut Client) -> Value {
    tokio::time::timeout(
        Duration::from_secs(10),
        client.notification("textDocument/publishDiagnostics"),
    )
    .await
    .expect("the server published diagnostics")
}

async fn published_pair(client: &mut Client, project: &Project) -> (Value, Value) {
    let first = published(client).await;
    let second = published(client).await;
    let (main, util) = if first["uri"] == project.main.as_str() {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(main["uri"], project.main.as_str());
    assert_eq!(util["uri"], project.util.as_str());
    (main, util)
}

#[tokio::test]
async fn the_server_answers_what_an_editor_asks() {
    let mut client = Client::start();
    let init = client
        .request("initialize", json!({"capabilities": {}}))
        .await;
    let capabilities = &init["capabilities"];
    for capability in [
        "hoverProvider",
        "definitionProvider",
        "documentSymbolProvider",
        "documentFormattingProvider",
        "completionProvider",
        "signatureHelpProvider",
    ] {
        assert!(!capabilities[capability].is_null(), "{capability}: {init}");
    }
    assert_eq!(
        capabilities["codeActionProvider"]["codeActionKinds"],
        json!(["quickfix"])
    );
    client.notify("initialized", json!({})).await;
    let log = client.notification("window/logMessage").await;
    assert_eq!(log["message"], "Mesh LSP server initialized");

    // Asked about a document it has not seen, the server has nothing to say.
    for method in [
        "textDocument/hover",
        "textDocument/definition",
        "textDocument/completion",
        "textDocument/signatureHelp",
    ] {
        assert!(client.request(method, at(0, 0)).await.is_null(), "{method}");
    }
    let document = json!({"textDocument": {"uri": URI}});
    assert!(client
        .request("textDocument/documentSymbol", document.clone())
        .await
        .is_null());
    let formatting =
        json!({"textDocument": {"uri": URI}, "options": {"tabSize": 2, "insertSpaces": true}});
    assert!(client
        .request("textDocument/formatting", formatting.clone())
        .await
        .is_null());

    let source = "fn add(a :: Int, b :: Int) -> Int do\n  a + b\nend\n\nfn main() do\n  let total = add(1, 2)\n  println(\"#{total}\")\n  let bad :: String = 5\nend\n";
    client
        .notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": URI, "languageId": "mesh", "version": 1, "text": source}}),
        )
        .await;
    let diagnostics = client.notification("textDocument/publishDiagnostics").await;
    assert_eq!(diagnostics["uri"], URI);
    let reported = diagnostics["diagnostics"].as_array().unwrap();
    assert_eq!(reported.len(), 1, "{diagnostics}");
    assert_eq!(reported[0]["range"]["start"]["line"], 7);

    // `total` on line 6 is an Int, defined on line 5.
    let hover = client.request("textDocument/hover", at(6, 13)).await;
    assert!(
        hover["contents"]["value"].as_str().unwrap().contains("Int"),
        "{hover}"
    );
    let definition = client.request("textDocument/definition", at(6, 13)).await;
    assert_eq!(definition["uri"], URI);
    assert_eq!(definition["range"]["start"]["line"], 5);
    assert!(client
        .request("textDocument/definition", at(3, 0))
        .await
        .is_null());

    let symbols = client
        .request("textDocument/documentSymbol", document.clone())
        .await;
    let names: Vec<&str> = symbols
        .as_array()
        .unwrap()
        .iter()
        .map(|symbol| symbol["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["add", "main"]);

    let completions = client.request("textDocument/completion", at(6, 2)).await;
    assert!(
        completions
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["label"] == "total"),
        "{completions}"
    );
    // Inside `add(1, 2)`, at the second argument.
    let signature = client
        .request("textDocument/signatureHelp", at(5, 21))
        .await;
    assert_eq!(signature["activeParameter"], 1, "{signature}");

    // The document is already formatted: nothing to change.
    assert!(client
        .request("textDocument/formatting", formatting.clone())
        .await
        .is_null());

    let unformatted = "fn main() do\nprintln(\"hi\")\nend\n";
    client
        .notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": URI, "version": 2}, "contentChanges": [{"text": unformatted}]}),
        )
        .await;
    let diagnostics = client.notification("textDocument/publishDiagnostics").await;
    assert!(diagnostics["diagnostics"].as_array().unwrap().is_empty());
    let edits = client.request("textDocument/formatting", formatting).await;
    assert_eq!(
        edits[0]["newText"],
        "fn main() do\n  println(\"hi\")\nend\n"
    );
    // The edit replaces the whole text: it ends where the text ends.
    assert_eq!(edits[0]["range"]["end"], json!({"line": 3, "character": 0}));

    client.notify("textDocument/didClose", document).await;
    let diagnostics = client.notification("textDocument/publishDiagnostics").await;
    assert!(diagnostics["diagnostics"].as_array().unwrap().is_empty());
    assert!(client
        .request("textDocument/hover", at(1, 2))
        .await
        .is_null());

    assert!(client.request("shutdown", Value::Null).await.is_null());
    client.notify("exit", Value::Null).await;
}

#[tokio::test]
async fn pipe_placeholder_diagnostic_has_its_code_and_utf16_range() {
    let mut client = Client::start();
    client
        .request("initialize", json!({"capabilities": {}}))
        .await;
    client.notify("initialized", json!({})).await;

    let source = r#"fn triple(a :: String, b :: String, c :: String) do
  a <> b <> c
end
fn main() do
  println("é😀" |> triple("a", _, "c"))
  triple("a", "b", "c", "d")
end
"#;
    client
        .notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": URI, "languageId": "mesh", "version": 1, "text": source}}),
        )
        .await;
    let published = client.notification("textDocument/publishDiagnostics").await;
    assert_eq!(published["version"], 1, "{published}");
    let diagnostics = published["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 2, "{published}");
    let pipe = &diagnostics[0];
    assert_eq!(pipe["code"], "E0003");
    assert_eq!(
        pipe["codeDescription"]["href"],
        "https://meshlang.dev/docs/errors/#e0003"
    );
    assert_eq!(pipe["severity"], 1);
    assert_eq!(
        pipe["range"],
        json!({"start": {"line": 4, "character": 19}, "end": {"line": 4, "character": 38}})
    );
    let message = pipe["message"].as_str().unwrap();
    assert!(message.contains("Use `|2>` and remove `_`"), "{message}");
    let ordinary = &diagnostics[1];
    assert_eq!(ordinary["code"], "E0003");
    assert_eq!(
        ordinary["message"],
        "arity mismatch: expected 3 arguments, found 4\nhelp: 1 extra argument(s)"
    );

    let repaired = source
        .replace("|> triple(\"a\", _, \"c\")", "|2> triple(\"a\", \"c\")")
        .replace(", \"d\"", "");
    client
        .notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": URI, "version": 2}, "contentChanges": [{"text": repaired}]}),
        )
        .await;
    let published = client.notification("textDocument/publishDiagnostics").await;
    assert_eq!(published["version"], 2, "{published}");
    assert_eq!(published["diagnostics"], json!([]));
}

#[tokio::test]
async fn non_exhaustive_match_diagnostic_explains_the_wildcard_default() {
    let mut client = Client::start();
    client
        .request("initialize", json!({"capabilities": {}}))
        .await;
    client.notify("initialized", json!({})).await;

    let source = "fn main() do\n  case Some(1) do\n    Some(n) -> n\n  end\nend\n";
    client
        .notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": URI, "languageId": "mesh", "version": 1, "text": source}}),
        )
        .await;
    let published = client.notification("textDocument/publishDiagnostics").await;
    let diagnostics = published["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{published}");
    assert_eq!(diagnostics[0]["code"], "E0012");
    let message = diagnostics[0]["message"].as_str().unwrap();
    assert!(message.contains("add an arm for `None`"), "{message}");
    assert!(message.contains("also covers future variants"), "{message}");
}

#[tokio::test]
async fn editing_an_open_imported_file_refreshes_and_clears_the_callers_diagnostics() {
    let main = "from Util import size\nfn main() do\n  let n :: Int = size()\nend\n";
    let good_util = "pub fn size() -> Int do\n  1\nend\n";
    let bad_util = "pub fn size() -> String do\n  \"one\"\nend\n";
    let project = Project::new(main, good_util);
    let mut client = initialized_client().await;

    open(&mut client, project.main.as_str(), 9, main).await;
    assert_eq!(published(&mut client).await["diagnostics"], json!([]));
    open(&mut client, project.util.as_str(), 1, good_util).await;
    assert_eq!(published(&mut client).await["diagnostics"], json!([]));

    change(&mut client, project.util.as_str(), 2, bad_util).await;
    let (main, util) = published_pair(&mut client, &project).await;
    assert_eq!(main["version"], 9);
    assert_eq!(main["diagnostics"][0]["code"], "E0001");
    assert_eq!(main["diagnostics"][0]["range"]["start"]["line"], 2);
    assert_eq!(util["version"], 2);
    assert_eq!(util["diagnostics"], json!([]));

    change(&mut client, project.util.as_str(), 3, good_util).await;
    let (main, util) = published_pair(&mut client, &project).await;
    assert_eq!(main["version"], 9);
    assert_eq!(main["diagnostics"], json!([]));
    assert_eq!(util["version"], 3);
    assert_eq!(util["diagnostics"], json!([]));
}

#[tokio::test]
async fn duplicate_exports_are_reported_on_the_unopened_sibling_and_cleared() {
    let main = "from Util import size\npub fn size() -> Int do\n  2\nend\nfn main() do\nend\n";
    let fixed = main.replace("pub fn size()", "pub fn length()");
    let util = "pub fn size() -> Int do\n  1\nend\n";
    let project = Project::new(main, util);
    let mut client = initialized_client().await;

    open(&mut client, project.main.as_str(), 1, main).await;
    let (main, util) = published_pair(&mut client, &project).await;
    assert_eq!(main["diagnostics"], json!([]));
    assert!(util.get("version").is_none(), "{util}");
    let d = &util["diagnostics"][0];
    assert_eq!(d["code"], "E0103", "{util}");
    assert_eq!(
        d["range"],
        json!({"start": {"line": 0, "character": 7}, "end": {"line": 0, "character": 11}})
    );
    assert_eq!(
        d["relatedInformation"][0]["location"]["uri"],
        project.main.as_str()
    );

    change(&mut client, project.main.as_str(), 2, &fixed).await;
    let (main, util) = published_pair(&mut client, &project).await;
    assert_eq!(main["version"], 2);
    assert_eq!(main["diagnostics"], json!([]));
    assert!(util.get("version").is_none(), "{util}");
    assert_eq!(util["diagnostics"], json!([]));
}

#[tokio::test]
async fn closing_a_sibling_uses_the_disk_source_until_the_last_buffer_closes() {
    let main = "from Util import size\nfn main() do\n  size()\nend\n";
    let disk = "pub fn size() -> Int do\n  \"one\"\nend\n";
    let overlay = "pub fn size() -> Int do\n  1\nend\n";
    let project = Project::new(main, disk);
    let mut client = initialized_client().await;

    open(&mut client, project.main.as_str(), 1, main).await;
    let (_, util) = published_pair(&mut client, &project).await;
    assert!(util.get("version").is_none(), "{util}");
    assert_eq!(util["diagnostics"][0]["code"], "E0001");

    open(&mut client, project.util.as_str(), 2, overlay).await;
    let util = published(&mut client).await;
    assert_eq!(util["uri"], project.util.as_str());
    assert_eq!(util["version"], 2);
    assert_eq!(util["diagnostics"], json!([]));

    client
        .notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": project.util}}),
        )
        .await;
    let (_, util) = published_pair(&mut client, &project).await;
    assert!(util.get("version").is_none(), "{util}");
    assert_eq!(util["diagnostics"][0]["code"], "E0001");

    client
        .notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": project.main}}),
        )
        .await;
    let (main, util) = published_pair(&mut client, &project).await;
    for clear in [main, util] {
        assert!(clear.get("version").is_none(), "{clear}");
        assert_eq!(clear["diagnostics"], json!([]));
    }
}

#[tokio::test]
async fn a_spelling_suggestion_is_a_nonpreferred_utf16_quick_fix() {
    let mut client = initialized_client().await;
    let source = "fn main() do\n  let count = 1\n  (\"é😀\", cuont)\nend\n";
    open(&mut client, URI, 1, source).await;
    let published_diagnostics = published(&mut client).await;
    let diagnostic = &published_diagnostics["diagnostics"][0];
    assert_eq!(diagnostic["code"], "E0004", "{published_diagnostics}");
    let range = json!({"start": {"line": 2, "character": 10}, "end": {"line": 2, "character": 15}});
    assert_eq!(diagnostic["range"], range);

    let request = |range: &Value, diagnostics: Value| {
        json!({
            "textDocument": {"uri": URI},
            "range": range,
            "context": {"diagnostics": diagnostics, "only": ["quickfix"]}
        })
    };
    let actions = client
        .request("textDocument/codeAction", request(&range, json!([])))
        .await;
    assert_eq!(actions.as_array().unwrap().len(), 1, "{actions}");
    let action = &actions[0];
    assert_eq!(action["kind"], "quickfix");
    assert_eq!(action["title"], "did you mean `count`?");
    assert_eq!(action["isPreferred"], false);
    assert_eq!(action["diagnostics"], json!([diagnostic]));
    assert_eq!(
        action["edit"]["changes"][URI],
        json!([{"range": range, "newText": "count"}])
    );

    let elsewhere =
        json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}});
    assert!(client
        .request("textDocument/codeAction", request(&elsewhere, json!([])))
        .await
        .is_null());
    assert_eq!(
        client
            .request(
                "textDocument/codeAction",
                request(&elsewhere, json!([diagnostic]))
            )
            .await,
        actions
    );

    change(&mut client, URI, 2, &source.replace("cuont", "unknownzzzz")).await;
    let no_edit = published(&mut client).await;
    let diagnostic = &no_edit["diagnostics"][0];
    assert_eq!(diagnostic["code"], "E0004", "{no_edit}");
    assert!(client
        .request(
            "textDocument/codeAction",
            request(&diagnostic["range"], json!([diagnostic]))
        )
        .await
        .is_null());
}

#[tokio::test]
async fn a_bool_comparison_is_a_preferred_quick_fix_to_the_value() {
    let mut client = initialized_client().await;
    let example = mesh_diagnostics::Code::BoolComparison
        .info()
        .example
        .unwrap();
    open(&mut client, URI, 1, example.bad).await;
    let published_diagnostics = published(&mut client).await;
    let diagnostic = &published_diagnostics["diagnostics"][0];
    assert_eq!(diagnostic["code"], "L0004", "{published_diagnostics}");
    assert_eq!(diagnostic["severity"], 2, "a warning");
    let range = json!({"start": {"line": 2, "character": 5}, "end": {"line": 2, "character": 18}});
    assert_eq!(diagnostic["range"], range);

    let actions = client
        .request(
            "textDocument/codeAction",
            json!({
                "textDocument": {"uri": URI},
                "range": range,
                "context": {"diagnostics": [], "only": ["quickfix"]}
            }),
        )
        .await;
    assert_eq!(actions.as_array().unwrap().len(), 1, "{actions}");
    let action = &actions[0];
    assert_eq!(action["title"], "Replace the comparison with `ready`.");
    assert_eq!(action["isPreferred"], true);
    assert_eq!(
        action["edit"]["changes"][URI],
        json!([{"range": range, "newText": "ready"}])
    );
    assert_eq!(
        example.bad.replacen("ready == true", "ready", 1),
        example.fixed
    );
}

#[tokio::test]
async fn deep_project_worker_does_not_block_frontend_and_rejects_old_generation() {
    use mesh_common::work_control::{WorkControl, WorkStopped};
    use mesh_diagnostics::{Code, Diagnostic, SourceFile};
    use mesh_lsp::{
        DeepPhase, DeepPhaseOutcome, DeepSnapshot, DeepValidation, DeepValidator, SourceCoverage,
    };
    use std::sync::{mpsc, Arc};

    struct Barrier {
        starts: tokio::sync::mpsc::UnboundedSender<(u64, i32, String, mpsc::Sender<()>)>,
        stops: tokio::sync::mpsc::UnboundedSender<(u64, Result<(), WorkStopped>)>,
    }
    impl DeepValidator for Barrier {
        fn validate(
            &self,
            snapshot: &DeepSnapshot,
            work: &WorkControl<'_>,
        ) -> Result<DeepValidation, WorkStopped> {
            let source = &snapshot.overlays[0];
            let (release, gate) = mpsc::channel();
            self.starts
                .send((
                    snapshot.generation,
                    source.version,
                    source.text.to_string(),
                    release,
                ))
                .unwrap();
            let stop = loop {
                if let Err(reason) = work.checkpoint() {
                    break Err(reason);
                }
                match gate.recv_timeout(Duration::from_millis(2)) {
                    Ok(()) => break work.checkpoint(),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break work.checkpoint(),
                }
            };
            self.stops.send((snapshot.generation, stop)).unwrap();
            stop?;
            Ok(DeepValidation {
                read_set: None,
                phases: vec![DeepPhaseOutcome {
                    phase: DeepPhase::PrepareProject,
                    diagnostics: vec![Diagnostic::in_file(
                        Code::ExportSymbolCollision,
                        &SourceFile::new(&source.path, source.text.as_ref()),
                        "fake diagnostic-only finding",
                    )],
                    continuation: Vec::new(),
                    coverage: SourceCoverage::Partial("fake deep coverage, no proof verdict"),
                }],
                coverage: SourceCoverage::Partial("fake deep coverage, no proof verdict"),
            })
        }
    }

    let (starts, mut started) = tokio::sync::mpsc::unbounded_channel();
    let (stops, mut stopped) = tokio::sync::mpsc::unbounded_channel();
    let validator = Arc::new(Barrier { starts, stops });
    let mut client = Client::start_with(move |client| {
        mesh_lsp::server::MeshBackend::with_validators(client, None, Some(validator))
    });
    let initial = "fn main() do\n  let value = 1\n  value\nend\n";
    let updated = "fn main() do\n  let value = 2\n  value\nend\n";
    let project = Project::new(initial, "pub fn identity(n :: Int) -> Int do n end\n");
    let uri = project.main.as_str();
    tokio::time::timeout(Duration::from_secs(10), async {
        client
            .request("initialize", json!({"capabilities": {}}))
            .await;
        client.notify("initialized", json!({})).await;
        let submitted = std::time::Instant::now();
        open(&mut client, uri, 1, initial).await;
        assert!(client.diagnostics(uri, 1).await.is_empty());
        let (first, version, captured, _first_gate) = started.recv().await.unwrap();
        assert!(submitted.elapsed() >= Duration::from_millis(300));
        assert_eq!((version, captured.as_str()), (1, initial));
        let hover = client
            .request(
                "textDocument/hover",
                json!({
                    "textDocument": {"uri": uri}, "position": {"line": 2, "character": 3}
                }),
            )
            .await;
        assert!(hover["contents"]["value"].as_str().unwrap().contains("Int"));

        change(&mut client, uri, 2, updated).await;
        assert!(client.diagnostics(uri, 2).await.is_empty());
        assert_eq!(
            stopped.recv().await.unwrap(),
            (first, Err(WorkStopped::Cancelled))
        );
        let (second, version, captured, gate) = started.recv().await.unwrap();
        assert!(second > first);
        assert_eq!((version, captured.as_str()), (2, updated));
        gate.send(()).unwrap();
        assert_eq!(stopped.recv().await.unwrap(), (second, Ok(())));
        let diagnostics = client.diagnostics(uri, 2).await;
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0]["code"], "E0108");
        assert!(diagnostics[0]["message"]
            .as_str()
            .unwrap()
            .contains("fake diagnostic-only finding"));

        // A save to a law in the same project invalidates project deep work
        // without changing the ordinary frontend version.
        let law_path = project._dir.path().join("identity.law");
        fs::write(
            &law_path,
            "from Util import identity\nlaw identity(n :: Int) -> Int do n end\n",
        )
        .unwrap();
        client
            .notify(
                "workspace/didChangeWatchedFiles",
                json!({
                    "changes": [{"uri": Url::from_file_path(law_path).unwrap(), "type": 1}]
                }),
            )
            .await;
        assert!(client.diagnostics(uri, 2).await.is_empty());
        let (third, _, _, _gate) = started.recv().await.unwrap();
        assert!(third > second);
        client
            .notify(
                "textDocument/didClose",
                json!({"textDocument": {"uri": uri}}),
            )
            .await;
        let cleared = published(&mut client).await;
        assert_eq!(cleared["uri"], uri);
        assert!(cleared["version"].is_null());
        assert_eq!(cleared["diagnostics"], json!([]));
        assert_eq!(
            stopped.recv().await.unwrap(),
            (third, Err(WorkStopped::Cancelled))
        );
        // Reusing an LSP version after close must not revive the old result.
        open(&mut client, uri, 1, updated).await;
        assert!(client.diagnostics(uri, 1).await.is_empty());
        let (fourth, version, captured, _gate) = started.recv().await.unwrap();
        assert!(fourth > third);
        assert_eq!((version, captured.as_str()), (1, updated));
        assert!(client.request("shutdown", json!(null)).await.is_null());
        assert_eq!(
            stopped.recv().await.unwrap(),
            (fourth, Err(WorkStopped::Cancelled))
        );
        client.notify("exit", json!(null)).await;
    })
    .await
    .expect("ordinary project scheduling, publications and shutdown finish");
}

#[tokio::test]
async fn dependency_overlay_edits_and_close_fan_out_to_all_reading_projects() {
    use mesh_common::work_control::{WorkControl, WorkStopped};
    use mesh_diagnostics::{Code, Diagnostic, SourceFile};
    use mesh_lsp::{
        DeepPhase, DeepPhaseOutcome, DeepSnapshot, DeepValidation, DeepValidator, OverlayScope,
        SourceCoverage,
    };
    use std::path::PathBuf;
    use std::sync::{mpsc, Arc};

    struct Started {
        root: PathBuf,
        generation: u64,
        helper: Option<(i32, String, OverlayScope)>,
        release: mpsc::Sender<()>,
    }
    struct Barrier {
        starts: tokio::sync::mpsc::UnboundedSender<Started>,
        stops: tokio::sync::mpsc::UnboundedSender<(u64, Result<(), WorkStopped>)>,
        app1: PathBuf,
        dep: PathBuf,
    }
    impl DeepValidator for Barrier {
        fn validate(
            &self,
            snapshot: &DeepSnapshot,
            work: &WorkControl<'_>,
        ) -> Result<DeepValidation, WorkStopped> {
            let (release, gate) = mpsc::channel();
            let helper = snapshot
                .overlays
                .iter()
                .find(|source| source.path == self.dep.join("helper.mpl"));
            self.starts
                .send(Started {
                    root: snapshot.root.clone(),
                    generation: snapshot.generation,
                    helper: helper.map(|s| (s.version, s.text.to_string(), s.scope.clone())),
                    release,
                })
                .unwrap();
            let stop = loop {
                if let Err(reason) = work.checkpoint() {
                    break Err(reason);
                }
                match gate.recv_timeout(Duration::from_millis(2)) {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break work.checkpoint(),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                }
            };
            self.stops.send((snapshot.generation, stop)).unwrap();
            stop?;
            let diagnostics = if snapshot.root == self.app1 {
                let root = snapshot
                    .overlays
                    .iter()
                    .find(|s| s.scope == OverlayScope::Root)
                    .unwrap();
                vec![Diagnostic::in_file(
                    Code::ExportSymbolCollision,
                    &SourceFile::new(&root.path, root.text.as_ref()),
                    "fake reader finding",
                )]
            } else {
                vec![]
            };
            Ok(DeepValidation {
                read_set: None,
                phases: vec![DeepPhaseOutcome {
                    phase: DeepPhase::PrepareProject,
                    diagnostics,
                    continuation: Vec::new(),
                    coverage: SourceCoverage::Partial("fake deep phase"),
                }],
                coverage: SourceCoverage::Partial("fake deep phase"),
            })
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let app1 = base.join("app1");
    let app2 = base.join("app2");
    let dep = base.join("dep");
    let main_text = "fn main() do nil end\n";
    let law_text = "law identity(n :: Int) -> Int do n end\n";
    let helper_disk = "pub fn identity(n :: Int) -> Int do n end\n";
    let helper_v1 = "pub fn identity(n :: Int) -> Int do n + 0 end\n";
    let helper_v2 = "pub fn identity(n :: Int) -> Int do 0 + n end\n";
    for (root, name) in [(&app1, "app1"), (&app2, "app2"), (&dep, "dep")] {
        fs::create_dir(root).unwrap();
        let mut manifest = format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
        if root != &dep {
            manifest += "[dependencies]\ndep = { path = \"../dep\" }\n";
        }
        fs::write(root.join("mesh.toml"), manifest).unwrap();
        fs::write(root.join("main.mpl"), main_text).unwrap();
    }
    fs::write(app2.join("identity.law"), law_text).unwrap();
    fs::write(dep.join("identity.law"), law_text).unwrap();
    fs::write(dep.join("helper.mpl"), helper_disk).unwrap();
    let uri =
        |root: &PathBuf, name: &str| Url::from_file_path(root.join(name)).unwrap().to_string();
    let main = uri(&app1, "main.mpl");
    let law = uri(&app2, "identity.law");
    let helper = uri(&dep, "helper.mpl");
    let dep_main = uri(&dep, "main.mpl");
    let dep_law = uri(&dep, "identity.law");
    let (starts, mut started) = tokio::sync::mpsc::unbounded_channel();
    let (stops, mut stopped) = tokio::sync::mpsc::unbounded_channel();
    let validator = Arc::new(Barrier {
        starts,
        stops,
        app1: app1.clone(),
        dep: dep.clone(),
    });
    let mut client = Client::start_with(move |client| {
        mesh_lsp::server::MeshBackend::with_validators(client, None, Some(validator))
    });
    let dependency_scope = OverlayScope::PathDependency {
        package_root: dep.clone(),
    };
    let expect_helper = |job: &Started, root: &PathBuf, version, text: &str| {
        assert_eq!(&job.root, root);
        let scope = if root == &dep {
            OverlayScope::Root
        } else {
            dependency_scope.clone()
        };
        assert_eq!(job.helper, Some((version, text.to_string(), scope)));
    };
    tokio::time::timeout(Duration::from_secs(15), async {
        client
            .request("initialize", json!({"capabilities": {}}))
            .await;
        client.notify("initialized", json!({})).await;
        open(&mut client, &main, 1, main_text).await;
        assert!(client.diagnostics(&main, 1).await.is_empty());
        let first = started.recv().await.unwrap();
        assert_eq!(first.root, app1);
        assert!(first.helper.is_none());
        first.release.send(()).unwrap();
        assert_eq!(stopped.recv().await.unwrap(), (first.generation, Ok(())));
        assert_eq!(client.diagnostics(&main, 1).await[0]["code"], "E0108");

        // The law-only reader learns its dependencies without a frontend project analysis.
        open(&mut client, &law, 1, law_text).await;
        assert!(client.diagnostics(&law, 1).await.is_empty());
        let cold = started.recv().await.unwrap();
        assert_eq!(cold.root, app2);
        assert!(cold.helper.is_none());

        open(&mut client, &helper, 1, helper_v1).await;
        assert_eq!(
            stopped.recv().await.unwrap(),
            (cold.generation, Err(WorkStopped::Cancelled))
        );
        assert!(client.diagnostics(&main, 1).await.is_empty());
        let _ = client.diagnostics(&helper, 1).await;
        let first_v1 = started.recv().await.unwrap();
        expect_helper(&first_v1, &app1, 1, helper_v1);
        assert!(first_v1.generation > first.generation);
        first_v1.release.send(()).unwrap();
        assert_eq!(stopped.recv().await.unwrap(), (first_v1.generation, Ok(())));
        assert_eq!(client.diagnostics(&main, 1).await[0]["code"], "E0108");
        let second_v1 = started.recv().await.unwrap();
        expect_helper(&second_v1, &app2, 1, helper_v1);
        assert!(second_v1.generation > cold.generation);

        // The single worker is in app2; app1 already published. One dependency
        // edit must cancel app2 and clear app1 before either is rescheduled.
        change(&mut client, &helper, 2, helper_v2).await;
        assert_eq!(
            stopped.recv().await.unwrap(),
            (second_v1.generation, Err(WorkStopped::Cancelled))
        );
        assert!(client.diagnostics(&main, 1).await.is_empty());
        let _ = client.diagnostics(&helper, 2).await;
        let first_v2 = started.recv().await.unwrap();
        expect_helper(&first_v2, &app1, 2, helper_v2);
        assert!(first_v2.generation > first_v1.generation);
        first_v2.release.send(()).unwrap();
        assert_eq!(stopped.recv().await.unwrap(), (first_v2.generation, Ok(())));
        assert_eq!(client.diagnostics(&main, 1).await[0]["code"], "E0108");
        let second_v2 = started.recv().await.unwrap();
        expect_helper(&second_v2, &app2, 2, helper_v2);
        assert!(second_v2.generation > second_v1.generation);

        // Root-only dependency files are not read by app1 or app2. While app2
        // holds the worker, their ordinary open/change/close must affect dep only.
        open(&mut client, &dep_main, 1, main_text).await;
        let _ = client.diagnostics(&dep_main, 1).await;
        change(&mut client, &dep_main, 2, "fn main() do 1 end\n").await;
        let _ = client.diagnostics(&dep_main, 2).await;
        open(&mut client, &dep_law, 1, law_text).await;
        let _ = client.diagnostics(&dep_law, 1).await;
        change(
            &mut client,
            &dep_law,
            2,
            "law identity(n :: Int) -> Int do n + 0 end\n",
        )
        .await;
        let _ = client.diagnostics(&dep_law, 2).await;
        second_v2.release.send(()).unwrap();
        assert_eq!(
            stopped.recv().await.unwrap(),
            (second_v2.generation, Ok(()))
        );
        let dep_v2 = started.recv().await.unwrap();
        expect_helper(&dep_v2, &dep, 2, helper_v2);
        dep_v2.release.send(()).unwrap();
        assert_eq!(stopped.recv().await.unwrap(), (dep_v2.generation, Ok(())));

        // Close the root-only files first so helper is the last document in dep.
        for closed in [&dep_main, &dep_law] {
            client
                .notify(
                    "textDocument/didClose",
                    json!({"textDocument": {"uri": closed}}),
                )
                .await;
        }
        let finishing_dep = started.recv().await.unwrap();
        expect_helper(&finishing_dep, &dep, 2, helper_v2);
        client
            .notify(
                "textDocument/didClose",
                json!({"textDocument": {"uri": helper}}),
            )
            .await;
        assert_eq!(
            stopped.recv().await.unwrap(),
            (finishing_dep.generation, Err(WorkStopped::Cancelled))
        );
        assert!(client.diagnostics(&main, 1).await.is_empty());
        loop {
            let clear = published(&mut client).await;
            if clear["uri"] == helper && clear["version"].is_null() {
                assert_eq!(clear["diagnostics"], json!([]));
                break;
            }
        }
        for reader in [&app1, &app2] {
            let next = started.recv().await.unwrap();
            assert_eq!(&next.root, reader);
            assert!(next.generation > second_v2.generation);
            assert!(next.helper.is_none());
            next.release.send(()).unwrap();
            assert_eq!(stopped.recv().await.unwrap(), (next.generation, Ok(())));
        }
        assert_eq!(client.diagnostics(&main, 1).await[0]["code"], "E0108");
        assert_eq!(
            fs::read_to_string(dep.join("helper.mpl")).unwrap(),
            helper_disk
        );
        assert!(client.request("shutdown", json!(null)).await.is_null());
        assert!(started.try_recv().is_err());
        client.notify("exit", json!(null)).await;
    })
    .await
    .expect("ordinary multi-reader scheduling, publications and shutdown finish");
}

#[tokio::test]
async fn did_save_and_root_lock_watch_advance_deep_generation_without_did_change() {
    use mesh_common::work_control::{WorkControl, WorkStopped};
    use mesh_diagnostics::{Code, Diagnostic, SourceFile};
    use mesh_lsp::{
        DeepPhase, DeepPhaseOutcome, DeepSnapshot, DeepValidation, DeepValidator, OpenSource,
        OverlayScope, SourceCoverage,
    };
    use mesh_pkg::lockfile::{LockedPackage, Lockfile};
    use std::sync::{mpsc, Arc};

    struct Started {
        snapshot: DeepSnapshot,
        saved_law: bool,
        release: mpsc::Sender<()>,
    }
    struct Barrier {
        starts: tokio::sync::mpsc::UnboundedSender<Started>,
        stops: tokio::sync::mpsc::UnboundedSender<(u64, Result<(), WorkStopped>)>,
    }
    impl DeepValidator for Barrier {
        fn validate(
            &self,
            snapshot: &DeepSnapshot,
            work: &WorkControl<'_>,
        ) -> Result<DeepValidation, WorkStopped> {
            let (release, gate) = mpsc::channel();
            self.starts
                .send(Started {
                    snapshot: DeepSnapshot {
                        root: snapshot.root.clone(),
                        generation: snapshot.generation,
                        dependency_roots: snapshot.dependency_roots.clone(),
                        dependency_roots_complete: snapshot.dependency_roots_complete,
                        overlays: snapshot
                            .overlays
                            .iter()
                            .map(|source| OpenSource {
                                uri: source.uri.clone(),
                                path: source.path.clone(),
                                version: source.version,
                                text_generation: source.text_generation,
                                kind: source.kind,
                                scope: source.scope.clone(),
                                text: source.text.clone(),
                            })
                            .collect(),
                    },
                    saved_law: snapshot.root.join("preview.law").is_file(),
                    release,
                })
                .unwrap();
            let stop = loop {
                if let Err(reason) = work.checkpoint() {
                    break Err(reason);
                }
                match gate.recv_timeout(Duration::from_millis(2)) {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break work.checkpoint(),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                }
            };
            self.stops.send((snapshot.generation, stop)).unwrap();
            stop?;
            let diagnostics = snapshot
                .overlays
                .iter()
                .filter(|source| {
                    source.scope == OverlayScope::Root && source.path.ends_with("preview.law")
                })
                .map(|source| {
                    Diagnostic::in_file(
                        Code::ExportSymbolCollision,
                        &SourceFile::new(&source.path, source.text.as_ref()),
                        "fake saved-input finding",
                    )
                })
                .collect();
            Ok(DeepValidation {
                read_set: None,
                phases: vec![DeepPhaseOutcome {
                    phase: DeepPhase::PrepareProject,
                    diagnostics,
                    continuation: Vec::new(),
                    coverage: SourceCoverage::Partial("fake saved-input phase"),
                }],
                coverage: SourceCoverage::Partial("fake saved-input phase"),
            })
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let app = base.join("app");
    let dep = base.join("dep");
    let dep2 = base.join("dep2");
    let main_text = "fn main() do nil end\n";
    let law_text = "law identity(n :: Int) -> Int do n end\n";
    let helper_text = "pub fn identity(n :: Int) -> Int do n end\n";
    let helper_open = "pub fn identity(n :: Int) -> Int do n + 0 end\n";
    let manifest = "[package]\nname = \"app\"\nversion = \"0.1.0\"\n[dependencies]\ndep = { path = \"../dep\" }\n";
    for (root, name) in [(&app, "app"), (&dep, "dep"), (&dep2, "dep2")] {
        fs::create_dir(root).unwrap();
        fs::write(root.join("main.mpl"), main_text).unwrap();
        fs::write(
            root.join("mesh.toml"),
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n"),
        )
        .unwrap();
    }
    fs::write(app.join("mesh.toml"), manifest).unwrap();
    fs::write(dep2.join("util.mpl"), helper_text).unwrap();
    let lock = LockedPackage {
        name: "dep".into(),
        version: String::new(),
        source: "../dep".into(),
        revision: "local".into(),
        sha256: None,
    };
    // An ordinary lockfile reconciliation on disk, initially with no resolved entries.
    Lockfile::new(vec![]).write(&app.join("mesh.lock")).unwrap();
    let law_path = app.join("preview.law");
    let law = Url::from_file_path(&law_path).unwrap().to_string();
    let util = Url::from_file_path(dep2.join("util.mpl"))
        .unwrap()
        .to_string();
    let (starts, mut started) = tokio::sync::mpsc::unbounded_channel();
    let (stops, mut stopped) = tokio::sync::mpsc::unbounded_channel();
    let validator = Arc::new(Barrier { starts, stops });
    let mut client = Client::start_with(move |client| {
        mesh_lsp::server::MeshBackend::with_validators(client, None, Some(validator))
    });

    tokio::time::timeout(Duration::from_secs(15), async {
        let init = client
            .request("initialize", json!({"capabilities": {}}))
            .await;
        assert_eq!(
            init["capabilities"]["textDocumentSync"],
            json!({
                "openClose": true, "change": 1, "save": true
            })
        );
        client.notify("initialized", json!({})).await;
        open(&mut client, &law, 1, law_text).await;
        assert!(client.diagnostics(&law, 1).await.is_empty());
        let first = started.recv().await.unwrap();
        assert_eq!(first.snapshot.root, app);
        assert!(!first.saved_law);
        let epoch = first.snapshot.overlays[0].text_generation;
        assert_eq!(first.snapshot.overlays[0].text.as_ref(), law_text);
        fs::write(&law_path, law_text).unwrap();
        client
            .notify(
                "textDocument/didSave",
                json!({"textDocument": {"uri": law}}),
            )
            .await;
        assert_eq!(
            stopped.recv().await.unwrap(),
            (first.snapshot.generation, Err(WorkStopped::Cancelled))
        );

        let saved = started.recv().await.unwrap();
        assert_eq!(saved.snapshot.root, app);
        assert!(saved.saved_law);
        assert!(saved.snapshot.generation > first.snapshot.generation);
        let source = &saved.snapshot.overlays[0];
        assert_eq!(
            (source.version, source.text_generation, source.text.as_ref()),
            (1, epoch, law_text)
        );
        saved.release.send(()).unwrap();
        assert_eq!(
            stopped.recv().await.unwrap(),
            (saved.snapshot.generation, Ok(()))
        );
        let diagnostics = client.diagnostics(&law, 1).await;
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0]["code"], "E0108");

        fs::write(
            app.join("mesh.lock"),
            format!("{}\n", Lockfile::new(vec![lock]).to_string().unwrap()),
        )
        .unwrap();
        client.notify("workspace/didChangeWatchedFiles", json!({
            "changes": [{"uri": Url::from_file_path(app.join("mesh.lock")).unwrap(), "type": 2}]
        })).await;
        assert!(client.diagnostics(&law, 1).await.is_empty());
        let locked = started.recv().await.unwrap();
        assert_eq!(locked.snapshot.root, app);
        assert!(locked.snapshot.generation > saved.snapshot.generation);
        assert_eq!(locked.snapshot.overlays[0].text_generation, epoch);
        locked.release.send(()).unwrap();
        assert_eq!(
            stopped.recv().await.unwrap(),
            (locked.snapshot.generation, Ok(()))
        );
        assert_eq!(client.diagnostics(&law, 1).await[0]["code"], "E0108");

        open(&mut client, &util, 1, helper_open).await;
        assert!(client.diagnostics(&util, 1).await.is_empty());
        let opened = started.recv().await.unwrap();
        assert_eq!(opened.snapshot.root, dep2);
        opened.release.send(()).unwrap();
        assert_eq!(
            stopped.recv().await.unwrap(),
            (opened.snapshot.generation, Ok(()))
        );

        fs::write(
            app.join("mesh.toml"),
            format!("{manifest}dep2 = {{ path = \"../dep2\" }}\n"),
        )
        .unwrap();
        client.notify("workspace/didChangeWatchedFiles", json!({
            "changes": [{"uri": Url::from_file_path(app.join("mesh.toml")).unwrap(), "type": 2}]
        })).await;
        assert!(client.diagnostics(&law, 1).await.is_empty());
        let routed = started.recv().await.unwrap();
        assert_eq!(routed.snapshot.root, app);
        assert!(routed.snapshot.generation > locked.snapshot.generation);
        assert_eq!(
            routed.snapshot.dependency_roots,
            vec![dep.clone(), dep2.clone()]
        );
        assert!(routed.snapshot.dependency_roots_complete);
        let dependency = routed
            .snapshot
            .overlays
            .iter()
            .find(|source| source.uri.as_str() == util)
            .unwrap();
        assert_eq!(dependency.version, 1);
        assert_eq!(dependency.text.as_ref(), helper_open);
        assert_eq!(
            dependency.scope,
            OverlayScope::PathDependency {
                package_root: dep2.clone()
            }
        );
        routed.release.send(()).unwrap();
        assert_eq!(
            stopped.recv().await.unwrap(),
            (routed.snapshot.generation, Ok(()))
        );
        assert_eq!(client.diagnostics(&law, 1).await[0]["code"], "E0108");
        assert_eq!(
            fs::read_to_string(dep2.join("util.mpl")).unwrap(),
            helper_text
        );
        assert!(client.request("shutdown", json!(null)).await.is_null());
        assert!(started.try_recv().is_err());
        client.notify("exit", json!(null)).await;
    })
    .await
    .expect("ordinary save, lock and manifest routing and shutdown finish");
}

#[tokio::test]
async fn deep_phase_closed_file_and_manifest_anchor_publish_dedup_and_clear_on_close() {
    use mesh_common::{
        span::Span,
        work_control::{WorkControl, WorkStopped},
    };
    use mesh_diagnostics::{Code, Diagnostic, SourceFile};
    use mesh_lsp::{
        CapturedSource, CapturedSourceOrigin, DeepPhase, DeepPhaseOutcome, DeepReadSet,
        DeepSnapshot, DeepValidation, DeepValidator, OverlayScope, ProjectAnchor, SourceCoverage,
        SourceValidator, SourceWork, ValidationOutcome,
    };
    use mesh_pkg::frontend::Analysis;
    use mesh_pkg::lockfile::{LockedPackage, Lockfile};
    use std::{
        path::PathBuf,
        sync::{mpsc, Arc},
    };

    const MANIFEST: &str = "# proj 😀\n[package]\nname = \"app\"\nversion = \"0.1.0\"\n[dependencies]\ndep = { path = \"../dep\" }\n";
    const LAW: &str = "# note 😃\nlaw identity(n :: Int) -> Int do n end\n";
    const UPDATED: &str = "# note 😃\nlaw identity(n :: Int) -> Int do n + 0 end\n";
    const FLAGS: &str = "# note 😃\npub fn flags() -> Int do 1 end\n";
    const HELPER: &str = "# note 😃\npub fn helper() -> Int do 1 end\n";
    const COVERAGE: SourceCoverage = SourceCoverage::Partial("fake ordinary phase");
    struct Fast;
    impl SourceValidator for Fast {
        fn prepare(&self, _: &Analysis, _: &SourceWork) -> ValidationOutcome {
            ValidationOutcome {
                diagnostics: vec![],
                coverage: COVERAGE,
            }
        }
        fn law_syntax(&self, _: &SourceFile, _: &SourceWork) -> ValidationOutcome {
            ValidationOutcome {
                diagnostics: vec![],
                coverage: COVERAGE,
            }
        }
    }
    struct Barrier {
        starts: tokio::sync::mpsc::UnboundedSender<(u64, mpsc::Sender<()>)>,
        stops: tokio::sync::mpsc::UnboundedSender<(u64, Result<(), WorkStopped>)>,
        dep: PathBuf,
    }
    impl DeepValidator for Barrier {
        fn validate(
            &self,
            snapshot: &DeepSnapshot,
            work: &WorkControl<'_>,
        ) -> Result<DeepValidation, WorkStopped> {
            let (release, gate) = mpsc::channel();
            self.starts.send((snapshot.generation, release)).unwrap();
            let stop = loop {
                if let Err(reason) = work.checkpoint() {
                    break Err(reason);
                }
                match gate.recv_timeout(Duration::from_millis(2)) {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => break work.checkpoint(),
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                }
            };
            self.stops.send((snapshot.generation, stop)).unwrap();
            stop?;
            let flags_path = snapshot.root.join("flags.mpl");
            let law_path = snapshot.root.join("keep.law");
            let manifest_path = snapshot.root.join("mesh.toml");
            let helper_path = self.dep.join("helper.mpl");
            let mut sources: Vec<_> = snapshot
                .overlays
                .iter()
                .map(|source| CapturedSource {
                    path: source.path.clone(),
                    scope: source.scope.clone(),
                    origin: CapturedSourceOrigin::Overlay,
                    text: source.text.clone(),
                })
                .collect();
            for (path, scope, text) in [
                (flags_path.clone(), OverlayScope::Root, FLAGS),
                (manifest_path.clone(), OverlayScope::Root, MANIFEST),
                (
                    helper_path.clone(),
                    OverlayScope::PathDependency {
                        package_root: self.dep.clone(),
                    },
                    HELPER,
                ),
            ] {
                if !sources.iter().any(|source| source.path == path) {
                    sources.push(CapturedSource {
                        path,
                        scope,
                        origin: CapturedSourceOrigin::SavedDisk,
                        text: text.into(),
                    });
                }
            }
            let file = |path: &PathBuf| {
                let source = sources.iter().find(|source| &source.path == path).unwrap();
                SourceFile::new(&source.path, source.text.clone())
            };
            let flags = file(&flags_path);
            let law = file(&law_path);
            let helper = file(&helper_path);
            let span = Span::new(7, 11);
            let anchor = Diagnostic::new(Code::ArtifactEntryMissing, "fake manifest finding");
            let root =
                Diagnostic::in_file(Code::LawFalsified, &flags, "fake root finding").at(span, "");
            let written = Diagnostic::in_file(Code::LawFalsified, &law, "fake law finding")
                .at(span, "")
                .with_label_in(&flags, span, "root flags")
                .with_label_in(&helper, span, "dependency helper");
            Ok(DeepValidation {
                read_set: Some(DeepReadSet {
                    project_anchor: Some(ProjectAnchor::Manifest {
                        path: manifest_path,
                        text: MANIFEST.into(),
                    }),
                    sources,
                    revalidated: true,
                }),
                phases: vec![
                    DeepPhaseOutcome {
                        phase: DeepPhase::PrepareProject,
                        diagnostics: vec![anchor.clone(), root],
                        continuation: Vec::new(),
                        coverage: COVERAGE,
                    },
                    DeepPhaseOutcome {
                        phase: DeepPhase::StandaloneNativeVerify,
                        diagnostics: vec![anchor, written],
                        continuation: Vec::new(),
                        coverage: COVERAGE,
                    },
                ],
                coverage: COVERAGE,
            })
        }
    }

    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let app = base.join("app");
    let dep = base.join("dep");
    fs::create_dir(&app).unwrap();
    fs::create_dir(&dep).unwrap();
    fs::write(app.join("mesh.toml"), MANIFEST).unwrap();
    fs::write(
        dep.join("mesh.toml"),
        "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(app.join("main.mpl"), "fn main() do nil end\n").unwrap();
    fs::write(app.join("keep.law"), LAW).unwrap();
    fs::write(app.join("flags.mpl"), FLAGS).unwrap();
    fs::write(dep.join("helper.mpl"), HELPER).unwrap();
    Lockfile::new(vec![LockedPackage {
        name: "dep".into(),
        version: String::new(),
        source: "../dep".into(),
        revision: "local".into(),
        sha256: None,
    }])
    .write(&app.join("mesh.lock"))
    .unwrap();
    let uri = |path| Url::from_file_path(path).unwrap();
    let keep = uri(app.join("keep.law"));
    let flags = uri(app.join("flags.mpl"));
    let manifest = uri(app.join("mesh.toml"));
    let helper = uri(dep.join("helper.mpl"));
    let (starts, mut started) = tokio::sync::mpsc::unbounded_channel();
    let (stops, mut stopped) = tokio::sync::mpsc::unbounded_channel();
    let validator = Arc::new(Barrier { starts, stops, dep });
    let mut client = Client::start_with(move |client| {
        mesh_lsp::server::MeshBackend::with_validators(
            client,
            Some(Arc::new(Fast)),
            Some(validator),
        )
    });
    let range = json!({"start":{"line":0,"character":7},"end":{"line":0,"character":9}});
    // Fileless project findings share the foundation diagnostic anchor.
    let anchor_range = json!({"start":{"line":0,"character":0},"end":{"line":0,"character":0}});
    let check = |p: &Value, uri: &Url, version: Option<i32>, code: &str, range: &Value| {
        assert_eq!(p["uri"], uri.as_str());
        if let Some(version) = version {
            assert_eq!(p["version"], version);
        } else {
            assert!(p.get("version").is_none(), "{p}");
        }
        assert_eq!(p["diagnostics"].as_array().unwrap().len(), 1, "{p}");
        assert_eq!(p["diagnostics"][0]["code"], code);
        assert_eq!(&p["diagnostics"][0]["range"], range);
    };
    let clear = |p: &Value, uri: &Url, version: Option<i32>| {
        assert_eq!(p["uri"], uri.as_str());
        if let Some(version) = version {
            assert_eq!(p["version"], version);
        } else {
            assert!(p.get("version").is_none(), "{p}");
        }
        assert_eq!(p["diagnostics"], json!([]));
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        client
            .request("initialize", json!({"capabilities": {}}))
            .await;
        client.notify("initialized", json!({})).await;
        open(&mut client, keep.as_str(), 1, LAW).await;
        clear(&published(&mut client).await, &keep, Some(1));
        let (first, gate) = started.recv().await.unwrap();
        gate.send(()).unwrap();
        assert_eq!(stopped.recv().await.unwrap(), (first, Ok(())));
        check(&published(&mut client).await, &flags, None, "V0001", &range);
        let law = published(&mut client).await;
        check(&law, &keep, Some(1), "V0001", &range);
        let related = law["diagnostics"][0]["relatedInformation"]
            .as_array()
            .unwrap();
        assert_eq!(related.len(), 2);
        for (label, uri) in related.iter().zip([&flags, &helper]) {
            assert_eq!(label["location"]["uri"], uri.as_str());
            assert_eq!(label["location"]["range"], range);
        }
        check(
            &published(&mut client).await,
            &manifest,
            None,
            "B0302",
            &anchor_range,
        );

        // Opening a formerly closed primary invalidates the whole generation;
        // the open URI must wait for the versioned fast result, not a closed clear.
        open(&mut client, flags.as_str(), 1, FLAGS).await;
        clear(&published(&mut client).await, &keep, Some(1));
        clear(&published(&mut client).await, &manifest, None);
        clear(&published(&mut client).await, &flags, Some(1));
        let (second, _second_gate) = started.recv().await.unwrap();
        assert!(second > first);
        change(&mut client, keep.as_str(), 2, UPDATED).await;
        clear(&published(&mut client).await, &keep, Some(2));
        assert_eq!(
            stopped.recv().await.unwrap(),
            (second, Err(WorkStopped::Cancelled))
        );
        let (third, gate) = started.recv().await.unwrap();
        assert!(third > second);
        gate.send(()).unwrap();
        assert_eq!(stopped.recv().await.unwrap(), (third, Ok(())));
        check(
            &published(&mut client).await,
            &flags,
            Some(1),
            "V0001",
            &range,
        );
        check(
            &published(&mut client).await,
            &keep,
            Some(2),
            "V0001",
            &range,
        );
        check(
            &published(&mut client).await,
            &manifest,
            None,
            "B0302",
            &anchor_range,
        );

        // After the current generation republishes the manifest, an ordinary
        // edit clears that live anchor immediately, before the next barrier.
        // The previous mid-barrier edit could not repeat an already-sent clear.
        change(&mut client, keep.as_str(), 3, LAW).await;
        clear(&published(&mut client).await, &flags, Some(1));
        clear(&published(&mut client).await, &manifest, None);
        clear(&published(&mut client).await, &keep, Some(3));
        let (fourth, gate) = started.recv().await.unwrap();
        assert!(fourth > third);
        gate.send(()).unwrap();
        assert_eq!(stopped.recv().await.unwrap(), (fourth, Ok(())));
        check(
            &published(&mut client).await,
            &flags,
            Some(1),
            "V0001",
            &range,
        );
        check(
            &published(&mut client).await,
            &keep,
            Some(3),
            "V0001",
            &range,
        );
        check(
            &published(&mut client).await,
            &manifest,
            None,
            "B0302",
            &anchor_range,
        );

        client
            .notify(
                "textDocument/didClose",
                json!({"textDocument":{"uri":flags}}),
            )
            .await;
        clear(&published(&mut client).await, &flags, None);
        clear(&published(&mut client).await, &keep, Some(3));
        clear(&published(&mut client).await, &manifest, None);
        client
            .notify(
                "textDocument/didClose",
                json!({"textDocument":{"uri":keep}}),
            )
            .await;
        clear(&published(&mut client).await, &keep, None);
        assert!(client.request("shutdown", json!(null)).await.is_null());
        client.notify("exit", json!(null)).await;
    })
    .await
    .expect("ordinary phase publication and shutdown complete");
    assert_eq!(fs::read_to_string(app.join("keep.law")).unwrap(), LAW);
    assert_eq!(fs::read_to_string(app.join("flags.mpl")).unwrap(), FLAGS);
    assert_eq!(fs::read_to_string(app.join("mesh.toml")).unwrap(), MANIFEST);
}
