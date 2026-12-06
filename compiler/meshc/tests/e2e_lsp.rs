//! End-to-end JSON-RPC tests for `meshc lsp` against manifest-driven
//! override-entry projects.
//!
//! Proves that a real LSP process behaves correctly on:
//! - override-entry projects rooted by `mesh.toml` + `lib/start.mpl`
//! - clean and broken diagnostics publication over stdio JSON-RPC
//! - semantic provider requests that cross the project module graph
//! - document formatting through the shared formatter path
//! - signature help as an editor assist surface

#[path = "support/test_artifacts.rs"]
mod artifacts;

use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

const MESSAGE_TIMEOUT: Duration = Duration::from_secs(8);
/// The first message waits for the server to start too, which a host that
/// assesses each new process (macOS under cargo) can hold for seconds.
const FIRST_MESSAGE_TIMEOUT: Duration = Duration::from_secs(60);
const DEFAULT_ENTRYPOINT: &str = "main.mpl";

fn meshc_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_meshc"))
}

fn artifact_dir(test_name: &str) -> PathBuf {
    artifacts::artifact_dir("lsp", test_name)
}

fn file_uri(path: &Path) -> String {
    format!("file://{}", path.to_string_lossy())
}

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Err(format!(
            "File '{}' is missing a parent directory",
            path.display()
        ));
    };
    fs::create_dir_all(parent)
        .map_err(|error| format!("Failed to create '{}': {error}", parent.display()))?;
    fs::write(path, contents)
        .map_err(|error| format!("Failed to write '{}': {error}", path.display()))
}

fn validate_relative_fixture_path(path: &str) -> Result<(), String> {
    let path = Path::new(path);
    if path.is_absolute() {
        return Err(format!(
            "Fixture path '{}' must stay relative to the temp project root",
            path.display()
        ));
    }

    for component in path.components() {
        match component {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!(
                    "Fixture path '{}' escapes the temp project root",
                    path.display()
                ));
            }
            Component::CurDir | Component::Normal(_) => {}
        }
    }

    Ok(())
}

fn package_manifest(name: &str, entrypoint: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nentrypoint = \"{entrypoint}\"\n")
}

fn source_position(source: &str, needle: &str, occurrence: usize) -> (u64, u64) {
    let (byte_index, _) = source
        .match_indices(needle)
        .nth(occurrence)
        .unwrap_or_else(|| {
            panic!(
                "could not find occurrence {} of {:?} in source",
                occurrence, needle
            )
        });
    let prefix = &source[..byte_index];
    let line = prefix.bytes().filter(|byte| *byte == b'\n').count() as u64;
    let character = prefix
        .rsplit('\n')
        .next()
        .map(|segment| segment.chars().count())
        .unwrap_or_else(|| prefix.chars().count()) as u64;
    (line, character)
}

fn pretty_json(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

#[derive(Debug)]
struct OverrideProjectFixture {
    _tempdir: tempfile::TempDir,
    project_dir: PathBuf,
    entry_path: PathBuf,
    entry_uri: String,
    entry_source: String,
    nested_support_path: PathBuf,
    nested_support_uri: String,
    nested_support_source: String,
    artifacts: PathBuf,
}

struct OverrideProjectSpec<'a> {
    name: &'a str,
    manifest_entrypoint: &'a str,
    entry_path: &'a str,
    nested_support_path: &'a str,
    files: &'a [(&'a str, &'a str)],
}

fn write_override_project_fixture(
    test_name: &str,
    spec: &OverrideProjectSpec<'_>,
) -> Result<OverrideProjectFixture, String> {
    validate_relative_fixture_path(spec.manifest_entrypoint)?;
    validate_relative_fixture_path(spec.entry_path)?;
    validate_relative_fixture_path(spec.nested_support_path)?;

    let artifacts = artifact_dir(test_name);
    let tempdir =
        tempfile::tempdir().map_err(|error| format!("Failed to create temp dir: {error}"))?;
    let project_dir = tempdir.path().join(spec.name);
    fs::create_dir_all(&project_dir)
        .map_err(|error| format!("Failed to create '{}': {error}", project_dir.display()))?;

    write_file(
        &project_dir.join("mesh.toml"),
        &package_manifest(spec.name, spec.manifest_entrypoint),
    )?;

    for (relative_path, contents) in spec.files {
        validate_relative_fixture_path(relative_path)?;
        write_file(&project_dir.join(relative_path), contents)?;
    }

    let expected_entry = project_dir.join(spec.entry_path);
    if !expected_entry.is_file() {
        return Err(format!(
            "Fixture '{}' is missing expected executable entry '{}'; refusing to run a malformed acceptance project.",
            spec.name, spec.entry_path
        ));
    }

    let expected_nested_support = project_dir.join(spec.nested_support_path);
    if !expected_nested_support.is_file() {
        return Err(format!(
            "Fixture '{}' is missing nested support module '{}'; refusing to run a malformed acceptance project.",
            spec.name, spec.nested_support_path
        ));
    }

    artifacts::archive_directory_tree(&project_dir, &artifacts.join("project"));

    let project_dir = fs::canonicalize(&project_dir).map_err(|error| {
        format!(
            "Failed to canonicalize '{}': {error}",
            project_dir.display()
        )
    })?;
    let entry_path = fs::canonicalize(&expected_entry).map_err(|error| {
        format!(
            "Failed to canonicalize '{}': {error}",
            expected_entry.display()
        )
    })?;
    let nested_support_path = fs::canonicalize(&expected_nested_support).map_err(|error| {
        format!(
            "Failed to canonicalize '{}': {error}",
            expected_nested_support.display()
        )
    })?;
    let entry_source = fs::read_to_string(&entry_path)
        .map_err(|error| format!("Failed to read '{}': {error}", entry_path.display()))?;
    let nested_support_source = fs::read_to_string(&nested_support_path).map_err(|error| {
        format!(
            "Failed to read '{}': {error}",
            nested_support_path.display()
        )
    })?;

    artifacts::write_artifact(
        &artifacts.join("fixture-paths.txt"),
        format!(
            "project_dir: {}\nentry_path: {}\nnested_support_path: {}\n",
            project_dir.display(),
            entry_path.display(),
            nested_support_path.display()
        ),
    );

    Ok(OverrideProjectFixture {
        _tempdir: tempdir,
        project_dir,
        entry_uri: file_uri(&entry_path),
        entry_path,
        entry_source,
        nested_support_uri: file_uri(&nested_support_path),
        nested_support_path,
        nested_support_source,
        artifacts,
    })
}

