//! Thin Mesh ABI 1 bridge. No owned Rust allocation crosses the boundary.

use crate::{parse, Error, Language, Limits};
use std::ffi::c_void;
use std::panic::catch_unwind;

#[repr(C)]
pub struct MeshBytes {
    length: u64,
}

#[repr(C)]
pub struct MeshResult {
    tag: u8,
    value: *mut c_void,
}

// The advertised target triples all use the 64-bit ABI 1 layout.
const _: () = {
    assert!(std::mem::size_of::<MeshBytes>() == 8);
    assert!(std::mem::size_of::<MeshResult>() == 16);
    assert!(std::mem::offset_of!(MeshResult, value) == 8);
};

extern "C" {
    fn mesh_bytes_copy_from(data: *const u8, length: u64) -> *mut MeshBytes;
    fn mesh_string_new(data: *const u8, length: u64) -> *mut c_void;
}

/// # Safety
/// The source must be a live borrowed Mesh ABI 1 Bytes allocation containing
/// its declared inline payload, or null (refused). Called on a Mesh runtime
/// thread. The payload remains borrowed until the call completes.
#[no_mangle]
pub unsafe extern "C" fn mesh_treesitter_parse_v1(
    source: *const MeshBytes,
    language: i64,
    input: i64,
    depth: i64,
    nodes: i64,
    output: i64,
    timeout_ms: i64,
) -> MeshResult {
    let result = catch_unwind(|| {
        let language = Language::from_code(language)?;
        let limits = Limits::checked(input, depth, nodes, output, timeout_ms)?;
        if source.is_null() {
            return Err(Error::InvalidInput);
        }
        // Refuse the header length before constructing a Rust slice.
        let length = usize::try_from(unsafe { (*source).length }).map_err(|_| Error::InputLimit)?;
        limits.check_input(length)?;
        let bytes = unsafe { std::slice::from_raw_parts(source.add(1).cast::<u8>(), length) };
        parse(bytes, language, limits)
    })
    .unwrap_or(Err(Error::NativeFailure));
    match result {
        Ok(bytes) => MeshResult {
            tag: 0,
            // The runtime copies the result into Mesh-owned memory.
            value: unsafe { mesh_bytes_copy_from(bytes.as_ptr(), bytes.len() as u64) }.cast(),
        },
        Err(error) => {
            let code = error.code();
            MeshResult {
                tag: 1,
                value: unsafe { mesh_string_new(code.as_ptr(), code.len() as u64) },
            }
        }
    }
}
