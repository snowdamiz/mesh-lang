//! Mesh Language Server Protocol (LSP) implementation.
//!
//! This crate provides an LSP server for the Mesh programming language,
//! enabling real-time feedback in editors like VS Code and Neovim:
//!
//! - **Diagnostics**: what `meshc check` reports, displayed inline
//! - **Hover**: Type information shown on hover
//! - **Go-to-definition**: Navigate to variable, function, and type definitions
//! - **Completion**: Keywords, built-in types, snippets, and scope-aware names
//! - **Signature help**: Parameter info and active parameter highlighting in function calls
//!
//! The server communicates via stdin/stdout using the LSP protocol over
//! JSON-RPC, powered by the `tower-lsp` framework.

pub mod analysis;
pub mod completion;
mod deep;
pub mod definition;
mod diagnostics;
pub mod server;
pub mod signature_help;
mod syntax;

use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use tokio::sync::Notify;
use tower_lsp::jsonrpc::{Request, Response};
use tower_lsp::{ExitedError, LspService, Server};
use tower_service::Service;

use server::MeshBackend;

pub use deep::{
    CapturedSource, CapturedSourceOrigin, DeepPhase, DeepPhaseOutcome, DeepReadSet, DeepSnapshot,
    DeepValidation, DeepValidator, OpenSource, OverlayScope, ProjectAnchor,
};

/// Read-only, source diagnostic preparation provided by the compiler host.
/// The editor cannot ask it to emit artifacts or run a command.
pub trait SourceValidator: Send + Sync {
    fn prepare(
        &self,
        analysis: &mesh_pkg::frontend::Analysis,
        work: &SourceWork,
    ) -> ValidationOutcome;
    fn law_syntax(
        &self,
        file: &mesh_diagnostics::SourceFile,
        work: &SourceWork,
    ) -> ValidationOutcome;
}

/// Control for the additional bounded source scans. It deliberately does
/// not change the frontend's or the CLI verifier's existing limits.
pub struct SourceWork<'a> {
    cancelled: &'a AtomicBool,
    deadline: Instant,
}

impl<'a> SourceWork<'a> {
    pub(crate) fn new(cancelled: &'a AtomicBool) -> Self {
        Self {
            cancelled,
            deadline: Instant::now() + Duration::from_millis(750),
        }
    }

    pub fn stop_reason(&self) -> Option<SourceStop> {
        if self.cancelled.load(Ordering::Relaxed) {
            Some(SourceStop::Cancelled)
        } else if Instant::now() >= self.deadline {
            Some(SourceStop::DeadlineExpired)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceStop {
    Cancelled,
    DeadlineExpired,
}

/// Coverage of the currently admitted editor stages, never a proof verdict.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceCoverage {
    Partial(&'static str),
    BudgetExceeded(&'static str),
    DeadlineExpired(&'static str),
    NotApplicable(&'static str),
    Cancelled,
}

impl SourceCoverage {
    pub fn notice(self) -> Option<&'static str> {
        match self {
            Self::Partial(message)
            | Self::BudgetExceeded(message)
            | Self::DeadlineExpired(message)
            | Self::NotApplicable(message) => Some(message),
            Self::Cancelled => None,
        }
    }
}

pub struct ValidationOutcome {
    pub diagnostics: Vec<mesh_diagnostics::Diagnostic>,
    /// Information about what was not checked, not a compiler diagnostic.
    pub coverage: SourceCoverage,
}

/// Run the Mesh LSP server on stdin/stdout.
///
/// This is the main entry point called by `meshc lsp`. It runs until the
/// client says `exit` or closes stdin. The caller should not wait for the
/// runtime's stdin read, which cannot be cancelled.
pub async fn run_server() {
    run(None, None).await;
}

pub async fn run_server_with_validator(validator: Arc<dyn SourceValidator>) {
    run(Some(validator), None).await;
}

pub async fn run_server_with_validators(
    source: Arc<dyn SourceValidator>,
    deep: Arc<dyn DeepValidator>,
) {
    run(Some(source), Some(deep)).await;
}

async fn run(validator: Option<Arc<dyn SourceValidator>>, deep: Option<Arc<dyn DeepValidator>>) {
    let (service, socket) = LspService::new(|client| {
        MeshBackend::with_validators(client, validator.clone(), deep.clone())
    });
    // Keep an explicit shutdown handle even if tower-lsp owns outstanding
    // request futures when serve is dropped on exit or EOF.
    let deep = service.inner().deep_scheduler();
    let exited = Arc::new(Notify::new());
    let service = ExitWatch {
        service,
        exited: exited.clone(),
    };
    // tower-lsp reads on after `exit` until stdin ends, so a client that
    // waits for the server to end, as the protocol has it, would wait for
    // good.
    tokio::select! {
        () = Server::new(tokio::io::stdin(), tokio::io::stdout(), socket).serve(service) => {}
        () = exited.notified() => {}
    }
    if let Some(deep) = deep {
        deep.shutdown();
    }
}

/// The language server, noting when the client says `exit`.
struct ExitWatch {
    service: LspService<MeshBackend>,
    exited: Arc<Notify>,
}

impl Service<Request> for ExitWatch {
    type Response = Option<Response>;
    type Error = ExitedError;
    type Future = <LspService<MeshBackend> as Service<Request>>::Future;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), ExitedError>> {
        self.service.poll_ready(cx)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        if request.method() == "exit" {
            self.exited.notify_one();
        }
        self.service.call(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_work_distinguishes_deadline_and_cancellation() {
        let cancelled = AtomicBool::new(false);
        let work = SourceWork {
            cancelled: &cancelled,
            deadline: Instant::now(),
        };
        assert_eq!(work.stop_reason(), Some(SourceStop::DeadlineExpired));
        cancelled.store(true, Ordering::Relaxed);
        assert_eq!(work.stop_reason(), Some(SourceStop::Cancelled));
        assert_eq!(SourceCoverage::Cancelled.notice(), None);
    }

    #[tokio::test]
    async fn the_server_stops_when_the_client_says_exit() {
        let (service, _socket) = LspService::new(MeshBackend::new);
        let exited = Arc::new(Notify::new());
        let mut watch = ExitWatch {
            service,
            exited: exited.clone(),
        };
        std::future::poll_fn(|cx| watch.poll_ready(cx))
            .await
            .unwrap();
        watch.call(Request::build("exit").finish()).await.unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), exited.notified())
            .await
            .expect("exit is noticed");
    }
}
