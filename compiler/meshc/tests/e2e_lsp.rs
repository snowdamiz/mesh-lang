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
        Self::new_configured(cwd, artifacts, session_label, |_| {})
    }

    fn new_configured(
        cwd: &Path,
        artifacts: PathBuf,
        session_label: &str,
        configure: impl FnOnce(&mut Command),
    ) -> Self {
        let mut command = Command::new(meshc_bin());
        configure(&mut command);
        let mut child = command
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
fn a2_lsp_cli(project: &Path, args: &[&str], status: i32) -> std::process::Output {
    let output = Command::new(meshc_bin())
        .current_dir(project)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(status), "{args:?}: {output:?}");
    output
}

fn a2_ndjson(output: &std::process::Output) -> Vec<Value> {
    assert!(output.stdout.is_empty(), "{output:?}");
    std::str::from_utf8(&output.stderr)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn a2_codes(diagnostics: &[Value]) -> Vec<&str> {
    let mut codes: Vec<_> = diagnostics
        .iter()
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    codes.sort_unstable();
    codes
}

fn a2_utf16_position(source: &str, byte: usize) -> Value {
    let prefix = &source[..byte];
    json!({
        "line": prefix.matches('\n').count(),
        "character": prefix.rsplit('\n').next().unwrap().encode_utf16().count(),
    })
}

fn a2_byte_position(source: &str, position: &Value) -> usize {
    let line = position["line"].as_u64().unwrap() as usize;
    let character = position["character"].as_u64().unwrap() as usize;
    let offset: usize = source.split_inclusive('\n').take(line).map(str::len).sum();
    let mut units = 0;
    let line_source = source.split_inclusive('\n').nth(line).unwrap();
    for (byte, ch) in line_source.char_indices() {
        if units == character {
            return offset + byte;
        }
        assert!(
            units < character,
            "position must be at a character boundary"
        );
        units += ch.len_utf16();
    }
    assert_eq!(units, character);
    offset + line_source.len()
}

fn a2_open(session: &mut LspSession, uri: &str, source: &str) {
    session.notify(
        "textDocument/didOpen",
        json!({
            "textDocument": {"uri": uri, "languageId": "mesh", "version": 1, "text": source}
        }),
    );
}

fn a2_change(session: &mut LspSession, uri: &str, version: u32, source: &str) {
    session.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": uri, "version": version},
            "contentChanges": [{"text": source}]
        }),
    );
}

fn a2_wait_codes(session: &mut LspSession, uri: &str, codes: &[&str]) -> Vec<Value> {
    let message = session.recv_matching(&format!("diagnostics {codes:?} for {uri}"), |value| {
        value["method"] == "textDocument/publishDiagnostics"
            && value["params"]["uri"] == uri
            && value["params"]["diagnostics"]
                .as_array()
                .is_some_and(|d| a2_codes(d) == codes)
    });
    message["params"]["diagnostics"].as_array().unwrap().clone()
}

fn a2_initialize(session: &mut LspSession, project: &Path) {
    session.request(
        "initialize",
        json!({
            "processId": Value::Null,
            "rootUri": file_uri(project),
            "capabilities": {},
        }),
    );
    session.notify("initialized", json!({}));
}

