//! gzip and zstd, with bounded, actor-owned incremental decode state.
//! Output from push is provisional until finish validates the complete stream.

use std::collections::HashMap;
use std::mem;

use zlib_rs::{Deflate, DeflateConfig, DeflateFlush, Inflate, InflateFlush, Status};
use zstd_safe::{DCtx, DParameter, FrameHeaderStatus, InBuffer, OutBuffer};

use crate::actor::process::{Process, ProcessState};
use crate::bytes::{mesh_bytes_new, MeshBytes};
use crate::io::{alloc_result, err_result, MeshResult};

const MAX_OUTPUT: usize = 16 * 1024 * 1024;
const MAX_INPUT: usize = 32 * 1024 * 1024;
const MAX_WINDOW_LOG: u32 = 24;
const MAX_DECODERS: usize = 4;
const SCRATCH: usize = 16 * 1024;
const ZSTD_HEADER_MAX: usize = 18;
const LEVEL: i32 = 3;
const GZIP_WINDOW: u8 = 31;
const MALFORMED: &str = "invalid compressed stream";
const TRUNCATED: &str = "incomplete compressed stream";
const OUTPUT_LIMIT: &str = "decoded output exceeds limit";
const INPUT_LIMIT: &str = "compressed input exceeds limit";
const INVALID_LIMIT: &str = "invalid output limit";
const INVALID_HANDLE: &str = "invalid codec decoder";
const ALLOCATION: &str = "codec allocation failed";

type CodecResult<T> = Result<T, &'static str>;

#[derive(Clone, Copy)]
enum Format {
    Gzip,
    Zstd,
}

fn encode(format: Format, input: &[u8]) -> CodecResult<Vec<u8>> {
    if input.len() > MAX_OUTPUT {
        return Err("codec input exceeds limit");
    }
    match format {
        Format::Gzip => {
            let mut encoder = Deflate::new_with_config(DeflateConfig {
                window_bits: i32::from(GZIP_WINDOW),
                level: LEVEL,
                ..DeflateConfig::default()
            });
            let mut result = Vec::new();
            let mut scratch = [0; SCRATCH];
            let mut position = 0;
            loop {
                let before = (encoder.total_in(), encoder.total_out());
                let status = encoder
                    .compress(&input[position..], &mut scratch, DeflateFlush::Finish)
                    .map_err(|_| "gzip encode failed")?;
                let read = (encoder.total_in() - before.0) as usize;
                let written = (encoder.total_out() - before.1) as usize;
                position += read;
                append(&mut result, &scratch[..written])?;
                if status == Status::StreamEnd {
                    return if position == input.len() {
                        Ok(result)
                    } else {
                        Err("gzip encode failed")
                    };
                }
                if read == 0 && written == 0 {
                    return Err("gzip encode failed");
                }
            }
        }
        Format::Zstd => {
            let mut result = Vec::new();
            let bound = zstd_safe::compress_bound(input.len());
            result.try_reserve_exact(bound).map_err(|_| ALLOCATION)?;
            result.resize(bound, 0);
            let written = zstd_safe::compress(result.as_mut_slice(), input, LEVEL)
                .map_err(|_| "zstd encode failed")?;
            result.truncate(written);
            Ok(result)
        }
    }
}

fn append(output: &mut Vec<u8>, data: &[u8]) -> CodecResult<()> {
    output.try_reserve(data.len()).map_err(|_| ALLOCATION)?;
    output.extend_from_slice(data);
    Ok(())
}

struct Budget {
    remaining: usize,
    input_remaining: usize,
}

impl Budget {
    fn new(limit: i64) -> CodecResult<Self> {
        let remaining = usize::try_from(limit).map_err(|_| INVALID_LIMIT)?;
        if remaining > MAX_OUTPUT {
            return Err(INVALID_LIMIT);
        }
        Ok(Self {
            remaining,
            input_remaining: MAX_INPUT,
        })
    }

    fn output(&mut self, output: &mut Vec<u8>, data: &[u8]) -> CodecResult<()> {
        self.remaining = self.remaining.checked_sub(data.len()).ok_or(OUTPUT_LIMIT)?;
        append(output, data)
    }

    fn scratch_size(&self) -> usize {
        // Allow the trailer to be consumed at exactly the limit; one extra
        // byte is sufficient to detect an over-limit stream.
        (self.remaining + 1).min(SCRATCH)
    }
}

