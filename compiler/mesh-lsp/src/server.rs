//! Tower-lsp Backend implementation for the Mesh language server.
//!
//! Implements the LSP `LanguageServer` trait with support for:
//! - textDocument/didOpen, didChange, didClose (diagnostics, dropped
//!   when the project changes again before its analysis finishes)
//! - textDocument/codeAction (quick fixes for diagnostic edits)
//! - textDocument/hover (type information)
//! - textDocument/definition (go-to-definition)
//! - textDocument/documentSymbol (Outline, Breadcrumbs, Go-to-Symbol)
//! - textDocument/completion (keyword, type, snippet, scope-aware completions)
//! - textDocument/signatureHelp (parameter info and active parameter tracking)
//! - Server capabilities advertisement

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

use mesh_diagnostics::SourceFile;
use mesh_parser::ast::item::ImplDef;
use mesh_parser::ast::AstNode;
use mesh_parser::SyntaxKind;
use mesh_parser::SyntaxNode;

use crate::analysis::{self, AnalysisResult};
use crate::diagnostics::{self, PublishedDiagnostic};
use crate::syntax::name_child_text;
use crate::SourceValidator;

/// Per-document state stored in the server.
struct DocumentState {
    /// The latest source text.
    source: String,
    /// Which edit `source` is; see [`Documents::edit`].
    revision: u64,
    version: i32,
    path: Option<PathBuf>,
    scope: DiagnosticScope,
    owner: AnalysisOwner,
    /// The analysis of the latest text analyzed: of an older text while an
    /// analysis runs, and `None` until the first one is done.
    analysis: Option<AnalysisResult>,
}

/// The open documents, by URI.
#[derive(Default)]
struct Documents {
    open: HashMap<Url, DocumentState>,
    diagnostics: HashMap<DiagnosticScope, ScopeDiagnostics>,
    last_revision: u64,
    last_generation: u64,
}

#[derive(Clone, Eq, Hash, PartialEq)]
enum DiagnosticScope {
    Project(PathBuf),
    Loose(Url),
}

/// Which analysis owns a set of published diagnostics inside a scope.
#[derive(Clone, Eq, Hash, PartialEq)]
enum AnalysisOwner {
    Project,
    TestHelpers,
    TestFile(Url),
    Law(Url),
    Loose(Url),
}

#[derive(Default)]
struct OwnerDiagnostics {
    revision: u64,
    queued_generation: u64,
    cancelled: Arc<AtomicBool>,
    published_revision: u64,
    published_generation: u64,
    loaded: bool,
    preparation: HashMap<Url, Vec<PublishedDiagnostic>>,
    incomplete: Option<&'static str>,
    by_uri: HashMap<Url, Vec<PublishedDiagnostic>>,
}

#[derive(Default)]
struct ScopeDiagnostics {
    entry: Option<Url>,
    owners: HashMap<AnalysisOwner, OwnerDiagnostics>,
    by_uri: HashMap<Url, Vec<PublishedDiagnostic>>,
}

fn uri_role(scope: &DiagnosticScope, uri: &Url) -> Option<analysis::ProjectRole> {
    let DiagnosticScope::Project(root) = scope else {
        return None;
    };
    analysis::canonical_file_path(uri.as_str()).map(|path| analysis::project_role(root, &path))
}

fn owner_covers_uri(
    scope: &DiagnosticScope,
    entry: Option<&Url>,
    owner: &AnalysisOwner,
    uri: &Url,
    role: Option<analysis::ProjectRole>,
) -> bool {
    let DiagnosticScope::Project(_) = scope else {
        return true;
    };
    if role == Some(analysis::ProjectRole::Law) {
        return matches!(owner, AnalysisOwner::Law(law_uri) if law_uri == uri);
    }
    match owner {
        AnalysisOwner::Law(_) => false,
        AnalysisOwner::Loose(_) => true,
        AnalysisOwner::Project => !matches!(
            role,
            Some(analysis::ProjectRole::TestFile | analysis::ProjectRole::TestHelper)
        ),
        AnalysisOwner::TestHelpers => role != Some(analysis::ProjectRole::TestFile),
        AnalysisOwner::TestFile(test_uri) => {
            if role == Some(analysis::ProjectRole::TestFile) {
                test_uri == uri
            } else {
                entry != Some(uri)
            }
        }
    }
}

fn owner_sort_key(owner: &AnalysisOwner) -> (u8, &str) {
    match owner {
        AnalysisOwner::Project => (0, ""),
        AnalysisOwner::TestHelpers => (1, ""),
        AnalysisOwner::TestFile(uri) => (2, uri.as_str()),
        AnalysisOwner::Law(uri) => (3, uri.as_str()),
        AnalysisOwner::Loose(uri) => (4, uri.as_str()),
    }
}

fn lsp_diagnostics_equal(
    left: Option<&Vec<PublishedDiagnostic>>,
    right: Option<&Vec<PublishedDiagnostic>>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.lsp == y.lsp)
        }
        _ => false,
    }
}

impl ScopeDiagnostics {
    fn recompute_effective(
        &mut self,
        scope: &DiagnosticScope,
    ) -> HashMap<Url, Vec<PublishedDiagnostic>> {
        let mut uris = HashSet::new();
        for owner in self.owners.values() {
            if owner.published_generation > 0 {
                uris.extend(owner.by_uri.keys().cloned());
                if owner.published_revision == owner.revision {
                    uris.extend(owner.preparation.keys().cloned());
                }
            }
        }
        let mut next = HashMap::with_capacity(uris.len());
        let mut owners: Vec<_> = self.owners.iter().collect();
        owners.sort_unstable_by(|(a, _), (b, _)| owner_sort_key(a).cmp(&owner_sort_key(b)));
        for uri in uris {
            let diagnostics = match scope {
                DiagnosticScope::Loose(loose_uri) => self
                    .owners
                    .get(&AnalysisOwner::Loose(loose_uri.clone()))
                    .filter(|state| state.published_generation > 0)
                    .and_then(|state| state.by_uri.get(&uri)),
                DiagnosticScope::Project(_) => {
                    let role = uri_role(scope, &uri);
                    self.authoritative_diagnostics(&uri, role)
                }
            };
            let mut combined = diagnostics.cloned().unwrap_or_default();
            for (_, owner) in &owners {
                if owner.published_revision != owner.revision {
                    continue;
                }
                if let Some(preparation) = owner.preparation.get(&uri) {
                    for diagnostic in preparation {
                        if !combined
                            .iter()
                            .any(|existing| existing.lsp == diagnostic.lsp)
                        {
                            combined.push(diagnostic.clone());
                        }
                    }
                }
            }
            if !combined.is_empty() || diagnostics.is_some() {
                next.insert(uri, combined);
            }
        }
        std::mem::replace(&mut self.by_uri, next)
    }

    fn authoritative_diagnostics(
        &self,
        uri: &Url,
        role: Option<analysis::ProjectRole>,
    ) -> Option<&Vec<PublishedDiagnostic>> {
        let published = |owner: &AnalysisOwner| {
            self.owners
                .get(owner)
                .filter(|state| state.published_generation > 0)
        };
        match role {
            Some(analysis::ProjectRole::Law) => {
                published(&AnalysisOwner::Law(uri.clone())).and_then(|state| state.by_uri.get(uri))
            }
            Some(analysis::ProjectRole::TestFile) => {
                published(&AnalysisOwner::TestFile(uri.clone()))
                    .and_then(|state| state.by_uri.get(uri))
            }
            Some(analysis::ProjectRole::TestHelper) => {
                if let Some(helpers) = published(&AnalysisOwner::TestHelpers) {
                    helpers.by_uri.get(uri)
                } else {
                    self.best_test_file_diagnostics(uri)
                }
            }
            _ => {
                if let Some(project) = published(&AnalysisOwner::Project) {
                    project.by_uri.get(uri)
                } else if let Some(helpers) = published(&AnalysisOwner::TestHelpers) {
                    helpers.by_uri.get(uri)
                } else {
                    self.best_test_file_diagnostics(uri)
                }
            }
        }
    }

    fn best_test_file_diagnostics(&self, uri: &Url) -> Option<&Vec<PublishedDiagnostic>> {
        self.owners
            .iter()
            .filter_map(|(owner, state)| {
                let AnalysisOwner::TestFile(test_uri) = owner else {
                    return None;
                };
                if state.published_generation == 0 {
                    return None;
                }
                let diagnostics = state.by_uri.get(uri)?;
                Some((
                    (state.loaded, diagnostics.len(), test_uri.as_str()),
                    diagnostics,
                ))
            })
            .max_by(|(a, _), (b, _)| a.cmp(b))
            .map(|(_, diagnostics)| diagnostics)
    }
}