#[test]
fn a2_f10_lsp_cli_utf16_quickfix_overlay_and_execution() {
    artifacts::ensure_mesh_rt_staticlib();
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path();
    let start_path = project.join("lib/start.mpl");
    let domain_path = project.join("lib/domain.mpl");
    let start_uri = file_uri(&start_path);
    let domain_uri = file_uri(&domain_path);
    let start = r##"from Lib.Domain import Mode, evaluate
from Lib.Extra import bonus

fn score_text(ready :: Bool) -> Int do
  let flag = if String.length("🚀 café") > 0 && ready == true do 1 else 0 end
  let bad :: Int = if String.length("🚀 café") > 0 do "oops" else "nope" end
  flag + bad
end

fn main() do
  let s = evaluate(Safe(4), bonus())
  println("#{s.label}:#{s.score}:#{score_text(true)}")
end
"##;
    let domain = r##"pub type Mode do
  Fast
  Safe(Int)
end

pub struct Summary do
  label :: String
  score :: Int
end

pub fn apply_twice(f :: Fun(Int) -> Int, x :: Int) -> Int do
  f(f(x))
end

pub fn evaluate(mode :: Mode, bonus :: Int) -> Summary do
  let step = fn n -> n + 3 end
  let total = case mode do
    Safe(n) when n > 0 -> apply_twice(step, n) + bonus
    Safe(_) -> bonus
    Fast -> 10 + bonus
  end
  Summary { label: "ok", score: total }
end
"##;
    write_file(
        &project.join("mesh.toml"),
        "[package]\nname = \"xbnd-parity\"\nversion = \"0.1.0\"\nentrypoint = \"lib/start.mpl\"\n",
    )
    .unwrap();
    write_file(&start_path, start).unwrap();
    write_file(&domain_path, domain).unwrap();
    write_file(
        &project.join("lib/extra.mpl"),
        "pub fn bonus() -> Int do\n  5\nend\n",
    )
    .unwrap();
    write_file(
        &project.join("tests/domain.test.mpl"),
        r##"from Lib.Domain import Mode, evaluate
from Lib.Extra import bonus

describe("multi-family domain") do
  setup do
    let b = bonus()
  end
  test("safe positive applies closure twice plus bonus") do
    let s = evaluate(Safe(4), b)
    assert_eq(s.label, "ok")
    assert_eq(s.score, 15)
  end
  test("fast and safe zero branches") do
    assert_eq(evaluate(Fast, b).score, 15)
    assert_eq(evaluate(Safe(0), b).score, 5)
  end
end
"##,
    )
    .unwrap();
    let cli = [("check", "E0001"), ("lint", "L0004")].map(|(command, code)| {
        let diagnostics = a2_ndjson(&a2_lsp_cli(project, &[command, "--json", "."], 1));
        assert_eq!(a2_codes(&diagnostics), [code]);
        diagnostics.into_iter().next().unwrap()
    });

    // Use a temporary trace directory owned by this test, rather than leaving
    // new artifact directories behind under the checkout.
    let trace = tempfile::tempdir().unwrap();
    let mut session = LspSession::new(project, trace.path().to_owned(), "a2-f10");
    a2_initialize(&mut session, project);
    a2_open(&mut session, &start_uri, start);
    let diagnostics = session.wait_for_diagnostics(&start_uri, "initial entry");
    assert_eq!(a2_codes(&diagnostics), ["E0001", "L0004"]);

    for (cli_diagnostic, code, range) in [
        (
            &cli[0],
            "E0001",
            json!({"start":{"line":5,"character":10},"end":{"line":5,"character":16}}),
        ),
        (
            &cli[1],
            "L0004",
            json!({"start":{"line":4,"character":48},"end":{"line":4,"character":61}}),
        ),
    ] {
        let diagnostic = diagnostics.iter().find(|d| d["code"] == code).unwrap();
        assert_eq!(diagnostic["range"], range, "{diagnostic}");
        assert!(
            cli_diagnostic["file"]
                .as_str()
                .unwrap()
                .ends_with("lib/start.mpl")
                || cli_diagnostic["file"]
                    .as_str()
                    .unwrap()
                    .ends_with("lib\\start.mpl")
        );
        let span = &cli_diagnostic["spans"][0];
        assert_eq!(
            json!({
                "start": a2_utf16_position(start, span["start"].as_u64().unwrap() as usize),
                "end": a2_utf16_position(start, span["end"].as_u64().unwrap() as usize),
            }),
            range
        );
    }
    let lint = diagnostics.iter().find(|d| d["code"] == "L0004").unwrap();
    assert_eq!(
        lint["data"]["edits"][0]["applicability"],
        "machine-applicable"
    );
    let response = session.request(
        "textDocument/codeAction",
        json!({
            "textDocument": {"uri": start_uri},
            "range": lint["range"],
            "context": {"diagnostics": [lint]},
        }),
    );
    let actions = response["result"].as_array().unwrap();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0]["kind"], "quickfix");
    assert_eq!(actions[0]["isPreferred"], true);
    let edits = actions[0]["edit"]["changes"][&start_uri]
        .as_array()
        .unwrap();
    assert_eq!(edits.len(), 1);
    let edit = &edits[0];
    let begin = a2_byte_position(start, &edit["range"]["start"]);
    let end = a2_byte_position(start, &edit["range"]["end"]);
    assert_eq!(&start[begin..end], "ready == true");
    assert_eq!(edit["newText"], "ready");
    let mut fixed = start.to_owned();
    fixed.replace_range(begin..end, edit["newText"].as_str().unwrap());
    assert_eq!(fixed, start.replace("ready == true", "ready"));
    fixed = fixed.replace("do \"oops\" else \"nope\" end", "do 10 else 0 end");
    assert!(fixed.contains("🚀 café"));
    a2_open(&mut session, &domain_uri, domain);
    assert!(session
        .wait_for_diagnostics(&domain_uri, "open imported module")
        .is_empty());

    let broken = domain.replace(
        "bonus :: Int) -> Summary",
        "bonus :: Int, extra :: Int) -> Summary",
    );
    a2_change(&mut session, &domain_uri, 2, &broken);
    let changed = a2_wait_codes(
        &mut session,
        &start_uri,
        &["E0001", "E0003", "E0070", "E0070", "L0004"],
    );
    assert!(changed.iter().any(|d| d["code"] == "E0003"));
    assert_eq!(fs::read_to_string(&domain_path).unwrap(), domain);
    session.pending.retain(|message| {
        !(message["method"] == "textDocument/publishDiagnostics"
            && message["params"]["uri"] == start_uri)
    });
    a2_change(&mut session, &domain_uri, 3, domain);
    a2_wait_codes(&mut session, &start_uri, &["E0001", "L0004"]);

    a2_change(&mut session, &start_uri, 2, &fixed);
    a2_wait_codes(&mut session, &start_uri, &[]);
    write_file(&start_path, &fixed).unwrap();
    session.request_without_params("shutdown");
    assert!(session.exits_within(Duration::from_secs(5)));
    drop(session);

    for args in [
        vec!["check", "--json", "."],
        vec!["check", "--tests", "--json", "."],
        vec!["lint", "--json", "."],
    ] {
        assert!(a2_ndjson(&a2_lsp_cli(project, &args, 0)).is_empty());
    }
    // Safe(4) -> 4+3+3+5=15, true -> 1+10=11.
    let output_dir = tempfile::tempdir().unwrap();
    for opt in ["0", "2"] {
        let executable = output_dir.path().join(if cfg!(windows) {
            format!("app-{opt}.exe")
        } else {
            format!("app-{opt}")
        });
        a2_lsp_cli(
            project,
            &[
                "build",
                ".",
                "--opt-level",
                opt,
                "-o",
                executable.to_str().unwrap(),
            ],
            0,
        );
        let output = Command::new(executable).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, b"ok:15:11\n");
        assert!(output.stderr.is_empty(), "{output:?}");
    }
    let tests = a2_lsp_cli(project, &["test", "."], 0);
    let stdout = String::from_utf8(tests.stdout).unwrap();
    assert!(
        stdout.contains("2 passed") && stdout.contains("1 test file passed"),
        "{stdout}"
    );
}

