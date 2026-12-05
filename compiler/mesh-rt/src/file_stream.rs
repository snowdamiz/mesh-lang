//! Versioned, owner-pulled ordinary binary file operations.
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, OnceLock};

use crate::actor::process::{Process, ProcessState};
use crate::actor::{cooperative_channel, cooperative_recv, CooperativeSender};
use crate::bytes::{mesh_bytes_new, MeshBytes};
use crate::io::{alloc_result, err_result, ok_int, MeshResult};
use crate::option::alloc_option;
use crate::string::MeshString;

const QUANTUM: usize = 8192;
fn observe() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("MESH_FILE_V1_OBSERVE").is_some())
}

fn event(message: &str) {
    if observe() {
        eprintln!("file-v1 {message}");
    }
}

const MAGIC: u64 = 0x4d45_5348_4649_4c31;
type Fallible<T> = Result<T, String>;

struct Admission;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
impl Admission {
    fn acquire() -> Fallible<Self> {
        // This new, isolated driver profile has no production default.
        static LIMIT: OnceLock<Option<usize>> = OnceLock::new();
        let limit = LIMIT
            .get_or_init(|| {
                std::env::var("MESH_FILE_V1_ACTIVE_DRIVERS")
                    .ok()?
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0)
            })
            .ok_or("file v1 requires an explicit active driver budget")?;
        ACTIVE
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < limit).then(|| n + 1)
            })
            .map_err(|_| "file v1 driver admission unavailable")?;
        event("driver admitted");
        Ok(Self)
    }
}
impl Drop for Admission {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::AcqRel);
        event("driver released");
    }
}

enum Mode {
    Read,
    Write { exact: bool },
}
enum Request {
    Read,
    Write(Vec<u8>),
    Finish,
    Cancel,
}
enum Reply {
    Open,
    Read(Option<Vec<u8>>),
    Written,
    Finished(i64),
    Cancelled,
}
type Answer = Fallible<Reply>;

// A single reply is sent even if an ordinary command cannot be completed.
// Native data only; the caller creates the managed result after waking.
struct ReplyOnce(Option<CooperativeSender<Answer>>);
impl ReplyOnce {
    fn send(mut self, answer: Answer) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(answer);
        }
    }
}
impl Drop for ReplyOnce {
    fn drop(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(Err("file driver stopped".into()));
        }
    }
}
type Command = (Request, ReplyOnce);
struct Driver {
    commands: mpsc::SyncSender<Command>,
}

fn wait(rx: &mpsc::Receiver<Answer>) -> Answer {
    cooperative_recv(rx).map_err(|_| "file driver disconnected".to_string())?
}

impl Driver {
    fn start(path: String, limit: i64, mode: Mode) -> Fallible<Arc<Self>> {
        let admission = Admission::acquire()?;
        let (commands, rx) = mpsc::sync_channel(1);
        let (tx, ready) = cooperative_channel();
        let reply = ReplyOnce(Some(tx));
        std::thread::Builder::new()
            .name("mesh-file-v1".into())
            .spawn(move || run_driver(path, limit, mode, rx, reply, admission))
            .map_err(|e| e.to_string())?;
        match wait(&ready)? {
            Reply::Open => Ok(Arc::new(Self { commands })),
            _ => Err("unexpected file open reply".into()),
        }
    }
    fn request(&self, request: Request) -> Answer {
        let (tx, rx) = cooperative_channel();
        self.commands
            .try_send((request, ReplyOnce(Some(tx))))
            .map_err(|_| "file driver is unavailable".to_string())?;
        event("demand submitted");
        let answer = wait(&rx);
        event("reply taken");
        answer
    }
}

struct Stream {
    file: File,
    mode: Mode,
    limit: i64,
    count: i64,
    ended: bool,
}
impl Stream {
    fn open(path: &str, limit: i64, mode: Mode) -> Fallible<Self> {
        let file = match mode {
            Mode::Read => File::open(path),
            Mode::Write { .. } => OpenOptions::new().write(true).create_new(true).open(path),
        }
        .map_err(|e| e.to_string())?;
        if !file.metadata().map_err(|e| e.to_string())?.is_file() {
            return Err("file v1 expects a regular file".into());
        }
        Ok(Self {
            file,
            mode,
            limit,
            count: 0,
            ended: false,
        })
    }

