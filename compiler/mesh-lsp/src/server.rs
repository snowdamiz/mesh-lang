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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use tower_lsp::jsonrpc::Result;
use tower_lsp::lsp_types::*;
use tower_lsp::{Client, LanguageServer};

use mesh_common::work_control::{WorkControl, WorkStopped};
use mesh_diagnostics::SourceFile;
use mesh_parser::ast::item::ImplDef;
use mesh_parser::ast::AstNode;
use mesh_parser::SyntaxKind;
use mesh_parser::SyntaxNode;
use mesh_pkg::project::snapshot::{discover_saved_path_dependencies, PathDependencyScan};

use crate::analysis::{self, AnalysisResult, DocumentKind};
use crate::deep::{
    DeepPhase, DeepPhaseDiagnostics, DeepResult, DeepScheduler, DeepSnapshot, DeepValidator,
    Intent, OpenSource, OverlayScope,
};
use crate::diagnostics::{self, PublishedDiagnostic};
use crate::syntax::name_child_text;
use crate::{SourceCoverage, SourceValidator};

/// Per-document state stored in the server.
struct DocumentState {
    /// The latest source text.
    source: Arc<str>,
    /// Which edit `source` is; see [`Documents::edit`].
    revision: u64,
    version: i32,
    text_generation: u64,
    kind: DocumentKind,
    path: Option<PathBuf>,
    deep_root: Option<PathBuf>,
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
    last_deep_generation: u64,
    deep_index: DeepProjectIndex,
    sent: HashMap<Url, Publication>,
    force: HashSet<Url>,
    stopped: bool,
}

#[derive(Default)]
struct DeepProjectOwner {
    generation: Option<u64>,
    dependency_roots: BTreeSet<PathBuf>,
    dependencies_complete: bool,
    published_overlays: Vec<(Url, u64)>,
    phases: BTreeMap<DeepPhase, DeepPhaseDiagnostics>,
}

#[derive(Default)]
struct DeepProjectIndex {
    projects: BTreeMap<PathBuf, DeepProjectOwner>,
    reverse_deps: BTreeMap<PathBuf, BTreeSet<PathBuf>>,
}

impl DeepProjectIndex {
    fn ensure_project(&mut self, root: &Path) {
        self.projects.entry(root.to_path_buf()).or_default();
    }

    fn apply_dependency_scan(&mut self, root: &Path, scan: &PathDependencyScan) {
        let owner = self.projects.get_mut(root).expect("active deep owner");
        let (complete, roots) = match scan {
            PathDependencyScan::Complete {
                dependency_roots, ..
            } => (true, dependency_roots),
            PathDependencyScan::Incomplete { reached, .. } => (false, reached),
        };
        let mut next = if complete {
            BTreeSet::new()
        } else {
            owner.dependency_roots.clone()
        };
        next.extend(roots.iter().filter(|dep| dep.as_path() != root).cloned());
        for dep in owner.dependency_roots.difference(&next) {
            let readers = self.reverse_deps.get_mut(dep).expect("reverse edge");
            readers.remove(root);
            if readers.is_empty() {
                self.reverse_deps.remove(dep);
            }
        }
        for dep in next.difference(&owner.dependency_roots) {
            self.reverse_deps
                .entry(dep.clone())
                .or_default()
                .insert(root.to_path_buf());
        }
        owner.dependency_roots = next;
        owner.dependencies_complete = complete;
    }

    fn remove_project(&mut self, root: &Path) {
        if let Some(owner) = self.projects.remove(root) {
            for dep in owner.dependency_roots {
                let readers = self.reverse_deps.get_mut(&dep).expect("reverse edge");
                readers.remove(root);
                if readers.is_empty() {
                    self.reverse_deps.remove(&dep);
                }
            }
        }
    }
}

fn is_dependency_module_path(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    relative != Path::new("main.mpl")
        && !relative.starts_with("tests")
        && !relative
            .components()
            .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
        && relative
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                name.ends_with(".mpl")
                    && !name.ends_with(".test.mpl")
                    && !name.ends_with(".test-support.mpl")
            })
}