#[test]
fn a2_f10_lsp_test_support_and_stdio_usage_diagnostics() {
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path();
    let usage = a2_ndjson(&a2_lsp_cli(project, &["lsp", "--stdio", "--json"], 2));
    assert_eq!(a2_codes(&usage), ["X0001"]);
    write_file(
        &project.join("mesh.toml"),
        "[package]\nname = \"support\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    write_file(
        &project.join("account.mpl"),
        "fn normalize_id(raw :: String) -> String do\n  String.trim(raw)\nend\n",
    )
    .unwrap();
    write_file(
        &project.join("account.test-support.mpl"),
        "pub fn normalize_id_for_test(raw :: String) -> String do\n  normalize_id(raw)\nend\n",
    )
    .unwrap();
    let source = "from Account import normalize_id_for_test\n\nfn main() do\n  println(normalize_id_for_test(\"  ada  \"))\nend\n";
    let entry = project.join("main.mpl");
    write_file(&entry, source).unwrap();
    let cli = a2_ndjson(&a2_lsp_cli(project, &["build", "--json", "."], 1));
    assert_eq!(a2_codes(&cli), ["E0004", "E0034"]);

    let trace = tempfile::tempdir().unwrap();
    let mut session = LspSession::new(project, trace.path().to_owned(), "a2-f10-support");
    a2_initialize(&mut session, project);
    let uri = file_uri(&entry);
    a2_open(&mut session, &uri, source);
    let diagnostics = session.wait_for_diagnostics(&uri, "test-only import from ordinary module");
    assert_eq!(a2_codes(&diagnostics), ["E0004", "E0034"]);
    session.request_without_params("shutdown");
    assert!(session.exits_within(Duration::from_secs(5)));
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

const NATIVE_LAW_COMPLETED: &str = "Deep diagnostics incomplete: ordinary standalone native-law diagnostic pass completed and inputs revalidated; original and any selected-test findings retained independently. Build/test preparation, excluded proof modes and emission/link not run.";
const NATIVE_LAW_REPORTED: &str = "Deep diagnostics incomplete: ordinary standalone native-law findings reported and inputs revalidated; verification incomplete. Original and any selected-test findings retained independently. Build/test preparation, excluded proof modes and emission/link not run.";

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
    let deep_notice = |session: &mut LspSession, coverage: &str| {
        let notice = session.recv_matching("deep overlay coverage", |message| {
            message["method"] == "window/logMessage"
                && message["params"]["message"]
                    .as_str()
                    .is_some_and(|text| text.contains("deep generation"))
        });
        let message = notice["params"]["message"].as_str().unwrap();
        assert!(message.starts_with(root.to_str().unwrap()));
        assert!(message.contains(coverage));
        message.to_string()
    };
    let first = deep_notice(&mut session, NATIVE_LAW_COMPLETED);
    let changed_helper = "pub fn identity(n :: Int) -> Int do n + 0 end\n";
    write_file(&root.join("helper.mpl"), changed_helper).unwrap();
    session.notify(
        "workspace/didChangeWatchedFiles",
        json!({"changes": [{"uri": file_uri(&root.join("helper.mpl")), "type": 2}]}),
    );
    let next = deep_notice(&mut session, NATIVE_LAW_COMPLETED);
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
    assert_ne!(next, deep_notice(&mut session, NATIVE_LAW_REPORTED));
    session.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": new_uri}}),
    );
    assert!(session
        .diagnostics_at(&new_uri, None, "unsaved law close clear")
        .is_empty());
    deep_notice(&mut session, NATIVE_LAW_COMPLETED);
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
fn lsp_frontend_worker_completes_and_supersedes_ordinary_edits() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let manifest = package_manifest("editor-worker-frontend", "main.mpl");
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
    let mut session = LspSession::new(&root, artifact_dir("frontend-worker"), "frontend-worker");
    session.request("initialize", json!({"capabilities": {}}));
    session.notify("initialized", json!({}));
    let is_deep = |message: &Value| {
        message["method"] == "window/logMessage"
            && message["params"]["message"]
                .as_str()
                .is_some_and(|text| text.contains(" (deep generation "))
    };
    let completed = |session: &mut LspSession| -> u64 {
        let message = session.recv_matching("isolated frontend completed", is_deep);
        let text = message["params"]["message"].as_str().unwrap();
        let (reported_root, rest) = text.split_once(" (deep generation ").unwrap();
        let (generation, coverage) = rest.split_once("): ").unwrap();
        assert_eq!(Path::new(reported_root), root.as_path());
        // This notice is emitted only after a correlated diagnostic worker reply,
        // clean child exit, joined pipes and parent revalidation.
        assert_eq!(coverage, NATIVE_LAW_COMPLETED);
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
fn lsp_frontend_worker_publishes_original_type_diagnostic_and_restores_saved_source() {
    use mesh_pkg::frontend::{check, CheckOptions, Target};

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let manifest = package_manifest("editor-worker-parity", "main.mpl");
    let saved = "pub fn answer() -> Int do\n  \"one\"\nend\nfn main() do nil end\n";
    let valid = "pub fn answer() -> Int do\n  1\nend\nfn main() do nil end\n";
    let helper = "pub fn identity(n :: Int) -> Int do n end\n";
    let law = "from Helper import identity\nlaw identity(n :: Int) -> Int do n end\n";
    let files = [
        ("mesh.toml", manifest.as_str()),
        ("main.mpl", saved),
        ("helper.mpl", helper),
        ("identity.law", law),
    ];
    for (path, source) in files {
        write_file(&root.join(path), source).unwrap();
    }
    let main_path = root.join("main.mpl");
    let main_uri = file_uri(&main_path);
    let law_uri = file_uri(&root.join("identity.law"));
    let expected = check(Target::Project { root: &root }, &CheckOptions::cli());
    let [diagnostic] = expected.diagnostics.as_slice() else {
        panic!(
            "expected an ordinary frontend type diagnostic: {:?}",
            expected.diagnostics
        );
    };
    assert_eq!(diagnostic.code(), mesh_diagnostics::Code::TypeMismatch);
    assert_eq!(diagnostic.file().unwrap().path(), main_path);
    assert_eq!(diagnostic.file().unwrap().text(), Some(saved));
    let span = diagnostic.span().unwrap();
    assert!(diagnostic.edits().is_empty());
    let range = json!({
        "start": a2_utf16_position(saved, span.start as usize),
        "end": a2_utf16_position(saved, span.end as usize),
    });
    let mut message = format!("{}\nhelp: {}", diagnostic.message(), diagnostic.repair());
    for note in diagnostic.notes() {
        message.push_str("\nnote: ");
        message.push_str(note);
    }
    let related: Vec<_> = diagnostic
        .labels()
        .iter()
        .map(|label| {
            let file = label.file().or_else(|| diagnostic.file()).unwrap();
            let span = label.span();
            let text = file.text().unwrap();
            json!({
                "location": {
                    "uri": file_uri(file.path()),
                    "range": {
                        "start": a2_utf16_position(text, span.start as usize),
                        "end": a2_utf16_position(text, span.end as usize),
                    },
                },
                "message": label.message(),
            })
        })
        .collect();
    let mut session = LspSession::new(
        &root,
        artifact_dir("frontend-worker-parity"),
        "frontend-worker-parity",
    );
    session.request("initialize", json!({"capabilities": {}}));
    session.notify("initialized", json!({}));
    let mut last_generation = 0;
    let mut completed = |session: &mut LspSession, blocked: bool| {
        let notice = session.recv_matching("original frontend terminal coverage", |message| {
            message["method"] == "window/logMessage"
                && message["params"]["message"]
                    .as_str()
                    .is_some_and(|text| text.contains(" (deep generation "))
        });
        let text = notice["params"]["message"].as_str().unwrap();
        let (reported_root, rest) = text.split_once(" (deep generation ").unwrap();
        let (generation, coverage) = rest.split_once("): ").unwrap();
        let generation: u64 = generation.parse().unwrap();
        assert_eq!(Path::new(reported_root), root);
        assert!(generation > last_generation);
        last_generation = generation;
        assert_eq!(
            coverage,
            if blocked {
                "Deep diagnostics incomplete: frozen original-entry frontend blocked by source diagnostics and inputs revalidated; build/test preparation, MIR and native proof checks not run."
            } else {
                NATIVE_LAW_COMPLETED
            }
        );
    };
    // Only a law is open. Its foundation syntax lane cannot produce the
    // closed original Mesh file's type diagnostic.
    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": law_uri, "languageId": "mesh-law", "version": 1, "text": law}}),
    );
    assert!(session
        .diagnostics_at(&law_uri, Some(1), "law foundation")
        .is_empty());
    // completed() has received the terminal notice after its publications.
    // Check the last publication for this version, not an earlier foundation
    // result that might have been superseded by the deep phase.
    let last_main_diagnostics = |session: &mut LspSession, version: Option<i32>| {
        let mut last = None;
        session.pending.retain(|m| {
            if m["method"] == "textDocument/publishDiagnostics"
                && m["params"]["uri"] == main_uri
                && m["params"]["version"] == json!(version)
            {
                last = Some(m["params"]["diagnostics"].as_array().unwrap().clone());
                false
            } else {
                true
            }
        });
        last.expect("main diagnostics before terminal frontend coverage")
    };
    let closed_diagnostic = |session: &mut LspSession| {
        let diagnostics = last_main_diagnostics(session, None);
        assert_eq!(a2_codes(&diagnostics), ["E0001"]);
        assert_eq!(diagnostics[0]["range"], range);
        assert_eq!(diagnostics[0]["severity"], 1);
        assert_eq!(diagnostics[0]["message"], message);
        assert_eq!(
            diagnostics[0]["relatedInformation"],
            if related.is_empty() {
                Value::Null
            } else {
                json!(related)
            }
        );
        diagnostics[0].clone()
    };
    completed(&mut session, true);
    let first = closed_diagnostic(&mut session);

    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": main_uri, "languageId": "mesh", "version": 1, "text": valid}}),
    );
    completed(&mut session, false);
    assert!(last_main_diagnostics(&mut session, Some(1)).is_empty());

    let edited = format!("# ordinary source edit\n{saved}");
    session.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": main_uri, "version": 2}, "contentChanges": [{"text": edited}]}),
    );
    completed(&mut session, true);
    let diagnostics = last_main_diagnostics(&mut session, Some(2));
    assert_eq!(a2_codes(&diagnostics), ["E0001"]);
    assert_eq!(
        diagnostics[0]["range"],
        json!({
            "start": a2_utf16_position(&edited, span.start as usize + "# ordinary source edit\n".len()),
            "end": a2_utf16_position(&edited, span.end as usize + "# ordinary source edit\n".len()),
        })
    );
    session.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": main_uri, "version": 3}, "contentChanges": [{"text": valid}]}),
    );
    completed(&mut session, false);
    assert!(last_main_diagnostics(&mut session, Some(3)).is_empty());

    session.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": main_uri}}),
    );
    completed(&mut session, true);
    assert_eq!(closed_diagnostic(&mut session), first);
    assert_eq!(
        session.request_without_params("shutdown")["result"],
        Value::Null
    );
    assert!(session.exits_within(Duration::from_secs(5)));
    assert!(session.child.try_wait().unwrap().unwrap().success());
    assert!(session.stderr_output().is_empty());
    assert_eq!(fs::read_dir(&root).unwrap().count(), files.len());
    for (path, source) in files {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), source);
    }
}