fn override_only_nested_fixture(test_name: &str) -> Result<OverrideProjectFixture, String> {
    let spec = OverrideProjectSpec {
        name: "override-entry-lsp-project",
        manifest_entrypoint: "lib/start.mpl",
        entry_path: "lib/start.mpl",
        nested_support_path: "lib/support/message.mpl",
        files: &[
            (
                "lib/start.mpl",
                "from Lib.Support.Message import message\n\nfn main() do\n  let rendered = message()\n  println(\"proof=#{rendered}\")\nend\n",
            ),
            (
                "lib/support/message.mpl",
                "pub fn message() -> String do\n  \"nested-support\"\nend\n",
            ),
        ],
    };

    write_override_project_fixture(test_name, &spec)
}

fn override_precedence_nested_fixture(test_name: &str) -> Result<OverrideProjectFixture, String> {
    let spec = OverrideProjectSpec {
        name: "override-precedence-lsp-project",
        manifest_entrypoint: "lib/start.mpl",
        entry_path: "lib/start.mpl",
        nested_support_path: "lib/support/message.mpl",
        files: &[
            (
                DEFAULT_ENTRYPOINT,
                "fn main() do\n  println(\"default-root-main\")\nend\n",
            ),
            (
                "lib/start.mpl",
                "from Lib.Support.Message import message\n\nfn main() do\n  println(message())\nend\n",
            ),
            (
                "lib/support/message.mpl",
                "pub fn message() -> String do\n  \"override-precedence\"\nend\n",
            ),
        ],
    };

    write_override_project_fixture(test_name, &spec)
}

fn read_json_rpc_message(reader: &mut impl BufRead) -> Result<Option<Value>, String> {
    let mut content_length = None;

    loop {
        let mut line = String::new();
        let bytes = reader
            .read_line(&mut line)
            .map_err(|error| format!("failed to read JSON-RPC header: {error}"))?;
        if bytes == 0 {
            return Ok(None);
        }
        if line == "\r\n" {
            break;
        }
        if let Some(value) = line.strip_prefix("Content-Length:") {
            let parsed = value.trim().parse::<usize>().map_err(|error| {
                format!("invalid JSON-RPC Content-Length header {line:?}: {error}")
            })?;
            content_length = Some(parsed);
        }
    }

    let len = content_length.ok_or_else(|| "missing JSON-RPC Content-Length header".to_string())?;
    let mut body = vec![0; len];
    reader
        .read_exact(&mut body)
        .map_err(|error| format!("failed to read JSON-RPC body (len={len}): {error}"))?;
    serde_json::from_slice(&body).map(Some).map_err(|error| {
        format!(
            "failed to parse JSON-RPC body as JSON: {error}; raw body: {}",
            String::from_utf8_lossy(&body)
        )
    })
}

enum LspEvent {
    Message(Value),
    ReadError(String),
}

struct LspSession {
    child: Child,
    stdin: ChildStdin,
    rx: mpsc::Receiver<LspEvent>,
    pending: VecDeque<Value>,
    stderr: Arc<Mutex<String>>,
    trace: Arc<Mutex<Vec<String>>>,
    artifacts: PathBuf,
    session_label: String,
    next_id: u64,
    /// Whether the server has said anything yet.
    started: bool,
}

impl LspSession {
    fn new(cwd: &Path, artifacts: PathBuf, session_label: &str) -> Self {
        let mut child = Command::new(meshc_bin())
            .current_dir(cwd)
            .arg("lsp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|error| {
                panic!(
                    "failed to spawn meshc lsp in {} (artifacts: {}): {error}",
                    cwd.display(),
                    artifacts.display()
                )
            });

        let stdin = child.stdin.take().expect("meshc lsp stdin should be piped");
        let stdout = child
            .stdout
            .take()
            .expect("meshc lsp stdout should be piped");
        let stderr_reader = child
            .stderr
            .take()
            .expect("meshc lsp stderr should be piped");

