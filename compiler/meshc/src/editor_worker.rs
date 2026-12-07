//! Private one-shot original-project diagnostics. The parent owns
//! revalidation and publication; ordinary preparation, restricted original
//! embedded native diagnostics, selected-test preparation and standalone native
//! laws are diagnostic-only continuations.

mod process;
use process::Executable;
pub(crate) use process::{entry, is_worker_invocation};

use mesh_common::work_control::{WorkControl, WorkStopped};
use mesh_diagnostics::{
    wire::{SourceId, WireDiagnostic},
    Code, Diagnostic, Severity, SourceFile,
};
use mesh_pkg::frontend::{
    check_frozen_worker_original, register_frozen_worker_original, WorkerOriginalFrontend,
    WorkerOriginalRegistration,
};
use mesh_pkg::project::snapshot::{CaptureError, FrozenBundle, FrozenBundleError, FrozenProject};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{self, Write},
    marker::PhantomData,
    num::{NonZeroU32, NonZeroUsize},
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
    time::Instant,
};

use crate::proof_free_preparation::{self, OriginalObservation, SelectedObservation, Status};
use crate::verify::{
    diagnose_frozen_worker_original_laws, EmbeddedBuildConfig, FrozenLawCollectError,
    FrozenLawStage,
};

const PROTOCOL: u32 = 7;
// The existing scheduler's whole-job allowance, not a new admission budget.
const MAX_GRANT: usize = 512 * 1024;

// The process client derives this from the embedded build stamp, compiled
// version, and pinned executable file identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct BuildIdentity([u8; 32]);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct JobId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Stage {
    RegisterOriginal,
    CheckOriginalFrontend,
    CheckOriginalAndPrepareOrdinary,
    CheckOriginalAndSelectedOrdinary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Identity {
    protocol: u32,
    build: BuildIdentity,
    job: JobId,
    stage: Stage,
}

#[derive(Debug, Serialize, Deserialize)]
struct WorkerRequest {
    identity: Identity,
    grant: NonZeroU32,
    reply_limit: NonZeroU32,
    embedded_config: EmbeddedBuildConfig,
    bundle: FrozenBundle,
}

#[derive(Debug, Serialize, Deserialize)]
struct WorkerReply {
    identity: Identity,
    charged: u32,
    status: WorkerStatus,
    selected: Option<SelectedTestOutcome<WireDiagnostic>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native_laws: Option<NativeLawOutcome<WireDiagnostic>>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WorkerStatus {
    Registered,
    RegistrationBlocked(WireDiagnostic),
    FrontendFinished(Vec<WireDiagnostic>),
    FrontendBlocked(Vec<WireDiagnostic>),
    OriginalPreparation {
        frontend: Vec<WireDiagnostic>,
        preparation: PreparationOutcome<WireDiagnostic>,
    },
    Deferred(DeferredReason),
    Stopped(StopReason),
}

/// Independent diagnostic-only result for the test membership in the request.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SelectedTestOutcome<D> {
    Blocked(Vec<D>),
    Preparation {
        frontend: Vec<D>,
        preparation: PreparationOutcome<D>,
    },
    Deferred(DeferredReason),
}

/// Independent diagnostic-only observation, not a verification verdict or
/// an assurance. Reported findings may include binding or unsupported laws.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NativeLawOutcome<D> {
    Finished(Vec<D>),
    Reported(Vec<D>),
    Deferred(DeferredReason),
}

/// Stage terminal only, never overall project or test completion. A deferred
/// continuation carries no diagnostics and cannot erase frontend findings.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PreparationOutcome<D> {
    Prepared(Vec<D>),
    Blocked(Vec<D>),
    EmbeddedNativeChecked(Vec<D>),
    EmbeddedNativeBlocked(Vec<D>),
    Deferred(proof_free_preparation::DeferredReason),
    DiagnosticUnavailable,
}