#[derive(Debug, PartialEq)]
struct Publication {
    uri: Url,
    version: Option<i32>,
    diagnostics: Vec<Diagnostic>,
}

/// One text of a document to analyze, with the open documents as they
/// were when it was the latest.
struct Pending {
    uri: Url,
    revision: u64,
    generation: u64,
    force_publish: bool,
    cancelled: Arc<AtomicBool>,
    source: String,
    open_documents: Vec<(String, String)>,
}

impl Documents {
    /// Records `source` as the document's latest text. Each edit gets a
    /// revision no edit had before, of any document and across closing and
    /// reopening, so an analysis of an older text is recognized.
    fn edit(&mut self, uri: &Url, version: i32, source: String) -> Vec<Pending> {
        let state = self.open.entry(uri.clone()).or_insert_with(|| {
            let path = analysis::canonical_file_path(uri.as_str());
            let (scope, owner) = match path
                .as_deref()
                .and_then(|path| analysis::find_project_root(path).map(|root| (root, path)))
            {
                Some((root, path)) => {
                    let owner = match analysis::project_role(&root, path) {
                        analysis::ProjectRole::Project => AnalysisOwner::Project,
                        analysis::ProjectRole::TestHelper => AnalysisOwner::TestHelpers,
                        analysis::ProjectRole::TestFile => AnalysisOwner::TestFile(uri.clone()),
                        analysis::ProjectRole::Law => AnalysisOwner::Law(uri.clone()),
                    };
                    (DiagnosticScope::Project(root), owner)
                }
                None => (
                    DiagnosticScope::Loose(uri.clone()),
                    AnalysisOwner::Loose(uri.clone()),
                ),
            };
            DocumentState {
                source: String::new(),
                revision: 0,
                version,
                path,
                scope,
                owner,
                analysis: None,
            }
        });
        state.source = source;
        state.version = version;
        let scope = state.scope.clone();
        let owner = state.owner.clone();
        self.last_generation += 1;
        let generation = self.last_generation;
        let mut pending = vec![self.start_analysis(uri, generation, true)];
        pending.extend(self.dependent_pending(&scope, &owner, generation));
        pending
    }

    fn start_analysis(&mut self, uri: &Url, generation: u64, force_publish: bool) -> Pending {
        self.last_revision += 1;
        let revision = self.last_revision;
        let state = self.open.get_mut(uri).expect("analyzing an open document");
        state.revision = revision;
        let owner_state = self
            .diagnostics
            .entry(state.scope.clone())
            .or_default()
            .owners
            .entry(state.owner.clone())
            .or_default();
        owner_state.cancelled.store(true, Ordering::Relaxed);
        owner_state.cancelled = Arc::new(AtomicBool::new(false));
        let cancelled = owner_state.cancelled.clone();
        owner_state.revision = revision;
        owner_state.queued_generation = generation;
        let source = state.source.clone();
        let mut open: Vec<_> = self.open.iter().collect();
        open.sort_unstable_by_key(|(_, state)| state.revision);
        Pending {
            uri: uri.clone(),
            revision,
            generation,
            force_publish,
            cancelled,
            source,
            open_documents: open
                .into_iter()
                .map(|(uri, state)| (uri.to_string(), state.source.clone()))
                .collect(),
        }
    }

    fn watched(&mut self, paths: &[PathBuf]) -> Vec<Pending> {
        let mut owners = HashSet::new();
        for state in self.open.values() {
            if matches!(state.owner, AnalysisOwner::Law(_)) {
                continue;
            }
            let affected = match &state.scope {
                DiagnosticScope::Project(root) => paths.iter().any(|path| path.starts_with(root)),
                DiagnosticScope::Loose(_) => {
                    state.path.as_ref().is_some_and(|path| paths.contains(path))
                }
            };
            if affected {
                owners.insert((state.scope.clone(), state.owner.clone()));
            }
        }
        let mut targets: Vec<_> = owners
            .into_iter()
            .filter_map(|(scope, owner)| self.owner_document(&scope, &owner))
            .collect();
        targets.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        self.last_generation += 1;
        let generation = self.last_generation;
        targets
            .iter()
            .map(|uri| self.start_analysis(uri, generation, true))
            .collect()
    }

    fn owner_document(&self, scope: &DiagnosticScope, owner: &AnalysisOwner) -> Option<Url> {
        self.open
            .iter()
            .filter(|(_, state)| &state.scope == scope && &state.owner == owner)
            .max_by_key(|(_, state)| state.revision)
            .map(|(uri, _)| uri.clone())
    }

    fn is_current(&self, pending: &Pending) -> bool {
        if pending.cancelled.load(Ordering::Relaxed) {
            return false;
        }
        let Some(state) = self
            .open
            .get(&pending.uri)
            .filter(|state| state.revision == pending.revision)
        else {
            return false;
        };
        self.diagnostics
            .get(&state.scope)
            .and_then(|scope| scope.owners.get(&state.owner))
            .is_some_and(|owner| owner.revision == pending.revision)
    }

    /// Other analyses in `scope` whose results depend on files owned by
    /// `changed_owner`. Editing a project module refreshes open helpers and
    /// test files; editing a test file affects no other analysis.
    fn dependent_pending(
        &mut self,
        scope: &DiagnosticScope,
        changed_owner: &AnalysisOwner,
        generation: u64,
    ) -> Vec<Pending> {
        let mut targets = Vec::new();
        match changed_owner {
            AnalysisOwner::Project => {
                if let Some(helper) = self.owner_document(scope, &AnalysisOwner::TestHelpers) {
                    targets.push(helper);
                }
                let mut tests: Vec<Url> = self
                    .open
                    .iter()
                    .filter(|(_, state)| {
                        &state.scope == scope && matches!(state.owner, AnalysisOwner::TestFile(_))
                    })
                    .map(|(uri, _)| uri.clone())
                    .collect();
                tests.sort_by(|a, b| a.as_str().cmp(b.as_str()));
                targets.extend(tests);
            }
            AnalysisOwner::TestHelpers => {
                let mut tests: Vec<Url> = self
                    .open
                    .iter()
                    .filter(|(_, state)| {
                        &state.scope == scope && matches!(state.owner, AnalysisOwner::TestFile(_))
                    })
                    .map(|(uri, _)| uri.clone())
                    .collect();
                tests.sort_by(|a, b| a.as_str().cmp(b.as_str()));
                targets.extend(tests);
            }
            AnalysisOwner::TestFile(_) | AnalysisOwner::Law(_) | AnalysisOwner::Loose(_) => {}
        }
        targets
            .into_iter()
            .map(|uri| self.start_analysis(&uri, generation, true))
            .collect()
    }

    fn close(&mut self, uri: &Url) -> (Vec<Pending>, Vec<Publication>) {
        let Some(state) = self.open.remove(uri) else {
            return (vec![], vec![]);
        };
        if let Some(owner) = self
            .diagnostics
            .get(&state.scope)
            .and_then(|scope| scope.owners.get(&state.owner))
        {
            owner.cancelled.store(true, Ordering::Relaxed);
        }
        let has_remaining_in_scope = self.open.values().any(|other| other.scope == state.scope);
        if !has_remaining_in_scope {
            let mut by_uri = self.diagnostics.remove(&state.scope).unwrap().by_uri;
            by_uri.entry(uri.clone()).or_default();
            let clears = by_uri
                .into_keys()
                .map(|uri| self.publication(uri, vec![]))
                .collect();
            return (vec![], clears);
        }

        self.last_generation += 1;
        let generation = self.last_generation;
        let same_owner = self.owner_document(&state.scope, &state.owner);
        let mut pending = Vec::new();
        let mut updates = Vec::new();
        if let Some(remaining) = same_owner {
            pending.push(self.start_analysis(&remaining, generation, true));
        } else if let Some(prev_effective) = self.diagnostics.get_mut(&state.scope).map(|scope| {
            scope.owners.remove(&state.owner);
            scope.recompute_effective(&state.scope)
        }) {
            updates = self.diff_publications(
                &prev_effective,
                &self.diagnostics[&state.scope].by_uri,
                None,
            );
        }
        pending.extend(self.dependent_pending(&state.scope, &state.owner, generation));
        (pending, updates)
    }