#[test]
fn lsp_selected_test_worker_reports_written_source_independently() {
    use mesh_pkg::frontend::{check, CheckOptions, Target};
    use std::collections::HashMap;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let manifest = package_manifest("selected-frontend", "main.mpl");
    let main = "fn main() do\n  let n :: Int = \"one\"\nend\n";
    let saved =
        "from Tests.Helpers import count\n\ntest(\"count\") do\n  assert_eq(count(), 1)\nend\n";
    let written = "from Tests.Helpers import count\n\ntest(\"count\") do\n  assert_eq(count(), \"one\")\nend\n";
    let collision = format!(
        "{saved}\n@export(\"echo_bytes\")\npub fn first(request :: Bytes) -> Bytes ! String do\n  Ok(request)\nend\n@export(\"echo_bytes\")\npub fn second(request :: Bytes) -> Bytes ! String do\n  Ok(request)\nend\n"
    );
    let files = [
        ("mesh.toml", manifest.as_str()),
        ("main.mpl", main),
        ("tests/helpers.mpl", "pub fn count() -> Int do 1 end\n"),
        ("tests/count.test.mpl", saved),
    ];
    for (path, text) in files {
        write_file(&root.join(path), text).unwrap();
    }
    let path = root.join("tests/count.test.mpl");
    let uri = file_uri(&path);
    let main_uri = file_uri(&root.join("main.mpl"));
    let open = HashMap::from([(path.clone(), written.to_owned())]);
    let expected = check(
        Target::TestFile {
            root: &root,
            test: &path,
        },
        &CheckOptions::editor(&open),
    );
    let [finding] = expected.diagnostics.as_slice() else {
        panic!(
            "expected one selected diagnostic: {:?}",
            expected.diagnostics
        );
    };
    assert_eq!(finding.file().unwrap().path(), path);
    assert_eq!(finding.file().unwrap().text(), Some(written));
    let span = finding.span().unwrap();
    let range = json!({
        "start": a2_utf16_position(written, span.start as usize),
        "end": a2_utf16_position(written, span.end as usize),
    });
    assert_eq!(range["start"]["line"], 3);

    let mut session = LspSession::new(
        &root,
        artifact_dir("selected-frontend-worker"),
        "selected-frontend-worker",
    );
    session.request("initialize", json!({"capabilities": {}}));
    session.notify("initialized", json!({}));
    let mut generation = 0;
    let mut terminal = |session: &mut LspSession, expected_coverage: &str| {
        let notice = session.recv_matching("selected frontend terminal notice", |message| {
            message["method"] == "window/logMessage"
                && message["params"]["message"]
                    .as_str()
                    .is_some_and(|text| text.contains(" (deep generation "))
        });
        let text = notice["params"]["message"].as_str().unwrap();
        let (reported_root, rest) = text.split_once(" (deep generation ").unwrap();
        let (current, coverage) = rest.split_once("): ").unwrap();
        let current: u64 = current.parse().unwrap();
        assert_eq!(Path::new(reported_root), root);
        assert!(current > generation);
        generation = current;
        assert_eq!(coverage, expected_coverage);
    };
    let last = |session: &mut LspSession, target: &str, version: Option<i32>| {
        let mut result = None;
        session.pending.retain(|message| {
            if message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == target
                && message["params"]["version"] == json!(version)
            {
                result = Some(message["params"]["diagnostics"].as_array().unwrap().clone());
                false
            } else {
                true
            }
        });
        result.expect("publication through terminal notice")
    };
    // Open only the selected test. The original entry is a closed source;
    // it must retain its independent type finding rather than be substituted.
    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "mesh", "version": 1, "text": written}}),
    );
    terminal(&mut session, "Deep diagnostics incomplete: frozen selected-test frontend blocked by source diagnostics and inputs revalidated; original findings retained independently. Selected-test build preparation, MIR and native proof checks not run.");
    let diagnostics = last(&mut session, &uri, Some(1));
    assert_eq!(a2_codes(&diagnostics), [finding.code().id()]);
    assert_eq!(diagnostics[0]["range"], range);
    let original = last(&mut session, &main_uri, None);
    assert_eq!(a2_codes(&original), ["E0001"]);

    session.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 2}, "contentChanges": [{"text": saved}]}),
    );
    let prepared = "Deep diagnostics incomplete: frozen selected-test frontend and ordinary proof-free executable source preparation checked and inputs revalidated; original findings retained independently. Native proof checks, emission/link and test execution not run.";
    terminal(&mut session, prepared);
    assert!(last(&mut session, &uri, Some(2)).is_empty());
    assert_eq!(last(&mut session, &main_uri, None), original);

    // Both exported functions are individually valid, but their shared symbol
    // is diagnosed by the pre-emission declaration owner. The test header
    // transformation changes generated offsets before both declarations.
    session.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 3}, "contentChanges": [{"text": collision}]}),
    );
    terminal(&mut session, "Deep diagnostics incomplete: frozen selected-test frontend checked and ordinary proof-free executable source preparation blocked by source diagnostics; inputs revalidated and original findings retained independently. Native proof checks, emission/link and test execution not run.");
    let diagnostics = last(&mut session, &uri, Some(3));
    assert_eq!(a2_codes(&diagnostics), ["E0108"]);
    assert_eq!(
        diagnostics[0]["range"]["start"],
        json!({"line": 10, "character": 0})
    );
    assert_eq!(
        diagnostics[0]["relatedInformation"][0]["location"]["uri"],
        uri
    );
    assert_eq!(
        diagnostics[0]["relatedInformation"][0]["location"]["range"]["start"],
        json!({"line": 6, "character": 0})
    );
    assert_eq!(last(&mut session, &main_uri, None), original);

    session.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": uri, "version": 4}, "contentChanges": [{"text": saved}]}),
    );
    terminal(&mut session, prepared);
    assert!(last(&mut session, &uri, Some(4)).is_empty());
    assert_eq!(last(&mut session, &main_uri, None), original);
    assert_eq!(
        session.request_without_params("shutdown")["result"],
        Value::Null
    );
    assert!(session.exits_within(Duration::from_secs(5)));
    assert!(session.child.try_wait().unwrap().unwrap().success());
    assert!(session.stderr_output().is_empty());
    assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
    assert_eq!(fs::read_dir(root.join("tests")).unwrap().count(), 2);
    for (path, text) in files {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), text);
    }
}