struct Decoder {
    budget: Budget,
    state: DecodeState,
}

enum DecodeState {
    Gzip {
        inflater: Inflate,
        at_end: bool,
    },
    Zstd {
        context: DCtx<'static>,
        at_end: bool,
        // Only a complete, checked frame header is fed to zstd. Holding
        // this small prefix also works when a header spans several calls.
        header: [u8; ZSTD_HEADER_MAX],
        header_len: usize,
        need_header: bool,
    },
}

impl Decoder {
    fn new(format: Format, limit: i64) -> CodecResult<Self> {
        let budget = Budget::new(limit)?;
        let state = match format {
            Format::Gzip => DecodeState::Gzip {
                inflater: Inflate::new(true, GZIP_WINDOW),
                at_end: false,
            },
            Format::Zstd => {
                let mut context = DCtx::try_create().ok_or(ALLOCATION)?;
                context
                    .set_parameter(DParameter::WindowLogMax(MAX_WINDOW_LOG))
                    .map_err(|_| MALFORMED)?;
                DecodeState::Zstd {
                    context,
                    at_end: false,
                    header: [0; ZSTD_HEADER_MAX],
                    header_len: 0,
                    need_header: true,
                }
            }
        };
        Ok(Self { budget, state })
    }

    fn push(&mut self, mut input: &[u8]) -> CodecResult<Vec<u8>> {
        self.budget.input_remaining = self
            .budget
            .input_remaining
            .checked_sub(input.len())
            .ok_or(INPUT_LIMIT)?;
        let mut result = Vec::new();
        let mut scratch = [0; SCRATCH];
        match &mut self.state {
            DecodeState::Gzip { inflater, at_end } => {
                while !input.is_empty() {
                    if *at_end {
                        *inflater = Inflate::new(true, GZIP_WINDOW);
                        *at_end = false;
                    }
                    loop {
                        let before = (inflater.total_in(), inflater.total_out());
                        let capacity = self.budget.scratch_size();
                        let status = inflater
                            .decompress(input, &mut scratch[..capacity], InflateFlush::NoFlush)
                            .map_err(|_| MALFORMED)?;
                        let read = (inflater.total_in() - before.0) as usize;
                        let written = (inflater.total_out() - before.1) as usize;
                        input = &input[read..];
                        self.budget.output(&mut result, &scratch[..written])?;
                        if status == Status::StreamEnd {
                            *at_end = true;
                            break;
                        }
                        if read == 0 && written == 0 {
                            if !input.is_empty() {
                                return Err(MALFORMED);
                            }
                            break;
                        }
                        if input.is_empty() && written < capacity {
                            break;
                        }
                    }
                }
            }
            DecodeState::Zstd {
                context,
                at_end,
                header,
                header_len,
                need_header,
            } => {
                while !input.is_empty() {
                    if *need_header {
                        *at_end = false;
                        // zstd reports the total number of bytes it needs.
                        let needed = match zstd_safe::get_frame_header(&header[..*header_len])
                            .map_err(|_| MALFORMED)?
                        {
                            FrameHeaderStatus::Incomplete { src_size } => src_size,
                            FrameHeaderStatus::Complete(_) => return Err(MALFORMED),
                        };
                        if needed <= *header_len || needed > header.len() {
                            return Err(MALFORMED);
                        }
                        let read = (needed - *header_len).min(input.len());
                        header[*header_len..*header_len + read].copy_from_slice(&input[..read]);
                        *header_len += read;
                        input = &input[read..];
                        let FrameHeaderStatus::Complete(info) =
                            zstd_safe::get_frame_header(&header[..*header_len])
                                .map_err(|_| MALFORMED)?
                        else {
                            continue;
                        };
                        // Also guard zstd's single-pass path, which can bypass
                        // WindowLogMax, following the historical codec.
                        if info.windowSize > MAX_OUTPUT as u64 {
                            return Err("zstd window exceeds limit");
                        }
                        *need_header = false;
                        let mut prefix = &header[..*header_len];
                        *at_end = pump_zstd(
                            context,
                            &mut prefix,
                            &mut self.budget,
                            &mut result,
                            &mut scratch,
                        )?;
                        if !prefix.is_empty() {
                            return Err(MALFORMED);
                        }
                        *header_len = 0;
                        *need_header = *at_end;
                    } else {
                        *at_end = pump_zstd(
                            context,
                            &mut input,
                            &mut self.budget,
                            &mut result,
                            &mut scratch,
                        )?;
                        *need_header = *at_end;
                    }
                }
            }
        }
        Ok(result)
    }