        let trace = Arc::new(Mutex::new(Vec::new()));
        let stdout_trace = Arc::clone(&trace);
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                match read_json_rpc_message(&mut reader) {
                    Ok(Some(message)) => {
                        stdout_trace
                            .lock()
                            .unwrap()
                            .push(format!("<<< {}", pretty_json(&message)));
                        if tx.send(LspEvent::Message(message)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        stdout_trace
                            .lock()
                            .unwrap()
                            .push(format!("!!! stdout read error: {error}"));
                        let _ = tx.send(LspEvent::ReadError(error));
                        break;
                    }
                }
            }
        });

        let stderr = Arc::new(Mutex::new(String::new()));
        let stderr_capture = Arc::clone(&stderr);
        thread::spawn(move || {
            let mut reader = BufReader::new(stderr_reader);
            loop {
                let mut line = String::new();
                match reader.read_line(&mut line) {
                    Ok(0) => break,
                    Ok(_) => stderr_capture.lock().unwrap().push_str(&line),
                    Err(error) => {
                        stderr_capture
                            .lock()
                            .unwrap()
                            .push_str(&format!("[stderr read error] {error}\n"));
                        break;
                    }
                }
            }
        });

        Self {
            child,
            stdin,
            rx,
            pending: VecDeque::new(),
            stderr,
            trace,
            artifacts,
            session_label: session_label.to_string(),
            next_id: 1,
            started: false,
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }));

        self.recv_response(id, method)
    }

    fn request_without_params(&mut self, method: &str) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
        }));

        self.recv_response(id, method)
    }

    fn recv_response(&mut self, id: u64, method: &str) -> Value {
        let response = self.recv_matching(&format!("response for {method}"), |message| {
            message.get("id").and_then(Value::as_u64) == Some(id)
        });

        if let Some(error) = response.get("error") {
            self.persist_observability();
            panic!(
                "{method} returned JSON-RPC error: {}\n{}",
                error,
                self.failure_context(&format!("response for {method}"))
            );
        }

        response
    }

    fn notify(&mut self, method: &str, params: Value) {
        self.send(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }));
    }

    fn send(&mut self, message: &Value) {
        self.trace
            .lock()
            .unwrap()
            .push(format!(">>> {}", pretty_json(message)));

        let body = serde_json::to_vec(message).expect("JSON-RPC payload should serialize");
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        self.stdin
            .write_all(header.as_bytes())
            .expect("failed to write JSON-RPC header");
        self.stdin
            .write_all(&body)
            .expect("failed to write JSON-RPC body");
        self.stdin.flush().expect("failed to flush JSON-RPC body");
    }

    fn recv_matching<F>(&mut self, label: &str, mut predicate: F) -> Value
    where
        F: FnMut(&Value) -> bool,
    {
        if let Some(index) = self.pending.iter().position(&mut predicate) {
            return self
                .pending
                .remove(index)
                .expect("pending index should exist");
        }

        let timeout = if self.started {
            MESSAGE_TIMEOUT
        } else {
            FIRST_MESSAGE_TIMEOUT
        };
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or_else(|| Duration::from_millis(0));
            if remaining.is_zero() {
                self.persist_observability();
                panic!(
                    "timed out waiting for {label}\n{}",
                    self.failure_context(label)
                );
            }

            match self.rx.recv_timeout(remaining) {
                Ok(LspEvent::Message(message)) => {
                    self.started = true;
                    if predicate(&message) {
                        return message;
                    }
                    self.pending.push_back(message);
                }
                Ok(LspEvent::ReadError(error)) => {
                    self.persist_observability();
                    panic!(
                        "meshc lsp emitted malformed JSON-RPC while waiting for {label}: {error}\n{}",
                        self.failure_context(label)
                    );
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    self.persist_observability();
                    panic!(
                        "timed out waiting for {label}\n{}",
                        self.failure_context(label)
                    );
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    self.persist_observability();
                    panic!(
                        "meshc lsp stdout disconnected while waiting for {label}\n{}",
                        self.failure_context(label)
                    );
                }
            }
        }
    }

    fn wait_for_diagnostics(&mut self, uri: &str, phase: &str) -> Vec<Value> {
        let label = format!("publishDiagnostics for {uri} during {phase}");
        let message = self.recv_matching(&label, |value| {
            value.get("method").and_then(Value::as_str) == Some("textDocument/publishDiagnostics")
                && value
                    .get("params")
                    .and_then(|params| params.get("uri"))
                    .and_then(Value::as_str)
                    == Some(uri)
        });

        let diagnostics = if let Some(diagnostics) = message
            .get("params")
            .and_then(|params| params.get("diagnostics"))
            .and_then(Value::as_array)
            .cloned()
        {
            diagnostics
        } else {
            self.persist_observability();
            panic!(
                "publishDiagnostics for {uri} during {phase} did not include a diagnostics array; raw message: {}\n{}",
                pretty_json(&message),
                self.failure_context(&label)
            );
        };

        println!(
            "[e2e_lsp] phase={phase} uri={uri} diagnostics={}",
            diagnostics.len()
        );
        diagnostics
    }

    fn diagnostics_at(&mut self, uri: &str, version: Option<i32>, phase: &str) -> Vec<Value> {
        let message = self.recv_matching(phase, |m| {
            m["method"] == "textDocument/publishDiagnostics"
                && m["params"]["uri"] == uri
                && m["params"]["version"] == json!(version)
        });
        message["params"]["diagnostics"].as_array().unwrap().clone()
    }

    fn stderr_output(&self) -> String {
        self.stderr.lock().unwrap().clone()
    }

    fn trace_output(&self) -> String {
        let trace = self.trace.lock().unwrap();
        if trace.is_empty() {
            "<empty trace>".to_string()
        } else {
            trace.join("\n")
        }
    }

    fn child_status_line(&mut self) -> String {
        match self.child.try_wait() {
            Ok(Some(status)) => format!("child_status: {:?}", status.code()),
            Ok(None) => "child_status: still running".to_string(),
            Err(error) => format!("child_status: unavailable ({error})"),
        }
    }

    fn persist_observability(&self) {
        artifacts::write_artifact(
            &self
                .artifacts
                .join(format!("{}.trace.log", self.session_label)),
            self.trace_output(),
        );
        artifacts::write_artifact(
            &self
                .artifacts
                .join(format!("{}.stderr.log", self.session_label)),
            self.stderr_output(),
        );
    }

    fn failure_context(&mut self, label: &str) -> String {
        let artifacts = self.artifacts.display().to_string();
        let child_status = self.child_status_line();
        let pending = format!("{:?}", self.pending);
        let stderr = self.stderr_output();
        let trace = self.trace_output();

        format!(
            "phase: {label}\nartifacts: {artifacts}\n{child_status}\npending messages: {pending}\nstderr:\n{stderr}\ntrace:\n{trace}"
        )
    }
}

impl LspSession {
    /// Say `exit`, as an editor does, with stdin left open: whether the
    /// server then ends within `within`.
    fn exits_within(&mut self, within: Duration) -> bool {
        // Not `notify`, which panics on a failed write: the server may be gone.
        let body = json!({"jsonrpc": "2.0", "method": "exit"}).to_string();
        let _ = write!(self.stdin, "Content-Length: {}\r\n\r\n{body}", body.len());
        let _ = self.stdin.flush();
        let deadline = Instant::now() + within;
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }
}

impl Drop for LspSession {
    /// Ask the server to exit, so it ends normally (and a
    /// coverage-instrumented build writes what it recorded); kill it only if
    /// it has not ended within a few seconds.
    fn drop(&mut self) {
        self.exits_within(Duration::from_secs(5));
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.persist_observability();
    }
}

#[test]
fn override_entry_fixture_rejects_missing_configured_entry_file() {
    let spec = OverrideProjectSpec {
        name: "broken-override-entry-lsp-project",
        manifest_entrypoint: "lib/start.mpl",
        entry_path: "lib/start.mpl",
        nested_support_path: "lib/support/message.mpl",
        files: &[(
            "lib/support/message.mpl",
            "pub fn message() -> String do\n  \"nested-support\"\nend\n",
        )],
    };

    let error = write_override_project_fixture("fixture-missing-entry", &spec)
        .expect_err("fixture writer should reject a missing override entry file");

    assert!(error.contains("lib/start.mpl"), "unexpected error: {error}");
    assert!(
        error.contains("malformed acceptance project"),
        "unexpected error: {error}"
    );
}

#[test]
fn override_entry_fixture_rejects_invalid_relative_paths() {
    let spec = OverrideProjectSpec {
        name: "invalid-relative-path-lsp-project",
        manifest_entrypoint: "lib/start.mpl",
        entry_path: "lib/start.mpl",
        nested_support_path: "../escape/support.mpl",
        files: &[(
            "lib/start.mpl",
            "fn main() do\n  println(\"invalid\")\nend\n",
        )],
    };

    let error = write_override_project_fixture("fixture-invalid-relative-path", &spec)
        .expect_err("fixture writer should reject paths that escape the temp project root");

    assert!(error.contains("escapes the temp project root"), "{error}");
}

