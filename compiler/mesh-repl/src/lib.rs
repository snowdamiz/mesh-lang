//! Interactive REPL with LLVM JIT compilation for the Mesh language.
//!
//! This crate implements a Read-Eval-Print Loop that uses the full Mesh compiler
//! pipeline (parse -> typecheck -> MIR -> LLVM IR) with JIT execution. This
//! ensures REPL behavior is identical to compiled code.
//!
//! ## Architecture
//!
//! - [`jit`]: JIT compilation engine -- compiles and executes Mesh expressions
//! - [`session`]: Session state management -- tracks definitions and results
//!
//! ## Usage
//!
//! ```no_run
//! use mesh_repl::{ReplConfig, run_repl};
//!
//! let config = ReplConfig::default();
//! run_repl(&config).unwrap();
//! ```

pub mod jit;
pub mod session;

pub use jit::{jit_eval, EvalResult};
pub use session::ReplSession;

use mesh_common::token::TokenKind;

/// Configuration for the REPL.
pub struct ReplConfig {
    /// The primary prompt string (default: "mesh> ").
    pub prompt: String,
    /// The continuation prompt for multi-line input (default: "  ... ").
    pub continuation: String,
}

impl Default for ReplConfig {
    fn default() -> Self {
        Self {
            prompt: "mesh> ".to_string(),
            continuation: "  ... ".to_string(),
        }
    }
}

/// Result of processing a REPL command.
pub enum CommandResult {
    /// Display this text to the user.
    Output(String),
    /// Display type information.
    TypeInfo(String),
    /// Exit the REPL.
    Quit,
    /// Error message.
    Error(String),
}

/// Check whether the input is a REPL command (starts with ':').
pub fn is_command(input: &str) -> bool {
    input.trim().starts_with(':')
}

/// Process a REPL command and return the result.
///
/// Commands:
/// - `:help` or `:h` -- display available commands
/// - `:type <expr>` or `:t <expr>` -- show inferred type without evaluating
/// - `:quit` or `:q` -- exit the REPL
/// - `:clear` -- clear the screen
/// - `:reset` -- reset session state (clear definitions and history)
/// - `:load <file>` -- type-check a file and load its definitions without executing it
pub fn process_command(cmd: &str, session: &mut ReplSession) -> CommandResult {
    let trimmed = cmd.trim();

    // Strip the leading ':'
    let rest = &trimmed[1..];
    let parts: Vec<&str> = rest.splitn(2, char::is_whitespace).collect();
    let command = parts[0];
    let arg = parts.get(1).map(|s| s.trim()).unwrap_or("");

    match command {
        "help" | "h" => CommandResult::Output(help_text()),
        "quit" | "q" => CommandResult::Quit,
        "clear" => {
            // ANSI escape sequence to clear screen and move cursor to top-left
            CommandResult::Output("\x1b[2J\x1b[H".to_string())
        }
        "reset" => {
            session.reset();
            CommandResult::Output("Session reset. All definitions and history cleared.".to_string())
        }
        "type" | "t" => {
            if arg.is_empty() {
                return CommandResult::Error("Usage: :type <expression>".to_string());
            }
            type_check_expression(arg, session)
        }
        "load" => {
            if arg.is_empty() {
                return CommandResult::Error("Usage: :load <file>".to_string());
            }
            load_file(arg, session)
        }
        _ => CommandResult::Error(format!(
            "Unknown command: :{}\nType :help for available commands.",
            command
        )),
    }
}