    /// Keeps the active document's analysis for queries. Each analysis owns
    /// the diagnostics it reports: authoritative owners govern project and
    /// helper files, and when a fresher analysis disagrees with an older
    /// owner on a shared URI, the older owner is queued to refresh at the
    /// same generation instead of having its diagnostics pruned.
    fn finish(
        &mut self,
        pending: &Pending,
        analysis: AnalysisResult,
    ) -> Option<(Vec<Publication>, Vec<Pending>)> {
        let state = self
            .open
            .get_mut(&pending.uri)
            .filter(|state| state.revision == pending.revision)?;
        let scope = state.scope.clone();
        let owner = state.owner.clone();
        state.analysis = Some(analysis);
        if pending.cancelled.load(Ordering::Relaxed)
            || self.diagnostics.get(&scope)?.owners.get(&owner)?.revision != pending.revision
        {
            return None;
        }

        let analysis = self.open.get(&pending.uri)?.analysis.as_ref()?;
        let loaded = analysis.loaded;
        let mut open_by_path = HashMap::new();
        for (uri, _) in &pending.open_documents {
            let uri = Url::parse(uri).expect("the URI of an open document");
            if let Some(path) = self.open.get(&uri).and_then(|state| state.path.as_deref()) {
                open_by_path.insert(path, uri);
            }
        }
        let uri_for = |path: &Path| {
            if path == analysis.file.path() {
                Some(pending.uri.clone())
            } else {
                open_by_path
                    .get(path)
                    .cloned()
                    .or_else(|| Url::from_file_path(path).ok())
            }
        };
        let entry_uri = analysis.entry.as_deref().and_then(&uri_for);
        let owner_by_uri = diagnostics::by_uri(&analysis.diagnostics, &analysis.file, &uri_for);
        let preparation_anchor = match &scope {
            DiagnosticScope::Project(root) if !matches!(owner, AnalysisOwner::Law(_)) => {
                SourceFile::unread(root.join("mesh.toml"))
            }
            _ => analysis.file.clone(),
        };
        let preparation = analysis
            .preparation
            .as_ref()
            .map_or_else(HashMap::new, |outcome| {
                diagnostics::by_uri(&outcome.diagnostics, &preparation_anchor, &uri_for)
            });
        let incomplete = analysis
            .preparation
            .as_ref()
            .map(|outcome| outcome.incomplete);
        let mut disagreed_owners = Vec::new();
        let prev_effective = {
            let scope_diagnostics = self.diagnostics.get_mut(&scope)?;
            if entry_uri.is_some() {
                scope_diagnostics.entry = entry_uri;
            }
            let entry = scope_diagnostics.entry.clone();
            let mut role_cache: HashMap<Url, Option<analysis::ProjectRole>> = HashMap::new();
            let mut role_for = |uri: &Url| -> Option<analysis::ProjectRole> {
                *role_cache
                    .entry(uri.clone())
                    .or_insert_with(|| uri_role(&scope, uri))
            };
            for (other_owner, other_state) in &scope_diagnostics.owners {
                if other_owner == &owner || other_state.queued_generation >= pending.generation {
                    continue;
                }
                let owner_reports_diff = owner_by_uri.iter().any(|(uri, diagnostics)| {
                    let role = role_for(uri);
                    owner_covers_uri(&scope, entry.as_ref(), other_owner, uri, role)
                        && !lsp_diagnostics_equal(Some(diagnostics), other_state.by_uri.get(uri))
                });
                let other_reports_diff = loaded
                    && other_state.by_uri.iter().any(|(uri, diagnostics)| {
                        let role = role_for(uri);
                        owner_covers_uri(&scope, entry.as_ref(), &owner, uri, role)
                            && !lsp_diagnostics_equal(owner_by_uri.get(uri), Some(diagnostics))
                    });
                if owner_reports_diff || other_reports_diff {
                    disagreed_owners.push(other_owner.clone());
                }
            }
            let owner_diagnostics = scope_diagnostics.owners.get_mut(&owner)?;
            owner_diagnostics.published_revision = pending.revision;
            owner_diagnostics.published_generation = pending.generation;
            owner_diagnostics.loaded = loaded;
            owner_diagnostics.by_uri = owner_by_uri;
            owner_diagnostics.preparation = preparation;
            owner_diagnostics.incomplete = incomplete;
            scope_diagnostics.recompute_effective(&scope)
        };

        let updates = self.diff_publications(
            &prev_effective,
            &self.diagnostics[&scope].by_uri,
            pending.force_publish.then_some(&pending.uri),
        );
        disagreed_owners.sort_by(|a, b| owner_sort_key(a).cmp(&owner_sort_key(b)));
        let followup_uris: Vec<Url> = disagreed_owners
            .into_iter()
            .filter_map(|other_owner| self.owner_document(&scope, &other_owner))
            .collect();
        let followups = followup_uris
            .into_iter()
            .map(|doc_uri| self.start_analysis(&doc_uri, pending.generation, false))
            .collect();
        Some((updates, followups))
    }

    fn diff_publications(
        &self,
        prev_effective: &HashMap<Url, Vec<PublishedDiagnostic>>,
        current_effective: &HashMap<Url, Vec<PublishedDiagnostic>>,
        force_uri: Option<&Url>,
    ) -> Vec<Publication> {
        let mut updates = Vec::new();
        for (uri, diagnostics) in current_effective {
            let changed = prev_effective
                .get(uri)
                .map(|prev| prev.iter().map(|d| &d.lsp).collect::<Vec<_>>())
                != Some(diagnostics.iter().map(|d| &d.lsp).collect::<Vec<_>>());
            if force_uri == Some(uri) || changed {
                updates.push(self.publication(
                    uri.clone(),
                    diagnostics.iter().map(|d| d.lsp.clone()).collect(),
                ));
            }
        }
        if let Some(uri) = force_uri {
            if !current_effective.contains_key(uri) {
                updates.push(self.publication(uri.clone(), vec![]));
            }
        }
        for old_uri in prev_effective.keys() {
            if !current_effective.contains_key(old_uri) && force_uri != Some(old_uri) {
                updates.push(self.publication(old_uri.clone(), vec![]));
            }
        }
        updates
    }

    fn publication(&self, uri: Url, diagnostics: Vec<Diagnostic>) -> Publication {
        Publication {
            version: self.open.get(&uri).map(|state| state.version),
            uri,
            diagnostics,
        }
    }

    fn published_diagnostics(&self, uri: &Url) -> Option<&[PublishedDiagnostic]> {
        if let Some(open) = self.open.get(uri) {
            let scope = self.diagnostics.get(&open.scope)?;
            let owner = scope.owners.get(&open.owner)?;
            return (owner.published_revision == owner.revision)
                .then(|| scope.by_uri.get(uri).map(Vec::as_slice))
                .flatten();
        }
        self.diagnostics
            .values()
            .filter_map(|scope| {
                let diagnostics = scope.by_uri.get(uri)?;
                let revision = scope
                    .owners
                    .values()
                    .filter(|owner| {
                        owner.published_revision == owner.revision
                            && (owner.by_uri.contains_key(uri)
                                || owner.preparation.contains_key(uri))
                    })
                    .map(|owner| owner.published_revision)
                    .max()?;
                Some((revision, diagnostics.as_slice()))
            })
            .max_by_key(|(revision, _)| *revision)
            .map(|(_, diagnostics)| diagnostics)
    }

    /// The latest analysis of the document at `uri`.
    fn analysis(&self, uri: &Url) -> Option<&AnalysisResult> {
        let state = self.open.get(uri)?;
        if state.path.as_deref().is_some_and(analysis::is_law) {
            return None;
        }
        state.analysis.as_ref()
    }

    fn incomplete(&self, uri: &Url) -> Option<&'static str> {
        let state = self.open.get(uri)?;
        self.diagnostics
            .get(&state.scope)?
            .owners
            .get(&state.owner)?
            .incomplete
    }
}

/// Type checking recurses as deep as the program nests, so analysis gets
/// the stack meshc's compiler thread has.
const ANALYSIS_STACK_BYTES: usize = 512 * 1024 * 1024;

/// Analyzes `pending` on a thread of its own, so the server goes on
/// reading the editor's messages, and an edit made meanwhile is seen.
async fn analyze(
    pending: Pending,
    validator: Option<&'static dyn SourceValidator>,
) -> Option<(Pending, AnalysisResult)> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("mesh-lsp-analysis".to_string())
        .stack_size(ANALYSIS_STACK_BYTES)
        .spawn(move || {
            let analysis = analysis::analyze_document_with_validator(
                pending.uri.as_str(),
                &pending.source,
                &pending.open_documents,
                validator,
                &pending.cancelled,
            );
            let _ = sender.send((pending, analysis));
        })
        .ok()?;
    receiver.await.ok()
}