#[test]
fn override_entry_fixture_supports_override_precedence_layout() {
    let fixture = override_precedence_nested_fixture("fixture-override-precedence")
        .expect("override-precedence fixture should materialize cleanly");

    assert!(
        fixture.project_dir.join(DEFAULT_ENTRYPOINT).is_file(),
        "override-precedence fixture should keep a root main.mpl for the precedence boundary"
    );
    assert!(
        fixture.entry_path.is_file(),
        "override-precedence fixture should keep the manifest-selected entry file"
    );
    assert!(
        fixture.nested_support_path.is_file(),
        "override-precedence fixture should keep the nested support module"
    );
}

#[test]
fn read_json_rpc_message_rejects_malformed_payload() {
    let body = "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":";
    let framed = format!("Content-Length: {}\r\n\r\n{}", body.len(), body);
    let mut cursor = std::io::Cursor::new(framed.into_bytes());

    let error = read_json_rpc_message(&mut cursor)
        .expect_err("malformed JSON-RPC payloads should fail instead of being treated as EOF");

    assert!(
        error.contains("failed to parse JSON-RPC body as JSON"),
        "unexpected parser error: {error}"
    );
}

#[test]
fn lsp_json_rpc_override_entry_flow() {
    let fixture = override_only_nested_fixture("override-entry-flow")
        .unwrap_or_else(|error| panic!("override-entry fixture should materialize: {error}"));
    let message_call = "message()";
    let (message_call_line, message_call_character) =
        source_position(&fixture.entry_source, message_call, 0);

    let mut session = LspSession::new(
        &fixture.project_dir,
        fixture.artifacts.clone(),
        "override-entry",
    );

    let initialize = session.request(
        "initialize",
        json!({
            "processId": Value::Null,
            "rootUri": file_uri(&fixture.project_dir),
            "capabilities": {},
        }),
    );
    assert_eq!(
        initialize["result"]["capabilities"]["hoverProvider"].as_bool(),
        Some(true),
        "initialize should advertise hover support for override-entry projects: {initialize:?}"
    );

    session.notify("initialized", json!({}));

    println!(
        "[e2e_lsp] phase=override-entry didOpen uri={} path={}",
        fixture.entry_uri,
        fixture.entry_path.display()
    );
    session.notify(
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": fixture.entry_uri,
                "languageId": "mesh",
                "version": 1,
                "text": fixture.entry_source,
            }
        }),
    );
    let entry_diagnostics =
        session.wait_for_diagnostics(&fixture.entry_uri, "override-entry didOpen entry");
    assert!(
        entry_diagnostics.is_empty(),
        "override-entry entry file should open cleanly through live JSON-RPC, got diagnostics: {:?}\nartifacts: {}",
        entry_diagnostics,
        fixture.artifacts.display()
    );

    println!(
        "[e2e_lsp] phase=override-entry didOpen uri={} path={}",
        fixture.nested_support_uri,
        fixture.nested_support_path.display()
    );
    session.notify(
        "textDocument/didOpen",
        json!({
            "textDocument": {
                "uri": fixture.nested_support_uri,
                "languageId": "mesh",
                "version": 1,
                "text": fixture.nested_support_source,
            }
        }),
    );
    let support_diagnostics = session.wait_for_diagnostics(
        &fixture.nested_support_uri,
        "override-entry didOpen nested support",
    );
    assert!(
        support_diagnostics.is_empty(),
        "override-entry nested support file should open cleanly through live JSON-RPC, got diagnostics: {:?}\nartifacts: {}",
        support_diagnostics,
        fixture.artifacts.display()
    );

    let hover = session.request(
        "textDocument/hover",
        json!({
            "textDocument": { "uri": fixture.entry_uri },
            "position": {
                "line": message_call_line,
                "character": message_call_character,
            },
        }),
    );
    println!(
        "[e2e_lsp] phase=override-entry provider=hover uri={} response={}",
        fixture.entry_uri,
        pretty_json(&hover)
    );
    let hover_contents = hover["result"]["contents"]["value"]
        .as_str()
        .unwrap_or_default();
    assert!(
        hover.get("result").is_some() && !hover_contents.is_empty(),
        "override-entry hover should return type information for the imported nested helper, got: {}\nartifacts: {}",
        pretty_json(&hover),
        fixture.artifacts.display()
    );
    assert!(
        hover_contents.contains("String"),
        "override-entry hover should prove nested import typing instead of falling back to empty local analysis, got: {}\nartifacts: {}",
        pretty_json(&hover),
        fixture.artifacts.display()
    );

    let shutdown = session.request_without_params("shutdown");
    assert!(
        shutdown.get("result").is_some(),
        "shutdown should return a JSON-RPC result for override-entry flow, got: {shutdown:?}"
    );
    // It kept reading stdin after `exit` until the client closed it.
    assert!(
        session.exits_within(Duration::from_secs(5)),
        "the server should end when told to exit\n{}",
        session.failure_context("exit")
    );
}