/// Check whether the accumulated input is complete (all blocks balanced).
///
/// Uses the Mesh lexer to tokenize incrementally and check for unmatched
/// `do`/`end` blocks, parentheses, brackets, braces, and string literals.
///
/// Returns `true` if the input is complete and ready for evaluation.
/// Returns `false` if more input is needed (continuation mode).
pub fn is_input_complete(input: &str) -> bool {
    let tokens = mesh_lexer::Lexer::tokenize(input);

    let mut do_count: i32 = 0;
    let mut paren_depth: i32 = 0;
    let mut bracket_depth: i32 = 0;
    let mut brace_depth: i32 = 0;
    let mut string_depth: i32 = 0;

    for token in &tokens {
        match &token.kind {
            // Block openers: do, fn (when followed by params), case, if, etc.
            // In Mesh, `do`/`end` are the primary block delimiters
            TokenKind::Do => do_count += 1,
            TokenKind::End => do_count -= 1,

            // Parentheses
            TokenKind::LParen => paren_depth += 1,
            TokenKind::RParen => paren_depth -= 1,

            // Brackets
            TokenKind::LBracket => bracket_depth += 1,
            TokenKind::RBracket => bracket_depth -= 1,

            // Braces (for interpolation, etc.)
            TokenKind::LBrace => brace_depth += 1,
            TokenKind::RBrace => brace_depth -= 1,

            // String literals
            TokenKind::StringStart => string_depth += 1,
            TokenKind::StringEnd => string_depth -= 1,

            _ => {}
        }
    }

    // Input is complete when all delimiters are balanced
    do_count <= 0 && paren_depth <= 0 && bracket_depth <= 0 && brace_depth <= 0 && string_depth <= 0
}

/// Format an evaluation result for display in the REPL.
///
/// Uses the `value :: Type` format for expressions.
/// Definitions are displayed as-is (they already contain their format).
pub fn format_result(result: &EvalResult) -> String {
    if result.ty == "Definition" {
        // Definition results are already formatted
        result.value.clone()
    } else if matches!(result.ty.as_str(), "Unit" | "()") || result.value.is_empty() {
        // Unit type doesn't need display
        String::new()
    } else {
        format!("{} :: {}", result.value, result.ty)
    }
}

// ── Internal helpers ──────────────────────────────────────────────────

/// Generate help text for the :help command.
fn help_text() -> String {
    "\
Mesh REPL -- Interactive Mesh with LLVM JIT

Commands:
  :help, :h          Show this help message
  :type <expr>, :t   Show the type of an expression without evaluating
  :quit, :q          Exit the REPL
  :clear             Clear the screen
  :reset             Reset session (clear all definitions and history)
  :load <file>       Type-check and load definitions without executing the file

Tips:
  - Expressions are evaluated and results shown as: value :: Type
  - Definitions (fn, let, type, struct) are stored for future use
  - Multi-line input: unmatched do/end blocks auto-continue
  - Previous results are available in session history"
        .to_string()
}

/// Type-check an expression and return its type without evaluating.
fn type_check_expression(expr: &str, session: &ReplSession) -> CommandResult {
    // Build full source with existing definitions + a wrapper function
    let mut full_source = session.definitions_source();
    if !full_source.is_empty() {
        full_source.push('\n');
    }

    // Wrap in a temporary function to get its type
    full_source.push_str(&format!("fn __repl_type_check() do\n  {}\nend\n", expr));

    match jit::check_source(&full_source) {
        Ok((_, typeck)) => CommandResult::TypeInfo(format!(
            "{expr} :: {}",
            jit::wrapped_result(&typeck).with_named_vars()
        )),
        Err(error) => CommandResult::Error(error),
    }
}

/// Load a file and evaluate each top-level item.
fn load_file(path: &str, session: &mut ReplSession) -> CommandResult {
    match std::fs::read_to_string(path) {
        Ok(contents) => {
            // Parse the file to check for errors
            let full_with_file = {
                let mut s = session.definitions_source();
                if !s.is_empty() {
                    s.push('\n');
                }
                s.push_str(&contents);
                s
            };

            let parse = mesh_parser::parse(&full_with_file);
            if !parse.ok() {
                let errors: Vec<String> = parse.errors().iter().map(|e| format!("{}", e)).collect();
                return CommandResult::Error(format!(
                    "Parse error in '{}': {}",
                    path,
                    errors.join(", ")
                ));
            }

            let typeck = mesh_typeck::check(&parse);
            if !typeck.errors.is_empty() {
                return CommandResult::Error(jit::render_type_errors(
                    &typeck,
                    &full_with_file,
                    path,
                ));
            }

            // Add the file contents as a definition block
            session.add_definition(&contents);
            CommandResult::Output(format!("Loaded '{}'", path))
        }
        Err(e) => CommandResult::Error(format!("Failed to read '{}': {}", path, e)),
    }
}

