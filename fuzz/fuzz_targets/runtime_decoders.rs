#![no_main]

use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use mesh_rt::dist::protocol::{ProtocolEnvelope, ProtocolHello, MAX_NEGOTIATED_FRAME_BYTES};
use mesh_rt::dist::routing::NodeLoadReport;
use mesh_rt::protobuf::wire;
use mesh_rt::ws::{is_valid_text_payload, parse_close_payload, read_frame};

fuzz_target!(|data: &[u8]| {
    let input = &data[..data.len().min(64 * 1_024)];
    mesh_rt::codec::fuzz_roundtrip(input);
    let _ = ProtocolHello::decode(input);
    let frame_limit = input
        .get(..4)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u32::from_le_bytes)
        .unwrap_or_default()
        % MAX_NEGOTIATED_FRAME_BYTES.max(1);
    let _ = ProtocolEnvelope::decode(input, frame_limit.max(64));
    let _ = NodeLoadReport::decode(input);

    let end = input.len() as i64;
    let max_payload = 1024;
    // No recursion or payload materialization. Check agreement of the flat
    // validator with the field-at-a-time cursor, including its progress.
    if let Ok(count) = wire::validate(input, 0, end, 1024, max_payload) {
        let mut cursor = 0;
        for _ in 0..count {
            let field = wire::next_field(input, cursor, end, max_payload).unwrap();
            assert!(field.payload_start as i64 > cursor);
            assert!(field.payload_start <= field.end && field.end <= input.len());
            if field.wire_type == 0 {
                wire::read_varint(input, field.payload_start as i64, field.end as i64).unwrap();
            }
            cursor = field.end as i64;
        }
        assert_eq!(cursor, end);
    }
    let _ = wire::next_field(input, 0, end, max_payload);
    let _ = wire::varint_end(input, 0, end);

    let mut word = [0; 8];
    let prefix = &input[..input.len().min(word.len())];
    word[..prefix.len()].copy_from_slice(prefix);
    let value = u64::from_le_bytes(word);
    let encoded = wire::encode_varint(1, value, 11).unwrap();
    let field = wire::next_field(&encoded, 0, encoded.len() as i64, 10).unwrap();
    assert_eq!(
        wire::read_varint(&encoded, field.payload_start as i64, field.end as i64),
        Ok(value)
    );
    let payload = &input[..input.len().min(64)];
    let encoded = wire::encode_bytes(2, payload, (2 + payload.len()) as i64).unwrap();
    let field = wire::next_field(&encoded, 0, encoded.len() as i64, 64).unwrap();
    assert_eq!(&encoded[field.payload_start..field.end], payload);
    let _ = read_frame(&mut Cursor::new(input));
    let _ = parse_close_payload(input);
    let _ = is_valid_text_payload(input);
});