#[test]
fn lsp_build_declaration_diagnostics_follow_overlay() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let manifest = package_manifest("declaration-diagnostics", "main.mpl");
    let main = "@export(\"editor_echo\")\npub fn first(request :: Bytes) -> Bytes ! String do\n  Ok(request)\nend\nfn main() do nil end\n";
    let helper = "@export(\"editor_other\")\npub fn second(request :: Bytes) -> Bytes ! String do\n  Ok(request)\nend\n";
    let duplicate = helper.replace("editor_other", "editor_echo");
    write_file(&root.join("mesh.toml"), &manifest).unwrap();
    write_file(&root.join("main.mpl"), main).unwrap();
    write_file(&root.join("helper.mpl"), &duplicate).unwrap();
    let build = Command::new(meshc_bin())
        .args(["build", "--json"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(!build.status.success());
    let cli: Value = serde_json::from_slice(&build.stderr).unwrap();
    assert_eq!(cli["code"], "E0108");
    write_file(&root.join("helper.mpl"), helper).unwrap();

    let main_uri = file_uri(&root.join("main.mpl"));
    let helper_uri = file_uri(&root.join("helper.mpl"));
    let mut session = LspSession::new(
        &root,
        artifact_dir("build-declaration-overlay"),
        "declarations",
    );
    session.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&root), "capabilities": {}}),
    );
    session.notify("initialized", json!({}));
    session.notify("textDocument/didOpen", json!({"textDocument": {"uri": main_uri, "languageId": "mesh", "version": 1, "text": main}}));
    assert!(session
        .diagnostics_at(&main_uri, Some(1), "clean entry")
        .is_empty());
    session.notify("textDocument/didOpen", json!({"textDocument": {"uri": helper_uri, "languageId": "mesh", "version": 1, "text": helper}}));
    assert!(session
        .diagnostics_at(&helper_uri, Some(1), "clean helper")
        .is_empty());
    session.notify("textDocument/didChange", json!({"textDocument": {"uri": helper_uri, "version": 2}, "contentChanges": [{"text": duplicate}]}));
    let diagnostics = session.diagnostics_at(&main_uri, Some(1), "unsaved duplicate");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    let editor = &diagnostics[0];
    assert_eq!(editor["code"], cli["code"]);
    assert!(editor["message"]
        .as_str()
        .unwrap()
        .starts_with(cli["message"].as_str().unwrap()));
    assert_eq!(editor["range"]["start"], json!({"line": 0, "character": 0}));
    assert_eq!(
        editor["relatedInformation"][0]["location"]["uri"],
        helper_uri
    );
    session.notify("textDocument/didChange", json!({"textDocument": {"uri": helper_uri, "version": 3}, "contentChanges": [{"text": helper}]}));
    assert!(session
        .diagnostics_at(&main_uri, Some(1), "restored declaration")
        .is_empty());
    assert_eq!(fs::read_to_string(root.join("helper.mpl")).unwrap(), helper);
    // Several ordinary typing updates may supersede a preparation scan. The
    // final generation must publish the clean text, not a stale duplicate.
    for version in 4..=9 {
        let text = if version % 2 == 0 {
            duplicate.as_str()
        } else {
            helper
        };
        session.notify("textDocument/didChange", json!({"textDocument": {"uri": helper_uri, "version": version}, "contentChanges": [{"text": text}]}));
    }
    let latest = session.recv_matching("latest overlay version", |m| {
        m["method"] == "textDocument/publishDiagnostics"
            && m["params"]["uri"] == helper_uri
            && m["params"]["version"] == 9
    });
    assert_eq!(latest["params"]["diagnostics"], json!([]));
    let messages_before_latest = session.pending.len();
    // Verify the actual diagnostic URI with a distinct current editor
    // version, not just the clean helper which never owned the collision.
    session.notify("textDocument/didChange", json!({"textDocument": {"uri": main_uri, "version": 2}, "contentChanges": [{"text": main}]}));
    assert!(session
        .diagnostics_at(&main_uri, Some(2), "current entry after burst")
        .is_empty());
    assert!(
        session
            .pending
            .iter()
            .skip(messages_before_latest)
            .all(|m| {
                m["method"] != "textDocument/publishDiagnostics"
                    || m["params"]["uri"] != main_uri
                    || m["params"]["diagnostics"]
                        .as_array()
                        .is_some_and(|ds| ds.iter().all(|d| d["code"] != "E0108"))
            }),
        "stale collision arrived after the final helper generation"
    );
    let hover = session.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": helper_uri}, "position": {"line": 2, "character": 5}}),
    );
    assert!(hover["result"].is_object(), "{hover:?}");
    session.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": helper_uri}}),
    );
    // Close the overlay and let a saved, closed module change. The current
    // project owner must recheck from disk when the watcher reports it.
    session.recv_matching("entry after helper close", |m| {
        m["method"] == "textDocument/publishDiagnostics"
            && m["params"]["uri"] == main_uri
            && m["params"]["version"] == 2
            && m["params"]["diagnostics"] == json!([])
    });
    write_file(&root.join("helper.mpl"), &duplicate).unwrap();
    session.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": helper_uri, "type": 2}]}),
    );
    let saved = session.recv_matching("saved closed module collision", |m| {
        m["method"] == "textDocument/publishDiagnostics"
            && m["params"]["uri"] == main_uri
            && m["params"]["version"] == 2
            && m["params"]["diagnostics"]
                .as_array()
                .is_some_and(|ds| ds.iter().any(|d| d["code"] == "E0108"))
    });
    assert_eq!(saved["params"]["diagnostics"][0]["code"], "E0108");
    write_file(&root.join("helper.mpl"), helper).unwrap();
    session.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": helper_uri, "type": 2}]}),
    );
    assert!(session
        .diagnostics_at(&main_uri, Some(2), "saved repair")
        .is_empty());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
}

#[test]
fn lsp_law_only_open_reports_incomplete_coverage_without_mesh_queries() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    write_file(
        &root.join("mesh.toml"),
        &package_manifest("editor-law-syntax", "main.mpl"),
    )
    .unwrap();
    write_file(&root.join("main.mpl"), "fn main() do nil end\n").unwrap();
    let path = root.join("identity.law");
    let mut session = LspSession::new(&root, artifact_dir("law-only-syntax"), "law-only");
    session.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&root), "capabilities": {}}),
    );
    session.notify("initialized", json!({}));
    let logic = "logic\ntheorem reflexive(n :: Nat) do n == n end\nproof reflexive do refl end\n";
    let result = "from Helper import identity\nlaw identity(n :: Int) -> Int do n end\n";
    write_file(
        &root.join("helper.mpl"),
        "pub fn identity(n :: Int) -> Int do n end\n",
    )
    .unwrap();
    for (uri, language, valid, broken, code) in [
        (
            file_uri(&path),
            "mesh-law",
            logic,
            "logic\ntheorem reflexive(n :: Nat) do n == n\n",
            "P0301",
        ),
        (
            "untitled:Untitled-1".to_string(),
            "mesh-law",
            result,
            "from Helper import identity\nlaw identity(n :: Int) -> Int do n\n",
            "P0201",
        ),
        (
            file_uri(&root.join("draft.txt")),
            "mesh-law",
            result,
            "from Helper import identity\nlaw identity(n :: Int) -> Int do n\n",
            "P0201",
        ),
    ] {
        session.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": language, "version": 1, "text": broken}}));
        let diagnostics = session.diagnostics_at(&uri, Some(1), "written law syntax error");
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        assert_eq!(diagnostics[0]["code"], code);
        let notice = session.recv_matching("law coverage notice", |m| {
            m["method"] == "window/logMessage"
                && m["params"]["message"].as_str().is_some_and(|text| {
                    text.starts_with(&uri)
                        && text.contains(
                            "Standalone law discovery, binding and native verification not run",
                        )
                })
        });
        assert!(notice["params"]["message"]
            .as_str()
            .unwrap()
            .contains("Written law syntax checked"));
        session.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": valid}]}));
        assert!(session
            .diagnostics_at(&uri, Some(2), "written law syntax repaired")
            .is_empty());
        let hover = session.request(
            "textDocument/hover",
            json!({"textDocument": {"uri": uri}, "position": {"line": 1, "character": 8}}),
        );
        assert!(hover["result"].is_null());
        let format = session.request(
            "textDocument/formatting",
            json!({"textDocument": {"uri": uri}, "options": {"tabSize": 2, "insertSpaces": true}}),
        );
        assert!(format["result"].is_null());
        session.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": 3}, "contentChanges": [{"text": broken}]}));
        let diagnostics = session.diagnostics_at(&uri, Some(3), "written law syntax error again");
        assert_eq!(diagnostics[0]["code"], code);
        session.notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": uri}}),
        );
        assert!(session
            .diagnostics_at(&uri, None, "law close clear")
            .is_empty());
        assert!(!session
            .pending
            .iter()
            .any(|m| m["method"] == "window/logMessage"
                && m["params"]["message"]
                    .as_str()
                    .is_some_and(|text| text.starts_with(&uri))));
    }
    assert!(!path.exists());
    assert!(!root.join("draft.txt").exists());
}

