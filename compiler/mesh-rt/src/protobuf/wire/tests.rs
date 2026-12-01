use super::*;

#[test]
fn canonical_varint_roundtrip_at_every_width_boundary() {
    let mut values = vec![0, 1, u64::MAX];
    for shift in 1..64 {
        let bit = 1u64 << shift;
        values.extend([bit - 1, bit, bit + 1]);
    }
    for value in values {
        let bytes = encode_varint_value(value);
        assert!((1..=10).contains(&bytes.len()));
        assert!(bytes[..bytes.len() - 1].iter().all(|&b| b >= 128));
        assert!(bytes.last().unwrap() < &128);
        if bytes.len() > 1 {
            assert_ne!(bytes.last(), Some(&0));
        }
        assert_eq!(read_varint(&bytes, 0, bytes.len() as i64), Ok(value));
        assert_eq!(varint_end(&bytes, 0, bytes.len() as i64), Ok(bytes.len()));
    }
    assert_eq!(encode_varint_value(150), [0x96, 0x01]);
    assert_eq!(
        encode_varint_value(u64::MAX),
        [255, 255, 255, 255, 255, 255, 255, 255, 255, 1]
    );
    assert_eq!(read_varint(&[0x80, 0], 0, 2), Ok(0));
}

#[test]
fn zigzag_is_inverse_at_signed_boundaries() {
    for n in [i64::MIN, i64::MIN + 1, -150, -2, -1, 0, 1, 2, 150, i64::MAX] {
        assert_eq!(zigzag_decode(zigzag_encode(n)), n);
    }
    assert_eq!(zigzag_encode(-1), 1);
    assert_eq!(zigzag_encode(1), 2);
    assert_eq!(zigzag_encode(i64::MIN), u64::MAX);
}

#[test]
fn ordinary_nested_record_wire_fixture() {
    // message Reading { uint64 id = 1; string title = 2; fixed32 count = 3;
    //   double ratio = 4; ReadingDetail detail = 5; repeated uint64 samples = 6; }
    // message ReadingDetail { sint64 delta = 1; }
    // Field 7 is unknown to the example schema and is skipped.
    let fixture = [
        0x08, 0x96, 0x01, 0x12, 0x05, b'c', b'a', b'f', 0xc3, 0xa9, 0x1d, 0x78, 0x56, 0x34, 0x12,
        0x21, 0, 0, 0, 0, 0, 0, 0x04, 0x40, 0x2a, 0x02, 0x08, 0x0d, 0x32, 0x03, 0x01, 0xac, 0x02,
        0x38, 0x01,
    ];
    let end = fixture.len() as i64;
    assert_eq!(validate(&fixture, 0, end, 7, 8), Ok(7));
    let mut cursor = 0;
    let mut fields = Vec::new();
    while cursor < fixture.len() {
        let field = next_field(&fixture, cursor as i64, end, 8).unwrap();
        assert!(cursor < field.end && field.payload_start <= field.end);
        cursor = field.end;
        fields.push(field);
    }
    assert_eq!(
        fields
            .iter()
            .map(|f| (f.number, f.wire_type, f.payload_start, f.end))
            .collect::<Vec<_>>(),
        [
            (1, 0, 1, 3),
            (2, 2, 5, 10),
            (3, 5, 11, 15),
            (4, 1, 16, 24),
            (5, 2, 26, 28),
            (6, 2, 30, 33),
            (7, 0, 34, 35)
        ]
    );
    assert_eq!(read_varint(&fixture, 1, 3), Ok(150));
    assert_eq!(&fixture[5..10], "café".as_bytes());
    assert_eq!(read_fixed32(&fixture, 11, 15), Ok(0x12345678));
    assert_eq!(read_fixed64(&fixture, 16, 24).map(f64::from_bits), Ok(2.5));
    assert_eq!(validate(&fixture, 26, 28, 1, 1), Ok(1));
    let detail = next_field(&fixture, 26, 28, 1).unwrap();
    assert_eq!(detail.payload_start, 27);
    assert_eq!(read_varint(&fixture, 27, 28).map(zigzag_decode), Ok(-7));
    assert_eq!(varint_end(&fixture, 30, 33), Ok(31));
    assert_eq!(varint_end(&fixture, 31, 33), Ok(33));
    assert_eq!(read_varint(&fixture, 31, 33), Ok(300));
    let packed = [encode_varint_value(1), encode_varint_value(300)].concat();
    let encoded = [
        encode_varint(1, 150, 3).unwrap(),
        encode_bytes(2, "café".as_bytes(), 7).unwrap(),
        encode_fixed32(3, 0x12345678, 5).unwrap(),
        encode_fixed64(4, 2.5f64.to_bits(), 9).unwrap(),
        encode_bytes(5, &encode_varint(1, zigzag_encode(-7), 2).unwrap(), 4).unwrap(),
        encode_bytes(6, &packed, 5).unwrap(),
        encode_varint(7, 1, 2).unwrap(),
    ]
    .concat();
    assert_eq!(encoded, fixture);
}

