//! Owned private process and bounded ordinary stdin/stdout exchange.

use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Read,
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread::{self, JoinHandle},
    time::{Duration, SystemTime},
};

const WORKER_ARG: &str = "--mesh-editor-registration-worker";
const HELLO_LIMIT: usize = 512;
// Two bounded handshake payloads and four length prefixes.
pub(super) const CONTROL_ALLOWANCE: usize = HELLO_LIMIT * 2 + 4 * 4;
const POLL: Duration = Duration::from_millis(2);

#[derive(Debug, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: SystemTime,
    #[cfg(unix)]
    unix: (u64, u64, i64, i64),
    #[cfg(not(unix))]
    created: SystemTime,
}

impl FileStamp {
    fn read(path: &Path) -> io::Result<Self> {
        let meta = fs::metadata(path)?;
        if !meta.is_file() {
            return Err(io::Error::other("worker executable is not a file"));
        }
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Ok(Self {
            len: meta.len(),
            modified: meta.modified()?,
            #[cfg(unix)]
            unix: (meta.dev(), meta.ino(), meta.ctime(), meta.ctime_nsec()),
            #[cfg(not(unix))]
            created: meta.created()?,
        })
    }

    fn identity(&self) -> BuildIdentity {
        let mut digest = Sha256::new();
        digest.update(env!("MESHC_LONG_VERSION"));
        digest.update(env!("MESHC_EDITOR_BUILD"));
        digest.update(format!("{self:?}"));
        BuildIdentity(digest.finalize().into())
    }
}

// Resolve once at the start of LSP, never fall back to PATH or a subsequent
// installed version. This detects ordinary observed replacement/drift, not
// an OS sandbox or a guarantee against concurrent external mutation.
pub(super) struct Executable {
    path: PathBuf,
    stamp: FileStamp,
    identity: BuildIdentity,
}

impl Executable {
    pub(super) fn current() -> io::Result<Self> {
        let path = fs::canonicalize(std::env::current_exe()?)?;
        let stamp = FileStamp::read(&path)?;
        #[cfg(target_os = "linux")]
        if FileStamp::read(Path::new("/proc/self/exe"))? != stamp {
            return Err(io::Error::other("running executable was replaced"));
        }
        let identity = stamp.identity();
        Ok(Self {
            path,
            stamp,
            identity,
        })
    }

    fn verify(&self) -> Result<(), AttemptError> {
        if FileStamp::read(&self.path).ok().as_ref() != Some(&self.stamp) {
            return Err(AttemptError::IdentityMismatch);
        }
        Ok(())
    }

    pub(super) fn identity(&self) -> BuildIdentity {
        self.identity
    }

    pub(super) fn exchange(
        &self,
        identity: Identity,
        remaining: Duration,
        request: Payload<WorkerRequest>,
        reply_limit: usize,
        work: &WorkControl<'_>,
    ) -> Result<Payload<WorkerReply>, AttemptError> {
        self.verify()?;
        work.checkpoint()?;
        let hello = Payload::encode(
            &Hello {
                identity,
                remaining,
            },
            HELLO_LIMIT,
        )?;
        let child = Command::new(&self.path)
            .arg(WORKER_ARG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| AttemptError::ProcessUnavailable)?;
        let mut owned = OwnedExchange {
            child,
            exit: None,
            io: None,
        };
        let result = owned
            .start(hello, identity, request, reply_limit)
            .and_then(|()| owned.finish(work));
        // Kill/reap (unless already reaped) and join the pipe owner before the
        // scheduler gets its slot back, even on cancellation or failure.
        owned.close()?;
        work.checkpoint()?;
        self.verify()?;
        result
    }
}

#[derive(Serialize, Deserialize)]
struct Hello {
    identity: Identity,
    remaining: Duration,
}

// Only the private exact argv is intercepted; no normal CLI dispatch or
// reporter is reachable from the worker entry.
pub(crate) fn is_worker_invocation() -> bool {
    let mut args = std::env::args_os().skip(1);
    args.next().is_some_and(|arg| arg == WORKER_ARG) && args.next().is_none()
}