/// Run the interactive REPL loop.
///
/// This is the main entry point for the REPL. It reads input from the user
/// using rustyline for line editing and history, evaluates it using JIT
/// compilation through the full Mesh compiler pipeline, and prints results.
///
/// The actor runtime is initialized at startup so that spawn/send/receive
/// work in the REPL.
pub fn run_repl(config: &ReplConfig) -> Result<(), String> {
    // Initialize runtime (GC arena + actor scheduler) once at startup
    jit::init_runtime();

    let mut editor =
        rustyline::DefaultEditor::new().map_err(|e| format!("Failed to create editor: {}", e))?;

    // Load history from file (ignore errors -- first run won't have history)
    let history_path = dirs_for_history();
    if let Some(ref path) = history_path {
        let _ = editor.load_history(path);
    }

    println!("Mesh REPL v0.1.0 (type :help for commands)");
    repl_loop(
        config,
        &mut ReplSession::new(),
        &mut editor,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    );

    // Save history
    if let Some(ref path) = history_path {
        let _ = editor.save_history(path);
    }

    Ok(())
}

/// Where the REPL reads lines, and keeps the inputs it evaluates.
trait LineEditor {
    fn read_line(&mut self, prompt: &str) -> Result<String, rustyline::error::ReadlineError>;
    fn remember(&mut self, input: &str);
}

impl LineEditor for rustyline::DefaultEditor {
    fn read_line(&mut self, prompt: &str) -> Result<String, rustyline::error::ReadlineError> {
        self.readline(prompt)
    }

    fn remember(&mut self, input: &str) {
        let _ = self.add_history_entry(input);
    }
}

/// Read, evaluate and print until the input ends, `:quit`, or the editor
/// fails. Ctrl-C drops an unfinished multi-line input.
fn repl_loop(
    config: &ReplConfig,
    session: &mut ReplSession,
    editor: &mut dyn LineEditor,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) {
    use rustyline::error::ReadlineError;

    let mut input_buffer = String::new();
    let mut in_continuation = false;

    loop {
        let prompt = if in_continuation {
            &config.continuation
        } else {
            &config.prompt
        };

        match editor.read_line(prompt) {
            Ok(line) => {
                if in_continuation {
                    input_buffer.push('\n');
                    input_buffer.push_str(&line);
                } else {
                    input_buffer = line;
                }

                // Check if input is complete (all blocks balanced)
                if !is_input_complete(&input_buffer) {
                    in_continuation = true;
                    continue;
                }

                in_continuation = false;
                let input = input_buffer.trim().to_string();

                if input.is_empty() {
                    continue;
                }

                editor.remember(&input);

                // Check if it's a REPL command
                if is_command(&input) {
                    match process_command(&input, session) {
                        CommandResult::Output(text) => {
                            if !text.is_empty() {
                                let _ = writeln!(out, "{}", text);
                            }
                        }
                        CommandResult::TypeInfo(info) => {
                            let _ = writeln!(out, "{}", info);
                        }
                        CommandResult::Quit => {
                            let _ = writeln!(out, "Goodbye!");
                            break;
                        }
                        CommandResult::Error(msg) => {
                            let _ = writeln!(err, "Error: {}", msg);
                        }
                    }
                    continue;
                }

                // Evaluate the input
                match jit::jit_eval(&input, session) {
                    Ok(result) => {
                        let formatted = format_result(&result);
                        if !formatted.is_empty() {
                            let _ = writeln!(out, "{}", formatted);
                        }
                    }
                    Err(msg) => {
                        let _ = writeln!(err, "Error: {}", msg);
                    }
                }
            }
            Err(ReadlineError::Eof) => {
                // Ctrl-D
                let _ = writeln!(out, "Goodbye!");
                break;
            }
            Err(ReadlineError::Interrupted) => {
                // Ctrl-C -- cancel current input, continue loop
                if in_continuation {
                    in_continuation = false;
                    input_buffer.clear();
                    let _ = writeln!(out, "^C");
                } else {
                    let _ = writeln!(out, "^C (use :quit or Ctrl-D to exit)");
                }
            }
            Err(e) => {
                let _ = writeln!(err, "Error: {}", e);
                break;
            }
        }
    }
}

