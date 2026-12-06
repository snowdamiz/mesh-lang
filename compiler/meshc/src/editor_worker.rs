//! Private one-shot frozen original registration. Nothing here admits a
//! checked frontend, build/test preparation, or a publishable deep finding.

mod process;
use process::Executable;
pub(crate) use process::{entry, is_worker_invocation};

use mesh_common::work_control::{WorkControl, WorkStopped};
use mesh_diagnostics::{
    wire::{SourceId, WireDiagnostic},
    Diagnostic, SourceFile,
};
use mesh_pkg::frontend::{register_frozen_worker_original, WorkerOriginalRegistration};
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

const PROTOCOL: u32 = 1;
// The existing scheduler's whole-job allowance, not a new admission budget.
const MAX_GRANT: usize = 512 * 1024;

// The process client derives this from the embedded build stamp, compiled
// version, and pinned executable file identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct BuildIdentity([u8; 32]);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct JobId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Identity {
    protocol: u32,
    build: BuildIdentity,
    job: JobId,
}

#[derive(Debug, Serialize, Deserialize)]
struct RegistrationRequest {
    identity: Identity,
    grant: NonZeroU32,
    reply_limit: NonZeroU32,
    bundle: FrozenBundle,
}

#[derive(Debug, Serialize, Deserialize)]
struct RegistrationReply {
    identity: Identity,
    charged: u32,
    status: RegistrationStatus,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RegistrationStatus {
    Registered,
    BlockedBySource(WireDiagnostic),
    Deferred(DeferredReason),
    Stopped(StopReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DeferredReason {
    FrozenInput,
    UncontrolledRegistration,
    DiagnosticUnavailable,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StopReason {
    Cancelled,
    Deadline,
    Allowance,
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
            return Err(io::Error::other("registration payload allowance"));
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
pub(crate) enum RegistrationObservation {
    Registered,
    BlockedBySource(Diagnostic),
    Deferred(DeferredReason),
}

// Revalidation reserves the original measured capture cost for unchanged
// inputs plus bounded membership comparison/projection. Changed membership
// can cost more; the parent ledger then stops rather than accepting a result.
// Reply mapping gets a second reply-sized reservation for source visits.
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
struct RegistrationAttempt<'p, 'w, 'c> {
    frozen: &'p FrozenProject,
    work: &'w WorkControl<'c>,
    identity: Identity,
    grant: NonZeroU32,
    reply_limit: NonZeroU32,
    sources: SourceTable,
}

impl<'p, 'w, 'c> RegistrationAttempt<'p, 'w, 'c> {
    fn prepare(
        frozen: &'p FrozenProject,
        work: &'w WorkControl<'c>,
        build: BuildIdentity,
        job: JobId,
        capture_units: usize,
    ) -> Result<(Self, Payload<RegistrationRequest>), AttemptError> {
        work.checkpoint()?;
        if work.remaining_allowance().is_none() {
            return Err(AttemptError::UncontrolledWork);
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
        };
        let request = Payload::encode(
            &RegistrationRequest {
                identity,
                grant,
                reply_limit: parent_reserve.reply_bytes,
                bundle,
            },
            parent_reserve.request_bytes.get() as usize,
        );
        // An unsuccessful bounded serialization also consumed parent work.
        let request = match request {
            Ok(request) => request,
            Err(error) => {
                work.charge(parent_reserve.request_bytes.get() as usize)?;
                return Err(error);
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
                sources,
            },
            request,
        ))
    }

    fn accept(
        self,
        reply: Payload<RegistrationReply>,
        overlays: &BTreeMap<PathBuf, Arc<str>>,
    ) -> Result<RegistrationObservation, AttemptError> {
        self.work.checkpoint()?;
        if reply.len() > self.reply_limit.get() as usize {
            self.work
                .charge(self.grant.get() as usize + self.reply_limit.get() as usize)?;
            return Err(AttemptError::PayloadUnavailable);
        }
        self.work.charge(reply.len())?;
        let decoded = reply.decode().and_then(|reply| {
            if self.identity != reply.identity {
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
        if let RegistrationStatus::Stopped(reason) = &reply.status {
            return Err(AttemptError::Stopped((*reason).into()));
        }
        self.frozen.revalidate(overlays, self.work)?;
        let observation = match reply.status {
            RegistrationStatus::Registered => RegistrationObservation::Registered,
            RegistrationStatus::BlockedBySource(diagnostic) => {
                match diagnostic.restore(|id| {
                    self.work.charge(1).ok()?;
                    self.sources.source(id)
                }) {
                    Ok(diagnostic) => RegistrationObservation::BlockedBySource(diagnostic),
                    Err(_) => {
                        RegistrationObservation::Deferred(DeferredReason::DiagnosticUnavailable)
                    }
                }
            }
            RegistrationStatus::Deferred(reason) => RegistrationObservation::Deferred(reason),
            RegistrationStatus::Stopped(reason) => {
                return Err(AttemptError::Stopped(reason.into()))
            }
        };
        self.work.checkpoint()?;
        Ok(observation)
    }
}

// Consume exactly one typed request. No disk/project discovery, external
// commands, selected-test transformation, syntax or later compiler stages.
fn register_once(
    request: Payload<RegistrationRequest>,
    expected: Identity,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<Payload<RegistrationReply>, AttemptError> {
    let RegistrationRequest {
        identity,
        grant,
        reply_limit,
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
    let compute = || -> Result<RegistrationStatus, WorkStopped> {
        let sources = SourceTable::new(&bundle, &work)?;
        let frozen = match FrozenProject::from_bundle(bundle, &work) {
            Ok(frozen) => frozen,
            Err(FrozenBundleError::Stopped(reason)) => return Err(reason),
            Err(_) => return Ok(RegistrationStatus::Deferred(DeferredReason::FrozenInput)),
        };
        let status = match register_frozen_worker_original(&frozen, &work) {
            WorkerOriginalRegistration::Registered => RegistrationStatus::Registered,
            WorkerOriginalRegistration::BlockedBySource(diagnostic) => {
                match WireDiagnostic::project(&diagnostic, |file| sources.id(file, &work)) {
                    Ok(value) => RegistrationStatus::BlockedBySource(value),
                    Err(_) => RegistrationStatus::Deferred(DeferredReason::DiagnosticUnavailable),
                }
            }
            WorkerOriginalRegistration::DeferredUncontrolledWork => {
                RegistrationStatus::Deferred(DeferredReason::UncontrolledRegistration)
            }
            WorkerOriginalRegistration::Stopped(reason) => return Err(reason),
        };
        work.checkpoint()?;
        Ok(status)
    };
    let status = compute()
        .and_then(|status| {
            work.checkpoint()?;
            Ok(status)
        })
        .unwrap_or_else(|reason| RegistrationStatus::Stopped(reason.into()));
    let remaining = work.remaining_allowance().unwrap() as u32;
    Payload::encode(
        &RegistrationReply {
            identity,
            charged: grant.get() - remaining,
            status,
        },
        reply_limit.get() as usize,
    )
}

// The production constructor never substitutes in-process registration for
// an unavailable child. Unit tests of capture/projection explicitly select
// the existing typed seam; actual process admission is tested over stdio.
pub(crate) struct RegistrationClient {
    backend: RegistrationBackend,
}

enum RegistrationBackend {
    Process(Executable),
    Unavailable,
    #[cfg(test)]
    InProcess,
}

impl RegistrationClient {
    pub(crate) fn new() -> Self {
        Self {
            backend: match Executable::current() {
                Ok(executable) => RegistrationBackend::Process(executable),
                Err(_) => RegistrationBackend::Unavailable,
            },
        }
    }

    #[cfg(test)]
    pub(crate) fn in_process() -> Self {
        Self {
            backend: RegistrationBackend::InProcess,
        }
    }

    pub(crate) fn register(
        &self,
        frozen: &FrozenProject,
        overlays: &BTreeMap<PathBuf, Arc<str>>,
        work: &WorkControl<'_>,
        generation: u64,
        capture_units: usize,
    ) -> Result<RegistrationObservation, AttemptError> {
        let build = match &self.backend {
            RegistrationBackend::Process(executable) => executable.identity(),
            #[cfg(test)]
            RegistrationBackend::InProcess => BuildIdentity([7; 32]),
            RegistrationBackend::Unavailable => return Err(AttemptError::ProcessUnavailable),
        };
        let (attempt, request) =
            RegistrationAttempt::prepare(frozen, work, build, JobId(generation), capture_units)?;
        let remaining = work
            .remaining_time()
            .ok_or(AttemptError::UncontrolledWork)?;
        let reply = match &self.backend {
            RegistrationBackend::Process(executable) => executable.exchange(
                attempt.identity,
                remaining,
                request,
                attempt.reply_limit.get() as usize,
                work,
            ),
            #[cfg(test)]
            RegistrationBackend::InProcess => register_once(
                request,
                attempt.identity,
                &AtomicBool::new(false),
                Instant::now() + remaining,
            ),
            RegistrationBackend::Unavailable => Err(AttemptError::ProcessUnavailable),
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