impl<D> PreparationOutcome<D> {
    fn is_embedded(&self) -> bool {
        matches!(
            self,
            Self::EmbeddedNativeChecked(_) | Self::EmbeddedNativeBlocked(_)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeferredReason {
    FrozenInput,
    UncontrolledWork,
    DiagnosticUnavailable,
    NativeLawNotAdmitted,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StopReason {
    Cancelled,
    Deadline,
    Allowance,
}

impl Stage {
    fn admits_native_laws(self, frozen: &FrozenProject) -> bool {
        matches!(
            self,
            Self::CheckOriginalAndPrepareOrdinary | Self::CheckOriginalAndSelectedOrdinary
        ) && !frozen.laws().paths.is_empty()
            && frozen.pending().is_empty()
    }
}

impl WorkerStatus {
    fn permits_native_laws(&self) -> bool {
        matches!(
            self,
            Self::OriginalPreparation { .. }
                | Self::Deferred(DeferredReason::DiagnosticUnavailable)
        )
    }

    fn matches_stage(&self, stage: Stage) -> bool {
        match self {
            Self::Registered | Self::RegistrationBlocked(_) => stage == Stage::RegisterOriginal,
            Self::FrontendFinished(_) => stage == Stage::CheckOriginalFrontend,
            Self::FrontendBlocked(_) => matches!(
                stage,
                Stage::CheckOriginalFrontend
                    | Stage::CheckOriginalAndPrepareOrdinary
                    | Stage::CheckOriginalAndSelectedOrdinary
            ),
            Self::OriginalPreparation { .. } => matches!(
                stage,
                Stage::CheckOriginalAndPrepareOrdinary | Stage::CheckOriginalAndSelectedOrdinary
            ),
            Self::Deferred(_) | Self::Stopped(_) => true,
        }
    }
}

impl From<WorkStopped> for StopReason {
    fn from(reason: WorkStopped) -> Self {
        match reason {
            WorkStopped::Cancelled => Self::Cancelled,
            WorkStopped::Deadline => Self::Deadline,
            WorkStopped::Allowance => Self::Allowance,
        }
    }
}

impl From<StopReason> for WorkStopped {
    fn from(reason: StopReason) -> Self {
        match reason {
            StopReason::Cancelled => Self::Cancelled,
            StopReason::Deadline => Self::Deadline,
            StopReason::Allowance => Self::Allowance,
        }
    }
}

#[derive(Debug)]
pub(crate) enum AttemptError {
    UncontrolledWork,
    IdentityMismatch,
    InvalidGrant,
    PayloadUnavailable,
    RequestUnavailable,
    ProcessUnavailable,
    Stopped(WorkStopped),
    FrozenInput,
    Revalidation(CaptureError),
}

impl From<WorkStopped> for AttemptError {
    fn from(reason: WorkStopped) -> Self {
        Self::Stopped(reason)
    }
}

impl From<FrozenBundleError> for AttemptError {
    fn from(error: FrozenBundleError) -> Self {
        match error {
            FrozenBundleError::Stopped(reason) => reason.into(),
            _ => Self::FrozenInput,
        }
    }
}

impl From<CaptureError> for AttemptError {
    fn from(error: CaptureError) -> Self {
        match error {
            CaptureError::Stopped(reason) => reason.into(),
            error => Self::Revalidation(error),
        }
    }
}

// The same capped JSON payload is used by the in-memory seam and framed I/O.
struct Payload<T> {
    bytes: Vec<u8>,
    kind: PhantomData<T>,
}

struct CappedBytes {
    bytes: Vec<u8>,
    limit: usize,
}

impl Write for CappedBytes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit - self.bytes.len() {
            return Err(io::Error::other("worker payload allowance"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<T: Serialize + DeserializeOwned> Payload<T> {
    fn encode(value: &T, limit: usize) -> Result<Self, AttemptError> {
        let mut out = CappedBytes {
            bytes: Vec::new(),
            limit: limit.min(MAX_GRANT),
        };
        serde_json::to_writer(&mut out, value).map_err(|_| AttemptError::PayloadUnavailable)?;
        Ok(Self {
            bytes: out.bytes,
            kind: PhantomData,
        })
    }

    fn decode(&self) -> Result<T, AttemptError> {
        serde_json::from_slice(&self.bytes).map_err(|_| AttemptError::PayloadUnavailable)
    }

    fn len(&self) -> usize {
        self.bytes.len()
    }
}

// Source IDs have the bundle owner's canonical order. Logical aliases are
// separate lookups; a readable source must match exact captured bytes too.
struct SourceTable {
    canonical: Vec<SourceFile>,
    aliases: BTreeMap<PathBuf, SourceId>,
}

impl SourceTable {
    fn new(bundle: &FrozenBundle, work: &WorkControl<'_>) -> Result<Self, WorkStopped> {
        let mut canonical = Vec::new();
        for source in bundle.sources() {
            work.charge(
                1usize
                    .saturating_add(source.canonical_path.as_os_str().len())
                    .saturating_add(source.text.len()),
            )?;
            canonical.push(SourceFile::new(
                source.canonical_path.clone(),
                source.text.as_str(),
            ));
        }
        let mut aliases = BTreeMap::new();
        for (path, id) in bundle.membership() {
            work.charge(1usize.saturating_add(path.as_os_str().len()))?;
            aliases.insert(path.clone(), SourceId(id.0));
        }
        work.checkpoint()?;
        Ok(Self { canonical, aliases })
    }

    fn source(&self, id: SourceId) -> Option<&SourceFile> {
        self.canonical.get(id.0 as usize)
    }

    fn id(&self, file: &SourceFile, work: &WorkControl<'_>) -> Option<SourceId> {
        let text = file.text()?;
        let canonical = self
            .canonical
            .binary_search_by(|source| source.path().cmp(file.path()))
            .ok()
            .and_then(|index| u32::try_from(index).ok())
            .map(SourceId);
        let alias = self.aliases.get(file.path()).copied();
        let mut found = None;
        for id in [canonical, alias].into_iter().flatten() {
            work.charge(text.len().saturating_add(1)).ok()?;
            if self.source(id).and_then(SourceFile::text) == Some(text) {
                if found.is_some_and(|previous| previous != id) {
                    return None;
                }
                found = Some(id);
            }
        }
        found
    }
}

// An observation is not a DeepPhase result and has no publication eligibility.
#[derive(Debug, PartialEq)]
pub(crate) enum WorkerObservation {
    Registered,
    RegistrationBlocked(Diagnostic),
    FrontendFinished(Vec<Diagnostic>),
    FrontendBlocked(Vec<Diagnostic>),
    OriginalPreparation {
        frontend: Vec<Diagnostic>,
        preparation: PreparationOutcome<Diagnostic>,
    },
    Deferred(DeferredReason),
}

#[derive(Debug, PartialEq)]
pub(crate) struct WorkerResult {
    pub(crate) original: WorkerObservation,
    pub(crate) selected: Option<SelectedTestOutcome<Diagnostic>>,
    pub(crate) native_laws: Option<NativeLawOutcome<Diagnostic>>,
}

// Revalidation reserves the original measured capture cost for unchanged
// inputs plus bounded membership comparison/projection. Changed membership
// can cost more; the parent ledger then stops rather than accepting a result.
// Reply mapping gets a second reply-sized reservation for diagnostic/source visits.
struct ParentReserve {
    request_bytes: NonZeroU32,
    reply_bytes: NonZeroU32,
    revalidation_units: NonZeroUsize,
}

impl ParentReserve {
    fn derive(
        remaining: usize,
        capture_units: usize,
        membership: usize,
    ) -> Result<Self, AttemptError> {
        let revalidation = capture_units
            .saturating_add(membership.saturating_mul(3))
            .saturating_add(1);
        let available = remaining
            .checked_sub(revalidation)
            .ok_or(WorkStopped::Allowance)?;
        let request = available / 3;
        let reply = (available / 8).min(16 * 1024);
        Ok(Self {
            request_bytes: NonZeroU32::new(request as u32).ok_or(WorkStopped::Allowance)?,
            reply_bytes: NonZeroU32::new(reply as u32).ok_or(WorkStopped::Allowance)?,
            revalidation_units: NonZeroUsize::new(revalidation.saturating_add(reply))
                .ok_or(WorkStopped::Allowance)?,
        })
    }

    fn total(&self) -> usize {
        (self.request_bytes.get() as usize)
            .saturating_add(self.reply_bytes.get() as usize)
            .saturating_add(self.revalidation_units.get())
    }
}

// Retain the original capture and the *same* parent ledger through acceptance.
// Consuming this attempt prevents accepting the reply twice.
struct WorkerAttempt<'p, 'w, 'c> {
    frozen: &'p FrozenProject,
    work: &'w WorkControl<'c>,
    identity: Identity,
    grant: NonZeroU32,
    reply_limit: NonZeroU32,
    embedded_config: EmbeddedBuildConfig,
    sources: SourceTable,
}

impl<'p, 'w, 'c> WorkerAttempt<'p, 'w, 'c> {
    fn prepare(
        frozen: &'p FrozenProject,
        work: &'w WorkControl<'c>,
        build: BuildIdentity,
        job: JobId,
        stage: Stage,
        capture_units: usize,
    ) -> Result<(Self, Payload<WorkerRequest>), AttemptError> {
        work.checkpoint()?;
        if work.remaining_allowance().is_none() {
            return Err(AttemptError::UncontrolledWork);
        }
        if (stage == Stage::CheckOriginalAndSelectedOrdinary) != frozen.test().is_some() {
            return Err(AttemptError::FrozenInput);
        }
        let bundle = frozen.to_bundle(work)?;
        let sources = SourceTable::new(&bundle, work)?;
        // Charge the bounded hello/ack and frame headers up front, including
        // attempts that stop before a reply arrives.
        work.charge(process::CONTROL_ALLOWANCE)?;
        let remaining = work
            .remaining_allowance()
            .ok_or(AttemptError::UncontrolledWork)?
            .min(MAX_GRANT);
        let parent_reserve =
            ParentReserve::derive(remaining, capture_units, bundle.membership().len())?;
        let grant = remaining
            .checked_sub(parent_reserve.total())
            .and_then(|units| NonZeroU32::new(units as u32))
            .ok_or(WorkStopped::Allowance)?;
        let identity = Identity {
            protocol: PROTOCOL,
            build,
            job,
            stage,
        };
        let embedded_config = if stage == Stage::CheckOriginalAndPrepareOrdinary {
            EmbeddedBuildConfig::from_parent()
        } else {
            EmbeddedBuildConfig::Deferred
        };
        let request = Payload::encode(
            &WorkerRequest {
                identity,
                grant,
                reply_limit: parent_reserve.reply_bytes,
                embedded_config,
                bundle,
            },
            parent_reserve.request_bytes.get() as usize,
        );
        // An unsuccessful bounded serialization also consumed parent work.
        let request = match request {
            Ok(request) => request,
            Err(_) => {
                work.charge(parent_reserve.request_bytes.get() as usize)?;
                return Err(AttemptError::RequestUnavailable);
            }
        };
        work.charge(request.len())?;
        Ok((
            Self {
                frozen,
                work,
                identity,
                grant,
                reply_limit: parent_reserve.reply_bytes,
                embedded_config,
                sources,
            },
            request,
        ))
    }

    fn accept(
        self,
        reply: Payload<WorkerReply>,
        overlays: &BTreeMap<PathBuf, Arc<str>>,
    ) -> Result<WorkerResult, AttemptError> {
        self.work.checkpoint()?;
        if reply.len() > self.reply_limit.get() as usize {
            self.work
                .charge(self.grant.get() as usize + self.reply_limit.get() as usize)?;
            return Err(AttemptError::PayloadUnavailable);
        }
        self.work.charge(reply.len())?;
        let decoded = reply.decode().and_then(|reply| {
            if self.identity != reply.identity || !reply.status.matches_stage(self.identity.stage) {
                return Err(AttemptError::IdentityMismatch);
            }
            let expects_selected = self.identity.stage == Stage::CheckOriginalAndSelectedOrdinary;
            if reply.selected.is_some() && !expects_selected
                || expects_selected
                    && reply.selected.is_none()
                    && !matches!(
                        &reply.status,
                        WorkerStatus::Deferred(DeferredReason::FrozenInput)
                            | WorkerStatus::Stopped(_)
                    )
            {
                return Err(AttemptError::IdentityMismatch);
            }
            if let WorkerStatus::OriginalPreparation { preparation, .. } = &reply.status {
                if preparation.is_embedded()
                    && (self.identity.stage != Stage::CheckOriginalAndPrepareOrdinary
                        || !matches!(self.embedded_config, EmbeddedBuildConfig::Native { .. }))
                {
                    return Err(AttemptError::IdentityMismatch);
                }
            }
            if matches!(&reply.selected, Some(SelectedTestOutcome::Preparation { preparation, .. }) if preparation.is_embedded()) {
                return Err(AttemptError::IdentityMismatch);
            }
            if reply.native_laws.is_some()
                && (!self.identity.stage.admits_native_laws(self.frozen)
                    || !reply.status.permits_native_laws())
            {
                return Err(AttemptError::IdentityMismatch);
            }
            if reply.charged > self.grant.get() {
                return Err(AttemptError::InvalidGrant);
            }
            Ok(reply)
        });
        let reply = match decoded {
            Ok(reply) => reply,
            Err(error) => {
                self.work.charge(self.grant.get() as usize)?;
                return Err(error);
            }
        };
        self.work.charge(reply.charged as usize)?;
        if let WorkerStatus::Stopped(reason) = &reply.status {
            return Err(AttemptError::Stopped((*reason).into()));
        }
        self.frozen.revalidate(overlays, self.work)?;
        let expects_native = self.identity.stage.admits_native_laws(self.frozen)
            && reply.status.permits_native_laws();
        let observation = match reply.status {
            WorkerStatus::Registered => WorkerObservation::Registered,
            WorkerStatus::RegistrationBlocked(diagnostic) => {
                match diagnostic.restore(|id| {
                    self.work.charge(1).ok()?;
                    self.sources.source(id)
                }) {
                    Ok(diagnostic) => WorkerObservation::RegistrationBlocked(diagnostic),
                    Err(_) => WorkerObservation::Deferred(DeferredReason::DiagnosticUnavailable),
                }
            }
            WorkerStatus::FrontendFinished(values) => self.restore_frontend(values, false)?,
            WorkerStatus::FrontendBlocked(values) => self.restore_frontend(values, true)?,
            WorkerStatus::OriginalPreparation {
                frontend,
                preparation,
            } => match self.restore_diagnostics(frontend, false)? {
                Some(frontend) => WorkerObservation::OriginalPreparation {
                    frontend,
                    preparation: self.restore_preparation(preparation)?,
                },
                None => WorkerObservation::Deferred(DeferredReason::DiagnosticUnavailable),
            },
            WorkerStatus::Deferred(reason) => WorkerObservation::Deferred(reason),
            WorkerStatus::Stopped(reason) => return Err(AttemptError::Stopped(reason.into())),
        };
        let selected = reply
            .selected
            .map(|outcome| self.restore_selected(outcome))
            .transpose()?;
        let native_laws = reply
            .native_laws
            .map(|outcome| self.restore_native_laws(outcome))
            .transpose()?
            .or_else(|| {
                expects_native.then_some(NativeLawOutcome::Deferred(
                    DeferredReason::DiagnosticUnavailable,
                ))
            });
        self.work.checkpoint()?;
        Ok(WorkerResult {
            original: observation,
            selected,
            native_laws,
        })
    }

    fn restore_native_laws(
        &self,
        outcome: NativeLawOutcome<WireDiagnostic>,
    ) -> Result<NativeLawOutcome<Diagnostic>, AttemptError> {
        use NativeLawOutcome::*;
        Ok(match outcome {
            Finished(values) => match self.restore_diagnostics(values, false)? {
                Some(diagnostics) => Finished(diagnostics),
                None => Deferred(DeferredReason::DiagnosticUnavailable),
            },
            Reported(values) => match self.restore_diagnostics(values, true)? {
                Some(diagnostics) => Reported(diagnostics),
                None => Deferred(DeferredReason::DiagnosticUnavailable),
            },
            Deferred(reason) => Deferred(reason),
        })
    }

    fn restore_selected(
        &self,
        outcome: SelectedTestOutcome<WireDiagnostic>,
    ) -> Result<SelectedTestOutcome<Diagnostic>, AttemptError> {
        use SelectedTestOutcome::*;
        Ok(match outcome {
            Blocked(values) => match self.restore_diagnostics(values, true)? {
                Some(diagnostics) => Blocked(diagnostics),
                None => Deferred(DeferredReason::DiagnosticUnavailable),
            },
            Preparation {
                frontend,
                preparation,
            } => match self.restore_diagnostics(frontend, false)? {
                Some(frontend) => Preparation {
                    frontend,
                    preparation: self.restore_preparation(preparation)?,
                },
                None => Deferred(DeferredReason::DiagnosticUnavailable),
            },
            Deferred(reason) => Deferred(reason),
        })
    }

    fn restore_frontend(
        &self,
        values: Vec<WireDiagnostic>,
        blocked: bool,
    ) -> Result<WorkerObservation, AttemptError> {
        Ok(match self.restore_diagnostics(values, blocked)? {
            Some(diagnostics) if blocked => WorkerObservation::FrontendBlocked(diagnostics),
            Some(diagnostics) => WorkerObservation::FrontendFinished(diagnostics),
            None => WorkerObservation::Deferred(DeferredReason::DiagnosticUnavailable),
        })
    }

    fn restore_preparation(
        &self,
        outcome: PreparationOutcome<WireDiagnostic>,
    ) -> Result<PreparationOutcome<Diagnostic>, AttemptError> {
        Ok(match outcome {
            PreparationOutcome::Prepared(values) => {
                match self.restore_diagnostics(values, false)? {
                    Some(diagnostics) => PreparationOutcome::Prepared(diagnostics),
                    None => PreparationOutcome::DiagnosticUnavailable,
                }
            }
            PreparationOutcome::Blocked(values) => match self.restore_diagnostics(values, true)? {
                Some(diagnostics) => PreparationOutcome::Blocked(diagnostics),
                None => PreparationOutcome::DiagnosticUnavailable,
            },
            PreparationOutcome::EmbeddedNativeChecked(values) => {
                match self.restore_diagnostics(values, false)? {
                    Some(diagnostics) => PreparationOutcome::EmbeddedNativeChecked(diagnostics),
                    None => PreparationOutcome::DiagnosticUnavailable,
                }
            }
            PreparationOutcome::EmbeddedNativeBlocked(values) => {
                match self.restore_diagnostics(values, true)? {
                    Some(diagnostics) => PreparationOutcome::EmbeddedNativeBlocked(diagnostics),
                    None => PreparationOutcome::DiagnosticUnavailable,
                }
            }
            PreparationOutcome::Deferred(reason) => PreparationOutcome::Deferred(reason),
            PreparationOutcome::DiagnosticUnavailable => PreparationOutcome::DiagnosticUnavailable,
        })
    }

    fn restore_diagnostics(
        &self,
        values: Vec<WireDiagnostic>,
        blocked: bool,
    ) -> Result<Option<Vec<Diagnostic>>, AttemptError> {
        let mut diagnostics = Vec::new();
        for value in values {
            self.work.charge(1)?;
            match value.restore(|id| {
                self.work.charge(1).ok()?;
                self.sources.source(id)
            }) {
                Ok(diagnostic) => diagnostics.push(diagnostic),
                Err(_) => {
                    self.work.checkpoint()?;
                    return Ok(None);
                }
            }
        }
        if blocked != diagnostics.iter().any(|d| d.severity() == Severity::Error) {
            return Ok(None);
        }
        Ok(Some(diagnostics))
    }
}

// Charge visits and variable-sized fields before projecting the collection;
// explicit source comparisons also charge exact bytes in SourceTable::id.
// The serialized reply remains subject to the separate parent-owned frame cap.
fn project_diagnostics(
    diagnostics: Vec<Diagnostic>,
    sources: &SourceTable,
    work: &WorkControl<'_>,
) -> Result<Option<Vec<WireDiagnostic>>, WorkStopped> {
    let mut values = Vec::new();
    for diagnostic in diagnostics {
        for text in [
            diagnostic.code().id(),
            diagnostic.message(),
            diagnostic.repair(),
        ] {
            work.charge(1usize.saturating_add(text.len()))?;
        }
        if let Some(label) = diagnostic.primary_label() {
            work.charge(1usize.saturating_add(label.len()))?;
        }
        for label in diagnostic.labels() {
            work.charge(1usize.saturating_add(label.message().len()))?;
        }
        for note in diagnostic.notes() {
            work.charge(1usize.saturating_add(note.len()))?;
        }
        for edit in diagnostic.edits() {
            work.charge(1usize.saturating_add(edit.replacement().len()))?;
        }
        match WireDiagnostic::project(&diagnostic, |file| sources.id(file, work)) {
            Ok(value) => values.push(value),
            Err(_) => {
                work.checkpoint()?;
                return Ok(None);
            }
        }
    }
    work.checkpoint()?;
    Ok(Some(values))
}

fn project_frontend(
    diagnostics: Vec<Diagnostic>,
    blocked: bool,
    sources: &SourceTable,
    work: &WorkControl<'_>,
) -> Result<WorkerStatus, WorkStopped> {
    Ok(match project_diagnostics(diagnostics, sources, work)? {
        Some(values) if blocked => WorkerStatus::FrontendBlocked(values),
        Some(values) => WorkerStatus::FrontendFinished(values),
        None => WorkerStatus::Deferred(DeferredReason::DiagnosticUnavailable),
    })
}

fn project_original(
    observation: OriginalObservation,
    sources: &SourceTable,
    work: &WorkControl<'_>,
) -> Result<WorkerStatus, WorkStopped> {
    Ok(match observation {
        OriginalObservation::FrontendUncontrolled => {
            WorkerStatus::Deferred(DeferredReason::UncontrolledWork)
        }
        OriginalObservation::FrontendBlocked(diagnostics) => {
            project_frontend(diagnostics, true, sources, work)?
        }
        OriginalObservation::FrontendFinished {
            diagnostics,
            preparation,
        } => {
            let Some(frontend) = project_diagnostics(diagnostics, sources, work)? else {
                return Ok(WorkerStatus::Deferred(
                    DeferredReason::DiagnosticUnavailable,
                ));
            };
            let preparation = project_preparation(preparation, sources, work)?;
            WorkerStatus::OriginalPreparation {
                frontend,
                preparation,
            }
        }
    })
}

fn project_preparation(
    preparation: proof_free_preparation::Observation,
    sources: &SourceTable,
    work: &WorkControl<'_>,
) -> Result<PreparationOutcome<WireDiagnostic>, WorkStopped> {
    Ok(match preparation.status {
        Status::Deferred(reason) => PreparationOutcome::Deferred(reason),
        status => match project_diagnostics(preparation.diagnostics, sources, work)? {
            Some(values) => match status {
                Status::BlockedBySource => PreparationOutcome::Blocked(values),
                Status::ProofFreeSourcePrepared => PreparationOutcome::Prepared(values),
                Status::EmbeddedNativeChecked => PreparationOutcome::EmbeddedNativeChecked(values),
                Status::EmbeddedNativeBlocked => PreparationOutcome::EmbeddedNativeBlocked(values),
                Status::Deferred(reason) => PreparationOutcome::Deferred(reason),
            },
            None => PreparationOutcome::DiagnosticUnavailable,
        },
    })
}

fn project_selected(
    observation: SelectedObservation,
    sources: &SourceTable,
    work: &WorkControl<'_>,
) -> Result<SelectedTestOutcome<WireDiagnostic>, WorkStopped> {
    use SelectedTestOutcome::*;
    Ok(match observation {
        SelectedObservation::FrontendFinished {
            diagnostics,
            preparation,
        } => match project_diagnostics(diagnostics, sources, work)? {
            Some(frontend) => Preparation {
                frontend,
                preparation: project_preparation(preparation, sources, work)?,
            },
            None => Deferred(DeferredReason::DiagnosticUnavailable),
        },
        SelectedObservation::FrontendBlocked(diagnostics) => {
            match project_diagnostics(diagnostics, sources, work)? {
                Some(values) => Blocked(values),
                None => Deferred(DeferredReason::DiagnosticUnavailable),
            }
        }
        SelectedObservation::FrontendUncontrolled => Deferred(DeferredReason::UncontrolledWork),
        SelectedObservation::TestNotCaptured => Deferred(DeferredReason::FrozenInput),
    })
}

// The owner's early binding error precedes its native scope checks. Publish
// only ordinary written result-law binding/signature diagnostics here, not
// named logic or contextual/helper binding errors. Syntax stays with its
// existing foundation owner. This is syntax classification, not proof logic.
fn ordinary_binding_diagnostic(
    diagnostic: &Diagnostic,
    work: &WorkControl<'_>,
) -> Result<bool, WorkStopped> {
    if !matches!(
        diagnostic.code(),
        Code::LawBindingUnresolved | Code::LawSignatureMismatch
    ) {
        return Ok(false);
    }
    let Some(file) = diagnostic.file() else {
        return Ok(false);
    };
    let Some(text) = file.text() else {
        return Ok(false);
    };
    if file.path().extension().is_none_or(|ext| ext != "law") {
        return Ok(false);
    }
    work.charge(text.len())?;
    let ordinary = mesh_parser::law::parse(text).is_ok_and(|law| {
        law.context_imports.is_empty()
            && law.premises.is_empty()
            && law.imports.iter().all(|import| !import.private)
    });
    work.checkpoint()?;
    Ok(ordinary)
}

fn project_native_laws(
    frozen: &FrozenProject,
    sources: &SourceTable,
    work: &WorkControl<'_>,
) -> Result<NativeLawOutcome<WireDiagnostic>, WorkStopped> {
    use NativeLawOutcome::*;
    let diagnostics = match diagnose_frozen_worker_original_laws(frozen, work) {
        Ok(diagnostics) => diagnostics,
        Err(FrozenLawCollectError::Diagnostic(diagnostic)) => {
            if !ordinary_binding_diagnostic(&diagnostic, work)? {
                return Ok(Deferred(DeferredReason::NativeLawNotAdmitted));
            }
            vec![diagnostic]
        }
        Err(FrozenLawCollectError::Stopped(reason)) => return Err(reason),
        // Original frontend findings already have their own owner.
        Err(FrozenLawCollectError::FrontendBlocked(_)) => {
            return Ok(Deferred(DeferredReason::FrozenInput))
        }
        Err(FrozenLawCollectError::Deferred(stage)) => {
            return Ok(Deferred(match stage {
                FrozenLawStage::UncontrolledWork => DeferredReason::UncontrolledWork,
                _ => DeferredReason::NativeLawNotAdmitted,
            }))
        }
    };
    let reported = diagnostics.iter().any(|d| d.severity() == Severity::Error);
    Ok(match project_diagnostics(diagnostics, sources, work)? {
        Some(values) if reported => Reported(values),
        Some(values) => Finished(values),
        None => Deferred(DeferredReason::DiagnosticUnavailable),
    })
}

enum WorkerLocation {
    IsolatedChild,
    #[cfg(test)]
    InProcess,
}

// Consume exactly one typed request. The selected view and ordinary native
// law diagnostics remain independent, with no external commands or emission.
fn run_once(
    request: Payload<WorkerRequest>,
    expected: Identity,
    cancelled: &AtomicBool,
    deadline: Instant,
    location: WorkerLocation,
) -> Result<Payload<WorkerReply>, AttemptError> {
    let WorkerRequest {
        identity,
        grant,
        reply_limit,
        embedded_config,
        bundle,
    } = request.decode()?;
    if identity.protocol != PROTOCOL || identity != expected {
        return Err(AttemptError::IdentityMismatch);
    }
    if (grant.get() as usize)
        .saturating_add(reply_limit.get() as usize)
        .saturating_add(request.len())
        > MAX_GRANT
    {
        return Err(AttemptError::InvalidGrant);
    }
    let work = WorkControl::editor(cancelled, deadline, grant.get() as usize);
    let compute = || -> Result<_, WorkStopped> {
        let sources = SourceTable::new(&bundle, &work)?;
        let frozen = match FrozenProject::from_bundle(bundle, &work) {
            Ok(frozen) => frozen,
            Err(FrozenBundleError::Stopped(reason)) => return Err(reason),
            Err(_) => {
                return Ok((
                    WorkerStatus::Deferred(DeferredReason::FrozenInput),
                    None,
                    None,
                ))
            }
        };
        if (identity.stage == Stage::CheckOriginalAndSelectedOrdinary) != frozen.test().is_some() {
            return Ok((
                WorkerStatus::Deferred(DeferredReason::FrozenInput),
                None,
                None,
            ));
        }
        let status = match identity.stage {
            Stage::RegisterOriginal => match register_frozen_worker_original(&frozen, &work) {
                WorkerOriginalRegistration::Registered => WorkerStatus::Registered,
                WorkerOriginalRegistration::BlockedBySource(diagnostic) => {
                    match WireDiagnostic::project(&diagnostic, |file| sources.id(file, &work)) {
                        Ok(value) => WorkerStatus::RegistrationBlocked(value),
                        Err(_) => WorkerStatus::Deferred(DeferredReason::DiagnosticUnavailable),
                    }
                }
                WorkerOriginalRegistration::DeferredUncontrolledWork => {
                    WorkerStatus::Deferred(DeferredReason::UncontrolledWork)
                }
                WorkerOriginalRegistration::Stopped(reason) => return Err(reason),
            },
            Stage::CheckOriginalFrontend => match check_frozen_worker_original(&frozen, &work) {
                WorkerOriginalFrontend::Finished(diagnostics) => {
                    project_frontend(diagnostics, false, &sources, &work)?
                }
                WorkerOriginalFrontend::BlockedBySource(diagnostics) => {
                    project_frontend(diagnostics, true, &sources, &work)?
                }
                WorkerOriginalFrontend::DeferredUncontrolledWork => {
                    WorkerStatus::Deferred(DeferredReason::UncontrolledWork)
                }
                WorkerOriginalFrontend::Stopped(reason) => return Err(reason),
            },
            Stage::CheckOriginalAndPrepareOrdinary | Stage::CheckOriginalAndSelectedOrdinary => {
                project_original(
                    proof_free_preparation::prepare_original(
                        &frozen,
                        &work,
                        (matches!(location, WorkerLocation::IsolatedChild)
                            && identity.stage == Stage::CheckOriginalAndPrepareOrdinary)
                            .then_some(embedded_config),
                    )?,
                    &sources,
                    &work,
                )?
            }
        };
        let selected = if identity.stage == Stage::CheckOriginalAndSelectedOrdinary {
            Some(project_selected(
                proof_free_preparation::prepare_selected(&frozen, &work)?,
                &sources,
                &work,
            )?)
        } else {
            None
        };
        let native_laws = if matches!(location, WorkerLocation::IsolatedChild)
            && identity.stage.admits_native_laws(&frozen)
            && status.permits_native_laws()
        {
            Some(project_native_laws(&frozen, &sources, &work)?)
        } else {
            None
        };
        work.checkpoint()?;
        Ok((status, selected, native_laws))
    };
    let (status, selected, native_laws) = compute()
        .and_then(|status| {
            work.checkpoint()?;
            Ok(status)
        })
        .unwrap_or_else(|reason| (WorkerStatus::Stopped(reason.into()), None, None));
    let mut reply = WorkerReply {
        identity,
        charged: grant.get() - work.remaining_allowance().unwrap() as u32,
        selected,
        native_laws,
        status,
    };
    let limit = reply_limit.get() as usize;
    match Payload::encode(&reply, limit) {
        Ok(payload) => Ok(payload),
        Err(error) => {
            if reply.native_laws.is_some() {
                // The optional law findings cannot crowd out either frontend.
                match work.charge(limit) {
                    // The parent recognizes the omitted optional observation
                    // on an applicable stage as diagnostic unavailability.
                    Ok(()) => reply.native_laws = None,
                    Err(reason) => {
                        reply.status = WorkerStatus::Stopped(reason.into());
                        reply.selected = None;
                        reply.native_laws = None;
                    }
                }
                reply.charged = grant.get() - work.remaining_allowance().unwrap() as u32;
                if let Ok(payload) = Payload::encode(&reply, limit) {
                    return Ok(payload);
                }
            }
            if let Some(SelectedTestOutcome::Preparation { preparation, .. }) = &mut reply.selected
            {
                if matches!(
                    preparation,
                    PreparationOutcome::Prepared(_) | PreparationOutcome::Blocked(_)
                ) {
                    // If only the extra preparation findings do not fit, keep
                    // both frontend groups under the same charged reply limit.
                    match work.charge(limit) {
                        Ok(()) => *preparation = PreparationOutcome::DiagnosticUnavailable,
                        Err(reason) => {
                            reply.status = WorkerStatus::Stopped(reason.into());
                            reply.selected = None;
                            reply.native_laws = None;
                        }
                    }
                    reply.charged = grant.get() - work.remaining_allowance().unwrap() as u32;
                    if let Ok(payload) = Payload::encode(&reply, limit) {
                        return Ok(payload);
                    }
                }
            }
            if matches!(
                reply.selected,
                Some(SelectedTestOutcome::Blocked(_) | SelectedTestOutcome::Preparation { .. })
            ) {
                // Selected projection must not crowd out the original result.
                // A stopped job still has no publication eligibility.
                match work.charge(limit) {
                    Ok(()) => {
                        reply.selected = Some(SelectedTestOutcome::Deferred(
                            DeferredReason::DiagnosticUnavailable,
                        ))
                    }
                    Err(reason) => {
                        reply.status = WorkerStatus::Stopped(reason.into());
                        reply.selected = None;
                        reply.native_laws = None;
                    }
                }
                reply.charged = grant.get() - work.remaining_allowance().unwrap() as u32;
                if let Ok(payload) = Payload::encode(&reply, limit) {
                    return Ok(payload);
                }
            }
            let WorkerStatus::OriginalPreparation { preparation, .. } = &mut reply.status else {
                return Err(error);
            };
            if !matches!(
                preparation,
                PreparationOutcome::Prepared(_)
                    | PreparationOutcome::Blocked(_)
                    | PreparationOutcome::EmbeddedNativeChecked(_)
                    | PreparationOutcome::EmbeddedNativeBlocked(_)
            ) {
                return Err(error);
            }
            // The bounded failed attempt also consumed child work. If the
            // frontend alone fits, retain it instead of losing it to the
            // additional diagnostics. A stop still wins for the whole job.
            match work.charge(limit) {
                Ok(()) => *preparation = PreparationOutcome::DiagnosticUnavailable,
                Err(reason) => {
                    reply.status = WorkerStatus::Stopped(reason.into());
                    reply.selected = None;
                    reply.native_laws = None;
                }
            }
            reply.charged = grant.get() - work.remaining_allowance().unwrap() as u32;
            Payload::encode(&reply, limit)
        }
    }
}

// The production constructor never substitutes in-process computation for
// an unavailable child. Unit tests of capture/projection explicitly select
// the existing typed seam; actual process admission is tested over stdio.
pub(crate) struct WorkerClient {
    backend: WorkerBackend,
}

enum WorkerBackend {
    Process(Executable),
    Unavailable,
    #[cfg(test)]
    InProcess,
}

impl WorkerClient {
    pub(crate) fn new() -> Self {
        Self {
            backend: match Executable::current() {
                Ok(executable) => WorkerBackend::Process(executable),
                Err(_) => WorkerBackend::Unavailable,
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn in_process() -> Self {
        Self {
            backend: WorkerBackend::InProcess,
        }
    }

    pub(crate) fn run(
        &self,
        frozen: &FrozenProject,
        overlays: &BTreeMap<PathBuf, Arc<str>>,
        work: &WorkControl<'_>,
        generation: u64,
        stage: Stage,
        capture_units: usize,
    ) -> Result<WorkerResult, AttemptError> {
        let build = match &self.backend {
            WorkerBackend::Process(executable) => executable.identity(),
            #[cfg(test)]
            WorkerBackend::InProcess => BuildIdentity([7; 32]),
            WorkerBackend::Unavailable => return Err(AttemptError::ProcessUnavailable),
        };
        let (attempt, request) =
            WorkerAttempt::prepare(frozen, work, build, JobId(generation), stage, capture_units)?;
        let remaining = work
            .remaining_time()
            .ok_or(AttemptError::UncontrolledWork)?;
        let reply = match &self.backend {
            WorkerBackend::Process(executable) => executable.exchange(
                attempt.identity,
                remaining,
                request,
                attempt.reply_limit.get() as usize,
                work,
            ),
            #[cfg(test)]
            WorkerBackend::InProcess => run_once(
                request,
                attempt.identity,
                &AtomicBool::new(false),
                Instant::now() + remaining,
                WorkerLocation::InProcess,
            ),
            WorkerBackend::Unavailable => Err(AttemptError::ProcessUnavailable),
        };
        let reply = match reply {
            Ok(reply) => reply,
            Err(error) => {
                // With no terminal observation, conservatively consume the
                // outstanding child/reply reservation. A sticky cancellation
                // or deadline remains the disposition, never a source error.
                work.charge(attempt.grant.get() as usize + attempt.reply_limit.get() as usize)?;
                return Err(error);
            }
        };
        attempt.accept(reply, overlays)
    }
}

#[cfg(test)]
mod tests;