/// Get the history file path, if available.
fn dirs_for_history() -> Option<std::path::PathBuf> {
    // Use $HOME/.mesh_repl_history
    std::env::var("HOME")
        .ok()
        .map(|home| std::path::PathBuf::from(home).join(".mesh_repl_history"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines as an editor would read them, then an end of input.
    struct Script(std::collections::VecDeque<Result<String, rustyline::error::ReadlineError>>);

    impl LineEditor for Script {
        fn read_line(&mut self, _prompt: &str) -> Result<String, rustyline::error::ReadlineError> {
            self.0
                .pop_front()
                .unwrap_or(Err(rustyline::error::ReadlineError::Eof))
        }

        fn remember(&mut self, _input: &str) {}
    }

    /// What the loop prints and reports for `lines`.
    fn run_script(lines: Vec<Result<&str, rustyline::error::ReadlineError>>) -> (String, String) {
        jit::init_runtime();
        let mut script = Script(
            lines
                .into_iter()
                .map(|line| line.map(str::to_string))
                .collect(),
        );
        let (mut out, mut err) = (Vec::new(), Vec::new());
        repl_loop(
            &ReplConfig::default(),
            &mut ReplSession::new(),
            &mut script,
            &mut out,
            &mut err,
        );
        (
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn a_source_without_items_has_a_unit_result() {
        let typeck = mesh_typeck::check(&mesh_parser::parse(""));
        assert_eq!(
            jit::wrapped_result(&typeck),
            mesh_typeck::ty::Ty::Tuple(Vec::new())
        );
    }

    /// Ctrl-C drops an unfinished input, or says how to leave; an editor
    /// failure ends the loop.
    #[test]
    fn the_loop_evaluates_cancels_and_stops() {
        use rustyline::error::ReadlineError;
        let (out, err) = run_script(vec![
            Ok("1 + 2"),
            Ok("if true do"),
            Err(ReadlineError::Interrupted),
            Err(ReadlineError::Interrupted),
            Ok(""),
            Ok(":type 1"),
            Ok(":nonsense"),
            Ok("undefined_name"),
            Err(ReadlineError::Io(std::io::Error::other("terminal gone"))),
            Ok("never read"),
        ]);
        assert!(out.contains("3"), "{out}");
        assert!(out.contains("^C\n"), "{out}");
        assert!(out.contains("^C (use :quit or Ctrl-D to exit)"), "{out}");
        assert!(out.contains("1 :: Int"), "{out}");
        assert!(err.contains("Error: "), "{err}");
        assert!(err.contains("terminal gone"), "{err}");
        assert!(!out.contains("Goodbye"), "{out}");

        let (out, _) = run_script(vec![Ok(":quit")]);
        assert!(out.contains("Goodbye!"), "{out}");
        let (out, _) = run_script(vec![]);
        assert!(out.contains("Goodbye!"), "{out}");
    }

    // ── Multi-line detection tests ────────────────────────────────────

    #[test]
    fn test_simple_expression_is_complete() {
        assert!(is_input_complete("1 + 2"));
        assert!(is_input_complete("42"));
        assert!(is_input_complete("true"));
    }

    #[test]
    fn test_unmatched_do_is_incomplete() {
        assert!(!is_input_complete("fn foo() do"));
        assert!(!is_input_complete("if true do"));
        assert!(!is_input_complete("case x do"));
    }

    #[test]
    fn test_matched_do_end_is_complete() {
        assert!(is_input_complete("fn foo() do\n  1\nend"));
        assert!(is_input_complete("if true do 1 else 2 end"));
        assert!(is_input_complete("case x do\n  1 -> 1\nend"));
    }

    #[test]
    fn test_nested_do_end_is_complete() {
        assert!(is_input_complete(
            "fn foo() do\n  if true do 1 else 2 end\nend"
        ));
    }

    #[test]
    fn test_nested_do_end_incomplete() {
        assert!(!is_input_complete("fn foo() do\n  if true do"));
    }

    #[test]
    fn test_unmatched_paren_is_incomplete() {
        assert!(!is_input_complete("foo(1, 2"));
        assert!(!is_input_complete("(1 + 2"));
    }

    #[test]
    fn test_matched_parens_complete() {
        assert!(is_input_complete("foo(1, 2)"));
        assert!(is_input_complete("(1 + 2)"));
    }

    #[test]
    fn test_string_balance() {
        assert!(is_input_complete("\"hello\""));
        // Unclosed string will show as unbalanced StringStart vs StringEnd
    }

    // ── Command parsing tests ─────────────────────────────────────────

    #[test]
    fn test_is_command() {
        assert!(is_command(":help"));
        assert!(is_command(":quit"));
        assert!(is_command(":type 1 + 2"));
        assert!(is_command("  :help  "));
        assert!(!is_command("1 + 2"));
        assert!(!is_command("fn foo() do end"));
    }

    #[test]
    fn test_help_command() {
        let mut session = ReplSession::new();
        match process_command(":help", &mut session) {
            CommandResult::Output(text) => {
                assert!(text.contains("Mesh REPL"));
                assert!(text.contains(":help"));
                assert!(text.contains(":quit"));
            }
            _ => panic!("Expected Output for :help"),
        }
    }

    #[test]
    fn test_help_shorthand() {
        let mut session = ReplSession::new();
        match process_command(":h", &mut session) {
            CommandResult::Output(text) => assert!(text.contains("Mesh REPL")),
            _ => panic!("Expected Output for :h"),
        }
    }

    #[test]
    fn test_quit_command() {
        let mut session = ReplSession::new();
        match process_command(":quit", &mut session) {
            CommandResult::Quit => {} // expected
            _ => panic!("Expected Quit for :quit"),
        }
    }

    #[test]
    fn test_quit_shorthand() {
        let mut session = ReplSession::new();
        match process_command(":q", &mut session) {
            CommandResult::Quit => {} // expected
            _ => panic!("Expected Quit for :q"),
        }
    }

    #[test]
    fn test_clear_command() {
        let mut session = ReplSession::new();
        match process_command(":clear", &mut session) {
            CommandResult::Output(text) => {
                assert!(text.contains("\x1b[2J")); // ANSI clear
            }
            _ => panic!("Expected Output for :clear"),
        }
    }

    #[test]
    fn test_reset_command() {
        let mut session = ReplSession::new();
        session.add_definition("fn foo() do 1 end");
        session.record_result("1".to_string(), "Int".to_string());

        match process_command(":reset", &mut session) {
            CommandResult::Output(text) => {
                assert!(text.contains("reset"));
            }
            _ => panic!("Expected Output for :reset"),
        }

        assert!(session.definitions_source().is_empty());
        assert!(session.results().is_empty());
    }

    #[test]
    fn test_type_command_missing_arg() {
        let mut session = ReplSession::new();
        match process_command(":type", &mut session) {
            CommandResult::Error(msg) => assert!(msg.contains("Usage")),
            _ => panic!("Expected Error for :type without arg"),
        }
    }

    #[test]
    fn test_type_command_with_expression() {
        let mut session = ReplSession::new();
        // The expression's type, not the `() -> Int` of the function
        // wrapped around it to check it.
        for (command, expected) in [
            (":type 1 + 2", "1 + 2 :: Int"),
            (":t \"a\" <> \"b\"", "\"a\" <> \"b\" :: String"),
        ] {
            match process_command(command, &mut session) {
                CommandResult::TypeInfo(info) => assert_eq!(info, expected),
                _ => panic!("expected TypeInfo for {command}"),
            }
        }
    }

    #[test]
    fn test_load_command_missing_arg() {
        let mut session = ReplSession::new();
        match process_command(":load", &mut session) {
            CommandResult::Error(msg) => assert!(msg.contains("Usage")),
            _ => panic!("Expected Error for :load without arg"),
        }
    }

    #[test]
    fn test_load_command_nonexistent_file() {
        let mut session = ReplSession::new();
        match process_command(":load /nonexistent/file.mpl", &mut session) {
            CommandResult::Error(msg) => assert!(msg.contains("Failed to read")),
            _ => panic!("Expected Error for nonexistent file"),
        }
    }

    #[test]
    fn test_unknown_command() {
        let mut session = ReplSession::new();
        match process_command(":foobar", &mut session) {
            CommandResult::Error(msg) => {
                assert!(msg.contains("Unknown command"));
                assert!(msg.contains(":help"));
            }
            _ => panic!("Expected Error for unknown command"),
        }
    }

    // ── Result formatting tests ───────────────────────────────────────

    #[test]
    fn test_format_result_expression() {
        let result = EvalResult {
            value: "42".to_string(),
            ty: "Int".to_string(),
        };
        assert_eq!(format_result(&result), "42 :: Int");
    }

    #[test]
    fn test_format_result_bool() {
        let result = EvalResult {
            value: "true".to_string(),
            ty: "Bool".to_string(),
        };
        assert_eq!(format_result(&result), "true :: Bool");
    }

    #[test]
    fn test_format_result_definition() {
        let result = EvalResult {
            value: "Defined: add :: (Int, Int) -> Int".to_string(),
            ty: "Definition".to_string(),
        };
        assert_eq!(format_result(&result), "Defined: add :: (Int, Int) -> Int");
    }

    #[test]
    fn test_format_result_unit() {
        let result = EvalResult {
            value: "()".to_string(),
            ty: "Unit".to_string(),
        };
        assert_eq!(format_result(&result), "");
    }

    #[test]
    fn test_format_result_empty_tuple_type_is_unit() {
        let result = EvalResult {
            value: "()".to_string(),
            ty: "()".to_string(),
        };
        assert_eq!(format_result(&result), "");
    }

    #[test]
    fn open_brackets_and_braces_continue_the_input() {
        assert!(!is_input_complete("[1,"));
        assert!(is_input_complete("[1, 2]"));
        assert!(!is_input_complete("%{\"a\" => 1"));
        assert!(is_input_complete("%{\"a\" => 1}"));
    }

    #[test]
    fn type_command_sees_definitions_and_reports_errors() {
        let mut session = ReplSession::default();
        session.add_definition("fn one() -> Int do 1 end");
        match process_command(":type one() + 1", &mut session) {
            CommandResult::TypeInfo(info) => assert_eq!(info, "one() + 1 :: Int"),
            _ => panic!("expected the type of `one() + 1`"),
        }
        assert!(matches!(
            process_command(":type 1 + \"a\"", &mut session),
            CommandResult::Error(_)
        ));
        assert!(matches!(
            process_command(":type (1", &mut session),
            CommandResult::Error(message) if message.starts_with("Parse error")
        ));
    }

    #[test]
    fn load_reports_a_file_that_does_not_parse() {
        let path = std::env::temp_dir().join(format!("mesh-repl-load-{}.mpl", std::process::id()));
        std::fs::write(&path, "fn broken( do\n").unwrap();
        let result = process_command(
            &format!(":load {}", path.display()),
            &mut ReplSession::new(),
        );
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(
            result,
            CommandResult::Error(message) if message.starts_with("Parse error in")
        ));
    }
}