/// The Mesh LSP server backend.
///
/// Holds a reference to the LSP client (for sending notifications like
/// diagnostics) and an in-memory document store keyed by URI.
pub struct MeshBackend {
    /// The LSP client used to send notifications (e.g., publishDiagnostics).
    client: Client,
    documents: Mutex<Documents>,
    /// Held from finding an analysis current until its diagnostics are
    /// sent, so that an older text's cannot be sent after a newer one's.
    publishing: tokio::sync::Mutex<()>,
    validator: Option<&'static dyn SourceValidator>,
}

impl MeshBackend {
    /// Create a new Mesh LSP backend.
    pub fn new(client: Client) -> Self {
        Self::with_validator(client, None)
    }

    pub(crate) fn with_validator(
        client: Client,
        validator: Option<&'static dyn SourceValidator>,
    ) -> Self {
        Self {
            client,
            documents: Mutex::new(Documents::default()),
            publishing: tokio::sync::Mutex::new(()),
            validator,
        }
    }

    /// Analyze the document's new text and publish its diagnostics, unless
    /// it changes again first.
    async fn analyze_and_publish(&self, uri: Url, version: i32, source: String) {
        let pending = {
            let _publishing = self.publishing.lock().await;
            self.documents.lock().unwrap().edit(&uri, version, source)
        };
        self.publish_analyses(pending).await;
    }

    async fn publish_analyses(&self, pending: Vec<Pending>) {
        let mut queue = VecDeque::from(pending);
        while let Some(item) = queue.pop_front() {
            if !self.documents.lock().unwrap().is_current(&item) {
                continue;
            }
            let uri = item.uri.clone();
            let Some((item, analysis)) = analyze(item, self.validator).await else {
                self.client
                    .log_message(
                        MessageType::ERROR,
                        format!("The analysis of {uri} did not finish"),
                    )
                    .await;
                continue;
            };
            let _publishing = self.publishing.lock().await;
            let (result, notice) = {
                let mut documents = self.documents.lock().unwrap();
                let before = documents.incomplete(&item.uri);
                let result = documents.finish(&item, analysis);
                let now = documents.incomplete(&item.uri);
                (result, now.filter(|status| Some(*status) != before))
            };
            if let Some((updates, followups)) = result {
                self.publish(updates).await;
                if let Some(notice) = notice {
                    self.client
                        .log_message(MessageType::INFO, format!("{uri}: {notice}"))
                        .await;
                }
                queue.extend(followups);
            }
        }
    }

    async fn publish(&self, updates: Vec<Publication>) {
        for update in updates {
            self.client
                .publish_diagnostics(update.uri, update.diagnostics, update.version)
                .await;
        }
    }
}

#[tower_lsp::async_trait]
impl LanguageServer for MeshBackend {
    async fn initialize(&self, _: InitializeParams) -> Result<InitializeResult> {
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                definition_provider: Some(OneOf::Left(true)),
                document_symbol_provider: Some(OneOf::Left(true)),
                document_formatting_provider: Some(OneOf::Left(true)),
                code_action_provider: Some(CodeActionProviderCapability::Options(
                    CodeActionOptions {
                        code_action_kinds: Some(vec![CodeActionKind::QUICKFIX]),
                        ..Default::default()
                    },
                )),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: None,
                    resolve_provider: Some(false),
                    ..Default::default()
                }),
                signature_help_provider: Some(SignatureHelpOptions {
                    trigger_characters: Some(vec!["(".to_string(), ",".to_string()]),
                    retrigger_characters: None,
                    work_done_progress_options: Default::default(),
                }),
                ..Default::default()
            },
            ..Default::default()
        })
    }

    async fn initialized(&self, _: InitializedParams) {
        self.client
            .log_message(MessageType::INFO, "Mesh LSP server initialized")
            .await;
    }

    async fn shutdown(&self) -> Result<()> {
        for scope in self.documents.lock().unwrap().diagnostics.values() {
            for owner in scope.owners.values() {
                owner.cancelled.store(true, Ordering::Relaxed);
            }
        }
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let document = params.text_document;
        self.analyze_and_publish(document.uri, document.version, document.text)
            .await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let document = params.text_document;
        // We use TextDocumentSyncKind::FULL, so the first content change
        // contains the entire document.
        if let Some(change) = params.content_changes.into_iter().next() {
            self.analyze_and_publish(document.uri, document.version, change.text)
                .await;
        }
    }

    async fn did_change_watched_files(&self, params: DidChangeWatchedFilesParams) {
        let paths = params
            .changes
            .iter()
            .filter_map(|event| analysis::canonical_file_path(event.uri.as_str()))
            .collect::<Vec<_>>();
        let pending = {
            let _publishing = self.publishing.lock().await;
            self.documents.lock().unwrap().watched(&paths)
        };
        self.publish_analyses(pending).await;
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let pending = {
            let _publishing = self.publishing.lock().await;
            let (pending, clears) = self
                .documents
                .lock()
                .unwrap()
                .close(&params.text_document.uri);
            self.publish(clears).await;
            pending
        };
        self.publish_analyses(pending).await;
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        if params.context.only.as_ref().is_some_and(|kinds| {
            !kinds
                .iter()
                .any(|kind| kind == &CodeActionKind::QUICKFIX || kind.as_str().is_empty())
        }) {
            return Ok(None);
        }
        let docs = self.documents.lock().unwrap();
        let Some(diagnostics) = docs.published_diagnostics(&params.text_document.uri) else {
            return Ok(None);
        };
        let actions: Vec<_> = diagnostics
            .iter()
            .filter(|d| {
                ranges_overlap(d.lsp.range, params.range)
                    || params.context.diagnostics.iter().any(|provided| {
                        provided.range == d.lsp.range
                            && provided.code == d.lsp.code
                            && provided.message == d.lsp.message
                    })
            })
            .filter_map(PublishedDiagnostic::quick_fix)
            .map(CodeActionOrCommand::CodeAction)
            .collect();
        Ok((!actions.is_empty()).then_some(actions))
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;

        let docs = self.documents.lock().unwrap();
        let Some(analysis) = docs.analysis(uri) else {
            return Ok(None);
        };

        // Positions are converted against the analyzed text (see
        // `AnalysisResult::file`).
        let type_info = analysis::type_at_position(&analysis.file, &analysis.typeck, &position);

        match type_info {
            Some(ty_str) => Ok(Some(Hover {
                contents: HoverContents::Markup(MarkupContent {
                    kind: MarkupKind::Markdown,
                    value: format!("```mesh\n{}\n```", ty_str),
                }),
                range: None,
            })),
            None => Ok(None),
        }
    }

    async fn goto_definition(
        &self,
        params: GotoDefinitionParams,
    ) -> Result<Option<GotoDefinitionResponse>> {
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .clone();
        let position = params.text_document_position_params.position;

        let docs = self.documents.lock().unwrap();
        let Some(analysis) = docs.analysis(&uri) else {
            return Ok(None);
        };

        // Convert LSP position to byte offset.
        let offset = match analysis::position_to_offset(&analysis.file, &position) {
            Some(o) => o,
            None => return Ok(None),
        };

        // Traverse the CST to find the definition.
        let root = analysis.parse.syntax();
        let def_range = match crate::definition::find_definition(&root, offset) {
            Some(r) => r,
            None => return Ok(None),
        };

        let location = Location {
            range: analysis::text_range_to_range(&analysis.file, def_range),
            uri,
        };

        Ok(Some(GotoDefinitionResponse::Scalar(location)))
    }

    async fn document_symbol(
        &self,
        params: DocumentSymbolParams,
    ) -> Result<Option<DocumentSymbolResponse>> {
        let docs = self.documents.lock().unwrap();
        let Some(analysis) = docs.analysis(&params.text_document.uri) else {
            return Ok(None);
        };

        let root = analysis.parse.syntax();
        let symbols = collect_symbols(&analysis.file, &root);

        Ok(Some(DocumentSymbolResponse::Nested(symbols)))
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let position = params.text_document_position.position;

        let docs = self.documents.lock().unwrap();
        let Some(analysis) = docs.analysis(&params.text_document_position.text_document.uri) else {
            return Ok(None);
        };

        let items = crate::completion::compute_completions(analysis, &position);

        if items.is_empty() {
            Ok(None)
        } else {
            Ok(Some(CompletionResponse::Array(items)))
        }
    }

    async fn signature_help(&self, params: SignatureHelpParams) -> Result<Option<SignatureHelp>> {
        let uri = &params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;

        let docs = self.documents.lock().unwrap();
        let Some(analysis) = docs.analysis(uri) else {
            return Ok(None);
        };

        Ok(crate::signature_help::compute_signature_help(
            analysis, &position,
        ))
    }

    async fn formatting(&self, params: DocumentFormattingParams) -> Result<Option<Vec<TextEdit>>> {
        let docs = self.documents.lock().unwrap();
        let Some(doc) = docs.open.get(&params.text_document.uri) else {
            return Ok(None);
        };

        if doc.path.as_deref().is_some_and(analysis::is_law) {
            return Ok(None);
        }
        let config = mesh_fmt::FormatConfig {
            indent_size: params.options.tab_size as usize,
            ..Default::default()
        };
        let formatted = mesh_fmt::format_source(&doc.source, &config);

        if formatted == doc.source {
            return Ok(None);
        }

        // Full-document replacement: single TextEdit covering entire document.
        let end = analysis::offset_to_position(
            &SourceFile::new("", doc.source.as_str()),
            doc.source.len(),
        );
        Ok(Some(vec![TextEdit {
            range: Range::new(Position::new(0, 0), end),
            new_text: formatted,
        }]))
    }
}