#[test]
fn lsp_ordinary_native_law_worker_completes_and_reports_binding() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let manifest = package_manifest("native-law-worker", "main.mpl");
    let law = "from Flags import id_int\nlaw id_int(n :: Int) -> Int do n end\nproof id_int do refl end\n";
    let test = "test(\"identity\") do\n  assert(true)\nend\n";
    let files = [
        ("mesh.toml", manifest.as_str()),
        ("main.mpl", "fn main() do nil end\n"),
        (
            "flags.mpl",
            "pub fn keep(x :: Bool) -> Bool do x end\npub fn id_int(n :: Int) -> Int do n end\n",
        ),
        (
            "keep.law",
            "from Flags import keep\nlaw keep(x :: Bool) -> Bool do x end\n",
        ),
        ("id_int.law", law),
        ("identity.test.mpl", test),
    ];
    for (path, text) in files {
        write_file(&root.join(path), text).unwrap();
    }
    let law_uri = file_uri(&root.join("id_int.law"));
    let test_uri = file_uri(&root.join("identity.test.mpl"));
    let mut session = LspSession::new(
        &root,
        artifact_dir("native-law-worker"),
        "native-law-worker",
    );
    session.request("initialize", json!({"capabilities": {}}));
    session.notify("initialized", json!({}));
    let mut generation = 0;
    let mut terminal = |session: &mut LspSession, expected: &str| {
        let notice = session.recv_matching("ordinary native law terminal notice", |m| {
            m["method"] == "window/logMessage"
                && m["params"]["message"]
                    .as_str()
                    .is_some_and(|s| s.contains(" (deep generation "))
        });
        let text = notice["params"]["message"].as_str().unwrap();
        let (reported_root, rest) = text.split_once(" (deep generation ").unwrap();
        let (current, coverage) = rest.split_once("): ").unwrap();
        let current: u64 = current.parse().unwrap();
        assert_eq!(Path::new(reported_root), root);
        assert!(current > generation);
        generation = current;
        assert_eq!(coverage, expected);
    };
    // The combined captured test view must not substitute for the original
    // project of the ordinary identity and authored reflexivity laws.
    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": test_uri, "languageId": "mesh", "version": 1, "text": test}}),
    );
    assert!(session
        .diagnostics_at(&test_uri, Some(1), "selected test foundation")
        .is_empty());
    terminal(&mut session, NATIVE_LAW_COMPLETED);

    // A written, syntactically valid law has an ordinary unresolved target
    // import. The deep finding must refer to the captured overlay, not disk.
    let written = format!(
        "# ordinary edit\n{}",
        law.replace("from Flags", "from Missing")
    );
    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": law_uri, "languageId": "mesh-law", "version": 1, "text": written}}),
    );
    terminal(&mut session, NATIVE_LAW_REPORTED);
    let mut last = None;
    session.pending.retain(|m| {
        if m["method"] == "textDocument/publishDiagnostics"
            && m["params"]["uri"] == law_uri
            && m["params"]["version"] == 1
        {
            last = Some(m["params"]["diagnostics"].as_array().unwrap().clone());
            false
        } else {
            true
        }
    });
    let diagnostics = last.expect("binding publication through terminal notice");
    assert_eq!(a2_codes(&diagnostics), ["V0101"]);
    assert_eq!(diagnostics[0]["severity"], 1);
    assert_eq!(
        diagnostics[0]["range"],
        json!({
            "start": {"line": 1, "character": 0},
            "end": {"line": 1, "character": "from Missing import id_int".len()}
        })
    );
    assert!(diagnostics[0]["message"]
        .as_str()
        .unwrap()
        .contains("Unknown target module `Missing`"));

    assert_eq!(
        session.request_without_params("shutdown")["result"],
        Value::Null
    );
    assert!(session.exits_within(Duration::from_secs(5)));
    assert!(session.child.try_wait().unwrap().unwrap().success());
    assert!(session.stderr_output().is_empty());
    assert_eq!(fs::read_dir(&root).unwrap().count(), files.len());
    for (path, text) in files {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), text);
    }
}