#[test]
fn range_and_extent_errors_are_local_to_the_selected_span() {
    let bytes = [0x12, 0x02, b'a', b'b', 0x08, 1];
    for (start, end) in [(-1, 2), (2, 1), (0, 7), (0, -1), (i64::MAX, i64::MAX)] {
        assert_eq!(
            next_field(&bytes, start, end, 8),
            Err("invalid protobuf range")
        );
        assert_eq!(
            validate(&bytes, start, end, 1, 8),
            Err("invalid protobuf range")
        );
    }
    assert_eq!(
        next_field(&bytes, 0, 3, 8),
        Err("truncated protobuf payload")
    );
    assert_eq!(
        next_field(&bytes, 0, 1, 8),
        Err("truncated protobuf varint")
    );
    assert_eq!(
        next_field(&bytes, 6, 6, 8),
        Err("truncated protobuf varint")
    );
    assert_eq!(next_field(&bytes, 4, 6, 1).unwrap().end, 6);
    assert_eq!(
        read_varint(&[0x96, 0x01, 0], 0, 3),
        Err("invalid protobuf varint extent")
    );
    assert_eq!(
        read_varint(&[0x96, 0x01], 0, 1),
        Err("truncated protobuf varint")
    );
    assert_eq!(
        read_fixed32(&bytes, 0, 3),
        Err("invalid protobuf fixed32 extent")
    );
    assert_eq!(
        read_fixed64(&[0; 9], 0, 9),
        Err("invalid protobuf fixed64 extent")
    );
}

#[test]
fn refuses_invalid_keys_wire_types_and_truncated_scalars() {
    assert_eq!(
        next_field(&[0, 1], 0, 2, 16),
        Err("invalid protobuf field number")
    );
    let too_high = encode_varint_value((MAX_FIELD_NUMBER + 1) << 3);
    assert_eq!(
        next_field(&too_high, 0, too_high.len() as i64, 16),
        Err("invalid protobuf field number")
    );
    for kind in [3, 4, 6, 7] {
        assert_eq!(
            next_field(&[8 | kind], 0, 1, 16),
            Err("unsupported protobuf wire type")
        );
    }
    assert_eq!(
        next_field(&[0x0d, 1, 2, 3], 0, 4, 16),
        Err("truncated protobuf payload")
    );
    assert_eq!(
        next_field(&[0x09, 1, 2, 3, 4, 5, 6, 7], 0, 8, 16),
        Err("truncated protobuf payload")
    );
    assert_eq!(
        read_varint(&[0x80; 9], 0, 9),
        Err("truncated protobuf varint")
    );
    assert_eq!(
        read_varint(&[0x80; 10], 0, 10),
        Err("protobuf varint overflow")
    );
    let mut too_wide = [0x80; 10];
    too_wide[9] = 2;
    assert_eq!(
        read_varint(&too_wide, 0, 10),
        Err("protobuf varint overflow")
    );
    let mut enormous_length = vec![0x12];
    enormous_length.extend(encode_varint_value(u64::MAX));
    assert_eq!(
        next_field(&enormous_length, 0, enormous_length.len() as i64, 16),
        Err("protobuf payload limit exceeded")
    );
}

