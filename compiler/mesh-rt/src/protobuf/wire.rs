//! Schema-independent protobuf wire primitives. Only the modern wire types
//! (0, 1, 2, 5) are supported. Length-delimited payloads are opaque ranges:
//! no speculative parsing, recursion, allocation or copying during scanning.

pub const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_FIELDS: usize = MAX_MESSAGE_BYTES / 2;
const MAX_FIELD_NUMBER: u64 = (1 << 29) - 1;

pub type WireResult<T> = Result<T, &'static str>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    pub number: u32,
    pub wire_type: u8,
    pub payload_start: usize,
    pub end: usize,
}

fn limit(value: i64, maximum: usize) -> WireResult<usize> {
    usize::try_from(value)
        .ok()
        .filter(|&n| n <= maximum)
        .ok_or("invalid protobuf limit")
}

fn span(input: &[u8], start: i64, end: i64) -> WireResult<&[u8]> {
    let start = usize::try_from(start).map_err(|_| "invalid protobuf range")?;
    let end = usize::try_from(end).map_err(|_| "invalid protobuf range")?;
    let selected = input.get(start..end).ok_or("invalid protobuf range")?;
    if selected.len() > MAX_MESSAGE_BYTES {
        return Err("protobuf message limit exceeded");
    }
    Ok(selected)
}

// Read at most ten bytes; the last byte may contain only bit 63. Accept
// non-minimal but in-range varints, as common protobuf readers do.
fn varint(input: &[u8]) -> WireResult<(u64, usize)> {
    let mut value = 0u64;
    for index in 0..10 {
        let byte = *input.get(index).ok_or("truncated protobuf varint")?;
        if index == 9 && byte > 1 {
            return Err("protobuf varint overflow");
        }
        value |= u64::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            return Ok((value, index + 1));
        }
    }
    Err("protobuf varint overflow")
}

fn key(number: u64, wire_type: u8) -> WireResult<u64> {
    if !(1..=MAX_FIELD_NUMBER).contains(&number) {
        return Err("invalid protobuf field number");
    }
    if !matches!(wire_type, 0 | 1 | 2 | 5) {
        return Err("unsupported protobuf wire type");
    }
    Ok((number << 3) | u64::from(wire_type))
}

fn parse_field(input: &[u8], max_payload: usize) -> WireResult<Field> {
    let (tag, tag_len) = varint(input)?;
    let number = tag >> 3;
    let wire_type = (tag & 7) as u8;
    key(number, wire_type)?;
    let tail = &input[tag_len..];
    let (payload_start, payload_len) = match wire_type {
        0 => (tag_len, varint(tail)?.1),
        1 => (tag_len, 8),
        2 => {
            let (length, prefix_len) = varint(tail)?;
            // Compare before converting to usize or adding offsets.
            if length > max_payload as u64 {
                return Err("protobuf payload limit exceeded");
            }
            (tag_len + prefix_len, length as usize)
        }
        5 => (tag_len, 4),
        _ => return Err("unsupported protobuf wire type"),
    };
    if payload_len > max_payload {
        return Err("protobuf payload limit exceeded");
    }
    let end = payload_start
        .checked_add(payload_len)
        .filter(|&end| end <= input.len())
        .ok_or("truncated protobuf payload")?;
    Ok(Field {
        number: number as u32,
        wire_type,
        payload_start,
        end,
    })
}

/// Locate exactly one complete field within [start, end). Offsets in the
/// returned descriptor are absolute within input. It is an error to call at
/// end-of-message. Unknown field numbers have the same semantics as known ones.
pub fn next_field(input: &[u8], start: i64, end: i64, max_payload: i64) -> WireResult<Field> {
    let bytes = span(input, start, end)?;
    let max_payload = limit(max_payload, MAX_MESSAGE_BYTES)?;
    let relative = parse_field(bytes, max_payload)?;
    // The relative offsets have already been checked against the selected span.
    let start = start as usize;
    Ok(Field {
        payload_start: relative.payload_start + start,
        end: relative.end + start,
        ..relative
    })
}