#[test]
fn lsp_ordinary_embedded_native_worker_checks_closed_reflexivity() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let manifest = package_manifest("embedded-native-worker", "main.mpl");
    let main = "fn main() do nil end\nlogic do\n  theorem identity() do 1 == 1 end\n  proof identity do refl end\nend\n";
    let files = [("mesh.toml", manifest.as_str()), ("main.mpl", main)];
    for (path, source) in files {
        write_file(&root.join(path), source).unwrap();
    }
    let uri = file_uri(&root.join("main.mpl"));
    let mut session = LspSession::new_configured(
        &root,
        artifact_dir("embedded-native-worker"),
        "embedded-native-worker",
        |command| {
            command
                .env("MESH_VERIFY_BUILD_BACKEND", "native")
                .env_remove("MESH_VERIFY_TIMEOUT_MS");
        },
    );
    session.request("initialize", json!({"capabilities": {}}));
    session.notify("initialized", json!({}));
    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": uri, "languageId": "mesh", "version": 1, "text": main}}),
    );
    assert!(session
        .diagnostics_at(&uri, Some(1), "ordinary embedded frontend")
        .is_empty());
    let notice = session.recv_matching("embedded native diagnostic terminal notice", |message| {
        message["method"] == "window/logMessage"
            && message["params"]["message"]
                .as_str()
                .is_some_and(|text| text.contains(" (deep generation "))
    });
    let text = notice["params"]["message"].as_str().unwrap();
    let (reported_root, rest) = text.split_once(" (deep generation ").unwrap();
    let (_, coverage) = rest.split_once("): ").unwrap();
    assert_eq!(Path::new(reported_root), root);
    assert_eq!(coverage, "Deep diagnostics incomplete: frozen original-entry frontend and ordinary closed embedded native build diagnostics checked and inputs revalidated; remaining source preparation, selected-test preparation and emission/link not run.");
    assert_eq!(
        session.request_without_params("shutdown")["result"],
        Value::Null
    );
    assert!(session.exits_within(Duration::from_secs(5)));
    assert!(session.child.try_wait().unwrap().unwrap().success());
    assert!(session.stderr_output().is_empty());
    assert_eq!(fs::read_dir(&root).unwrap().count(), files.len());
    for (path, source) in files {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), source);
    }
}