    fn step(&mut self, request: Request) -> Answer {
        match (&self.mode, request) {
            (Mode::Read, Request::Read) => {
                if self.ended {
                    return Ok(Reply::Read(None));
                }
                let remaining = self.limit - self.count;
                let length = remaining.min(QUANTUM as i64).max(1) as usize;
                let mut data = vec![0; length];
                let got = loop {
                    match self.file.read(&mut data) {
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        result => break result.map_err(|e| e.to_string())?,
                    }
                };
                if got == 0 {
                    self.ended = true;
                    return Ok(Reply::Read(None));
                }
                if got as i64 > remaining {
                    return Err("file read byte limit exceeded".into());
                }
                self.count += got as i64;
                data.truncate(got);
                Ok(Reply::Read(Some(data)))
            }
            (Mode::Write { .. }, Request::Write(bytes)) => {
                if bytes.len() as i64 > self.limit - self.count {
                    return Err("file write byte limit exceeded".into());
                }
                self.file.write_all(&bytes).map_err(|e| e.to_string())?;
                self.count += bytes.len() as i64;
                Ok(Reply::Written)
            }
            (Mode::Read, Request::Finish) if self.ended => Ok(Reply::Finished(self.count)),
            (Mode::Write { exact }, Request::Finish) if !exact || self.count == self.limit => {
                self.file.flush().map_err(|e| e.to_string())?;
                Ok(Reply::Finished(self.count))
            }
            (_, Request::Cancel) => Ok(Reply::Cancelled),
            _ => Err("file operation cannot finish in its current state".into()),
        }
    }
}

fn run_driver(
    path: String,
    limit: i64,
    mode: Mode,
    commands: mpsc::Receiver<Command>,
    ready: ReplyOnce,
    admission: Admission,
) {
    let mut stream = match Stream::open(&path, limit, mode) {
        Ok(stream) => stream,
        Err(error) => {
            drop(admission);
            ready.send(Err(error));
            return;
        }
    };
    event("file opened");
    ready.send(Ok(Reply::Open));
    while let Ok((request, reply)) = commands.recv() {
        event("demand taken");
        if let Request::Write(bytes) = &request {
            if observe() {
                eprintln!(
                    "file-v1 native write bytes={} capacity={}",
                    bytes.len(),
                    bytes.capacity()
                );
            }
        }
        let answer = stream.step(request);
        if let Ok(Reply::Read(Some(bytes))) = &answer {
            if observe() {
                eprintln!(
                    "file-v1 native read bytes={} capacity={}",
                    bytes.len(),
                    bytes.capacity()
                );
            }
        }
        if !matches!(answer, Ok(Reply::Read(_) | Reply::Written)) {
            // Close before reporting terminal completion. No successful receipt
            // comes from destruction or cancellation.
            drop(stream);
            event("file closed terminal");
            drop(admission);
            reply.send(answer);
            return;
        }
        reply.send(answer);
    }
    drop(stream);
    event("file closed abandoned");
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Source,
    Reader,
    Writer,
}
enum Resource {
    Source(String, i64),
    Reader(Arc<Driver>),
    Writer(Arc<Driver>),
}
impl Resource {
    fn kind(&self) -> Kind {
        match self {
            Self::Source(..) => Kind::Source,
            Self::Reader(_) => Kind::Reader,
            Self::Writer(_) => Kind::Writer,
        }
    }
}
#[repr(C)]
struct Handle {
    magic: u64,
    id: u64,
}
#[derive(Default)]
pub(crate) struct Slots {
    next: u64,
    entries: Vec<(u64, Resource)>,
}
impl Slots {
    pub(crate) fn clear(&mut self) {
        if !self.entries.is_empty() {
            event("owner exit clear");
        }
        self.entries.clear();
    }
}