pub(crate) fn entry() -> Result<(), AttemptError> {
    let executable = Executable::current().map_err(|_| AttemptError::ProcessUnavailable)?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let hello: Hello = read_frame::<Hello>(&mut input, HELLO_LIMIT)?.decode()?;
    let identity = Identity {
        protocol: PROTOCOL,
        build: executable.identity(),
        job: hello.identity.job,
        stage: hello.identity.stage,
    };
    if hello.identity != identity {
        return Err(AttemptError::IdentityMismatch);
    }
    let deadline = Instant::now()
        .checked_add(hello.remaining)
        .ok_or(AttemptError::InvalidGrant)?;
    write_frame(&mut output, &Payload::encode(&identity, HELLO_LIMIT)?)?;
    let request = read_frame::<WorkerRequest>(&mut input, MAX_GRANT)?;
    let reply = run_once(
        request,
        identity,
        &AtomicBool::new(false),
        deadline,
        WorkerLocation::IsolatedChild,
    )?;
    write_frame(&mut output, &reply)
}

fn read_frame<T>(input: &mut impl Read, limit: usize) -> Result<Payload<T>, AttemptError> {
    let mut prefix = [0; 4];
    input
        .read_exact(&mut prefix)
        .map_err(|_| AttemptError::ProcessUnavailable)?;
    let len = u32::from_be_bytes(prefix) as usize;
    if len == 0 || len > limit.min(MAX_GRANT) {
        return Err(AttemptError::PayloadUnavailable);
    }
    let mut bytes = vec![0; len];
    input
        .read_exact(&mut bytes)
        .map_err(|_| AttemptError::ProcessUnavailable)?;
    Ok(Payload {
        bytes,
        kind: PhantomData,
    })
}

fn write_frame<T>(output: &mut impl Write, payload: &Payload<T>) -> Result<(), AttemptError> {
    let len = u32::try_from(payload.bytes.len()).map_err(|_| AttemptError::PayloadUnavailable)?;
    output
        .write_all(&len.to_be_bytes())
        .and_then(|()| output.write_all(&payload.bytes))
        .and_then(|()| output.flush())
        .map_err(|_| AttemptError::ProcessUnavailable)
}

type PipeResult = Result<Payload<WorkerReply>, AttemptError>;

struct OwnedExchange {
    child: Child,
    exit: Option<ExitStatus>,
    io: Option<JoinHandle<PipeResult>>,
}

impl OwnedExchange {
    fn start(
        &mut self,
        hello: Payload<Hello>,
        identity: Identity,
        request: Payload<WorkerRequest>,
        reply_limit: usize,
    ) -> Result<(), AttemptError> {
        let mut input = self
            .child
            .stdin
            .take()
            .ok_or(AttemptError::ProcessUnavailable)?;
        let mut output = self
            .child
            .stdout
            .take()
            .ok_or(AttemptError::ProcessUnavailable)?;
        self.io = Some(
            thread::Builder::new()
                .name("mesh-editor-diagnostic-pipe".into())
                .spawn(move || {
                    write_frame(&mut input, &hello)?;
                    let ack = read_frame::<Identity>(&mut output, HELLO_LIMIT)?.decode()?;
                    if ack != identity {
                        return Err(AttemptError::IdentityMismatch);
                    }
                    write_frame(&mut input, &request)?;
                    drop(input);
                    let reply = read_frame(&mut output, reply_limit)?;
                    // Ordinary success is one result followed by pipe closure.
                    let mut extra = [0];
                    if output
                        .read(&mut extra)
                        .map_err(|_| AttemptError::ProcessUnavailable)?
                        != 0
                    {
                        return Err(AttemptError::PayloadUnavailable);
                    }
                    Ok(reply)
                })
                .map_err(|_| AttemptError::ProcessUnavailable)?,
        );
        Ok(())
    }