#[test]
fn lsp_ordinary_preparation_worker_reports_pre_emission_diagnostic() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let manifest = package_manifest("ordinary-preparation", "main.mpl");
    let main = "from Handler import serve\nfn main() do\n  let _ = HTTP.router() |> HTTP.on_get(\"/first\", HTTP.clustered(2, serve))\nend\n";
    let setup = "from Handler import serve\npub fn setup() do\n  HTTP.router() |> HTTP.on_get(\"/second\", HTTP.clustered(3, serve))\nend\n";
    let files = [
        ("mesh.toml", manifest.as_str()),
        ("main.mpl", main),
        (
            "handler.mpl",
            "pub fn serve(_req :: Request) -> Response do\n  HTTP.response(200, \"ok\")\nend\n",
        ),
        ("router.mpl", setup),
    ];
    for (path, source) in files {
        write_file(&root.join(path), source).unwrap();
    }
    let main_uri = file_uri(&root.join("main.mpl"));
    let manifest_uri = file_uri(&root.join("mesh.toml"));
    let mut session = LspSession::new(
        &root,
        artifact_dir("ordinary-preparation-worker"),
        "ordinary-preparation-worker",
    );
    session.request("initialize", json!({"capabilities": {}}));
    session.notify("initialized", json!({}));
    let mut generation = 0;
    let mut terminal = |session: &mut LspSession, coverage: &str| {
        let notice = session.recv_matching("ordinary preparation terminal notice", |message| {
            message["method"] == "window/logMessage"
                && message["params"]["message"]
                    .as_str()
                    .is_some_and(|text| text.contains(" (deep generation "))
        });
        let text = notice["params"]["message"].as_str().unwrap();
        let (reported_root, rest) = text.split_once(" (deep generation ").unwrap();
        let (current, actual_coverage) = rest.split_once("): ").unwrap();
        let current: u64 = current.parse().unwrap();
        assert_eq!(Path::new(reported_root), root);
        assert!(current > generation);
        generation = current;
        assert_eq!(actual_coverage, coverage);

        // The parent publishes before its terminal notice. The foundation
        // can also find the declaration conflict, so check the last merged
        // manifest publication, not a first match or an extra duplicate.
        let mut last = None;
        session.pending.retain(|message| {
            if message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == manifest_uri
                && message["params"]["version"].is_null()
            {
                last = Some(message["params"]["diagnostics"].as_array().unwrap().clone());
                false
            } else {
                true
            }
        });
        last.expect("manifest publication through terminal notice")
    };

    session.notify(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": main_uri, "languageId": "mesh", "version": 1, "text": main}}),
    );
    let diagnostics = terminal(&mut session, "Deep diagnostics incomplete: frozen original-entry frontend checked and ordinary proof-free executable source preparation blocked by source diagnostics; inputs revalidated. Selected-test preparation, native proof checks and emission/link not run.");
    assert_eq!(a2_codes(&diagnostics), ["CFG0001"]);
    assert_eq!(diagnostics[0]["severity"], 1);
    assert_eq!(
        diagnostics[0]["range"],
        json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}})
    );
    assert!(diagnostics[0]["message"]
        .as_str()
        .unwrap()
        .contains("replication counts"));

    // A source entry file without main is not sufficient executable intent.
    // The original frontend still checks it; do not synthesize B0302.
    let library = "pub fn answer() -> Int do 1 end\n";
    session.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": main_uri, "version": 2}, "contentChanges": [{"text": library}]}),
    );
    assert!(terminal(&mut session, "Deep diagnostics incomplete: frozen original-entry frontend checked and source and law inputs revalidated; build/test preparation, MIR and native proof checks not run.").is_empty());
    let mut last_main = None;
    session.pending.retain(|message| {
        if message["method"] == "textDocument/publishDiagnostics"
            && message["params"]["uri"] == main_uri
            && message["params"]["version"] == 2
        {
            last_main = Some(message["params"]["diagnostics"].as_array().unwrap().clone());
            false
        } else {
            true
        }
    });
    assert!(last_main.expect("original frontend publication").is_empty());
    assert_eq!(
        session.request_without_params("shutdown")["result"],
        Value::Null
    );
    assert!(session.exits_within(Duration::from_secs(5)));
    assert!(session.child.try_wait().unwrap().unwrap().success());
    assert!(session.stderr_output().is_empty());
    assert_eq!(fs::read_dir(&root).unwrap().count(), files.len());
    for (path, text) in files {
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), text);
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

    // The law targets a dependency rather than a function in the selected
    // package; the ordinary binder reports that without checking a proof.
    let routed = NATIVE_LAW_REPORTED;
    let local = "Deep diagnostics incomplete: frozen original-entry frontend and ordinary proof-free executable source preparation checked and inputs revalidated; selected-test preparation, native proof checks and emission/link not run.";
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