#[test]
fn lsp_fileless_cluster_diagnostic_uses_manifest_and_clears() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let manifest = root.join("mesh.toml");
    write_file(
        &manifest,
        &package_manifest("editor-route-counts", "main.mpl"),
    )
    .unwrap();
    let handler =
        "pub fn handle(_req :: Request) -> Response do\n  HTTP.response(200, \"ok\")\nend\n";
    let main = "from Handler import handle\nfn main() do\n  let _ = HTTP.router() |> HTTP.on_get(\"/one\", HTTP.clustered(2, handle))\nend\n";
    let router = "from Handler import handle\npub fn build() do\n  HTTP.router() |> HTTP.on_get(\"/two\", HTTP.clustered(3, handle))\nend\n";
    let fixed = main.replace("HTTP.clustered(2, handle)", "HTTP.clustered(3, handle)");
    let path = root.join("main.mpl");
    write_file(&path, main).unwrap();
    write_file(&root.join("handler.mpl"), handler).unwrap();
    write_file(&root.join("router.mpl"), router).unwrap();
    let cli = Command::new(meshc_bin())
        .args(["build", "--json"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(!cli.status.success());
    let stderr = String::from_utf8_lossy(&cli.stderr);
    assert!(
        stderr
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|d| d["code"] == "CFG0001"),
        "{stderr}"
    );
    let uri = file_uri(&path);
    let manifest_uri = file_uri(&manifest);
    let mut session = LspSession::new(&root, artifact_dir("cluster-manifest-anchor"), "cluster");
    session.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&root), "capabilities": {}}),
    );
    session.notify("initialized", json!({}));
    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "mesh", "version": 1, "text": main}}),
    );
    let diagnostics =
        session.diagnostics_at(&manifest_uri, None, "fileless preparation diagnostic");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "CFG0001");
    assert_eq!(
        diagnostics[0]["range"],
        json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}})
    );
    session.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": fixed}]}),
    );
    assert!(session
        .diagnostics_at(&manifest_uri, None, "fileless preparation repair")
        .is_empty());
    session.diagnostics_at(&uri, Some(2), "current source version");
    session.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 3}, "contentChanges": [{"text": main}]}),
    );
    assert_eq!(
        session.diagnostics_at(&manifest_uri, None, "fileless preparation restored")[0]["code"],
        "CFG0001"
    );
    session.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": uri}}),
    );
    assert!(session
        .diagnostics_at(&manifest_uri, None, "last owner close clear")
        .is_empty());
    assert_eq!(fs::read_to_string(&path).unwrap(), main);
}

#[test]
fn lsp_test_declaration_diagnostics_use_written_source() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    write_file(
        &root.join("mesh.toml"),
        &package_manifest("editor-test-declarations", "main.mpl"),
    )
    .unwrap();
    write_file(&root.join("main.mpl"), "fn main() do nil end\n").unwrap();
    let helper = "@export(\"editor_echo\")\npub fn first(request :: Bytes) -> Bytes ! String do\n  Ok(request)\nend\n";
    write_file(&root.join("helper.mpl"), helper).unwrap();
    let test = "describe(\"math\") do\n  test(\"identity\") do\n    assert(true)\n  end\nend\n\n@export(\"editor_echo\")\npub fn second(request :: Bytes) -> Bytes ! String do\n  Ok(request)\nend\n";
    let test_path = root.join("example.test.mpl");
    write_file(&test_path, test).unwrap();
    let uri = file_uri(&test_path);
    let helper_uri = file_uri(&root.join("helper.mpl"));
    let mut session = LspSession::new(
        &root,
        artifact_dir("test-declaration-map"),
        "test-declarations",
    );
    session.request(
        "initialize",
        json!({"processId": null, "rootUri": file_uri(&root), "capabilities": {}}),
    );
    session.notify("initialized", json!({}));
    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "mesh", "version": 1, "text": test}}),
    );
    let message = session.recv_matching("test declaration collision", |m| {
        m["method"] == "textDocument/publishDiagnostics"
            && m["params"]["diagnostics"]
                .as_array()
                .is_some_and(|ds| ds.iter().any(|d| d["code"] == "E0108"))
    });
    let diagnostic = message["params"]["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["code"] == "E0108")
        .unwrap();
    let expected = json!({"line": 6, "character": 0});
    // The declaration order may place either copy first. Whichever label
    // points to the generated entry must be relocated to the written test.
    if message["params"]["uri"] == uri {
        assert_eq!(diagnostic["range"]["start"], expected);
        assert_eq!(
            diagnostic["relatedInformation"][0]["location"]["uri"],
            helper_uri
        );
    } else {
        assert_eq!(message["params"]["uri"], helper_uri);
        assert_eq!(diagnostic["relatedInformation"][0]["location"]["uri"], uri);
        assert_eq!(
            diagnostic["relatedInformation"][0]["location"]["range"]["start"],
            expected
        );
    }
    assert_eq!(fs::read_to_string(&test_path).unwrap(), test);
}

