//! Mesh Protobuf module: thin ABI adapters over the bounded wire primitives.
//! No external decoder, retained cursor, resource handle or schema dependency.

use crate::bytes::{mesh_bytes_new, MeshBytes};
use crate::io::{alloc_result, box_scalar, err_result, ok_int, MeshResult};
use crate::wide_num::{mesh_u64_new, mesh_u64_value, MeshWideNum};

#[doc(hidden)]
pub mod wire;

use wire::WireResult;

// Compiled Mesh tuples have a word count followed by one word per element.
// All four elements here are Ints.
#[repr(C)]
#[derive(Clone, Copy)]
struct FieldTuple {
    len: u64,
    number: i64,
    wire_type: i64,
    payload_start: i64,
    end: i64,
}

fn with_bytes<T>(bytes: *const MeshBytes, f: impl FnOnce(&[u8]) -> WireResult<T>) -> WireResult<T> {
    if bytes.is_null() {
        return Err("invalid protobuf bytes");
    }
    // As with other Bytes runtime functions, the generated caller owns a
    // valid, live MeshBytes. The borrow cannot escape this synchronous call.
    f(unsafe { (*bytes).as_slice() })
}

fn with_u64<T>(value: *const MeshWideNum, f: impl FnOnce(u64) -> WireResult<T>) -> WireResult<T> {
    if value.is_null() {
        return Err("invalid protobuf integer");
    }
    f(unsafe { mesh_u64_value(value) })
}

fn ok_u64(value: u64) -> *mut MeshResult {
    alloc_result(0, mesh_u64_new(value).cast())
}

fn ok_float(value: f64) -> *mut MeshResult {
    alloc_result(0, box_scalar(value.to_bits()))
}