/// Validate a whole, flat message, returning its field count. Embedded
/// messages and packed values are opaque until their ranges are selected by
/// the caller. All limits are inclusive.
pub fn validate(
    input: &[u8],
    start: i64,
    end: i64,
    max_fields: i64,
    max_payload: i64,
) -> WireResult<usize> {
    let mut bytes = span(input, start, end)?;
    let max_fields = limit(max_fields, MAX_FIELDS)?;
    let max_payload = limit(max_payload, MAX_MESSAGE_BYTES)?;
    let mut count = 0;
    while !bytes.is_empty() {
        if count == max_fields {
            return Err("protobuf field limit exceeded");
        }
        let field = parse_field(bytes, max_payload)?;
        bytes = &bytes[field.end..];
        count += 1;
    }
    Ok(count)
}

/// End offset of one varint, including when scanning a packed payload.
pub fn varint_end(input: &[u8], start: i64, end: i64) -> WireResult<usize> {
    let (_, width) = varint(span(input, start, end)?)?;
    Ok(start as usize + width)
}

pub fn read_varint(input: &[u8], start: i64, end: i64) -> WireResult<u64> {
    let bytes = span(input, start, end)?;
    let (value, width) = varint(bytes)?;
    if width != bytes.len() {
        return Err("invalid protobuf varint extent");
    }
    Ok(value)
}

pub fn read_fixed32(input: &[u8], start: i64, end: i64) -> WireResult<u32> {
    let bytes = span(input, start, end)?
        .try_into()
        .map_err(|_| "invalid protobuf fixed32 extent")?;
    Ok(u32::from_le_bytes(bytes))
}

pub fn read_fixed64(input: &[u8], start: i64, end: i64) -> WireResult<u64> {
    let bytes = span(input, start, end)?
        .try_into()
        .map_err(|_| "invalid protobuf fixed64 extent")?;
    Ok(u64::from_le_bytes(bytes))
}

pub fn zigzag_encode(value: i64) -> u64 {
    ((value as u64) << 1) ^ ((value >> 63) as u64)
}

pub fn zigzag_decode(value: u64) -> i64 {
    (value >> 1) as i64 ^ -((value & 1) as i64)
}

/// A canonical varint, with bounded stack storage even for the full u64 range.
fn varint_bytes(mut value: u64) -> ([u8; 10], usize) {
    let mut bytes = [0; 10];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            return (bytes, index + 1);
        }
        *byte |= 0x80;
    }
    unreachable!("a u64 always terminates in ten varint bytes")
}

pub fn encode_varint_value(value: u64) -> Vec<u8> {
    let (bytes, len) = varint_bytes(value);
    bytes[..len].to_vec()
}

fn encode_field(
    number: i64,
    wire_type: u8,
    payload: &[u8],
    max_output: i64,
) -> WireResult<Vec<u8>> {
    let max_output = limit(max_output, MAX_MESSAGE_BYTES)?;
    let number = u64::try_from(number).map_err(|_| "invalid protobuf field number")?;
    let (tag, tag_len) = varint_bytes(key(number, wire_type)?);
    let (length_prefix, prefix_len) = if wire_type == 2 {
        // Reject oversized input before computing or reserving output.
        if payload.len() > max_output {
            return Err("protobuf output limit exceeded");
        }
        varint_bytes(payload.len() as u64)
    } else {
        ([0; 10], 0)
    };
    let total = tag_len
        .checked_add(prefix_len)
        .and_then(|n| n.checked_add(payload.len()))
        .filter(|&n| n <= max_output)
        .ok_or("protobuf output limit exceeded")?;
    let mut result = Vec::with_capacity(total);
    result.extend_from_slice(&tag[..tag_len]);
    result.extend_from_slice(&length_prefix[..prefix_len]);
    result.extend_from_slice(payload);
    Ok(result)
}

pub fn encode_varint(number: i64, value: u64, max_output: i64) -> WireResult<Vec<u8>> {
    let (payload, len) = varint_bytes(value);
    encode_field(number, 0, &payload[..len], max_output)
}

pub fn encode_fixed32(number: i64, value: u64, max_output: i64) -> WireResult<Vec<u8>> {
    let value = u32::try_from(value).map_err(|_| "protobuf fixed32 value out of range")?;
    encode_field(number, 5, &value.to_le_bytes(), max_output)
}

pub fn encode_fixed64(number: i64, value: u64, max_output: i64) -> WireResult<Vec<u8>> {
    encode_field(number, 1, &value.to_le_bytes(), max_output)
}

pub fn encode_bytes(number: i64, payload: &[u8], max_output: i64) -> WireResult<Vec<u8>> {
    encode_field(number, 2, payload, max_output)
}

#[cfg(test)]
mod tests;