    fn finish(self) -> CodecResult<()> {
        match self.state {
            DecodeState::Gzip { at_end: true, .. } | DecodeState::Zstd { at_end: true, .. } => {
                Ok(())
            }
            _ => Err(TRUNCATED),
        }
    }
}

/// Feed a checked frame, stopping at its exact boundary or when more input
/// is needed. At most a scratch buffer and the bounded output are retained.
fn pump_zstd(
    context: &mut DCtx<'_>,
    input: &mut &[u8],
    budget: &mut Budget,
    result: &mut Vec<u8>,
    scratch: &mut [u8; SCRATCH],
) -> CodecResult<bool> {
    loop {
        let capacity = budget.scratch_size();
        let (remaining, read, written) = {
            let mut source = InBuffer::around(input);
            let mut destination = OutBuffer::around(&mut scratch[..capacity]);
            let remaining = context
                .decompress_stream(&mut destination, &mut source)
                .map_err(|_| MALFORMED)?;
            (remaining, source.pos(), destination.pos())
        };
        *input = &input[read..];
        budget.output(result, &scratch[..written])?;
        if remaining == 0 {
            return Ok(true);
        }
        if read == 0 && written == 0 {
            return if input.is_empty() {
                Ok(false)
            } else {
                Err(MALFORMED)
            };
        }
        if input.is_empty() && written < capacity {
            return Ok(false);
        }
    }
}

fn decode(format: Format, input: &[u8], limit: i64) -> CodecResult<Vec<u8>> {
    let mut decoder = Decoder::new(format, limit)?;
    let output = decoder.push(input)?;
    decoder.finish()?;
    Ok(output)
}

// Actor heap carries only a token, not the Rust object. The decoder has
// deterministic Drop on completion, error, scope cleanup and actor exit.
const HANDLE_MAGIC: u64 = 0x4d45_5348_434f_4443;

#[repr(C)]
struct Handle {
    magic: u64,
    id: u64,
}

#[derive(Default)]
pub(crate) struct DecoderSlots {
    next: u64,
    entries: HashMap<u64, Decoder>,
}

impl DecoderSlots {
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }
}

fn handle_id(process: &Process, pointer: *const u8) -> Option<u64> {
    if process.heap.live_allocation_size(pointer)? != mem::size_of::<Handle>() {
        return None;
    }
    let handle = unsafe { pointer.cast::<Handle>().read_unaligned() };
    (handle.magic == HANDLE_MAGIC).then_some(handle.id)
}

/// Called before the generic private-resource destructor. Invalid/foreign
/// pointers are ignored without dereferencing them; repeated drops are safe.
pub(crate) fn destroy_for_process(process: &mut Process, pointer: *const u8) -> bool {
    let Some(id) = handle_id(process, pointer) else {
        return false;
    };
    process.codec_decoders.entries.remove(&id);
    true
}

fn with_process<T>(call: impl FnOnce(&mut Process) -> CodecResult<T>) -> CodecResult<T> {
    let process = crate::actor::current_process().ok_or(INVALID_HANDLE)?;
    let mut process = process.lock();
    if matches!(process.state, ProcessState::Exited(_)) {
        return Err(INVALID_HANDLE);
    }
    call(&mut process)
}

fn new_handle(format: Format, limit: i64) -> CodecResult<*mut u8> {
    with_process(|process| {
        if process.codec_decoders.entries.len() >= MAX_DECODERS {
            return Err("too many codec decoders");
        }
        let decoder = Decoder::new(format, limit)?;
        let id = process
            .codec_decoders
            .next
            .checked_add(1)
            .ok_or(INVALID_HANDLE)?;
        process.codec_decoders.next = id;
        process.codec_decoders.entries.insert(id, decoder);
        let pointer = process
            .heap
            .alloc_exact(mem::size_of::<Handle>(), mem::align_of::<Handle>());
        unsafe {
            pointer.cast::<Handle>().write(Handle {
                magic: HANDLE_MAGIC,
                id,
            });
        }
        Ok(pointer)
    })
}