fn ranges_overlap(first: Range, second: Range) -> bool {
    if first.start == first.end || second.start == second.end {
        first.start <= second.end && second.start <= first.end
    } else {
        first.start < second.end && second.start < first.end
    }
}

/// Walk CST children and collect document symbols for the Outline panel.
///
/// Recursively descends into container nodes (modules, actors, services,
/// interfaces, impls) to produce a hierarchical symbol tree.
fn collect_symbols(file: &SourceFile, node: &SyntaxNode) -> Vec<DocumentSymbol> {
    node.children()
        .filter_map(|child| {
            let kind = match child.kind() {
                SyntaxKind::FN_DEF | SyntaxKind::CALL_HANDLER | SyntaxKind::CAST_HANDLER => {
                    SymbolKind::FUNCTION
                }
                SyntaxKind::STRUCT_DEF => SymbolKind::STRUCT,
                SyntaxKind::MODULE_DEF => SymbolKind::MODULE,
                SyntaxKind::ACTOR_DEF | SyntaxKind::SERVICE_DEF | SyntaxKind::SUPERVISOR_DEF => {
                    SymbolKind::CLASS
                }
                SyntaxKind::INTERFACE_DEF => SymbolKind::INTERFACE,
                SyntaxKind::IMPL_DEF => SymbolKind::OBJECT,
                SyntaxKind::LET_BINDING => SymbolKind::VARIABLE,
                SyntaxKind::SUM_TYPE_DEF => SymbolKind::ENUM,
                SyntaxKind::TYPE_ALIAS_DEF => SymbolKind::TYPE_PARAMETER,
                _ => return None,
            };
            // An impl has no NAME child: it is named for its interface and
            // type, and selected at its interface.
            let override_name = ImplDef::cast(child.clone()).map(|impl_def| {
                let path = child.children().find(|n| n.kind() == SyntaxKind::PATH);
                (impl_name(&impl_def), path)
            });
            let mut symbol = make_symbol(file, &child, kind, override_name)?;
            // An interface's members are its methods; a module's, an actor's,
            // a service's and an impl's are the definitions in their bodies.
            let members: Vec<DocumentSymbol> = match child.kind() {
                SyntaxKind::INTERFACE_DEF => child
                    .children()
                    .filter(|n| n.kind() == SyntaxKind::INTERFACE_METHOD)
                    .filter_map(|method| make_symbol(file, &method, SymbolKind::FUNCTION, None))
                    .collect(),
                SyntaxKind::MODULE_DEF
                | SyntaxKind::ACTOR_DEF
                | SyntaxKind::SERVICE_DEF
                | SyntaxKind::IMPL_DEF => child
                    .children()
                    .filter(|n| n.kind() == SyntaxKind::BLOCK)
                    .flat_map(|block| collect_symbols(file, &block))
                    .collect(),
                _ => Vec::new(),
            };
            if !members.is_empty() {
                symbol.children = Some(members);
            }
            Some(symbol)
        })
        .collect()
}

/// An impl's display name: `impl Show for Point`.
fn impl_name(impl_def: &ImplDef) -> String {
    match (impl_def.interface_name(), impl_def.type_name()) {
        (Some(interface), Some(ty)) => format!("impl {} for {}", interface.text(), ty.text()),
        (Some(interface), None) => format!("impl {}", interface.text()),
        _ => "impl".to_string(),
    }
}