    fn finish(&mut self, work: &WorkControl<'_>) -> PipeResult {
        let mut reply = None;
        loop {
            work.checkpoint()?;
            if self.io.as_ref().is_some_and(|io| io.is_finished()) {
                reply = Some(
                    self.io
                        .take()
                        .unwrap()
                        .join()
                        .map_err(|_| AttemptError::ProcessUnavailable)??,
                );
            }
            if self.exit.is_none() {
                self.exit = self
                    .child
                    .try_wait()
                    .map_err(|_| AttemptError::ProcessUnavailable)?;
            }
            if let Some(exit) = &self.exit {
                if !exit.success() {
                    return Err(AttemptError::ProcessUnavailable);
                }
                if let Some(reply) = reply {
                    return Ok(reply);
                }
            }
            thread::sleep(POLL);
        }
    }

    fn close(&mut self) -> Result<(), AttemptError> {
        if self.exit.is_none() {
            // A process can exit naturally between the last poll and kill.
            // Waiting, even if kill reports it already exited, reaps it.
            let _ = self.child.kill();
            self.exit = Some(
                self.child
                    .wait()
                    .map_err(|_| AttemptError::ProcessUnavailable)?,
            );
        }
        if let Some(io) = self.io.take() {
            let _ = io.join().map_err(|_| AttemptError::ProcessUnavailable)?;
        }
        Ok(())
    }
}

impl Drop for OwnedExchange {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use std::{os::unix::process::ExitStatusExt, sync::atomic::Ordering, sync::mpsc};

    #[test]
    fn active_child_cancellation_reaps_and_joins_pipe() {
        // This unit harness is not the standalone meshc executable. Use a
        // test-owned, single-process echo with no worker protocol involved.
        let child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut owned = OwnedExchange {
            child,
            exit: None,
            io: None,
        };
        let mut input = owned.child.stdin.take().unwrap();
        let mut output = owned.child.stdout.take().unwrap();
        let (ready, active) = mpsc::channel();
        let (done, pipe_finished) = mpsc::channel();
        owned.io = Some(thread::spawn(move || {
            const LINE: &[u8] = b"ordinary child\n";
            input.write_all(LINE).unwrap();
            input.flush().unwrap();
            let mut echoed = [0; LINE.len()];
            output.read_exact(&mut echoed).unwrap();
            assert_eq!(echoed.as_slice(), LINE);
            ready.send(()).unwrap();

            // Keep stdin open while reading stdout. The child cannot exit by
            // ordinary input EOF; the owner's cancellation must end it.
            assert_eq!(output.read(&mut [0]).unwrap(), 0);
            drop(input);
            drop(output);
            done.send(()).unwrap();
            Err(AttemptError::ProcessUnavailable)
        }));

        // Wait for positive evidence of ordinary child I/O, not a sleep or a
        // guessed compute window. The timeout is only a readiness watchdog.
        active.recv_timeout(Duration::from_secs(30)).unwrap();
        assert!(owned.child.try_wait().unwrap().is_none());
        let cancelled = AtomicBool::new(false);
        let work = WorkControl::editor(
            &cancelled,
            Instant::now() + Duration::from_secs(60),
            MAX_GRANT,
        );
        assert_eq!(work.checkpoint(), Ok(()));

        // Supersession and shutdown both set this job's cancellation flag.
        cancelled.store(true, Ordering::Release);
        assert!(matches!(
            owned.finish(&work),
            Err(AttemptError::Stopped(WorkStopped::Cancelled))
        ));
        owned.close().unwrap();

        let exit = owned.exit.expect("cancelled child must be reaped");
        assert_eq!(exit.signal(), Some(libc::SIGKILL));
        assert_eq!(owned.child.try_wait().unwrap(), Some(exit));
        assert!(owned.io.is_none());
        assert_eq!(pipe_finished.try_recv(), Ok(()));
        assert_eq!(
            pipe_finished.try_recv(),
            Err(mpsc::TryRecvError::Disconnected)
        );
    }
}
