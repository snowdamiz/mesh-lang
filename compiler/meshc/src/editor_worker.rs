//! Registration-only owner seam. Compiled only in tests until executable
//! identity, framed process supervision and the parent reservation are qualified.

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

// Opaque here: obtaining the identity of a running executable is a separate
// transport prerequisite. Test tokens do not establish build equivalence.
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
enum DeferredReason {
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
enum AttemptError {
    UncontrolledWork,
    IdentityMismatch,
    InvalidGrant,
    PayloadUnavailable,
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

// A bounded in-memory payload, not a pipe frame or a process lifetime.
// The owning parent charges actual payload bytes on send/receive; both
// decoded values use the existing same-version DTOs.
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
enum RegistrationObservation {
    Registered,
    BlockedBySource(Diagnostic),
    Deferred(DeferredReason),
}

// Explicit caller reservation for this test-only seam. Production must derive
// conservative sizes from the admitted job before allowing a process launch.
struct ParentReserve {
    request_bytes: NonZeroU32,
    reply_bytes: NonZeroU32,
    revalidation_units: NonZeroUsize,
}

impl ParentReserve {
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
        parent_reserve: ParentReserve,
    ) -> Result<(Self, Payload<RegistrationRequest>), AttemptError> {
        work.checkpoint()?;
        if work.remaining_allowance().is_none() {
            return Err(AttemptError::UncontrolledWork);
        }
        if parent_reserve.request_bytes.get() as usize > MAX_GRANT
            || parent_reserve.reply_bytes.get() as usize > MAX_GRANT
        {
            return Err(AttemptError::InvalidGrant);
        }
        let bundle = frozen.to_bundle(work)?;
        let sources = SourceTable::new(&bundle, work)?;
        let grant = work
            .remaining_allowance()
            .unwrap()
            .min(MAX_GRANT)
            .checked_sub(parent_reserve.total())
            .and_then(|units| NonZeroU32::new(units as u32))
            .ok_or(AttemptError::Stopped(WorkStopped::Allowance))?;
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
        )?;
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
            return Err(AttemptError::PayloadUnavailable);
        }
        self.work.charge(reply.len())?;
        let reply = reply.decode()?;
        if self.identity != reply.identity {
            return Err(AttemptError::IdentityMismatch);
        }
        if reply.charged > self.grant.get() {
            return Err(AttemptError::InvalidGrant);
        }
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
    worker_build: BuildIdentity,
    cancelled: &AtomicBool,
    deadline: Instant,
) -> Result<Payload<RegistrationReply>, AttemptError> {
    let RegistrationRequest {
        identity,
        grant,
        reply_limit,
        bundle,
    } = request.decode()?;
    if identity.protocol != PROTOCOL || identity.build != worker_build {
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

#[cfg(test)]
mod tests;