fn ok_bytes(bytes: Vec<u8>) -> *mut MeshResult {
    alloc_result(0, mesh_bytes_new(bytes.as_ptr(), bytes.len() as u64).cast())
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_next_field(
    bytes: *const MeshBytes,
    start: i64,
    end: i64,
    max_payload: i64,
) -> *mut MeshResult {
    with_bytes(bytes, |input| {
        wire::next_field(input, start, end, max_payload)
    })
    .map(|field| {
        alloc_result(
            0,
            box_scalar(FieldTuple {
                len: 4,
                number: i64::from(field.number),
                wire_type: i64::from(field.wire_type),
                payload_start: field.payload_start as i64,
                end: field.end as i64,
            }),
        )
    })
    .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_validate(
    bytes: *const MeshBytes,
    start: i64,
    end: i64,
    max_fields: i64,
    max_payload: i64,
) -> *mut MeshResult {
    with_bytes(bytes, |input| {
        wire::validate(input, start, end, max_fields, max_payload)
    })
    .map(|count| ok_int(count as i64))
    .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_varint_end(
    bytes: *const MeshBytes,
    start: i64,
    end: i64,
) -> *mut MeshResult {
    with_bytes(bytes, |input| wire::varint_end(input, start, end))
        .map(|offset| ok_int(offset as i64))
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_read_varint(
    bytes: *const MeshBytes,
    start: i64,
    end: i64,
) -> *mut MeshResult {
    with_bytes(bytes, |input| wire::read_varint(input, start, end))
        .map(ok_u64)
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_read_int64(
    bytes: *const MeshBytes,
    start: i64,
    end: i64,
) -> *mut MeshResult {
    with_bytes(bytes, |input| wire::read_varint(input, start, end))
        .map(|value| ok_int(value as i64))
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_read_sint64(
    bytes: *const MeshBytes,
    start: i64,
    end: i64,
) -> *mut MeshResult {
    with_bytes(bytes, |input| wire::read_varint(input, start, end))
        .map(|value| ok_int(wire::zigzag_decode(value)))
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_read_fixed32(
    bytes: *const MeshBytes,
    start: i64,
    end: i64,
) -> *mut MeshResult {
    with_bytes(bytes, |input| wire::read_fixed32(input, start, end))
        .map(|value| ok_u64(u64::from(value)))
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_read_fixed64(
    bytes: *const MeshBytes,
    start: i64,
    end: i64,
) -> *mut MeshResult {
    with_bytes(bytes, |input| wire::read_fixed64(input, start, end))
        .map(ok_u64)
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_read_float(
    bytes: *const MeshBytes,
    start: i64,
    end: i64,
) -> *mut MeshResult {
    with_bytes(bytes, |input| wire::read_fixed32(input, start, end))
        .map(|value| ok_float(f64::from(f32::from_bits(value))))
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_read_double(
    bytes: *const MeshBytes,
    start: i64,
    end: i64,
) -> *mut MeshResult {
    with_bytes(bytes, |input| wire::read_fixed64(input, start, end))
        .map(|value| ok_float(f64::from_bits(value)))
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_encode_varint_value(value: *const MeshWideNum) -> *mut MeshResult {
    with_u64(value, |value| Ok(wire::encode_varint_value(value)))
        .map(ok_bytes)
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_encode_varint(
    number: i64,
    value: *const MeshWideNum,
    max_output: i64,
) -> *mut MeshResult {
    with_u64(value, |value| {
        wire::encode_varint(number, value, max_output)
    })
    .map(ok_bytes)
    .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_encode_int64(
    number: i64,
    value: i64,
    max_output: i64,
) -> *mut MeshResult {
    wire::encode_varint(number, value as u64, max_output)
        .map(ok_bytes)
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_encode_sint64(
    number: i64,
    value: i64,
    max_output: i64,
) -> *mut MeshResult {
    wire::encode_varint(number, wire::zigzag_encode(value), max_output)
        .map(ok_bytes)
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_encode_fixed32(
    number: i64,
    value: *const MeshWideNum,
    max_output: i64,
) -> *mut MeshResult {
    with_u64(value, |value| {
        wire::encode_fixed32(number, value, max_output)
    })
    .map(ok_bytes)
    .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_encode_fixed64(
    number: i64,
    value: *const MeshWideNum,
    max_output: i64,
) -> *mut MeshResult {
    with_u64(value, |value| {
        wire::encode_fixed64(number, value, max_output)
    })
    .map(ok_bytes)
    .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_encode_float(
    number: i64,
    value: f64,
    max_output: i64,
) -> *mut MeshResult {
    wire::encode_fixed32(number, u64::from((value as f32).to_bits()), max_output)
        .map(ok_bytes)
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_encode_double(
    number: i64,
    value: f64,
    max_output: i64,
) -> *mut MeshResult {
    wire::encode_fixed64(number, value.to_bits(), max_output)
        .map(ok_bytes)
        .unwrap_or_else(err_result)
}

#[no_mangle]
pub extern "C" fn mesh_protobuf_encode_bytes(
    number: i64,
    value: *const MeshBytes,
    max_output: i64,
) -> *mut MeshResult {
    with_bytes(value, |value| wire::encode_bytes(number, value, max_output))
        .map(ok_bytes)
        .unwrap_or_else(err_result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gc::mesh_rt_init;
    use crate::string::MeshString;

    fn accepted(result: *mut MeshResult) -> *mut u8 {
        let result = unsafe { &*result };
        assert_eq!(result.tag, 0);
        assert!(!result.value.is_null());
        result.value
    }

    fn refused(result: *mut MeshResult) -> String {
        let result = unsafe { &*result };
        assert_eq!(result.tag, 1);
        unsafe { (*(result.value as *const MeshString)).as_str().to_string() }
    }

    #[test]
    fn managed_results_match_compiler_value_layouts() {
        mesh_rt_init();
        let full = mesh_u64_new(u64::MAX);
        let raw = accepted(mesh_protobuf_encode_fixed64(1, full, 9)).cast::<MeshBytes>();
        let field = accepted(mesh_protobuf_next_field(raw, 0, 9, 8)).cast::<FieldTuple>();
        unsafe {
            assert_eq!(
                (*raw).as_slice(),
                [9, 255, 255, 255, 255, 255, 255, 255, 255]
            );
            assert_eq!((*field).len, 4);
            assert_eq!(
                (
                    (*field).number,
                    (*field).wire_type,
                    (*field).payload_start,
                    (*field).end
                ),
                (1, 1, 1, 9)
            );
            let decoded = accepted(mesh_protobuf_read_fixed64(raw, 1, 9)).cast::<MeshWideNum>();
            assert_eq!(mesh_u64_value(decoded), u64::MAX);
        }
        let count = accepted(mesh_protobuf_validate(raw, 0, 9, 1, 8)).cast::<i64>();
        assert_eq!(unsafe { *count }, 1);
        let float = accepted(mesh_protobuf_encode_double(1, 2.5, 9)).cast::<MeshBytes>();
        let bits = accepted(mesh_protobuf_read_double(float, 1, 9)).cast::<u64>();
        assert_eq!(unsafe { *bits }, 2.5f64.to_bits());
        assert_eq!(
            refused(mesh_protobuf_next_field(raw, 0, 8, 8)),
            "truncated protobuf payload"
        );
        assert_eq!(
            refused(mesh_protobuf_encode_fixed64(1, full, 8)),
            "protobuf output limit exceeded"
        );
    }
}