fn push_handle(pointer: *const u8, input: &[u8]) -> CodecResult<Vec<u8>> {
    with_process(|process| {
        let id = handle_id(process, pointer).ok_or(INVALID_HANDLE)?;
        let mut decoder = process
            .codec_decoders
            .entries
            .remove(&id)
            .ok_or(INVALID_HANDLE)?;
        // An error permanently invalidates the handle and releases its state.
        let output = decoder.push(input)?;
        process.codec_decoders.entries.insert(id, decoder);
        Ok(output)
    })
}

fn finish_handle(pointer: *const u8) -> CodecResult<()> {
    with_process(|process| {
        let id = handle_id(process, pointer).ok_or(INVALID_HANDLE)?;
        process
            .codec_decoders
            .entries
            .remove(&id)
            .ok_or(INVALID_HANDLE)?
            .finish()
    })
}

fn input_bytes(input: &MeshBytes) -> &[u8] {
    // The compiler lends a live Bytes for the duration of the call.
    unsafe { input.as_slice() }
}

fn ok_bytes(bytes: Vec<u8>) -> *mut MeshResult {
    alloc_result(0, mesh_bytes_new(bytes.as_ptr(), bytes.len() as u64).cast())
}

fn encode_abi(format: Format, input: *const MeshBytes) -> *mut MeshResult {
    let result = unsafe { input.as_ref() }
        .ok_or("invalid bytes")
        .and_then(|input| encode(format, input_bytes(input)));
    result.map(ok_bytes).unwrap_or_else(err_result)
}

fn decode_abi(format: Format, input: *const MeshBytes, limit: i64) -> *mut MeshResult {
    let result = unsafe { input.as_ref() }
        .ok_or("invalid bytes")
        .and_then(|input| decode(format, input_bytes(input), limit));
    result.map(ok_bytes).unwrap_or_else(err_result)
}

fn new_abi(format: Format, limit: i64) -> *mut MeshResult {
    new_handle(format, limit)
        .map(|pointer| alloc_result(0, pointer))
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_gzip_encode(input: *const MeshBytes) -> *mut MeshResult {
    encode_abi(Format::Gzip, input)
}

#[no_mangle]
pub extern "C" fn mesh_gzip_decode(input: *const MeshBytes, limit: i64) -> *mut MeshResult {
    decode_abi(Format::Gzip, input, limit)
}

#[no_mangle]
pub extern "C" fn mesh_gzip_decoder(limit: i64) -> *mut MeshResult {
    new_abi(Format::Gzip, limit)
}

#[no_mangle]
pub extern "C" fn mesh_zstd_encode(input: *const MeshBytes) -> *mut MeshResult {
    encode_abi(Format::Zstd, input)
}

#[no_mangle]
pub extern "C" fn mesh_zstd_decode(input: *const MeshBytes, limit: i64) -> *mut MeshResult {
    decode_abi(Format::Zstd, input, limit)
}

#[no_mangle]
pub extern "C" fn mesh_zstd_decoder(limit: i64) -> *mut MeshResult {
    new_abi(Format::Zstd, limit)
}

#[no_mangle]
pub extern "C" fn mesh_codec_decoder_push(
    pointer: *mut u8,
    input: *const MeshBytes,
) -> *mut MeshResult {
    let Some(input) = (unsafe { input.as_ref() }) else {
        let _ = with_process(|process| {
            destroy_for_process(process, pointer);
            Ok(())
        });
        return err_result("invalid bytes");
    };
    push_handle(pointer, input_bytes(input))
        .map(ok_bytes)
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_codec_decoder_finish(pointer: *mut u8) -> *mut MeshResult {
    finish_handle(pointer)
        .map(|()| alloc_result(0, std::ptr::null_mut()))
        .unwrap_or_else(err_result)
}

#[cfg(test)]
mod tests;

/// Exercise both codec paths using only a small, self-generated round trip.
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub fn fuzz_roundtrip(input: &[u8]) {
    let input = &input[..input.len().min(2048)];
    for format in [Format::Gzip, Format::Zstd] {
        let encoded = encode(format, input).expect("bounded encode");
        let mut decoder = Decoder::new(format, input.len() as i64).unwrap();
        let mut decoded = Vec::new();
        for chunk in encoded.chunks(17) {
            decoded.extend(decoder.push(chunk).expect("incremental round trip"));
        }
        decoder.finish().expect("complete stream");
        assert_eq!(decoded, input);
        assert!(decode(format, &encoded[..encoded.len() - 1], input.len() as i64).is_err());
    }
}