#[test]
fn lsp_law_only_project_captures_frozen_inputs_and_reports_incomplete_coverage() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let manifest = package_manifest("editor-deep-overlay", "main.mpl");
    let main = "fn main() do nil end\n";
    let helper = "pub fn identity(n :: Int) -> Int do n end\n";
    let law = "from Helper import identity\nlaw identity(n :: Int) -> Int do n end\n";
    for (path, text) in [
        ("mesh.toml", manifest.as_str()),
        ("main.mpl", main),
        ("helper.mpl", helper),
        ("identity.law", law),
    ] {
        write_file(&root.join(path), text).unwrap();
    }
    let uri = file_uri(&root.join("identity.law"));
    let mut session = LspSession::new(&root, artifact_dir("deep-overlay"), "deep-overlay");
    session.request("initialize", json!({"capabilities": {}}));
    session.notify("initialized", json!({}));
    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "mesh-law", "version": 1, "text": law}}),
    );
    assert!(session
        .diagnostics_at(&uri, Some(1), "immediate law syntax")
        .is_empty());
    let deep_notice = |session: &mut LspSession| {
        let notice = session.recv_matching("deep overlay coverage", |message| {
            message["method"] == "window/logMessage"
                && message["params"]["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("deep generation"))
        });
        let message = notice["params"]["message"].as_str().unwrap();
        assert!(message.starts_with(root.to_str().unwrap()));
        assert!(message.contains("Deep diagnostics incomplete: frozen original-entry file modules registered and source and law inputs revalidated; parsing, graph linking, type checking, MIR and native proof checks not run."));
        message.to_string()
    };
    let first = deep_notice(&mut session);
    let changed_helper = "pub fn identity(n :: Int) -> Int do n + 0 end\n";
    write_file(&root.join("helper.mpl"), changed_helper).unwrap();
    session.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": file_uri(&root.join("helper.mpl")), "type": 2}]}),
    );
    let next = deep_notice(&mut session);
    assert_ne!(
        first, next,
        "saved source change must start a new project generation"
    );
    // A named unsaved law in a real reached directory can join the
    // snapshot without a project/source write.
    let new_uri = file_uri(&root.join("preview.law"));
    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": new_uri, "languageId": "mesh-law", "version": 1, "text": law}}),
    );
    assert!(session
        .diagnostics_at(&new_uri, Some(1), "unsaved law syntax")
        .is_empty());
    assert_ne!(next, deep_notice(&mut session));
    session.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": new_uri}}),
    );
    assert!(session
        .diagnostics_at(&new_uri, None, "unsaved law close clear")
        .is_empty());
    deep_notice(&mut session);
    session.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": uri}}),
    );
    assert!(session
        .diagnostics_at(&uri, None, "last law close clear")
        .is_empty());
    assert!(session
        .request_without_params("shutdown")
        .get("result")
        .is_some());
    assert!(session.exits_within(Duration::from_secs(5)));
    let expected = [
        ("mesh.toml", manifest.as_str()),
        ("main.mpl", main),
        ("helper.mpl", changed_helper),
        ("identity.law", law),
    ];
    assert_eq!(fs::read_dir(&root).unwrap().count(), expected.len());
    for (path, text) in expected {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), text);
    }
}

#[test]
fn lsp_registration_worker_completes_and_supersedes_ordinary_edits() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let manifest = package_manifest("editor-worker-registration", "main.mpl");
    let main = "fn main() do nil end\n";
    let helper = "pub fn identity(n :: Int) -> Int do n end\n";
    let law = "from Helper import identity\nlaw identity(n :: Int) -> Int do n end\n";
    let files = [
        ("mesh.toml", manifest.as_str()),
        ("main.mpl", main),
        ("helper.mpl", helper),
        ("identity.law", law),
    ];
    for (path, source) in files {
        write_file(&root.join(path), source).unwrap();
    }
    let uri = file_uri(&root.join("identity.law"));
    let mut session = LspSession::new(
        &root,
        artifact_dir("registration-worker"),
        "registration-worker",
    );
    session.request("initialize", json!({"capabilities": {}}));
    session.notify("initialized", json!({}));
    let is_deep = |message: &Value| {
        message["method"] == "window/logMessage"
            && message["params"]["message"]
                .as_str()
                .is_some_and(|text| text.contains(" (deep generation "))
    };
    let completed = |session: &mut LspSession| -> u64 {
        let message = session.recv_matching("isolated registration completed", is_deep);
        let text = message["params"]["message"].as_str().unwrap();
        let (reported_root, rest) = text.split_once(" (deep generation ").unwrap();
        let (generation, coverage) = rest.split_once("): ").unwrap();
        assert_eq!(Path::new(reported_root), root.as_path());
        // This notice is emitted only after a correlated registered reply,
        // clean child exit, joined pipes and parent revalidation.
        assert_eq!(coverage, "Deep diagnostics incomplete: frozen original-entry file modules registered and source and law inputs revalidated; parsing, graph linking, type checking, MIR and native proof checks not run.");
        generation.parse().unwrap()
    };
    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "mesh-law", "version": 1, "text": law}}),
    );
    assert!(session
        .diagnostics_at(&uri, Some(1), "initial law syntax")
        .is_empty());
    let first = completed(&mut session);

    for (version, edit) in [
        (2, format!("# ordinary edit\n{law}")),
        (3, format!("# revised edit\n{law}")),
    ] {
        session.notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": uri, "version": version}, "contentChanges": [{"text": edit}]}),
        );
        assert!(session
            .diagnostics_at(&uri, Some(version), "edited law syntax")
            .is_empty());
    }
    // A generation already published before the last edit is legal; after
    // observing that edit's frontend publication only its deep job may win.
    session.pending.retain(|message| {
        if !is_deep(message) {
            return true;
        }
        let text = message["params"]["message"].as_str().unwrap();
        let (_, rest) = text.split_once(" (deep generation ").unwrap();
        let (generation, _) = rest.split_once("): ").unwrap();
        generation.parse::<u64>().unwrap() >= first + 2
    });
    assert_eq!(completed(&mut session), first + 2);

    session.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 4}, "contentChanges": [{"text": law}]}),
    );
    assert!(session
        .diagnostics_at(&uri, Some(4), "last law syntax")
        .is_empty());
    // Exit without a shutdown request, with another intent just admitted.
    assert!(session.exits_within(Duration::from_secs(5)));
    assert!(session.child.try_wait().unwrap().unwrap().success());
    assert!(session.stderr_output().is_empty());
    assert_eq!(fs::read_dir(&root).unwrap().count(), files.len());
    for (path, source) in files {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), source);
    }
}