fn is_dependency_overlay_candidate(root: &Path, path: &Path, kind: DocumentKind) -> bool {
    path == root.join("mesh.toml")
        || (kind == DocumentKind::Mesh && is_dependency_module_path(root, path))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SavedPathKind {
    MeshSource,
    Law,
    Manifest,
    RootLock,
}

struct WatchedEvent {
    path: PathBuf,
    owner_root: Option<PathBuf>,
    kind: SavedPathKind,
}

impl WatchedEvent {
    fn from_uri(uri: &Url) -> Option<Self> {
        Self::from_path(analysis::canonical_file_path(uri.as_str())?)
    }

    // Resolve ownership before taking either publication or document locks.
    fn from_path(path: PathBuf) -> Option<Self> {
        let kind = match path.file_name()?.to_str()? {
            "mesh.toml" => SavedPathKind::Manifest,
            "mesh.lock" => SavedPathKind::RootLock,
            name if name.ends_with(".mpl") => SavedPathKind::MeshSource,
            name if name.ends_with(".law") => SavedPathKind::Law,
            _ => return None,
        };
        let owner_root = analysis::find_project_root(&path);
        Some(Self {
            path,
            owner_root,
            kind,
        })
    }

    fn package<'a>(&'a self, roots: impl Iterator<Item = &'a PathBuf>) -> Option<&'a Path> {
        self.owner_root.as_deref().or_else(|| {
            roots
                .filter(|root| self.path.starts_with(root))
                .max_by_key(|root| root.components().count())
                .map(PathBuf::as_path)
        })
    }

    fn refreshes_source(&self) -> bool {
        matches!(
            self.kind,
            SavedPathKind::MeshSource | SavedPathKind::Manifest
        )
    }
}

#[derive(Clone, Eq, Hash, Ord, PartialEq, PartialOrd)]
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
    coverage: Option<SourceCoverage>,
    text_generations: HashMap<Url, u64>,
    dependency_roots: HashSet<PathBuf>,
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
    fn recompute_effective(&mut self, scope: &DiagnosticScope) {
        let mut uris = HashSet::new();
        for owner in self.owners.values() {
            if owner.published_generation > 0 {
                uris.extend(owner.by_uri.keys().cloned());
                uris.extend(owner.preparation.keys().cloned());
            }
        }
        let mut next = HashMap::with_capacity(uris.len());
        let mut owners: Vec<_> = self.owners.iter().collect();
        owners.sort_unstable_by(|(a, _), (b, _)| owner_sort_key(a).cmp(&owner_sort_key(b)));
        for uri in uris {
            let diagnostics = match scope {
                DiagnosticScope::Loose(_) => {
                    owners.iter().find_map(|(_, state)| state.by_uri.get(&uri))
                }
                DiagnosticScope::Project(_) => {
                    let role = uri_role(scope, &uri);
                    self.authoritative_diagnostics(&uri, role)
                }
            };
            let mut combined = diagnostics.cloned().unwrap_or_default();
            for (_, owner) in &owners {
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
        self.by_uri = next;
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

#[derive(Clone, Debug, PartialEq)]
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
    kind: DocumentKind,
    text_generations: HashMap<Url, u64>,
    open_documents: Vec<(String, String)>,
}

impl Documents {
    /// Records `source` as the document's latest text. Each edit gets a
    /// revision no edit had before, of any document and across closing and
    /// reopening, so an analysis of an older text is recognized.
    #[cfg(test)]
    fn edit(&mut self, uri: &Url, version: i32, source: String) -> Vec<Pending> {
        self.edit_document(uri, version, source, "")
    }

    fn edit_document(
        &mut self,
        uri: &Url,
        version: i32,
        source: String,
        language_id: &str,
    ) -> Vec<Pending> {
        if self.stopped
            || self
                .open
                .get(uri)
                .is_some_and(|state| version <= state.version)
        {
            return vec![];
        }
        self.last_generation += 1;
        let generation = self.last_generation;
        let state = self.open.entry(uri.clone()).or_insert_with(|| {
            let path = analysis::canonical_file_path(uri.as_str());
            let kind = DocumentKind::from_document(language_id, path.as_deref());
            let deep_root = path.as_deref().and_then(analysis::find_project_root);
            let (scope, owner) = if kind == DocumentKind::Law {
                (
                    DiagnosticScope::Loose(uri.clone()),
                    AnalysisOwner::Law(uri.clone()),
                )
            } else {
                match deep_root.clone().zip(path.as_deref()) {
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
                }
            };
            DocumentState {
                source: Arc::from(""),
                revision: 0,
                version,
                text_generation: generation,
                kind,
                path,
                deep_root,
                scope,
                owner,
                analysis: None,
            }
        });
        state.source = Arc::from(source);
        state.version = version;
        state.text_generation = generation;
        let scope = state.scope.clone();
        let owner = state.owner.clone();
        if let Some(root) = &state.deep_root {
            self.deep_index.ensure_project(root);
        }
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
        let source = state.source.to_string();
        let kind = state.kind;
        let mut open: Vec<_> = self.open.iter().collect();
        open.sort_unstable_by_key(|(_, state)| state.revision);
        Pending {
            uri: uri.clone(),
            revision,
            generation,
            force_publish,
            cancelled,
            source,
            kind,
            text_generations: open
                .iter()
                .map(|(uri, state)| ((*uri).clone(), state.text_generation))
                .collect(),
            open_documents: open
                .into_iter()
                .filter(|(_, state)| state.kind == DocumentKind::Mesh)
                .map(|(uri, state)| (uri.to_string(), state.source.to_string()))
                .collect(),
        }
    }

    fn foundation_watch_roots(&self, events: &[WatchedEvent]) -> BTreeSet<PathBuf> {
        if self.stopped || !events.iter().any(WatchedEvent::refreshes_source) {
            return BTreeSet::new();
        }
        self.open
            .values()
            .filter_map(|state| match &state.scope {
                DiagnosticScope::Project(root) if state.kind != DocumentKind::Law => {
                    Some(root.clone())
                }
                _ => None,
            })
            .collect()
    }

    fn watched(
        &mut self,
        events: &[WatchedEvent],
        live_deps: &HashMap<PathBuf, Vec<PathBuf>>,
    ) -> Vec<Pending> {
        if self.stopped || events.is_empty() {
            return vec![];
        }
        // The existing foundation fallback supplements the authoritative deep
        // index; it never installs deep edges. All disk reads were off-lock.
        let known_roots: BTreeSet<_> = self
            .deep_index
            .projects
            .keys()
            .chain(self.deep_index.reverse_deps.keys())
            .chain(live_deps.values().flatten())
            .chain(
                self.diagnostics
                    .values()
                    .flat_map(|scope| scope.owners.values())
                    .flat_map(|owner| owner.dependency_roots.iter()),
            )
            .collect();
        let mut owners = HashSet::new();
        for state in self.open.values() {
            if state.kind == DocumentKind::Law {
                continue;
            }
            let affected = match &state.scope {
                DiagnosticScope::Project(root) => {
                    let known =
                        &self.diagnostics[&state.scope].owners[&state.owner].dependency_roots;
                    let deps = || {
                        known
                            .iter()
                            .chain(live_deps.get(root).into_iter().flatten())
                            .chain(
                                self.deep_index
                                    .projects
                                    .get(root)
                                    .into_iter()
                                    .flat_map(|owner| &owner.dependency_roots),
                            )
                    };
                    events.iter().any(|event| match event.kind {
                        SavedPathKind::RootLock => event.path == root.join("mesh.lock"),
                        SavedPathKind::Law => false,
                        SavedPathKind::Manifest => {
                            event.path.starts_with(root)
                                || deps().any(|dep| event.path.starts_with(dep))
                        }
                        SavedPathKind::MeshSource => event
                            .package(known_roots.iter().copied())
                            .is_some_and(|pkg| {
                                pkg == root
                                    || (is_dependency_module_path(pkg, &event.path)
                                        && deps().any(|dep| dep == pkg))
                            }),
                    })
                }
                DiagnosticScope::Loose(_) => state.path.as_ref().is_some_and(|path| {
                    events
                        .iter()
                        .any(|event| event.refreshes_source() && &event.path == path)
                }),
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
        if targets.is_empty() {
            return vec![];
        }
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
        if self.stopped || pending.cancelled.load(Ordering::Relaxed) {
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

    /// An editor overlay belongs to its nearest package, not every enclosing
    /// path. Only eligible dependency overlays affect that package's readers.
    fn affected_open_deep_roots(&self, uri: &Url) -> Vec<PathBuf> {
        let Some(state) = self.open.get(uri) else {
            return vec![];
        };
        let Some(root) = &state.deep_root else {
            return vec![];
        };
        let mut roots = BTreeSet::from([root.clone()]);
        if state
            .path
            .as_ref()
            .is_some_and(|path| is_dependency_overlay_candidate(root, path, state.kind))
        {
            if let Some(readers) = self.deep_index.reverse_deps.get(root) {
                roots.extend(readers.iter().cloned());
            }
        }
        roots.into_iter().collect()
    }

    fn affected_deep_roots(&self, events: &[WatchedEvent]) -> Vec<PathBuf> {
        if self.stopped {
            return vec![];
        }
        let projects = &self.deep_index.projects;
        let reverse = &self.deep_index.reverse_deps;
        let mut roots = BTreeSet::new();
        for event in events {
            match event.kind {
                SavedPathKind::RootLock => {
                    if let Some(root) = event
                        .path
                        .parent()
                        .filter(|root| projects.contains_key(*root))
                    {
                        roots.insert(root.to_path_buf());
                    }
                }
                SavedPathKind::Law => {
                    if let Some(root) = event
                        .package(projects.keys())
                        .filter(|root| projects.contains_key(*root))
                    {
                        roots.insert(root.to_path_buf());
                    }
                }
                SavedPathKind::MeshSource => {
                    if let Some(pkg) = event.package(projects.keys().chain(reverse.keys())) {
                        if projects.contains_key(pkg) {
                            roots.insert(pkg.to_path_buf());
                        }
                        if is_dependency_module_path(pkg, &event.path) {
                            if let Some(readers) = reverse.get(pkg) {
                                roots.extend(readers.iter().cloned());
                            }
                        }
                    }
                }
                SavedPathKind::Manifest => {
                    // A manifest may create or remove a nested package boundary.
                    roots.extend(
                        projects
                            .keys()
                            .filter(|root| event.path.starts_with(root))
                            .cloned(),
                    );
                    for (dep, readers) in reverse {
                        if event.path.starts_with(dep) {
                            roots.extend(readers.iter().cloned());
                        }
                    }
                }
            }
        }
        roots.into_iter().collect()
    }

    fn invalidate_deep(&mut self, roots: &[PathBuf]) -> BTreeSet<Url> {
        let mut changed = BTreeSet::new();
        for root in roots {
            if let Some(owner) = self.deep_index.projects.get_mut(root) {
                owner.generation = None;
                owner.published_overlays.clear();
                for phase in std::mem::take(&mut owner.phases).into_values() {
                    changed.extend(phase.by_uri.into_keys());
                }
            }
        }
        changed
    }

    fn next_deep_intent(&mut self, root: PathBuf) -> Option<Intent> {
        if self.stopped {
            return None;
        }
        let owner = self.deep_index.projects.get_mut(&root)?;
        self.last_deep_generation += 1;
        let generation = self.last_deep_generation;
        owner.generation = Some(generation);
        Some(Intent { root, generation })
    }

    fn current_deep(&self, intent: &Intent) -> bool {
        !self.stopped
            && self
                .deep_index
                .projects
                .get(&intent.root)
                .is_some_and(|owner| owner.generation == Some(intent.generation))
    }

    fn capture_deep(
        &mut self,
        intent: &Intent,
        scan: &PathDependencyScan,
        work: &WorkControl<'_>,
    ) -> std::result::Result<DeepSnapshot, WorkStopped> {
        if !self.current_deep(intent) {
            return Err(WorkStopped::Cancelled);
        }
        work.checkpoint()?;
        let (scan_root, dependency_roots, complete) = match scan {
            PathDependencyScan::Complete {
                root,
                dependency_roots,
            } => (root, dependency_roots, true),
            PathDependencyScan::Incomplete { root, reached } => (root, reached, false),
        };
        if scan_root != &intent.root {
            return Err(WorkStopped::Cancelled);
        }
        // Install edges before releasing the documents lock: an eligible
        // edit during validation must invalidate this reading generation.
        self.deep_index.apply_dependency_scan(&intent.root, scan);
        let mut overlays = Vec::new();
        for (uri, state) in &self.open {
            work.charge(1)?;
            let (Some(root), Some(path)) = (&state.deep_root, &state.path) else {
                continue;
            };
            let scope = if root == &intent.root {
                OverlayScope::Root
            } else if dependency_roots.contains(root)
                && is_dependency_overlay_candidate(root, path, state.kind)
            {
                OverlayScope::PathDependency {
                    package_root: root.clone(),
                }
            } else {
                continue;
            };
            work.charge(state.source.len())?;
            overlays.push(OpenSource {
                uri: uri.clone(),
                path: path.clone(),
                version: state.version,
                text_generation: state.text_generation,
                kind: state.kind,
                scope,
                text: state.source.clone(),
            });
        }
        work.checkpoint()?;
        Ok(DeepSnapshot {
            root: intent.root.clone(),
            generation: intent.generation,
            dependency_roots: dependency_roots.iter().cloned().collect(),
            dependency_roots_complete: complete,
            overlays,
        })
    }

    fn finish_deep(&mut self, intent: &Intent, result: DeepResult) -> Option<Vec<Publication>> {
        if !self.current_deep(intent)
            || result.coverage == SourceCoverage::Cancelled
            || result
                .phases
                .values()
                .any(|phase| phase.coverage == Some(SourceCoverage::Cancelled))
            || !result.captured_overlays.iter().all(|(uri, generation)| {
                self.open
                    .get(uri)
                    .is_some_and(|state| state.text_generation == *generation)
            })
            || !result.open_primary_uris.iter().all(|uri| {
                self.open
                    .get(uri)
                    .is_some_and(|state| state.deep_root.as_ref() == Some(&intent.root))
            })
            || result.closed_targets.iter().any(|(uri, path)| {
                self.open.contains_key(uri)
                    || self
                        .open
                        .values()
                        .any(|state| state.path.as_deref() == Some(path.as_path()))
            })
        {
            return None;
        }
        let mut changed = self.invalidate_deep(std::slice::from_ref(&intent.root));
        let owner = self
            .deep_index
            .projects
            .get_mut(&intent.root)
            .expect("current owner");
        owner.generation = Some(intent.generation);
        owner.published_overlays = result.captured_overlays;
        for phase in result.phases.values() {
            changed.extend(phase.by_uri.keys().cloned());
        }
        owner.phases = result.phases;
        Some(self.flush_uris(changed, None))
    }

    fn cancel_all(&mut self) {
        self.stopped = true;
        for owner in self.deep_index.projects.values_mut() {
            owner.generation = None;
            owner.published_overlays.clear();
            owner.phases.clear();
        }
        for scope in self.diagnostics.values() {
            for owner in scope.owners.values() {
                owner.cancelled.store(true, Ordering::Relaxed);
            }
        }
    }

    #[cfg(test)]
    fn close(&mut self, uri: &Url) -> (Vec<Pending>, Vec<Publication>) {
        self.close_with_deep_uris(uri, BTreeSet::new())
    }

    fn close_with_deep_uris(
        &mut self,
        uri: &Url,
        mut changed: BTreeSet<Url>,
    ) -> (Vec<Pending>, Vec<Publication>) {
        let Some(state) = self.open.remove(uri) else {
            return (vec![], vec![]);
        };
        self.force.remove(uri);
        if let Some(root) = &state.deep_root {
            if !self
                .open
                .values()
                .any(|other| other.deep_root.as_ref() == Some(root))
            {
                changed.extend(self.invalidate_deep(std::slice::from_ref(root)));
                self.deep_index.remove_project(root);
            }
        }
        if let Some(owner) = self
            .diagnostics
            .get(&state.scope)
            .and_then(|scope| scope.owners.get(&state.owner))
        {
            owner.cancelled.store(true, Ordering::Relaxed);
        }
        let has_remaining_in_scope = self.open.values().any(|other| other.scope == state.scope);
        if !has_remaining_in_scope {
            let removed = self.diagnostics.remove(&state.scope).unwrap();
            changed.extend(removed.by_uri.into_keys());
            changed.insert(uri.clone());
            return (vec![], self.flush_uris(changed, Some(uri)));
        }

        self.last_generation += 1;
        let generation = self.last_generation;
        let same_owner = self.owner_document(&state.scope, &state.owner);
        let mut pending = Vec::new();
        if let Some(remaining) = same_owner {
            pending.push(self.start_analysis(&remaining, generation, true));
            // Wait for the disk analysis rather than re-publishing the
            // just-closed buffer's unsaved foundation diagnostics.
            if self.diagnostics[&state.scope].by_uri.contains_key(uri) {
                changed.remove(uri);
            } else {
                changed.insert(uri.clone());
            }
        } else if let Some(scope) = self.diagnostics.get_mut(&state.scope) {
            changed.extend(scope.by_uri.keys().cloned());
            scope.owners.remove(&state.owner);
            scope.recompute_effective(&state.scope);
            changed.extend(scope.by_uri.keys().cloned());
            changed.insert(uri.clone());
        }
        pending.extend(self.dependent_pending(&state.scope, &state.owner, generation));
        (pending, self.flush_uris(changed, None))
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
        if self.stopped {
            return None;
        }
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
        let coverage = analysis
            .preparation
            .as_ref()
            .map(|outcome| outcome.coverage);
        if coverage == Some(SourceCoverage::Cancelled) {
            return None;
        }
        let dependency_roots = analysis.dependency_roots.clone();
        let mut disagreed_owners = Vec::new();
        let mut changed = self.scope_uris(&scope);
        {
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
            owner_diagnostics.coverage = coverage;
            owner_diagnostics.text_generations = pending.text_generations.clone();
            if loaded {
                owner_diagnostics.dependency_roots = dependency_roots.into_iter().collect();
            }
            scope_diagnostics.recompute_effective(&scope);
        }
        if pending.force_publish {
            self.force.insert(pending.uri.clone());
        }
        changed.extend(self.scope_uris(&scope));
        let updates = self.flush_uris(changed, None);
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

    // A pending owner retains its entire previous result, but a publication
    // for an open URI must be backed by the current text of that URI. Keep
    // the last actually sent result separately so a deferred clear is not lost.
    fn ready_for_uri(&self, uri: &Url) -> bool {
        let Some(open) = self.open.get(uri) else {
            return true;
        };
        let scope = &self.diagnostics[&open.scope];
        let current = |owner: &OwnerDiagnostics| {
            owner.published_revision == owner.revision
                && owner.text_generations.get(uri) == Some(&open.text_generation)
        };
        scope.owners.get(&open.owner).is_some_and(current)
            && scope
                .owners
                .values()
                .filter(|owner| owner.preparation.contains_key(uri))
                .all(current)
    }

    fn scope_uris(&self, key: &DiagnosticScope) -> BTreeSet<Url> {
        self.diagnostics[key]
            .by_uri
            .keys()
            .cloned()
            .chain(
                self.open
                    .iter()
                    .filter(|(_, state)| &state.scope == key)
                    .map(|(uri, _)| uri.clone()),
            )
            .collect()
    }

    fn effective_diagnostics(&self, uri: &Url) -> Vec<PublishedDiagnostic> {
        let mut combined = Vec::<PublishedDiagnostic>::new();
        let mut merge = |diagnostics: &[PublishedDiagnostic]| {
            for diagnostic in diagnostics {
                if !combined.iter().any(|prior| prior.lsp == diagnostic.lsp) {
                    combined.push(diagnostic.clone());
                }
            }
        };
        if let Some(open) = self.open.get(uri) {
            if let Some(diagnostics) = self.diagnostics[&open.scope].by_uri.get(uri) {
                merge(diagnostics);
            }
            if let Some(owner) = open
                .deep_root
                .as_ref()
                .and_then(|root| self.deep_index.projects.get(root))
            {
                for phase in owner.phases.values() {
                    if let Some(diagnostics) = phase.by_uri.get(uri) {
                        merge(diagnostics);
                    }
                }
            }
        } else {
            let mut scopes: Vec<_> = self.diagnostics.iter().collect();
            scopes.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
            for (_, scope) in scopes {
                if let Some(diagnostics) = scope.by_uri.get(uri) {
                    merge(diagnostics);
                }
            }
            for owner in self.deep_index.projects.values() {
                for phase in owner.phases.values() {
                    if let Some(diagnostics) = phase.by_uri.get(uri) {
                        merge(diagnostics);
                    }
                }
            }
        }
        combined
    }

    fn flush_uris(
        &mut self,
        uris: BTreeSet<Url>,
        force_clear_if_empty: Option<&Url>,
    ) -> Vec<Publication> {
        let mut uris: Vec<_> = uris.into_iter().collect();
        uris.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        let mut updates = Vec::new();
        for uri in uris {
            if !self.ready_for_uri(&uri) {
                continue;
            }
            let version = self.open.get(&uri).map(|state| state.version);
            let publication = Publication {
                uri: uri.clone(),
                version,
                diagnostics: self
                    .effective_diagnostics(&uri)
                    .into_iter()
                    .map(|d| d.lsp)
                    .collect(),
            };
            let changed = match self.sent.get(&uri) {
                Some(old) if version.is_none() && publication.diagnostics.is_empty() => {
                    !old.diagnostics.is_empty()
                }
                Some(old) => *old != publication,
                None => version.is_some() || !publication.diagnostics.is_empty(),
            };
            if changed
                || self.force.contains(&uri)
                || (version.is_none()
                    && publication.diagnostics.is_empty()
                    && force_clear_if_empty == Some(&uri))
            {
                self.force.remove(&uri);
                self.sent.insert(uri, publication.clone());
                updates.push(publication);
            }
        }
        self.sent.retain(|uri, publication| {
            self.open.contains_key(uri) || !publication.diagnostics.is_empty()
        });
        updates
    }

    fn published_diagnostics(&self, uri: &Url) -> Option<Vec<PublishedDiagnostic>> {
        if !self.ready_for_uri(uri) {
            return None;
        }
        if !self.open.contains_key(uri)
            && self.diagnostics.values().any(|scope| {
                scope.by_uri.contains_key(uri)
                    && scope.owners.values().any(|owner| {
                        (owner.by_uri.contains_key(uri) || owner.preparation.contains_key(uri))
                            && owner.published_revision != owner.revision
                    })
            })
        {
            return None;
        }
        let diagnostics = self.effective_diagnostics(uri);
        (!diagnostics.is_empty()).then_some(diagnostics)
    }

    /// The latest analysis of the document at `uri`.
    fn analysis(&self, uri: &Url) -> Option<&AnalysisResult> {
        let state = self.open.get(uri)?;
        if state.kind == DocumentKind::Law {
            return None;
        }
        state.analysis.as_ref()
    }

    fn coverage(&self, uri: &Url) -> Option<SourceCoverage> {
        let state = self.open.get(uri)?;
        self.diagnostics
            .get(&state.scope)?
            .owners
            .get(&state.owner)?
            .coverage
    }
}

fn changed_coverage_notice(
    before: Option<SourceCoverage>,
    after: Option<SourceCoverage>,
) -> Option<&'static str> {
    after
        .filter(|status| Some(*status) != before)
        .and_then(SourceCoverage::notice)
}

/// Type checking recurses as deep as the program nests, so analysis gets
/// the stack meshc's compiler thread has.
const ANALYSIS_STACK_BYTES: usize = 512 * 1024 * 1024;

/// Analyzes `pending` on a thread of its own, so the server goes on
/// reading the editor's messages, and an edit made meanwhile is seen.
async fn analyze(
    pending: Pending,
    validator: Option<Arc<dyn SourceValidator>>,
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
                pending.kind,
                validator.as_deref(),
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
    documents: Arc<Mutex<Documents>>,
    /// Held from finding an analysis current until its diagnostics are
    /// sent, so that an older text's cannot be sent after a newer one's.
    publishing: Arc<tokio::sync::Mutex<()>>,
    validator: Option<Arc<dyn SourceValidator>>,
    deep: Option<Arc<DeepScheduler>>,
}

impl MeshBackend {
    /// Create a new Mesh LSP backend.
    pub fn new(client: Client) -> Self {
        Self::with_validator(client, None)
    }

    pub(crate) fn with_validator(
        client: Client,
        validator: Option<Arc<dyn SourceValidator>>,
    ) -> Self {
        Self::with_validators(client, validator, None)
    }

    pub fn with_validators(
        client: Client,
        validator: Option<Arc<dyn SourceValidator>>,
        deep_validator: Option<Arc<dyn DeepValidator>>,
    ) -> Self {
        let documents = Arc::new(Mutex::new(Documents::default()));
        let deep = deep_validator.map(|validator| {
            let documents = documents.clone();
            Arc::new(DeepScheduler::new(move |intent, work| {
                let scan = discover_saved_path_dependencies(&intent.root, work)?;
                work.checkpoint()?;
                let mut snapshot = documents
                    .lock()
                    .unwrap()
                    .capture_deep(intent, &scan, work)?;
                snapshot.normalize();
                work.checkpoint()?;
                crate::deep::validate_snapshot(&snapshot, validator.as_ref(), work)
            }))
        });
        Self {
            client,
            documents,
            publishing: Arc::new(tokio::sync::Mutex::new(())),
            validator,
            deep,
        }
    }

    pub(crate) fn deep_scheduler(&self) -> Option<Arc<DeepScheduler>> {
        self.deep.clone()
    }

    /// Invalidate before publishing any frontend update, and admit only a
    /// generation token. The single worker captures overlays after debounce.
    fn invalidate_deep(&self, documents: &mut Documents, roots: &[PathBuf]) -> BTreeSet<Url> {
        let Some(deep) = &self.deep else {
            return BTreeSet::new();
        };
        for root in roots {
            deep.invalidate(root);
        }
        documents.invalidate_deep(roots)
    }

    fn schedule_deep(&self, documents: &mut Documents, roots: Vec<PathBuf>) {
        let Some(deep) = &self.deep else { return };
        for root in roots {
            let Some(intent) = documents.next_deep_intent(root) else {
                continue;
            };
            let receiver = deep.submit(intent.clone());
            let documents = self.documents.clone();
            let publishing = self.publishing.clone();
            let client = self.client.clone();
            // A displaced pending sender closes immediately. Deep work and
            // its publication never occupy the frontend notification handler.
            tokio::spawn(async move {
                let result = match receiver {
                    Some(receiver) => match receiver.await {
                        Ok(result) => result,
                        Err(_) => return,
                    },
                    None => DeepResult::incomplete(SourceCoverage::Partial(
                        "Deep diagnostics deferred: project ready queue is full.",
                    )),
                };
                let _publishing = publishing.lock().await;
                let (updates, coverage) = {
                    let mut documents = documents.lock().unwrap();
                    // Both publication and document-lock wait are included
                    // in the admitted job's final deadline validation.
                    let result = result.before_publication();
                    let coverage = result.coverage;
                    (documents.finish_deep(&intent, result), coverage)
                };
                let Some(updates) = updates else { return };
                for update in updates {
                    client
                        .publish_diagnostics(update.uri, update.diagnostics, update.version)
                        .await;
                }
                if let Some(notice) = coverage.notice() {
                    client
                        .log_message(
                            MessageType::INFO,
                            format!(
                                "{} (deep generation {}): {notice}",
                                intent.root.display(),
                                intent.generation,
                            ),
                        )
                        .await;
                }
            });
        }
    }

    /// Analyze the document's new text and publish its diagnostics, unless
    /// it changes again first.
    async fn analyze_and_publish(&self, uri: Url, version: i32, source: String, language_id: &str) {
        let pending = {
            let _publishing = self.publishing.lock().await;
            let (pending, clears) = {
                let mut documents = self.documents.lock().unwrap();
                let pending = documents.edit_document(&uri, version, source, language_id);
                let mut clears = vec![];
                if !pending.is_empty() && self.deep.is_some() {
                    let roots = documents.affected_open_deep_roots(&uri);
                    let changed = self.invalidate_deep(&mut documents, &roots);
                    self.schedule_deep(&mut documents, roots);
                    clears = documents.flush_uris(changed, None);
                }
                (pending, clears)
            };
            self.publish(clears).await;
            pending
        };
        self.publish_analyses(pending).await;
    }

    async fn handle_saved_paths(&self, events: Vec<WatchedEvent>) {
        if events.is_empty() {
            return;
        }
        // Preserve the live foundation dependency fallback without doing
        // graph discovery inside the publication transaction.
        let roots = self
            .documents
            .lock()
            .unwrap()
            .foundation_watch_roots(&events);
        let live_deps = roots
            .into_iter()
            .map(|root| {
                let deps = mesh_pkg::manifest::source_dependency_roots(&root).unwrap_or_default();
                (root, deps)
            })
            .collect();
        let pending = {
            let _publishing = self.publishing.lock().await;
            let (pending, clears) = {
                let mut documents = self.documents.lock().unwrap();
                if documents.stopped {
                    return;
                }
                let pending = documents.watched(&events, &live_deps);
                let clears = if self.deep.is_some() {
                    let roots = documents.affected_deep_roots(&events);
                    let changed = self.invalidate_deep(&mut documents, &roots);
                    self.schedule_deep(&mut documents, roots);
                    documents.flush_uris(changed, None)
                } else {
                    vec![]
                };
                (pending, clears)
            };
            self.publish(clears).await;
            pending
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
            let Some((item, analysis)) = analyze(item, self.validator.clone()).await else {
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
                let before = documents.coverage(&item.uri);
                let result = documents.finish(&item, analysis);
                let now = documents.coverage(&item.uri);
                (result, changed_coverage_notice(before, now))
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

impl Drop for MeshBackend {
    fn drop(&mut self) {
        self.documents.lock().unwrap().cancel_all();
        if let Some(deep) = &self.deep {
            deep.shutdown();
        }
    }
}

#[tower_lsp::async_trait]
impl LanguageServer for MeshBackend {
    async fn initialize(&self, _: InitializeParams) -> Result<InitializeResult> {
        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                text_document_sync: Some(TextDocumentSyncCapability::Options(
                    TextDocumentSyncOptions {
                        open_close: Some(true),
                        change: Some(TextDocumentSyncKind::FULL),
                        save: Some(TextDocumentSyncSaveOptions::Supported(true)),
                        ..Default::default()
                    },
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
        {
            let _publishing = self.publishing.lock().await;
            self.documents.lock().unwrap().cancel_all();
        }
        if let Some(deep) = &self.deep {
            deep.shutdown();
        }
        Ok(())
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let document = params.text_document;
        self.analyze_and_publish(
            document.uri,
            document.version,
            document.text,
            &document.language_id,
        )
        .await;
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let document = params.text_document;
        // We use TextDocumentSyncKind::FULL, so the first content change
        // contains the entire document.
        if let Some(change) = params.content_changes.into_iter().next() {
            self.analyze_and_publish(document.uri, document.version, change.text, "")
                .await;
        }
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        self.handle_saved_paths(
            WatchedEvent::from_uri(&params.text_document.uri)
                .into_iter()
                .collect(),
        )
        .await;
    }

    async fn did_change_watched_files(&self, params: DidChangeWatchedFilesParams) {
        self.handle_saved_paths(
            params
                .changes
                .iter()
                .filter_map(|event| WatchedEvent::from_uri(&event.uri))
                .collect(),
        )
        .await;
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let pending = {
            let _publishing = self.publishing.lock().await;
            let (pending, clears) = {
                let mut documents = self.documents.lock().unwrap();
                if documents.stopped {
                    return;
                }
                let uri = &params.text_document.uri;
                let roots = if self.deep.is_some() {
                    documents.affected_open_deep_roots(uri)
                } else {
                    vec![]
                };
                let changed = self.invalidate_deep(&mut documents, &roots);
                let (pending, clears) = documents.close_with_deep_uris(uri, changed);
                self.schedule_deep(&mut documents, roots);
                (pending, clears)
            };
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

        if doc.kind == DocumentKind::Law {
            return Ok(None);
        }
        let config = mesh_fmt::FormatConfig {
            indent_size: params.options.tab_size as usize,
            ..Default::default()
        };
        let formatted = mesh_fmt::format_source(&doc.source, &config);

        if formatted == doc.source.as_ref() {
            return Ok(None);
        }

        // Full-document replacement: single TextEdit covering entire document.
        let end = analysis::offset_to_position(
            &SourceFile::new("", doc.source.as_ref()),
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
        assert!(documents.edit(&uri, 1, broken.to_string()).is_empty());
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

    #[test]
    fn deep_phase_merge_dedup_closed_file_clear_and_project_root_close_preserve_foundation_owners()
    {
        use mesh_common::span::Span;
        use mesh_diagnostics::{Applicability, Code, Diagnostic as Finding};
        const LAW: &str = "law identity(n :: Int) -> Int do n end\n";
        const OTHER: &str = "law other(n :: Int) -> Int do n end\n";
        const FLAGS: &str = "pub fn flags() -> Int do 1 end\n";
        let (temp, uris) = test_project(&[
            ("keep.law", LAW),
            ("other.law", OTHER),
            ("main.mpl", MAIN),
            ("flags.mpl", FLAGS),
        ]);
        let [keep, other, main, flags] = &uris[..] else {
            unreachable!()
        };
        let root = temp.path().canonicalize().unwrap();
        let manifest = Url::from_file_path(root.join("mesh.toml")).unwrap();
        let file = |uri: &Url, text: &str| SourceFile::new(uri.to_file_path().unwrap(), text);
        let keep_file = file(keep, LAW);
        let other_file = file(other, OTHER);
        let flags_file = file(flags, FLAGS);
        let manifest_file = file(
            &manifest,
            &std::fs::read_to_string(root.join("mesh.toml")).unwrap(),
        );
        let finding = |code, file: &SourceFile, message| Finding::in_file(code, file, message);
        let b = Finding::new(Code::ArtifactEntryMissing, "fake entry finding");
        let v = finding(Code::LawFalsified, &keep_file, "fake law finding").with_edit(
            Span::new(0, 3),
            "law",
            Applicability::MachineApplicable,
        );
        let o = finding(
            Code::LawBindingUnresolved,
            &other_file,
            "fake closed law finding",
        );
        let f = finding(Code::LawFalsified, &flags_file, "fake flags finding");
        let phase = |ds: &[Finding]| DeepPhaseDiagnostics {
            coverage: Some(SourceCoverage::Partial("fake phase")),
            by_uri: diagnostics::by_uri(ds, &manifest_file, &|path| Url::from_file_path(path).ok())
                .into_iter()
                .collect(),
        };
        let result = |docs: &Documents, prepare: &[Finding], verify: &[Finding]| {
            let mut r = DeepResult::incomplete(SourceCoverage::Partial("fake generation"));
            r.phases.insert(DeepPhase::PrepareProject, phase(prepare));
            r.phases
                .insert(DeepPhase::StandaloneNativeVerify, phase(verify));
            r.captured_overlays = docs
                .open
                .iter()
                .map(|(uri, state)| (uri.clone(), state.text_generation))
                .collect();
            for p in r.phases.values() {
                for uri in p.by_uri.keys() {
                    if docs.open.contains_key(uri) {
                        r.open_primary_uris.insert(uri.clone());
                    } else {
                        r.closed_targets
                            .insert(uri.clone(), uri.to_file_path().unwrap());
                    }
                }
            }
            r
        };
        let mut docs = Documents::default();
        open(&mut docs, keep, LAW);
        assert!(!docs
            .diagnostics
            .contains_key(&DiagnosticScope::Project(root.clone())));
        let intent = docs.next_deep_intent(root.clone()).unwrap();
        let publish = result(&docs, &[b.clone()], &[b.clone(), v.clone(), o.clone()]);
        let updates = docs.finish_deep(&intent, publish).unwrap();
        assert_eq!(
            updates
                .iter()
                .map(|p| (&p.uri, p.version, codes(p)))
                .collect::<Vec<_>>(),
            [
                (keep, Some(1), vec!["V0001".to_string()]),
                (&manifest, None, vec!["B0302".to_string()]),
                (other, None, vec!["V0101".to_string()])
            ]
        );
        assert_eq!(published_codes(&docs, &manifest), ["B0302"]);
        assert!(docs.published_diagnostics(keep).unwrap()[0]
            .quick_fix()
            .is_some());
        let publish = result(&docs, &[], &[b.clone(), v.clone(), o.clone()]);
        assert!(docs.finish_deep(&intent, publish).unwrap().is_empty());
        let publish = result(&docs, &[], &[v.clone(), o.clone()]);
        let updates = docs.finish_deep(&intent, publish).unwrap();
        assert_eq!(
            updates,
            [Publication {
                uri: manifest.clone(),
                version: None,
                diagnostics: vec![]
            }]
        );
        assert!(docs.published_diagnostics(&manifest).is_none());

        // Ordinary project foundation findings are independent of the phase table.
        let pending = docs.edit(main, 1, MAIN.into()).remove(0);
        let changed = docs.invalidate_deep(std::slice::from_ref(&root));
        docs.flush_uris(changed, None);
        assert!(docs.published_diagnostics(keep).is_none());
        let mut analysis = analyzed(&pending);
        analysis.diagnostics.push(finding(
            Code::UnboundVariable,
            &flags_file,
            "fake foundation finding",
        ));
        let (_, followups) = docs.finish(&pending, analysis).unwrap();
        assert!(followups.is_empty());
        let intent = docs.next_deep_intent(root.clone()).unwrap();
        let publish = result(&docs, &[b.clone(), f.clone()], &[v.clone(), o.clone()]);
        docs.finish_deep(&intent, publish).unwrap();
        assert_eq!(published_codes(&docs, flags), ["E0004", "V0001"]);

        // A closed target reopening under the same URI or another client
        // spelling must not admit a result captured while it was closed.
        let stale = result(&docs, &[f.clone()], &[]);
        let stale_alias = result(&docs, &[f.clone()], &[]);
        docs.edit(flags, 1, FLAGS.into());
        assert!(docs.current_deep(&intent));
        assert!(docs.finish_deep(&intent, stale).is_none());
        let (pending, _) = docs.close(flags);
        for job in pending {
            if docs.is_current(&job) {
                docs.finish(&job, analyzed(&job)).unwrap();
            }
        }
        let mut alias = flags.clone();
        alias.set_query(Some("editor=2"));
        docs.edit(&alias, 1, FLAGS.into());
        assert!(docs.current_deep(&intent));
        assert!(docs.finish_deep(&intent, stale_alias).is_none());
        let (pending, _) = docs.close(&alias);
        for job in pending {
            if docs.is_current(&job) {
                docs.finish(&job, analyzed(&job)).unwrap();
            }
        }
        // Resume the normal invalidation/publication transaction, then model
        // an unsaved foundation finding before closing an open sibling.
        let pending = docs.edit(flags, 1, FLAGS.into()).remove(0);
        let changed = docs.invalidate_deep(std::slice::from_ref(&root));
        docs.flush_uris(changed, None);
        let mut analysis = analyzed(&pending);
        analysis.diagnostics.push(finding(
            Code::UnboundVariable,
            &flags_file,
            "fake overlay finding",
        ));
        let (_, followups) = docs.finish(&pending, analysis).unwrap();
        assert!(followups.is_empty());
        let intent = docs.next_deep_intent(root.clone()).unwrap();
        let publish = result(&docs, &[f.clone()], &[]);
        docs.finish_deep(&intent, publish).unwrap();
        assert_eq!(published_codes(&docs, flags), ["E0004", "V0001"]);
        let changed = docs.invalidate_deep(std::slice::from_ref(&root));
        let (pending, clears) = docs.close_with_deep_uris(flags, changed);
        assert!(!clears
            .iter()
            .any(|p| p.uri == *flags && p.version.is_none()));
        for job in pending {
            if docs.is_current(&job) {
                docs.finish(&job, analyzed(&job)).unwrap();
            }
        }
        assert!(published_codes(&docs, flags).is_empty());

        let changed = docs.invalidate_deep(std::slice::from_ref(&root));
        let (pending, _) = docs.close_with_deep_uris(main, changed);
        assert!(pending.is_empty());
        assert!(!docs
            .diagnostics
            .contains_key(&DiagnosticScope::Project(root.clone())));
        assert!(docs.deep_index.projects.contains_key(&root));
        let intent = docs.next_deep_intent(root.clone()).unwrap();
        let publish = result(&docs, &[b, f], &[v, o]);
        docs.finish_deep(&intent, publish).unwrap();
        assert_eq!(published_codes(&docs, flags), ["V0001"]);
        let changed = docs.invalidate_deep(std::slice::from_ref(&root));
        let (pending, clears) = docs.close_with_deep_uris(keep, changed);
        assert!(pending.is_empty());
        assert_eq!(
            clears.iter().map(|p| &p.uri).collect::<Vec<_>>(),
            [flags, keep, &manifest, other]
        );
        assert!(clears
            .iter()
            .all(|p| p.version.is_none() && p.diagnostics.is_empty()));
        assert!(docs.next_deep_intent(root).is_none());
        assert!(docs.sent.is_empty());
        assert!(docs.published_diagnostics(flags).is_none());
    }

    #[test]
    fn closing_one_project_preserves_other_active_projects_shared_closed_uri_diagnostics() {
        use mesh_diagnostics::{Code, Diagnostic as Finding};
        use mesh_pkg::lockfile::{LockedPackage, Lockfile};

        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let a = base.join("app_a");
        let b = base.join("app_b");
        let dep = base.join("dep");
        for (root, name) in [(&a, "app_a"), (&b, "app_b"), (&dep, "dep")] {
            std::fs::create_dir(root).unwrap();
            let mut manifest = format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
            if root != &dep {
                manifest.push_str("[dependencies]\ndep = { path = \"../dep\" }\n");
                std::fs::write(root.join("main.mpl"), MAIN).unwrap();
                Lockfile::new(vec![LockedPackage {
                    name: "dep".into(),
                    version: String::new(),
                    source: "../dep".into(),
                    revision: "local".into(),
                    sha256: None,
                }])
                .write(&root.join("mesh.lock"))
                .unwrap();
            }
            std::fs::write(root.join("mesh.toml"), manifest).unwrap();
        }
        let a_uri = Url::from_file_path(a.join("main.mpl")).unwrap();
        let b_uri = Url::from_file_path(b.join("main.mpl")).unwrap();
        let helper_path = dep.join("helper.mpl");
        let helper_text = "pub fn helper() -> Int do 1 end\n";
        std::fs::write(&helper_path, helper_text).unwrap();
        let helper = Url::from_file_path(&helper_path).unwrap();
        let file = SourceFile::new(&helper_path, helper_text);
        let mut docs = Documents::default();
        for (i, uri) in [&a_uri, &b_uri].into_iter().enumerate() {
            let job = docs.edit(uri, 1, MAIN.into()).remove(0);
            let mut analysis = analyzed(&job);
            analysis.diagnostics.push(Finding::in_file(
                Code::UnboundVariable,
                &file,
                "fake shared finding",
            ));
            analysis.diagnostics.push(Finding::in_file(
                Code::UnboundVariable,
                &file,
                format!("fake reader {i}"),
            ));
            docs.finish(&job, analysis).unwrap();
        }
        assert_eq!(published_codes(&docs, &helper), ["E0004", "E0004", "E0004"]);
        let (_, updates) = docs.close(&a_uri);
        let remaining = updates.iter().find(|p| p.uri == helper).unwrap();
        assert_eq!(remaining.version, None);
        assert_eq!(codes(remaining), ["E0004", "E0004"]);
        assert!(remaining.diagnostics[0]
            .message
            .contains("fake shared finding"));
        assert!(remaining.diagnostics[1].message.contains("fake reader 1"));
        assert_eq!(published_codes(&docs, &helper), ["E0004", "E0004"]);
        let (_, updates) = docs.close(&b_uri);
        assert_eq!(
            updates
                .iter()
                .filter(|p| p.uri == helper)
                .collect::<Vec<_>>(),
            [&Publication {
                uri: helper.clone(),
                version: None,
                diagnostics: vec![]
            }]
        );
        assert!(docs.sent.is_empty());
    }

    #[test]
    fn deep_project_index_maintains_transpose_retention_and_close_cleanup() {
        let (app1, app2, a, b, c) = (
            PathBuf::from("/app1"),
            PathBuf::from("/app2"),
            PathBuf::from("/a"),
            PathBuf::from("/b"),
            PathBuf::from("/c"),
        );
        let mut index = DeepProjectIndex::default();
        let assert_transpose = |index: &DeepProjectIndex| {
            let mut expected = BTreeMap::<PathBuf, BTreeSet<PathBuf>>::new();
            for (root, owner) in &index.projects {
                assert!(!owner.dependency_roots.contains(root));
                for dep in &owner.dependency_roots {
                    expected
                        .entry(dep.clone())
                        .or_default()
                        .insert(root.clone());
                }
            }
            assert_eq!(index.reverse_deps, expected);
        };
        for app in [&app1, &app2] {
            index.ensure_project(app);
            index.apply_dependency_scan(
                app,
                &PathDependencyScan::Complete {
                    root: app.clone(),
                    dependency_roots: BTreeSet::from([a.clone()]),
                },
            );
            assert_transpose(&index);
        }
        assert_eq!(
            index.reverse_deps[&a],
            BTreeSet::from([app1.clone(), app2.clone()])
        );
        for app in [&app1, &app2] {
            index.apply_dependency_scan(
                app,
                &PathDependencyScan::Complete {
                    root: app.clone(),
                    dependency_roots: BTreeSet::from([b.clone()]),
                },
            );
            assert_transpose(&index);
        }
        assert!(!index.reverse_deps.contains_key(&a));
        index.apply_dependency_scan(
            &app1,
            &PathDependencyScan::Incomplete {
                root: app1.clone(),
                reached: BTreeSet::from([app1.clone(), c.clone()]),
            },
        );
        assert_transpose(&index);
        assert_eq!(
            index.projects[&app1].dependency_roots,
            BTreeSet::from([b.clone(), c.clone()])
        );
        assert!(!index.projects[&app1].dependencies_complete);
        assert!(index.projects[&app2].dependencies_complete);
        index.remove_project(&app1);
        assert_transpose(&index);
        assert!(!index.reverse_deps.contains_key(&c));
        index.remove_project(&app2);
        assert_transpose(&index);
        assert!(index.projects.is_empty());
        assert!(index.reverse_deps.is_empty());
    }

    #[test]
    fn dependency_overlay_capture_filters_excluded_files_and_tracks_nested_subdir_deps() {
        let source = "pub fn identity(n :: Int) -> Int do n end\n";
        let manifest = |name: &str| format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let app = base.join("app");
        let dep = base.join("dep");
        let sub = app.join("libs/sub");
        let other = base.join("other");
        for (root, name) in [
            (&app, "app"),
            (&dep, "dep"),
            (&sub, "sub"),
            (&other, "other"),
        ] {
            std::fs::create_dir_all(root).unwrap();
            std::fs::write(root.join("mesh.toml"), manifest(name)).unwrap();
        }
        std::fs::write(
            app.join("mesh.toml"),
            manifest("app")
                + "[dependencies]\ndep = { path = \"../dep\" }\nsub = { path = \"libs/sub\" }\n",
        )
        .unwrap();

        let mut docs = Documents::default();
        let mut included = BTreeMap::new();
        for (root, name, text, scope) in [
            (
                &app,
                "main.mpl",
                "fn main() do nil end\n",
                Some(OverlayScope::Root),
            ),
            (
                &dep,
                "helper.mpl",
                source,
                Some(OverlayScope::PathDependency {
                    package_root: dep.clone(),
                }),
            ),
            (&dep, "main.mpl", "fn main() do nil end\n", None),
            (
                &dep,
                "identity.law",
                "law identity(n :: Int) -> Int do n end\n",
                None,
            ),
            (
                &dep,
                "tests/t.test.mpl",
                "test(\"a\") do assert(1 == 1) end\n",
                None,
            ),
            (&dep, "unit.test-support.mpl", source, None),
            (&dep, ".hidden/helper.mpl", source, None),
            (
                &sub,
                "util.mpl",
                source,
                Some(OverlayScope::PathDependency {
                    package_root: sub.clone(),
                }),
            ),
            (&sub, "main.mpl", "fn main() do nil end\n", None),
            (&other, "main.mpl", "fn main() do nil end\n", None),
        ] {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            let uri = Url::from_file_path(&path).unwrap();
            docs.edit(&uri, 1, text.to_string());
            if let Some(scope) = scope {
                included.insert(path, (uri, scope, text.len()));
            }
        }
        // An unrelated editor alias must not taint the reading project's snapshot.
        let mut unrelated = Url::from_file_path(other.join("main.mpl")).unwrap();
        unrelated.set_query(Some("editor=2"));
        docs.edit(&unrelated, 1, "fn main() do nil end\n".into());
        let intent = docs.next_deep_intent(app.clone()).unwrap();
        let cancelled = AtomicBool::new(false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let scan = discover_saved_path_dependencies(
            &app,
            &WorkControl::editor(&cancelled, deadline, 4096),
        )
        .unwrap();
        let units = docs.open.len() + included.values().map(|(_, _, len)| len).sum::<usize>();
        let work = WorkControl::editor(&cancelled, deadline, units);
        let mut snapshot = docs.capture_deep(&intent, &scan, &work).unwrap();
        snapshot.normalize();
        assert_eq!(work.remaining_allowance(), Some(0));
        assert_eq!(snapshot.dependency_roots, vec![sub.clone(), dep.clone()]);
        assert!(snapshot.dependency_roots_complete);
        assert_eq!(
            snapshot
                .overlays
                .iter()
                .map(|source| (&source.path, &source.uri, &source.scope))
                .collect::<Vec<_>>(),
            included
                .iter()
                .map(|(path, (uri, scope, _))| (path, uri, scope))
                .collect::<Vec<_>>()
        );
        let helper = Url::from_file_path(dep.join("helper.mpl")).unwrap();
        assert_eq!(
            docs.affected_open_deep_roots(&helper),
            vec![app.clone(), dep.clone()]
        );
        assert_eq!(
            docs.affected_open_deep_roots(&Url::from_file_path(sub.join("main.mpl")).unwrap()),
            vec![sub.clone()]
        );
        let outcome = || {
            let mut result =
                DeepResult::incomplete(SourceCoverage::Partial("fake diagnostic-only phase"));
            result.captured_overlays = snapshot
                .overlays
                .iter()
                .map(|source| (source.uri.clone(), source.text_generation))
                .collect();
            result
        };
        assert!(docs.finish_deep(&intent, outcome()).is_some());
        assert_eq!(
            docs.deep_index.projects[&app].published_overlays,
            outcome().captured_overlays
        );
        // Isolate the overlay-epoch guard from scheduler generation invalidation.
        docs.close(&helper);
        docs.edit(&helper, 1, source.into());
        assert!(docs.current_deep(&intent));
        assert!(docs.finish_deep(&intent, outcome()).is_none());
        docs.edit(&helper, 2, source.into());
        assert!(docs.finish_deep(&intent, outcome()).is_none());
        // A complete scan for a superseded intent must not install edges.
        docs.invalidate_deep(std::slice::from_ref(&app));
        let replacement = docs.next_deep_intent(app.clone()).unwrap();
        let work = WorkControl::editor(&cancelled, deadline, 4096);
        let stale = PathDependencyScan::Complete {
            root: app.clone(),
            dependency_roots: BTreeSet::new(),
        };
        assert!(matches!(
            docs.capture_deep(&intent, &stale, &work),
            Err(WorkStopped::Cancelled)
        ));
        assert!(docs.current_deep(&replacement));
        assert!(docs.deep_index.reverse_deps[&dep].contains(&app));
        docs.close(&Url::from_file_path(app.join("main.mpl")).unwrap());
        assert!(!docs.deep_index.projects.contains_key(&app));
        assert!(!docs.deep_index.reverse_deps.contains_key(&dep));
        assert!(!docs.deep_index.reverse_deps.contains_key(&sub));
    }

    #[test]
    fn completed_deep_result_is_stale_after_law_edit_and_reopen() {
        let law_text = "from Helper import identity\nlaw identity(n :: Int) -> Int do n end\n";
        let (_temp, uris) = test_project(&[
            ("main.mpl", "fn main() do nil end\n"),
            ("helper.mpl", "pub fn identity(n :: Int) -> Int do n end\n"),
            ("identity.law", law_text),
        ]);
        let [main, _, law] = &uris[..] else {
            unreachable!()
        };
        let root = analysis::canonical_file_path(main.as_str())
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let mut docs = Documents::default();
        docs.edit(main, 1, "fn main() do nil end\n".into());
        docs.edit_document(law, 1, law_text.into(), "mesh-law");
        let old = docs.next_deep_intent(root.clone()).unwrap();
        let cancel = AtomicBool::new(false);
        let work = WorkControl::editor(
            &cancel,
            std::time::Instant::now() + std::time::Duration::from_secs(10),
            4096,
        );
        let scan = discover_saved_path_dependencies(&root, &work).unwrap();
        let snapshot = docs.capture_deep(&old, &scan, &work).unwrap();
        assert_eq!(snapshot.overlays.len(), 2);
        assert!(snapshot
            .overlays
            .iter()
            .any(|source| &source.uri == law && source.kind == DocumentKind::Law));
        let changed_law =
            "from Helper import identity\nlaw identity(n :: Int) -> Int do n + 0 end\n";
        docs.edit_document(law, 2, changed_law.into(), "mesh-law");
        docs.invalidate_deep(std::slice::from_ref(&root));
        let new = docs.next_deep_intent(root.clone()).unwrap();
        let outcome =
            || DeepResult::incomplete(SourceCoverage::Partial("fake diagnostic-only phase"));
        assert!(docs.finish_deep(&old, outcome()).is_none());
        assert_eq!(
            snapshot
                .overlays
                .iter()
                .find(|source| &source.uri == law)
                .unwrap()
                .text
                .as_ref(),
            law_text
        );
        let next = docs.capture_deep(&new, &scan, &work).unwrap();
        assert_eq!(
            next.overlays
                .iter()
                .find(|source| &source.uri == law)
                .unwrap()
                .text
                .as_ref(),
            changed_law
        );
        // Simulate completion racing with close/reopen of an identical LSP version.
        docs.invalidate_deep(std::slice::from_ref(&root));
        docs.close(law);
        docs.close(main);
        assert!(docs.next_deep_intent(root.clone()).is_none());
        docs.edit_document(law, 2, law_text.into(), "mesh-law");
        let reopened = docs.next_deep_intent(root).unwrap();
        assert!(reopened.generation > new.generation);
        assert!(docs.finish_deep(&new, outcome()).is_none());
        assert!(docs.finish_deep(&reopened, outcome()).is_some());
    }

    const MAIN: &str = "fn main() do\nend\n";
    const BROKEN_TEST: &str = "test(\"a\") do\n  assert(cuont == 1)\nend\n";

    struct FakeValidator {
        preparation: bool,
    }

    impl SourceValidator for FakeValidator {
        fn prepare(
            &self,
            analysis: &mesh_pkg::frontend::Analysis,
            _: &crate::SourceWork,
        ) -> crate::ValidationOutcome {
            let diagnostic = self.preparation.then(|| {
                mesh_diagnostics::Diagnostic::in_file(
                    mesh_diagnostics::Code::ExportSymbolCollision,
                    &analysis.files[0],
                    "fake declaration finding",
                )
            });
            crate::ValidationOutcome {
                // Two identical findings exercise merge dedup, not the compiler.
                diagnostics: diagnostic
                    .into_iter()
                    .flat_map(|d| [d.clone(), d])
                    .collect(),
                coverage: SourceCoverage::Partial("fake declaration coverage"),
            }
        }

        fn law_syntax(&self, file: &SourceFile, _: &crate::SourceWork) -> crate::ValidationOutcome {
            crate::ValidationOutcome {
                diagnostics: vec![mesh_diagnostics::Diagnostic::in_file(
                    mesh_diagnostics::Code::LawSyntax,
                    file,
                    "fake law finding",
                )],
                coverage: SourceCoverage::Partial("fake law syntax coverage"),
            }
        }
    }

    fn with_fake(pending: &Pending, preparation: bool) -> AnalysisResult {
        analysis::analyze_document_with_validator(
            pending.uri.as_str(),
            &pending.source,
            &pending.open_documents,
            pending.kind,
            Some(&FakeValidator { preparation }),
            &pending.cancelled,
        )
    }

    #[test]
    fn pending_project_preparation_is_never_published_as_a_new_document_version() {
        let (_temp, uris) = test_project(&[
            ("main.mpl", MAIN),
            ("tests/a.test.mpl", "test(\"a\") do assert(true) end\n"),
        ]);
        let [main, test] = &uris[..] else {
            unreachable!()
        };
        let mut docs = Documents::default();
        let first = docs.edit(main, 1, MAIN.into()).remove(0);
        let (updates, _) = docs.finish(&first, with_fake(&first, true)).unwrap();
        assert_eq!(
            codes(updates.iter().find(|p| &p.uri == main).unwrap()),
            ["E0108"]
        );
        assert_eq!(
            docs.coverage(main),
            Some(SourceCoverage::Partial("fake declaration coverage"))
        );

        let test_pending = docs
            .edit(test, 1, "test(\"a\") do assert(true) end\n".into())
            .remove(0);
        // Hold project v2 at the completion barrier, then finish the other
        // owner. No wall-clock timing or actual checker is involved.
        let mut edits = docs.edit(main, 2, MAIN.into());
        let project = edits.remove(0);
        let other = edits.remove(0);
        assert!(test_pending.cancelled.load(Ordering::Relaxed));
        let (updates, _) = docs.finish(&other, with_fake(&other, false)).unwrap();
        assert!(updates.iter().all(|p| &p.uri != main), "{updates:?}");
        assert!(docs.published_diagnostics(main).is_none());
        let (updates, _) = docs.finish(&project, with_fake(&project, false)).unwrap();
        assert!(
            updates.contains(&Publication {
                uri: main.clone(),
                version: Some(2),
                diagnostics: vec![]
            }),
            "{updates:?}"
        );
        assert_eq!(
            docs.coverage(main),
            Some(SourceCoverage::Partial("fake declaration coverage"))
        );
        assert!(docs
            .finish(&test_pending, with_fake(&test_pending, true))
            .is_none());
    }

    #[test]
    fn a_cross_owner_preparation_result_must_refresh_before_new_version_publication() {
        let util_text = "pub fn one() -> Int do 1 end\n";
        let test_text = "test(\"a\") do assert(true) end\n";
        let (_temp, uris) = test_project(&[
            ("main.mpl", MAIN),
            ("util.mpl", util_text),
            ("tests/a.test.mpl", test_text),
        ]);
        let [_, util, test] = &uris[..] else {
            unreachable!()
        };
        let mut docs = Documents::default();
        open(&mut docs, util, util_text);
        let test_job = docs.edit(test, 1, test_text.into()).remove(0);
        let mut result = with_fake(&test_job, false);
        result.preparation.as_mut().unwrap().diagnostics.push(
            mesh_diagnostics::Diagnostic::in_file(
                mesh_diagnostics::Code::ExportSymbolCollision,
                &SourceFile::new(util.to_file_path().unwrap(), util_text),
                "fake cross-owner finding",
            ),
        );
        let (updates, _) = docs.finish(&test_job, result).unwrap();
        let publication = updates.iter().find(|p| &p.uri == util).unwrap();
        assert_eq!(publication.version, Some(1));
        assert_eq!(codes(publication), ["E0108"]);

        let mut jobs = docs.edit(util, 2, util_text.into());
        let project = jobs.remove(0);
        let test = jobs.remove(0);
        let (updates, _) = docs.finish(&project, with_fake(&project, false)).unwrap();
        assert!(updates.iter().all(|p| &p.uri != util));
        assert!(docs.published_diagnostics(util).is_none());
        let (updates, _) = docs.finish(&test, with_fake(&test, false)).unwrap();
        assert!(
            updates.contains(&Publication {
                uri: util.clone(),
                version: Some(2),
                diagnostics: vec![]
            }),
            "{updates:?}"
        );
    }

    #[tokio::test]
    async fn injected_validator_cannot_publish_after_a_newer_version() {
        struct BarrierValidator {
            started: Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
            release: Mutex<std::sync::mpsc::Receiver<()>>,
        }
        impl SourceValidator for BarrierValidator {
            fn prepare(
                &self,
                _: &mesh_pkg::frontend::Analysis,
                work: &crate::SourceWork,
            ) -> crate::ValidationOutcome {
                self.started
                    .lock()
                    .unwrap()
                    .take()
                    .unwrap()
                    .send(())
                    .unwrap();
                self.release.lock().unwrap().recv().unwrap();
                assert_eq!(work.stop_reason(), Some(crate::SourceStop::Cancelled));
                crate::ValidationOutcome {
                    diagnostics: vec![],
                    coverage: SourceCoverage::Cancelled,
                }
            }
            fn law_syntax(
                &self,
                _: &SourceFile,
                _: &crate::SourceWork,
            ) -> crate::ValidationOutcome {
                unreachable!("Mesh source only")
            }
        }

        let uri = Url::parse("file:///nowhere/barrier.mpl").unwrap();
        let mut docs = Documents::default();
        let first = docs.edit(&uri, 1, MAIN.into()).remove(0);
        let (started, at_barrier) = tokio::sync::oneshot::channel();
        let (release, released) = std::sync::mpsc::channel();
        let validator = Arc::new(BarrierValidator {
            started: Mutex::new(Some(started)),
            release: Mutex::new(released),
        });
        let running = tokio::spawn(analyze(first, Some(validator)));
        at_barrier.await.unwrap();
        let latest = docs.edit(&uri, 2, MAIN.into()).remove(0);
        release.send(()).unwrap();
        let (first, result) = running.await.unwrap().unwrap();
        assert!(docs.finish(&first, result).is_none());
        let (updates, _) = docs.finish(&latest, with_fake(&latest, false)).unwrap();
        assert_eq!(
            updates,
            [Publication {
                uri: uri.clone(),
                version: Some(2),
                diagnostics: vec![]
            }]
        );
        let coverage = docs.coverage(&uri);
        assert_eq!(
            changed_coverage_notice(None, coverage),
            Some("fake declaration coverage")
        );
        assert_eq!(changed_coverage_notice(coverage, coverage), None);
        assert_eq!(
            changed_coverage_notice(coverage, Some(SourceCoverage::Cancelled)),
            None
        );
    }

    fn watch_paths(docs: &mut Documents, paths: &[PathBuf]) -> Vec<Pending> {
        let events: Vec<_> = paths
            .iter()
            .cloned()
            .filter_map(WatchedEvent::from_path)
            .collect();
        let live_deps = docs
            .foundation_watch_roots(&events)
            .into_iter()
            .map(|root| {
                let deps = mesh_pkg::manifest::source_dependency_roots(&root).unwrap_or_default();
                (root, deps)
            })
            .collect();
        docs.watched(&events, &live_deps)
    }

    #[tokio::test]
    async fn saved_root_lock_and_manifest_watchers_route_by_exact_ownership() {
        use mesh_pkg::lockfile::{LockedPackage, Lockfile};

        struct NoWork;
        impl DeepValidator for NoWork {
            fn validate(
                &self,
                _: &DeepSnapshot,
                _: &WorkControl<'_>,
            ) -> std::result::Result<crate::DeepValidation, WorkStopped> {
                panic!("stopped server must never schedule validation")
            }
        }
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let app = base.join("app");
        let dep = base.join("dep");
        let other = base.join("other");
        let law_text = "law identity(n :: Int) -> Int do n end\n";
        for (root, name) in [(&app, "app"), (&dep, "dep"), (&other, "other")] {
            std::fs::create_dir(root).unwrap();
            let mut manifest = format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\n");
            if root == &app {
                manifest += "[dependencies]\ndep = { path = \"../dep\" }\n";
            }
            std::fs::write(root.join("mesh.toml"), manifest).unwrap();
            std::fs::write(root.join("main.mpl"), MAIN).unwrap();
            std::fs::write(root.join("identity.law"), law_text).unwrap();
        }
        Lockfile::new(vec![LockedPackage {
            name: "dep".into(),
            version: "".into(),
            source: "../dep".into(),
            revision: "local".into(),
            sha256: None,
        }])
        .write(&app.join("mesh.lock"))
        .unwrap();
        Lockfile::new(vec![]).write(&dep.join("mesh.lock")).unwrap();
        std::fs::write(dep.join("helper.mpl"), "pub fn size() -> Int do 1 end\n").unwrap();

        let uri = |root: &Path, name: &str| Url::from_file_path(root.join(name)).unwrap();
        let main = uri(&app, "main.mpl");
        let law = uri(&app, "identity.law");
        let dep_main = uri(&dep, "main.mpl");
        let (service, _socket) = tower_lsp::LspService::new(|client| {
            MeshBackend::with_validators(client, None, Some(Arc::new(NoWork)))
        });
        let backend = service.inner();
        {
            let mut docs = Documents::default();
            docs.edit(&main, 1, MAIN.into());
            docs.edit_document(&law, 1, law_text.into(), "mesh-law");
            docs.edit(&uri(&other, "main.mpl"), 1, MAIN.into());

            // Without a prior deep scan the foundation still reads ordinary
            // path dependencies using its existing live dependency fallback.
            for (root, name, expected) in [
                (&app, "mesh.lock", vec![main.clone()]),
                (&dep, "mesh.lock", vec![]),
                (&dep, "helper.mpl", vec![main.clone()]),
                (&dep, "mesh.toml", vec![main.clone()]),
                (&dep, "main.mpl", vec![]),
                (&dep, "identity.law", vec![]),
            ] {
                assert_eq!(
                    watch_paths(&mut docs, &[root.join(name)])
                        .into_iter()
                        .map(|job| job.uri)
                        .collect::<Vec<_>>(),
                    expected,
                    "{name}"
                );
            }
            docs.edit(&dep_main, 1, MAIN.into());
            let scan = discover_saved_path_dependencies(&app, &WorkControl::cli()).unwrap();
            docs.deep_index.apply_dependency_scan(&app, &scan);
            for (root, name, expected) in [
                (&app, "mesh.lock", vec![app.clone()]),
                (&dep, "mesh.lock", vec![dep.clone()]),
                (&dep, "mesh.toml", vec![app.clone(), dep.clone()]),
                (&dep, "helper.mpl", vec![app.clone(), dep.clone()]),
                (&dep, "main.mpl", vec![dep.clone()]),
                (&dep, "identity.law", vec![dep.clone()]),
                (&dep, "tests/helper.mpl", vec![dep.clone()]),
            ] {
                let event = WatchedEvent::from_uri(&uri(root, name)).unwrap();
                assert_eq!(docs.affected_deep_roots(&[event]), expected, "{name}");
            }
            // Nested package boundaries affect manifest readers, but not
            // unrelated modules, laws or package locks.
            let nested = dep.join("nested");
            std::fs::create_dir(&nested).unwrap();
            std::fs::write(
                nested.join("mesh.toml"),
                "[package]\nname = \"nested\"\nversion = \"0.1.0\"\n",
            )
            .unwrap();
            for (name, expected) in [
                ("mesh.toml", vec![app.clone(), dep.clone()]),
                ("main.mpl", vec![]),
                ("identity.law", vec![]),
                ("mesh.lock", vec![]),
            ] {
                let event = WatchedEvent::from_uri(&uri(&nested, name)).unwrap();
                assert_eq!(docs.affected_deep_roots(&[event]), expected, "{name}");
            }

            // Last non-law root document closes: the owner and reverse edge
            // remain until the law closes, but foundation never runs on law.
            docs.close(&main);
            assert!(watch_paths(&mut docs, &[app.join("mesh.lock")]).is_empty());
            assert_eq!(
                docs.affected_deep_roots(&[
                    WatchedEvent::from_uri(&uri(&app, "mesh.lock")).unwrap()
                ]),
                vec![app.clone()],
            );
            docs.close(&dep_main);
            assert_eq!(
                docs.affected_deep_roots(&[
                    WatchedEvent::from_uri(&uri(&dep, "helper.mpl")).unwrap()
                ]),
                vec![app.clone()]
            );
            assert!(docs
                .affected_deep_roots(&[WatchedEvent::from_uri(&uri(&dep, "mesh.lock")).unwrap()])
                .is_empty());

            // An ordinary deleted dependency directory still has a reverse
            // membership until the next complete scan.
            std::fs::remove_dir_all(&dep).unwrap();
            let event = WatchedEvent::from_uri(&uri(&dep, "helper.mpl")).unwrap();
            assert!(event.owner_root.is_none());
            assert_eq!(docs.affected_deep_roots(&[event]), vec![app.clone()]);

            // Leave a completed phase installed, then stop. Shutdown
            // clears it; subsequent watch/save cannot bump any generation.
            let intent = docs.next_deep_intent(app.clone()).unwrap();
            assert!(docs.current_deep(&intent));
            docs.deep_index
                .projects
                .get_mut(&app)
                .unwrap()
                .phases
                .insert(
                    DeepPhase::StandaloneNativeVerify,
                    DeepPhaseDiagnostics::default(),
                );

            docs.cancel_all();
            *backend.documents.lock().unwrap() = docs;
        }
        let before = {
            let docs = backend.documents.lock().unwrap();
            (
                docs.last_revision,
                docs.last_generation,
                docs.last_deep_generation,
            )
        };
        backend
            .did_change_watched_files(DidChangeWatchedFilesParams {
                changes: vec![FileEvent {
                    uri: uri(&app, "mesh.lock"),
                    typ: FileChangeType::CHANGED,
                }],
            })
            .await;
        backend
            .did_save(DidSaveTextDocumentParams {
                text_document: TextDocumentIdentifier { uri: law.clone() },
                text: None,
            })
            .await;
        {
            let docs = backend.documents.lock().unwrap();
            assert_eq!(
                (
                    docs.last_revision,
                    docs.last_generation,
                    docs.last_deep_generation
                ),
                before
            );
            assert!(docs.deep_index.projects[&app].phases.is_empty());
        }
        backend.shutdown().await.unwrap();
    }

    #[test]
    fn law_language_id_is_isolated_and_ordinary_watches_refresh_only_mesh() {
        let (temp, uris) = test_project(&[("main.mpl", MAIN), ("tests/a.law", "")]);
        let [main, law] = &uris[..] else {
            unreachable!()
        };
        let untitled = Url::parse("untitled:Untitled-1").unwrap();
        let loose = Url::from_file_path(temp.path().parent().unwrap().join("loose.law")).unwrap();
        let renamed = Url::from_file_path(temp.path().join("draft.txt")).unwrap();
        let mut docs = Documents::default();
        let main_job = docs.edit(main, 1, MAIN.into()).remove(0);
        for uri in [law, &untitled, &loose, &renamed] {
            let job = docs
                .edit_document(
                    uri,
                    7,
                    "law identity(n :: Int) -> Int do n end".into(),
                    "mesh-law",
                )
                .remove(0);
            assert_eq!(job.kind, DocumentKind::Law);
            assert!(docs.is_current(&main_job));
            let (updates, followups) = docs.finish(&job, with_fake(&job, false)).unwrap();
            assert!(followups.is_empty());
            assert_eq!(updates.len(), 1);
            assert_eq!(updates[0].uri, *uri);
            assert_eq!(updates[0].version, Some(7));
            assert_eq!(codes(&updates[0]), ["P0201"]);
            assert!(docs.analysis(uri).is_none());
            assert!(watch_paths(
                &mut docs,
                &[
                    temp.path().join("tests/a.law"),
                    loose.to_file_path().unwrap()
                ]
            )
            .is_empty());
            let (_, clears) = docs.close(uri);
            assert_eq!(
                clears,
                [Publication {
                    uri: uri.clone(),
                    version: None,
                    diagnostics: vec![]
                }]
            );
        }
        let jobs = watch_paths(&mut docs, &[main.to_file_path().unwrap()]);
        assert_eq!(jobs.len(), 1);
        assert!(main_job.cancelled.load(Ordering::Relaxed));
        assert!(docs.is_current(&jobs[0]));
        docs.cancel_all();
        assert!(jobs[0].cancelled.load(Ordering::Relaxed));
        assert!(docs.finish(&jobs[0], with_fake(&jobs[0], false)).is_none());
    }

    #[test]
    fn dependency_source_and_manifest_saves_refresh_the_reading_project() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let app = root.join("app");
        let dep = root.join("dep");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::create_dir_all(&dep).unwrap();
        std::fs::write(app.join("mesh.toml"), "[package]\nname = \"app\"\nversion = \"0.1.0\"\n[dependencies]\ndep = { path = \"../dep\" }\n").unwrap();
        std::fs::write(
            dep.join("mesh.toml"),
            "[package]\nname = \"dep\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(dep.join("helper.mpl"), "pub fn size() -> Int do 1 end\n").unwrap();
        std::fs::write(app.join("main.mpl"), MAIN).unwrap();
        let main = Url::from_file_path(app.join("main.mpl")).unwrap();
        let mut docs = Documents::default();
        open(&mut docs, &main, MAIN);
        assert!(watch_paths(&mut docs, &[dep.join("identity.law")]).is_empty());
        for path in [dep.join("helper.mpl"), dep.join("mesh.toml")] {
            let jobs = watch_paths(&mut docs, &[path]);
            assert_eq!(jobs.len(), 1);
            assert_eq!(jobs[0].uri, main);
            docs.finish(&jobs[0], analyzed(&jobs[0])).unwrap();
        }
    }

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