#[test]
fn exact_limit_accounting_including_headers_empty_payload_and_field_count() {
    let data = [0x0a, 0, 0x10, 0x96, 0x01];
    assert_eq!(validate(&data, 0, 0, 0, 0), Ok(0));
    assert_eq!(next_field(&data, 0, 5, 0).unwrap().end, 2);
    assert_eq!(validate(&data, 0, 5, 2, 2), Ok(2));
    assert_eq!(
        validate(&data, 0, 5, 1, 2),
        Err("protobuf field limit exceeded")
    );
    assert_eq!(
        validate(&data, 0, 5, 2, 1),
        Err("protobuf payload limit exceeded")
    );
    assert_eq!(validate(&data, 0, 0, -1, 0), Err("invalid protobuf limit"));
    assert_eq!(
        validate(&data, 0, 0, (MAX_FIELDS + 1) as i64, 0),
        Err("invalid protobuf limit")
    );
    assert_eq!(next_field(&data, 0, 5, -1), Err("invalid protobuf limit"));
    assert_eq!(
        next_field(&data, 0, 5, MAX_MESSAGE_BYTES as i64 + 1),
        Err("invalid protobuf limit")
    );
    assert_eq!(encode_bytes(1, &[], 2), Ok(vec![0x0a, 0]));
    assert_eq!(
        encode_bytes(1, &[], 1),
        Err("protobuf output limit exceeded")
    );
    assert_eq!(
        encode_bytes(1, b"abc", 5),
        Ok(vec![0x0a, 3, b'a', b'b', b'c'])
    );
    assert_eq!(
        encode_bytes(1, b"abc", 4),
        Err("protobuf output limit exceeded")
    );
    assert_eq!(encode_varint(1, 150, 3), Ok(vec![0x08, 0x96, 1]));
    assert_eq!(
        encode_varint(1, 150, 2),
        Err("protobuf output limit exceeded")
    );
    assert_eq!(
        encode_fixed32(1, u32::MAX as u64, 4),
        Err("protobuf output limit exceeded")
    );
    assert_eq!(
        encode_fixed32(1, u32::MAX as u64 + 1, 5),
        Err("protobuf fixed32 value out of range")
    );
    assert_eq!(
        encode_fixed64(1, u64::MAX, 8),
        Err("protobuf output limit exceeded")
    );
    assert_eq!(encode_fixed64(1, u64::MAX, 9).unwrap().len(), 9);
    assert_eq!(encode_varint(1, 0, -1), Err("invalid protobuf limit"));
    assert_eq!(
        encode_varint(1, 0, MAX_MESSAGE_BYTES as i64 + 1),
        Err("invalid protobuf limit")
    );
    for field in [-1, 0, (MAX_FIELD_NUMBER + 1) as i64] {
        assert_eq!(
            encode_varint(field, 0, 16),
            Err("invalid protobuf field number")
        );
    }
    let last_field = encode_varint(MAX_FIELD_NUMBER as i64, 1, 6).unwrap();
    assert_eq!(last_field.len(), 6);
    assert_eq!(
        next_field(&last_field, 0, 6, 1).unwrap().number as u64,
        MAX_FIELD_NUMBER
    );
    let block = [b'a'; 128];
    assert_eq!(
        encode_bytes(1, &block, 130),
        Err("protobuf output limit exceeded")
    );
    assert_eq!(encode_bytes(1, &block, 131).unwrap().len(), 131);
    let oversized = vec![0; MAX_MESSAGE_BYTES + 1];
    assert_eq!(
        validate(&oversized, 0, oversized.len() as i64, 0, 0),
        Err("protobuf message limit exceeded")
    );
    assert_eq!(validate(&oversized, 1, 1, 0, 0), Ok(0));
}

#[test]
fn repeated_fields_and_hard_message_boundary() {
    let repeated = [0x08, 1, 0x12, 2, b'a', 0, 0x08, 2];
    assert_eq!(validate(&repeated, 0, 8, 3, 2), Ok(3));
    // Repeated values are neither deduplicated nor reordered.
    let first = next_field(&repeated, 0, 8, 2).unwrap();
    let middle = next_field(&repeated, first.end as i64, 8, 2).unwrap();
    let last = next_field(&repeated, middle.end as i64, 8, 2).unwrap();
    assert_eq!((first.number, middle.number, last.number), (1, 2, 1));
    assert_eq!(&repeated[middle.payload_start..middle.end], &[b'a', 0]);
    assert_eq!(
        read_varint(&repeated, last.payload_start as i64, last.end as i64),
        Ok(2)
    );

    // One key byte and a four-byte length prefix are charged to the
    // complete encoded field's budget, including at the hard cap.
    let payload = vec![b'a'; MAX_MESSAGE_BYTES - 5];
    let budget = MAX_MESSAGE_BYTES as i64;
    assert_eq!(
        encode_bytes(1, &payload, budget - 1),
        Err("protobuf output limit exceeded")
    );
    let encoded = encode_bytes(1, &payload, budget).unwrap();
    assert_eq!(encoded.len(), MAX_MESSAGE_BYTES);
    assert_eq!(
        validate(&encoded, 0, budget, 1, payload.len() as i64),
        Ok(1)
    );
    assert_eq!(
        validate(&encoded, 0, budget, 1, payload.len() as i64 - 1),
        Err("protobuf payload limit exceeded")
    );
    let field = next_field(&encoded, 0, budget, payload.len() as i64).unwrap();
    assert_eq!(field.payload_start, 5);
    assert_eq!(field.end, MAX_MESSAGE_BYTES);
}