/// Construct a `DocumentSymbol` from a CST node: its whole range, and its
/// name's for the selection.
///
/// The `override_name` parameter allows callers (e.g., for IMPL_DEF) to provide
/// a custom name and an alternative node for the selection range; without
/// one, the selection is the whole node.
fn make_symbol(
    file: &SourceFile,
    node: &SyntaxNode,
    kind: SymbolKind,
    override_name: Option<(String, Option<SyntaxNode>)>,
) -> Option<DocumentSymbol> {
    let (name, selection) = match override_name {
        Some(name_and_selection) => name_and_selection,
        None => (
            name_child_text(node)?,
            node.children().find(|n| n.kind() == SyntaxKind::NAME),
        ),
    };
    let range = analysis::text_range_to_range(file, node.text_range());
    let selection_range = selection.map_or(range, |selection| {
        analysis::text_range_to_range(file, selection.text_range())
    });

    #[allow(deprecated)] // `deprecated` field is deprecated but required by the struct
    Some(DocumentSymbol {
        name,
        detail: None,
        kind,
        tags: None,
        deprecated: None,
        range,
        selection_range,
        children: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every kind of definition is a symbol, with its members nested.
    #[test]
    fn every_definition_kind_is_a_document_symbol() {
        let source = "module Geo do\n  pub fn area(r) = r * r\nend\n\nstruct Point do\n  x :: Int\nend\n\ntype Shape do\n  Dot\nend\n\ntype Id = Int\n\ninterface Named do\n  fn name(self) -> String\nend\n\nimpl Named for Point do\n  fn name(self) -> String do\n    \"p\"\n  end\nend\n\nactor Pinger() do\n  1\nend\n\nservice Counter do\n  fn init() -> Int do\n    0\n  end\n  call Get() :: Int do |n|\n    (n, n)\n  end\n  cast Add(k :: Int) do |n|\n    n + k\n  end\nend\n\nsupervisor Sup do\n  strategy: one_for_one\nend\n\nlet limit = 3\n";
        let parse = mesh_parser::parse(source);
        assert!(parse.ok(), "{:?}", parse.errors());
        let symbols = collect_symbols(&SourceFile::new("", source), &parse.syntax());
        let described: Vec<(String, SymbolKind, Vec<String>)> = symbols
            .iter()
            .map(|symbol| {
                let members = symbol
                    .children
                    .iter()
                    .flatten()
                    .map(|member| member.name.clone())
                    .collect();
                (symbol.name.clone(), symbol.kind, members)
            })
            .collect();
        let expected = [
            ("Geo", SymbolKind::MODULE, vec!["area"]),
            ("Point", SymbolKind::STRUCT, vec![]),
            ("Shape", SymbolKind::ENUM, vec![]),
            ("Id", SymbolKind::TYPE_PARAMETER, vec![]),
            ("Named", SymbolKind::INTERFACE, vec!["name"]),
            ("impl Named for Point", SymbolKind::OBJECT, vec!["name"]),
            ("Pinger", SymbolKind::CLASS, vec![]),
            ("Counter", SymbolKind::CLASS, vec!["init", "Get", "Add"]),
            ("Sup", SymbolKind::CLASS, vec![]),
            ("limit", SymbolKind::VARIABLE, vec![]),
        ];
        assert_eq!(described.len(), expected.len(), "{described:?}");
        for ((name, kind, members), (want_name, want_kind, want_members)) in
            described.iter().zip(expected)
        {
            assert_eq!((name.as_str(), *kind), (want_name, want_kind));
            assert_eq!(members, &want_members);
        }
    }

    /// An impl still being typed is named for as much of it as there is.
    #[test]
    fn an_incomplete_impl_is_named_for_what_it_has() {
        for (source, expected) in [
            ("impl Named do\nend\n", "impl Named"),
            ("impl do\nend\n", "impl"),
        ] {
            let parse = mesh_parser::parse(source);
            let names: Vec<_> = collect_symbols(&SourceFile::new("", source), &parse.syntax())
                .into_iter()
                .map(|symbol| symbol.name)
                .collect();
            assert_eq!(names, [expected], "{source:?}");
        }
    }

    fn analyzed(pending: &Pending) -> AnalysisResult {
        analysis::analyze_document(
            pending.uri.as_str(),
            &pending.source,
            &pending.open_documents,
        )
    }

    /// An analysis that finishes after the document changed or closed is
    /// about a text the editor no longer shows: it is not published, and
    /// the newer text's analysis stays the one queries read.
    #[test]
    fn an_analysis_of_a_text_since_replaced_is_dropped() {
        let uri = Url::parse("file:///nowhere/main.mpl").unwrap();
        let broken = "fn main() do\n  let n :: Int = \"one\"\nend\n";
        let fixed = "fn main() do\n  let n :: Int = 1\nend\n";
        let mut documents = Documents::default();

        let first = documents.edit(&uri, 1, broken.to_string()).remove(0);
        let second = documents.edit(&uri, 2, fixed.to_string()).remove(0);
        assert!(first.cancelled.load(Ordering::Relaxed));
        assert!(!second.cancelled.load(Ordering::Relaxed));
        let (first_analysis, second_analysis) = (analyzed(&first), analyzed(&second));
        assert_eq!(
            documents.finish(&second, second_analysis).map(|(u, _)| u),
            Some(vec![Publication {
                uri: uri.clone(),
                version: Some(2),
                diagnostics: vec![],
            }])
        );
        assert!(documents.finish(&first, first_analysis).is_none());
        assert_eq!(documents.analysis(&uri).unwrap().source(), fixed);

        let third = documents.edit(&uri, 3, broken.to_string()).remove(0);
        documents.close(&uri);
        let third_analysis = analyzed(&third);
        assert!(documents.finish(&third, third_analysis).is_none());

        // Reopened at the version it had before it closed, it is a new text.
        let reopened = documents.edit(&uri, 3, fixed.to_string()).remove(0);
        assert!(documents.finish(&third, analyzed(&third)).is_none());
        let published = documents
            .finish(&reopened, analyzed(&reopened))
            .map(|(u, _)| u);
        assert_eq!(
            published,
            Some(vec![Publication {
                uri,
                version: Some(3),
                diagnostics: vec![],
            }])
        );
    }

    #[test]
    fn a_newer_sibling_overlay_invalidates_project_publication() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        std::fs::write(
            root.join("mesh.toml"),
            "[package]\nname = \"project\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let main = "from Util import size\nfn main() -> Int do\n  size()\nend\n";
        let util = "pub fn size() -> Int do\n  1\nend\n";
        std::fs::write(root.join("main.mpl"), main).unwrap();
        std::fs::write(root.join("util.mpl"), util).unwrap();
        let main_uri = Url::from_file_path(root.join("main.mpl")).unwrap();
        let util_uri = Url::from_file_path(root.join("util.mpl")).unwrap();

        let mut documents = Documents::default();
        let old = documents.edit(&main_uri, 4, main.to_string()).remove(0);
        let newer = documents.edit(&util_uri, 1, util.to_string()).remove(0);
        assert!(documents.finish(&newer, analyzed(&newer)).is_some());
        assert!(documents.finish(&old, analyzed(&old)).is_none());
        assert_eq!(documents.analysis(&main_uri).unwrap().source(), main);

        let pending = documents.edit(&main_uri, 5, main.to_string()).remove(0);
        let (mut refreshed, clears) = documents.close(&util_uri);
        assert!(clears.is_empty());
        assert!(documents.finish(&pending, analyzed(&pending)).is_none());
        let refreshed = refreshed.remove(0);
        assert!(documents.finish(&refreshed, analyzed(&refreshed)).is_some());
    }

    /// A project in a temporary directory: its canonical root, and a URI
    /// for each file written.
    fn test_project(files: &[(&str, &str)]) -> (tempfile::TempDir, Vec<Url>) {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        std::fs::write(
            root.join("mesh.toml"),
            "[package]\nname = \"project\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let uris = files
            .iter()
            .map(|(path, text)| {
                let path = root.join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, text).unwrap();
                Url::from_file_path(path).unwrap()
            })
            .collect();
        (temp, uris)
    }

    /// Edits or opens `uri` with `text`, runs every resulting analysis and
    /// follow-up refresh, and returns every publication emitted.
    fn edit_and_finish(
        documents: &mut Documents,
        uri: &Url,
        version: i32,
        text: &str,
    ) -> Vec<Publication> {
        let mut queue = VecDeque::from(documents.edit(uri, version, text.to_string()));
        let mut updates = Vec::new();
        while let Some(pending) = queue.pop_front() {
            if !documents.is_current(&pending) {
                continue;
            }
            let (published, followups) = documents
                .finish(&pending, analyzed(&pending))
                .expect("the latest analysis is published");
            updates.extend(published);
            queue.extend(followups);
        }
        updates
    }

    /// Opens `uri` with `text`, and returns what its analysis publishes.
    fn open(documents: &mut Documents, uri: &Url, text: &str) -> Vec<Publication> {
        edit_and_finish(documents, uri, 1, text)
    }

    fn codes(publication: &Publication) -> Vec<String> {
        publication
            .diagnostics
            .iter()
            .filter_map(|diagnostic| match &diagnostic.code {
                Some(NumberOrString::String(code)) => Some(code.clone()),
                _ => None,
            })
            .collect()
    }

    fn published_codes(documents: &Documents, uri: &Url) -> Vec<String> {
        documents
            .published_diagnostics(uri)
            .unwrap_or_default()
            .iter()
            .filter_map(|diagnostic| match &diagnostic.lsp.code {
                Some(NumberOrString::String(code)) => Some(code.clone()),
                _ => None,
            })
            .collect()
    }

    const MAIN: &str = "fn main() do\nend\n";
    const BROKEN_TEST: &str = "test(\"a\") do\n  assert(cuont == 1)\nend\n";

    /// A project analysis does not check test files or the helpers under
    /// `tests/`: what their analyses published stays.
    #[test]
    fn a_project_analysis_keeps_a_test_files_diagnostics() {
        let helper = "pub fn help() -> Int do\n  undefined_name\nend\n";
        let (_temp, uris) = test_project(&[
            ("main.mpl", MAIN),
            ("tests/a.test.mpl", BROKEN_TEST),
            ("tests/helper.mpl", helper),
        ]);
        let [main, test, helper_uri] = &uris[..] else {
            unreachable!()
        };
        let mut documents = Documents::default();

        let published = open(&mut documents, test, BROKEN_TEST);
        let ours = published.iter().find(|p| &p.uri == test).unwrap();
        assert_eq!(codes(ours), ["E0004"], "{published:?}");
        let helper_codes = open(&mut documents, helper_uri, helper)
            .iter()
            .filter(|p| &p.uri == helper_uri)
            .flat_map(codes)
            .collect::<Vec<_>>();
        assert_eq!(helper_codes, ["E0004"]);

        let published = open(&mut documents, main, MAIN);
        assert!(
            published
                .iter()
                .all(|p| !((&p.uri == test || &p.uri == helper_uri) && p.diagnostics.is_empty())),
            "the project analysis cleared a file it did not check: {published:?}"
        );
        assert_eq!(published_codes(&documents, test), ["E0004"]);
        assert_eq!(published_codes(&documents, helper_uri), ["E0004"]);

        // Closed while the project stays open, the test file's diagnostics
        // go with it: no remaining analysis checks it.
        let (_, clears) = documents.close(test);
        assert_eq!(
            clears,
            [Publication {
                uri: test.clone(),
                version: None,
                diagnostics: vec![]
            }]
        );
    }

    /// Each test file is checked as a program of its own, so one test
    /// file's analysis leaves another's diagnostics.
    #[test]
    fn test_files_keep_each_others_diagnostics() {
        let other = "test(\"b\") do\n  assert(totl == 1)\nend\n";
        let (_temp, uris) = test_project(&[
            ("main.mpl", MAIN),
            ("tests/a.test.mpl", BROKEN_TEST),
            ("tests/b.test.mpl", other),
        ]);
        let [_, a, b] = &uris[..] else { unreachable!() };
        let mut documents = Documents::default();

        open(&mut documents, a, BROKEN_TEST);
        let published = open(&mut documents, b, other);
        assert!(published.iter().all(|p| &p.uri != a), "{published:?}");
        assert_eq!(published_codes(&documents, a), ["E0004"]);
        assert_eq!(published_codes(&documents, b), ["E0004"]);
    }

    /// The test program replaces the project's entry, as `meshc test`
    /// builds it: a type both define is no `E0102`.
    #[test]
    fn a_test_file_replaces_the_entry_it_shares_names_with() {
        let main = "struct Point do\n  x :: Int\nend\n\nfn main() do\nend\n";
        let test = "struct Point do\n  y :: Int\nend\n\ntest(\"point\") do\n  let p = Point { y: 1 }\n  assert(p.y == 1)\nend\n";
        let (_temp, uris) = test_project(&[("main.mpl", main), ("tests/point.test.mpl", test)]);
        let [main_uri, test_uri] = &uris[..] else {
            unreachable!()
        };
        let mut documents = Documents::default();

        open(&mut documents, main_uri, main);
        let published = open(&mut documents, test_uri, test);
        let codes: Vec<_> = published.iter().flat_map(codes).collect();
        assert!(codes.is_empty(), "{published:?}");
    }

    #[test]
    fn fixing_a_manifest_clears_its_diagnostic() {
        let (temp, uris) = test_project(&[("main.mpl", MAIN)]);
        let root = temp.path().canonicalize().unwrap();
        let manifest_path = root.join("mesh.toml");
        let manifest_uri = Url::from_file_path(&manifest_path).unwrap();
        std::fs::write(
            &manifest_path,
            "[package]\nname = \"project\"\nversion = 5\n",
        )
        .unwrap();
        let [main] = &uris[..] else { unreachable!() };
        let mut documents = Documents::default();

        let published = open(&mut documents, main, MAIN);
        let manifest_pub = published.iter().find(|p| p.uri == manifest_uri).unwrap();
        assert_eq!(codes(manifest_pub), ["M0002"], "{published:?}");

        std::fs::write(
            &manifest_path,
            "[package]\nname = \"project\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let published = edit_and_finish(&mut documents, main, 2, MAIN);
        let cleared = published.iter().find(|p| p.uri == manifest_uri).unwrap();
        assert!(cleared.diagnostics.is_empty(), "{published:?}");
        assert!(published_codes(&documents, &manifest_uri).is_empty());
    }

    #[test]
    fn deleting_a_module_clears_its_diagnostic() {
        let broken_util = "pub fn size() -> Int do\n  missing_name\nend\n";
        let (temp, uris) = test_project(&[("main.mpl", MAIN), ("util.mpl", broken_util)]);
        let root = temp.path().canonicalize().unwrap();
        let [main, util] = &uris[..] else {
            unreachable!()
        };
        let mut documents = Documents::default();

        let published = open(&mut documents, main, MAIN);
        let util_pub = published.iter().find(|p| &p.uri == util).unwrap();
        assert_eq!(codes(util_pub), ["E0004"], "{published:?}");

        std::fs::remove_file(root.join("util.mpl")).unwrap();
        let published = edit_and_finish(&mut documents, main, 2, MAIN);
        let cleared = published.iter().find(|p| &p.uri == util).unwrap();
        assert!(cleared.diagnostics.is_empty(), "{published:?}");
        assert!(published_codes(&documents, util).is_empty());
    }

    #[test]
    fn closing_a_test_file_clears_diagnostics_on_an_unopened_helper() {
        let helper = "pub fn help() -> Int do\n  undefined_name\nend\n";
        let clean_test = "test(\"a\") do\n  assert(true)\nend\n";
        let (_temp, uris) = test_project(&[
            ("main.mpl", MAIN),
            ("tests/a.test.mpl", clean_test),
            ("tests/helper.mpl", helper),
        ]);
        let [main, test, helper_uri] = &uris[..] else {
            unreachable!()
        };
        let mut documents = Documents::default();

        open(&mut documents, main, MAIN);
        let published = open(&mut documents, test, clean_test);
        let helper_pub = published.iter().find(|p| &p.uri == helper_uri).unwrap();
        assert_eq!(codes(helper_pub), ["E0004"], "{published:?}");

        let (pending, clears) = documents.close(test);
        assert!(pending.is_empty());
        assert_eq!(
            clears,
            [Publication {
                uri: helper_uri.clone(),
                version: None,
                diagnostics: vec![],
            }]
        );
        assert!(published_codes(&documents, helper_uri).is_empty());
    }

    #[test]
    fn editing_a_module_refreshes_an_open_test_file() {
        let util_before = "pub fn other() -> Int do\n  1\nend\n";
        let util_after = "pub fn help() -> Int do\n  1\nend\n";
        let test = "from Util import help\n\ntest(\"uses util\") do\n  assert_eq(help(), 1)\nend\n";
        let (_temp, uris) = test_project(&[
            ("main.mpl", MAIN),
            ("util.mpl", util_before),
            ("tests/a.test.mpl", test),
        ]);
        let [_main, util, test_uri] = &uris[..] else {
            unreachable!()
        };
        let mut documents = Documents::default();

        open(&mut documents, util, util_before);
        let published = open(&mut documents, test_uri, test);
        assert!(
            !published_codes(&documents, test_uri).is_empty(),
            "{published:?}"
        );

        let published = edit_and_finish(&mut documents, util, 2, util_after);
        let refreshed = published
            .iter()
            .rev()
            .find(|p| &p.uri == test_uri)
            .expect("open test file is refreshed when an imported module changes");
        assert!(refreshed.diagnostics.is_empty(), "{published:?}");
        assert!(published_codes(&documents, test_uri).is_empty());
    }

    #[test]
    fn editing_a_test_clears_fixed_manifest_and_unopened_modules_and_helpers() {
        let broken_util = "pub fn size() -> Int do\n  missing_name\nend\n";
        let fixed_util = "pub fn size() -> Int do\n  1\nend\n";
        let broken_helper = "pub fn help() -> Int do\n  missing_helper\nend\n";
        let fixed_helper = "pub fn help() -> Int do\n  1\nend\n";
        let test_a = "test(\"a\") do\n  assert(true)\nend\n";
        let test_b = "test(\"b\") do\n  assert(true)\nend\n";
        let (temp, uris) = test_project(&[
            ("main.mpl", MAIN),
            ("util.mpl", broken_util),
            ("tests/helper.mpl", broken_helper),
            ("tests/a.test.mpl", test_a),
            ("tests/b.test.mpl", test_b),
        ]);
        let root = temp.path().canonicalize().unwrap();
        let manifest_path = root.join("mesh.toml");
        let manifest_uri = Url::from_file_path(&manifest_path).unwrap();
        let [main, util, helper, a, b] = &uris[..] else {
            unreachable!()
        };
        let mut documents = Documents::default();

        open(&mut documents, main, MAIN);
        open(&mut documents, a, test_a);
        open(&mut documents, b, test_b);
        assert_eq!(published_codes(&documents, util), ["E0004"]);
        assert_eq!(published_codes(&documents, helper), ["E0004"]);

        // Fix unopened util.mpl and helper.mpl on disk, then edit only a.test.mpl.
        std::fs::write(root.join("util.mpl"), fixed_util).unwrap();
        std::fs::write(root.join("tests/helper.mpl"), fixed_helper).unwrap();
        let published = edit_and_finish(&mut documents, a, 2, test_a);
        assert!(
            published
                .iter()
                .any(|p| &p.uri == util && p.diagnostics.is_empty()),
            "{published:?}"
        );
        assert!(
            published
                .iter()
                .any(|p| &p.uri == helper && p.diagnostics.is_empty()),
            "{published:?}"
        );
        assert!(published_codes(&documents, util).is_empty());
        assert!(published_codes(&documents, helper).is_empty());

        // Break and delete util.mpl, then edit only a.test.mpl.
        std::fs::write(root.join("util.mpl"), broken_util).unwrap();
        edit_and_finish(&mut documents, main, 2, MAIN);
        assert_eq!(published_codes(&documents, util), ["E0004"]);
        std::fs::remove_file(root.join("util.mpl")).unwrap();
        let published = edit_and_finish(&mut documents, a, 3, test_a);
        assert!(
            published
                .iter()
                .any(|p| &p.uri == util && p.diagnostics.is_empty()),
            "{published:?}"
        );
        assert!(published_codes(&documents, util).is_empty());

        // Break and fix mesh.toml, then edit only a.test.mpl.
        std::fs::write(
            &manifest_path,
            "[package]\nname = \"project\"\nversion = 5\n",
        )
        .unwrap();
        edit_and_finish(&mut documents, main, 3, MAIN);
        assert_eq!(published_codes(&documents, &manifest_uri), ["M0002"]);
        std::fs::write(
            &manifest_path,
            "[package]\nname = \"project\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let published = edit_and_finish(&mut documents, a, 4, test_a);
        assert!(
            published
                .iter()
                .any(|p| p.uri == manifest_uri && p.diagnostics.is_empty()),
            "{published:?}"
        );
        assert!(published_codes(&documents, &manifest_uri).is_empty());

        // Closing a.test.mpl afterwards does not resurrect pruned stale errors.
        let (_, updates) = documents.close(a);
        assert!(updates.is_empty(), "{updates:?}");
        assert!(published_codes(&documents, &manifest_uri).is_empty());
        assert!(published_codes(&documents, util).is_empty());
        assert!(published_codes(&documents, helper).is_empty());
    }

    #[test]
    fn fixing_a_module_with_an_open_test_clears_immediately_without_stale_republish() {
        let broken_util = "pub fn size() -> Int do\n  missing_name\nend\n";
        let fixed_util = "pub fn size() -> Int do\n  1\nend\n";
        let test = "test(\"a\") do\n  assert(true)\nend\n";
        let (_temp, uris) = test_project(&[
            ("main.mpl", MAIN),
            ("util.mpl", broken_util),
            ("tests/a.test.mpl", test),
        ]);
        let [_main, util, test_uri] = &uris[..] else {
            unreachable!()
        };
        let mut documents = Documents::default();

        open(&mut documents, util, broken_util);
        open(&mut documents, test_uri, test);
        assert_eq!(published_codes(&documents, util), ["E0004"]);

        let mut pending = documents.edit(util, 2, fixed_util.to_string());
        assert_eq!(pending.len(), 2);
        let first = pending.remove(0);
        let (updates, followups) = documents
            .finish(&first, analyzed(&first))
            .expect("project analysis publishes");
        assert!(followups.is_empty());
        let util_pub = updates.iter().find(|p| &p.uri == util).unwrap();
        assert!(util_pub.diagnostics.is_empty(), "{updates:?}");
        assert!(published_codes(&documents, util).is_empty());

        let second = pending.remove(0);
        let (updates, followups) = documents
            .finish(&second, analyzed(&second))
            .expect("test analysis publishes");
        assert!(followups.is_empty());
        assert!(
            updates.iter().all(|p| &p.uri != util),
            "test refresh should not republish unchanged util: {updates:?}"
        );
    }

    #[test]
    fn opening_a_test_keeps_entry_module_diagnostics() {
        let broken_main = "fn main() do\n  missing_entry_name\nend\n";
        let test = "test(\"a\") do\n  assert(true)\nend\n";
        let (_temp, uris) = test_project(&[("main.mpl", broken_main), ("tests/a.test.mpl", test)]);
        let [main, test_uri] = &uris[..] else {
            unreachable!()
        };
        let mut documents = Documents::default();

        open(&mut documents, main, broken_main);
        assert_eq!(published_codes(&documents, main), ["E0004"]);

        let published = open(&mut documents, test_uri, test);
        assert!(published.iter().all(|p| &p.uri != main), "{published:?}");
        assert_eq!(published_codes(&documents, main), ["E0004"]);
    }

    /// A broken test edit (either failing before project load, like P0401, or
    /// gating whole-program checks like CFG0001 and E0103) must not wipe
    /// still-valid diagnostics owned by the project analysis.
    #[test]
    fn a_broken_test_edit_keeps_valid_project_diagnostics() {
        let clean_test = "test(\"a\") do\n  assert(true)\nend\n";
        let duplicate_teardown = "describe(\"d\") do\n  teardown do\n    assert(true)\n  end\n  teardown do\n    assert(true)\n  end\n  test(\"a\") do\n    assert(true)\n  end\nend\n";

        // Row 1: second teardown in a describe (P0401, loaded = false) keeps util.mpl E0004.
        {
            let broken_util = "pub fn size() -> Int do\n  missing_name\nend\n";
            let (_temp, uris) = test_project(&[
                ("main.mpl", MAIN),
                ("util.mpl", broken_util),
                ("tests/a.test.mpl", clean_test),
            ]);
            let [_main, util, test] = &uris[..] else {
                unreachable!()
            };
            let mut documents = Documents::default();
            open(&mut documents, util, broken_util);
            open(&mut documents, test, clean_test);
            assert_eq!(published_codes(&documents, util), ["E0004"]);

            let published = edit_and_finish(&mut documents, test, 2, duplicate_teardown);
            assert_eq!(published_codes(&documents, test), ["P0401"]);
            assert!(
                published.iter().all(|p| &p.uri != util),
                "P0401 in test must not clear or republish util.mpl: {published:?}"
            );
            assert_eq!(published_codes(&documents, util), ["E0004"]);
        }

        // Row 2: typo in test (E0004) keeps CFG0001 on work.mpl.
        {
            let bad_work = "@cluster(3)\nfn hidden() do\nend\n";
            let (_temp, uris) = test_project(&[
                ("main.mpl", MAIN),
                ("work.mpl", bad_work),
                ("tests/a.test.mpl", clean_test),
            ]);
            let [_main, work, test] = &uris[..] else {
                unreachable!()
            };
            let mut documents = Documents::default();
            open(&mut documents, work, bad_work);
            open(&mut documents, test, clean_test);
            assert_eq!(published_codes(&documents, work), ["CFG0001"]);

            let published = edit_and_finish(&mut documents, test, 2, BROKEN_TEST);
            assert_eq!(published_codes(&documents, test), ["E0004"]);
            assert!(
                published.iter().all(|p| &p.uri != work),
                "typo in test must not clear work.mpl CFG0001: {published:?}"
            );
            assert_eq!(published_codes(&documents, work), ["CFG0001"]);
        }

        // Row 3: same typo in test (E0004) keeps E0103 on a.mpl / b.mpl.
        {
            let dup_a = "pub fn same() do\n  1\nend\n";
            let dup_b = "pub fn same() do\n  2\nend\n";
            let (_temp, uris) = test_project(&[
                ("main.mpl", MAIN),
                ("a.mpl", dup_a),
                ("b.mpl", dup_b),
                ("tests/a.test.mpl", clean_test),
            ]);
            let [_main, a, b, test] = &uris[..] else {
                unreachable!()
            };
            let mut documents = Documents::default();
            open(&mut documents, a, dup_a);
            open(&mut documents, test, clean_test);
            let e0103_uri = if !published_codes(&documents, a).is_empty() {
                a
            } else {
                b
            };
            assert_eq!(published_codes(&documents, e0103_uri), ["E0103"]);

            let published = edit_and_finish(&mut documents, test, 2, BROKEN_TEST);
            assert_eq!(published_codes(&documents, test), ["E0004"]);
            assert!(
                published.iter().all(|p| &p.uri != e0103_uri),
                "typo in test must not clear E0103: {published:?}"
            );
            assert_eq!(published_codes(&documents, e0103_uri), ["E0103"]);
        }
    }

    #[test]
    fn closing_project_tab_publishes_changed_nonempty_diagnostics_from_open_test() {
        let helper = "pub fn foo() -> String do\n  \"hi\"\nend\n";
        let util = "from Tests.Helper import foo\n\npub fn check() -> Int do\n  foo()\nend\n";
        let test = "test(\"a\") do\n  assert(true)\nend\n";
        let (_temp, uris) = test_project(&[
            ("main.mpl", MAIN),
            ("util.mpl", util),
            ("tests/helper.mpl", helper),
            ("tests/a.test.mpl", test),
        ]);
        let [main, util_uri, _helper, test_uri] = &uris[..] else {
            unreachable!()
        };
        let mut documents = Documents::default();

        open(&mut documents, main, MAIN);
        open(&mut documents, test_uri, test);
        let before_codes = published_codes(&documents, util_uri);
        assert!(
            !before_codes.is_empty(),
            "project should report an unresolved import on util.mpl"
        );
        assert_ne!(before_codes, ["E0001"]);

        let (pending, updates) = documents.close(main);
        let util_update = updates
            .iter()
            .find(|p| &p.uri == util_uri)
            .expect("closing project tab publishes updated non-empty diagnostics on util.mpl");
        assert_eq!(codes(util_update), ["E0001"], "{updates:?}");
        for item in pending {
            documents.finish(&item, analyzed(&item));
        }
        assert_eq!(published_codes(&documents, util_uri), ["E0001"]);
    }

    /// Verify that the server advertises the expected capabilities, and
    /// shuts down when asked.
    #[tokio::test]
    async fn server_capabilities() {
        let (service, _) = tower_lsp::LspService::new(MeshBackend::new);
        let server = service.inner();
        let result = server
            .initialize(InitializeParams::default())
            .await
            .unwrap();

        let caps = result.capabilities;
        assert!(caps.hover_provider.is_some());
        assert!(caps.text_document_sync.is_some());
        assert!(caps.document_symbol_provider.is_some());
        assert!(caps.completion_provider.is_some());
        assert!(caps.signature_help_provider.is_some());
        assert!(caps.document_formatting_provider.is_some());
        assert!(server.shutdown().await.is_ok());
    }
}