#[test]
fn lsp_path_dependency_overlay_lock_watch_and_did_save_preserve_truthful_partial_status() {
    use mesh_pkg::lockfile::{LockedPackage, Lockfile};
    use std::collections::BTreeMap;

    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let app = base.join("app");
    let reader = base.join("reader");
    let dep = base.join("dep");
    let main = "fn main() do nil end\n";
    let law = "from Helper import identity\nlaw identity(n :: Int) -> Int do n end\n";
    let helper = "pub fn identity(n :: Int) -> Int do n end\n";
    let open_helper = "pub fn identity(n :: Int) -> Int do n + 0 end\n";
    let edited_helper = "pub fn identity(n :: Int) -> Int do n + 0 + 0 end\n";
    let mut expected = BTreeMap::new();
    let lock = Lockfile::new(vec![LockedPackage {
        name: "dep".into(),
        version: String::new(),
        source: "../dep".into(),
        revision: "local".into(),
        sha256: None,
    }])
    .to_string()
    .unwrap();
    for (root, name) in [(&app, "app"), (&reader, "reader"), (&dep, "dep")] {
        let mut manifest = package_manifest(name, "main.mpl");
        if root != &dep {
            manifest.push_str("[dependencies]\ndep = { path = \"../dep\" }\n");
            expected.insert(root.join("identity.law"), law.to_string());
            expected.insert(root.join("mesh.lock"), lock.clone());
        }
        expected.insert(root.join("mesh.toml"), manifest);
        expected.insert(root.join("main.mpl"), main.to_string());
    }
    let helper_path = dep.join("helper.mpl");
    expected.insert(helper_path.clone(), helper.to_string());
    for (path, text) in &expected {
        write_file(path, text).unwrap();
    }

    let app_uri = file_uri(&app.join("identity.law"));
    let reader_uri = file_uri(&reader.join("identity.law"));
    let helper_uri = file_uri(&helper_path);
    let preview_path = app.join("preview.law");
    let preview_uri = file_uri(&preview_path);
    let mut session = LspSession::new(
        &app,
        artifact_dir("dependency-routing"),
        "dependency-routing",
    );
    let init = session.request("initialize", json!({"capabilities": {}}));
    assert_eq!(
        init["result"]["capabilities"]["textDocumentSync"],
        json!({"openClose": true, "change": 1, "save": true})
    );
    session.notify("initialized", json!({}));

    let routed = "Deep diagnostics incomplete: frozen original-entry and path dependency file modules registered and source, dependency and law inputs revalidated; parsing, graph linking, type checking, MIR and native proof checks not run.";
    let local = "Deep diagnostics incomplete: frozen original-entry file modules registered and source and law inputs revalidated; parsing, graph linking, type checking, MIR and native proof checks not run.";
    let mut generations = BTreeMap::new();
    let mut wait = |session: &mut LspSession, roots: &[&Path]| {
        let mut remaining: std::collections::BTreeSet<_> = roots.iter().copied().collect();
        while !remaining.is_empty() {
            let notice = session.recv_matching("next deep generation", |message| {
                message["method"] == "window/logMessage"
                    && message["params"]["message"]
                        .as_str()
                        .is_some_and(|text| text.contains(" (deep generation "))
            });
            let message = notice["params"]["message"].as_str().unwrap();
            let (root, rest) = message.split_once(" (deep generation ").unwrap();
            let (generation, coverage) = rest.split_once("): ").unwrap();
            let root = Path::new(root);
            assert!(
                remaining.remove(root),
                "unexpected deep generation: {message}"
            );
            let generation: u64 = generation.parse().unwrap();
            if let Some(previous) = generations.insert(root.to_path_buf(), generation) {
                assert!(generation > previous, "stale deep generation: {message}");
            } else {
                assert!(generation > 0);
            }
            assert_eq!(coverage, if root == dep { local } else { routed });
        }
    };
    for (root, uri) in [(&app, &app_uri), (&reader, &reader_uri)] {
        session.notify(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": uri, "languageId": "mesh-law", "version": 1, "text": law}}),
        );
        assert!(session
            .diagnostics_at(uri, Some(1), "immediate law syntax")
            .is_empty());
        wait(&mut session, &[root]);
    }

    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": helper_uri, "languageId": "mesh", "version": 1, "text": open_helper}}),
    );
    assert!(session
        .diagnostics_at(&helper_uri, Some(1), "dependency overlay open")
        .is_empty());
    wait(&mut session, &[&app, &reader, &dep]);
    session.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": helper_uri, "version": 2}, "contentChanges": [{"text": edited_helper}]}),
    );
    assert!(session
        .diagnostics_at(&helper_uri, Some(2), "dependency overlay edit")
        .is_empty());
    wait(&mut session, &[&app, &reader, &dep]);
    assert_eq!(fs::read_to_string(&helper_path).unwrap(), helper);

    // Change only saved lockfile bytes, preserving the same valid lock.
    let lock_path = app.join("mesh.lock");
    let changed_lock = format!("{lock}\n");
    write_file(&lock_path, &changed_lock).unwrap();
    expected.insert(lock_path.clone(), changed_lock);
    session.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": file_uri(&lock_path), "type": 2}]}),
    );
    wait(&mut session, &[&app]);

    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": preview_uri, "languageId": "mesh-law", "version": 1, "text": law}}),
    );
    assert!(session
        .diagnostics_at(&preview_uri, Some(1), "virtual law syntax")
        .is_empty());
    wait(&mut session, &[&app]);
    assert!(!preview_path.exists());
    write_file(&preview_path, law).unwrap();
    expected.insert(preview_path, law.to_string());
    session.notify(
        "textDocument/didSave",
        json!({"textDocument": {"uri": preview_uri}}),
    );
    wait(&mut session, &[&app]);

    // Last dependency document closes; both law-only readers rebuild from
    // the saved helper, with no new membership or diagnostic publication.
    session.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": helper_uri}}),
    );
    assert!(session
        .diagnostics_at(&helper_uri, None, "dependency close clear")
        .is_empty());
    wait(&mut session, &[&app, &reader]);
    assert_eq!(fs::read_to_string(&helper_path).unwrap(), helper);

    for (uri, roots) in [
        (&preview_uri, &[app.as_path()][..]),
        (&app_uri, &[][..]),
        (&reader_uri, &[][..]),
    ] {
        session.notify(
            "textDocument/didClose",
            json!({"textDocument": {"uri": uri}}),
        );
        assert!(session
            .diagnostics_at(uri, None, "law close clear")
            .is_empty());
        wait(&mut session, roots);
    }
    assert_eq!(
        session.request_without_params("shutdown")["result"],
        Value::Null
    );
    assert!(session.exits_within(Duration::from_secs(5)));
    assert!(session.child.try_wait().unwrap().unwrap().success());
    assert!(session.stderr_output().is_empty());

    // Only the explicit fixture writes above, not editor-generated artifacts.
    assert_eq!(fs::read_dir(&base).unwrap().count(), 3);
    for root in [&app, &reader, &dep] {
        assert_eq!(
            fs::read_dir(root).unwrap().count(),
            expected
                .keys()
                .filter(|path| path.parent() == Some(root.as_path()))
                .count()
        );
    }
    for (path, text) in expected {
        assert_eq!(fs::read_to_string(path).unwrap(), text);
    }
}