fn with_owner<T>(f: impl FnOnce(&mut Process) -> Fallible<T>) -> Fallible<T> {
    let process = crate::actor::current_process().ok_or("file v1 requires an owner")?;
    let mut process = process.lock();
    if matches!(process.state, ProcessState::Exited(_)) {
        return Err("file owner exited".into());
    }
    f(&mut process)
}
fn handle_id(process: &Process, pointer: *const u8) -> Option<u64> {
    if process.heap.live_allocation_size(pointer)? != std::mem::size_of::<Handle>() {
        return None;
    }
    let handle = unsafe { pointer.cast::<Handle>().read_unaligned() };
    (handle.magic == MAGIC).then_some(handle.id)
}
pub(crate) fn destroy_for_process(process: &mut Process, pointer: *const u8) -> bool {
    let Some(id) = handle_id(process, pointer) else {
        return false;
    };
    process
        .file_streams
        .entries
        .retain(|(entry, _)| *entry != id);
    true
}
fn ensure_vacant(kind: Kind) -> Fallible<()> {
    with_owner(|process| {
        if process
            .file_streams
            .entries
            .iter()
            .any(|(_, resource)| resource.kind() == kind)
        {
            return Err("file v1 owner already has this resource".into());
        }
        Ok(())
    })
}

fn insert(resource: Resource) -> Fallible<*mut u8> {
    with_owner(|process| {
        let slots = &mut process.file_streams;
        if slots
            .entries
            .iter()
            .any(|(_, entry)| entry.kind() == resource.kind())
        {
            return Err("file v1 owner already has this resource".into());
        }
        slots.next = slots
            .next
            .checked_add(1)
            .ok_or("file resource sequence exhausted")?;
        let id = slots.next;
        slots.entries.push((id, resource));
        let pointer = process.heap.alloc_exact(
            std::mem::size_of::<Handle>(),
            std::mem::align_of::<Handle>(),
        );
        unsafe {
            pointer.cast::<Handle>().write(Handle { magic: MAGIC, id });
        }
        Ok(pointer)
    })
}
fn take(pointer: *const u8, kind: Kind) -> Fallible<Resource> {
    with_owner(|process| {
        let id = handle_id(process, pointer).ok_or("invalid file resource")?;
        let entries = &mut process.file_streams.entries;
        let index = entries
            .iter()
            .position(|(entry, resource)| *entry == id && resource.kind() == kind)
            .ok_or("inactive file resource")?;
        Ok(entries.swap_remove(index).1)
    })
}
fn borrow_driver(pointer: *const u8, kind: Kind) -> Fallible<Arc<Driver>> {
    with_owner(|process| {
        let id = handle_id(process, pointer).ok_or("invalid file resource")?;
        match process
            .file_streams
            .entries
            .iter()
            .find(|(entry, r)| *entry == id && r.kind() == kind)
        {
            Some((_, Resource::Reader(driver) | Resource::Writer(driver))) => {
                Ok(Arc::clone(driver))
            }
            _ => Err("inactive file resource".into()),
        }
    })
}
fn request(pointer: *const u8, kind: Kind, request: Request) -> Answer {
    let driver = borrow_driver(pointer, kind)?;
    let answer = driver.request(request);
    if answer.is_err() {
        let _ = take(pointer, kind);
    }
    answer
}
fn terminal(pointer: *const u8, kind: Kind, command: Request) -> Answer {
    match take(pointer, kind)? {
        Resource::Reader(driver) | Resource::Writer(driver) => driver.request(command),
        Resource::Source(..) => Err("file source is not active".into()),
    }
}
fn result(value: Fallible<*mut u8>) -> *mut MeshResult {
    let result = match value {
        Ok(pointer) => alloc_result(0, pointer),
        Err(error) => err_result(&error),
    };
    if observe() {
        if let Some(owner) = crate::actor::current_process() {
            eprintln!(
                "file-v1 owner heap bytes={}",
                owner.lock().heap.total_bytes()
            );
        }
    }
    result
}
fn path_limit(path: *const MeshString, limit: i64) -> Fallible<(String, i64)> {
    if limit < 0 {
        return Err("file byte limit must be nonnegative".into());
    }
    Ok((unsafe { (*path).as_str() }.to_owned(), limit))
}
#[no_mangle]
pub extern "C" fn mesh_file_binary_source_v1(
    path: *const MeshString,
    limit: i64,
) -> *mut MeshResult {
    result(path_limit(path, limit).and_then(|(path, limit)| insert(Resource::Source(path, limit))))
}
#[no_mangle]
pub extern "C-unwind" fn mesh_file_open_reader_v1(source: *const u8) -> *mut MeshResult {
    result(take(source, Kind::Source).and_then(|resource| {
        match resource {
            Resource::Source(path, limit) => ensure_vacant(Kind::Reader)
                .and_then(|_| Driver::start(path, limit, Mode::Read))
                .and_then(|driver| insert(Resource::Reader(driver))),
            _ => Err("invalid file source".into()),
        }
    }))
}
fn open_writer(path: *const MeshString, limit: i64, exact: bool) -> *mut MeshResult {
    result(
        ensure_vacant(Kind::Writer)
            .and_then(|_| path_limit(path, limit))
            .and_then(|(path, limit)| Driver::start(path, limit, Mode::Write { exact }))
            .and_then(|driver| insert(Resource::Writer(driver))),
    )
}
#[no_mangle]
pub extern "C-unwind" fn mesh_file_open_binary_writer_v1(
    path: *const MeshString,
    limit: i64,
) -> *mut MeshResult {
    open_writer(path, limit, false)
}
#[no_mangle]
pub extern "C-unwind" fn mesh_file_open_exact_binary_writer_v1(
    path: *const MeshString,
    limit: i64,
) -> *mut MeshResult {
    open_writer(path, limit, true)
}
#[no_mangle]
pub extern "C-unwind" fn mesh_file_reader_read_v1(reader: *const u8) -> *mut MeshResult {
    result(
        request(reader, Kind::Reader, Request::Read).and_then(|answer| match answer {
            Reply::Read(Some(bytes)) => Ok(alloc_option(
                0,
                mesh_bytes_new(bytes.as_ptr(), bytes.len() as u64).cast(),
            )
            .cast()),
            Reply::Read(None) => Ok(alloc_option(1, std::ptr::null_mut()).cast()),
            _ => Err("unexpected read reply".into()),
        }),
    )
}
#[no_mangle]
pub extern "C-unwind" fn mesh_file_writer_write_v1(
    writer: *const u8,
    bytes: *const MeshBytes,
) -> *mut MeshResult {
    let bytes = unsafe { (*bytes).as_slice() };
    if bytes.is_empty() || bytes.len() > QUANTUM {
        return err_result("file writer expects one nonempty chunk of at most 8192 bytes");
    }
    result(
        request(writer, Kind::Writer, Request::Write(bytes.to_vec())).and_then(
            |answer| match answer {
                Reply::Written => Ok(std::ptr::null_mut()),
                _ => Err("unexpected write reply".into()),
            },
        ),
    )
}
fn finish(pointer: *const u8, kind: Kind) -> *mut MeshResult {
    match terminal(pointer, kind, Request::Finish) {
        Ok(Reply::Finished(count)) => ok_int(count),
        Ok(_) => err_result("unexpected file finish reply"),
        Err(error) => err_result(&error),
    }
}
fn cancel(pointer: *const u8, kind: Kind) -> *mut MeshResult {
    result(
        terminal(pointer, kind, Request::Cancel).and_then(|reply| match reply {
            Reply::Cancelled => Ok(std::ptr::null_mut()),
            _ => Err("unexpected file cancel reply".into()),
        }),
    )
}
#[no_mangle]
pub extern "C-unwind" fn mesh_file_reader_finish_v1(pointer: *const u8) -> *mut MeshResult {
    finish(pointer, Kind::Reader)
}
#[no_mangle]
pub extern "C-unwind" fn mesh_file_writer_finish_v1(pointer: *const u8) -> *mut MeshResult {
    finish(pointer, Kind::Writer)
}
#[no_mangle]
pub extern "C-unwind" fn mesh_file_reader_cancel_v1(pointer: *const u8) -> *mut MeshResult {
    cancel(pointer, Kind::Reader)
}
#[no_mangle]
pub extern "C-unwind" fn mesh_file_writer_cancel_v1(pointer: *const u8) -> *mut MeshResult {
    cancel(pointer, Kind::Writer)
}
