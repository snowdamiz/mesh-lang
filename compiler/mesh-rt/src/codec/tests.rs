use super::*;

fn formats() -> [Format; 2] {
    [Format::Gzip, Format::Zstd]
}

#[test]
fn roundtrip_and_incremental_at_every_small_chunk_size() {
    let plain = b"mesh codec: sample binary \x00\xff payload";
    for format in formats() {
        let compressed = encode(format, plain).unwrap();
        assert_eq!(
            decode(format, &compressed, plain.len() as i64),
            Ok(plain.to_vec())
        );
        for width in 1..=compressed.len() {
            let mut decoder = Decoder::new(format, plain.len() as i64).unwrap();
            let mut actual = Vec::new();
            assert!(decoder.push(&[]).unwrap().is_empty());
            for part in compressed.chunks(width) {
                actual.extend(decoder.push(part).unwrap());
            }
            assert!(decoder.push(&[]).unwrap().is_empty());
            assert_eq!(decoder.finish(), Ok(()));
            assert_eq!(actual, plain);
        }
        let empty = encode(format, b"").unwrap();
        assert_eq!(decode(format, &empty, 0), Ok(Vec::new()));
    }
}

#[test]
fn concatenation_and_limit_are_cumulative() {
    for format in formats() {
        let one = encode(format, b"hello").unwrap();
        let two = encode(format, b" world").unwrap();
        let both = [one.as_slice(), two.as_slice()].concat();
        assert_eq!(decode(format, &both, 11), Ok(b"hello world".to_vec()));
        assert_eq!(decode(format, &both, 10), Err(OUTPUT_LIMIT));
        let mut decoder = Decoder::new(format, 10).unwrap();
        assert_eq!(decoder.push(&one), Ok(b"hello".to_vec()));
        assert_eq!(decoder.push(&two), Err(OUTPUT_LIMIT));

        let mut decoder = Decoder::new(format, 11).unwrap();
        let mut actual = decoder.push(&both[..one.len() + 1]).unwrap();
        actual.extend(decoder.push(&both[one.len() + 1..]).unwrap());
        assert_eq!(decoder.finish(), Ok(()));
        assert_eq!(actual, b"hello world");
    }
}

#[test]
fn invalid_inputs_and_finalization() {
    for format in formats() {
        let encoded = encode(format, b"abc").unwrap();
        assert!(Decoder::new(format, -1).is_err());
        assert!(Decoder::new(format, MAX_OUTPUT as i64 + 1).is_err());
        assert_eq!(decode(format, &[], 3), Err(TRUNCATED));
        assert_eq!(decode(format, &encoded, 2), Err(OUTPUT_LIMIT));
        for end in 0..encoded.len() {
            assert!(decode(format, &encoded[..end], 3).is_err());
        }
        assert!(decode(format, b"not compressed", 32).is_err());
        let mut trailing = encoded.clone();
        trailing.extend_from_slice(b"suffix");
        assert!(decode(format, &trailing, 3).is_err());
        let mut decoder = Decoder::new(format, 3).unwrap();
        decoder.push(&encoded[..encoded.len() - 1]).unwrap();
        assert_eq!(decoder.finish(), Err(TRUNCATED));
    }
    let mut bad_crc = encode(Format::Gzip, b"abc").unwrap();
    let crc = bad_crc.len() - 8;
    bad_crc[crc] ^= 1;
    assert!(decode(Format::Gzip, &bad_crc, 3).is_err());
}

#[test]
fn output_spans_multiple_scratch_buffers() {
    // Ordinary bounded binary fixture with a range of byte values.
    let input: Vec<_> = (0..SCRATCH + 19).map(|n| (n % 251) as u8).collect();
    for format in formats() {
        let compressed = encode(format, &input).unwrap();
        assert_eq!(
            decode(format, &compressed, input.len() as i64),
            Ok(input.clone())
        );
        assert_eq!(
            decode(format, &compressed, input.len() as i64 - 1),
            Err(OUTPUT_LIMIT)
        );
    }
}

#[test]
fn resource_finish_failure_cleanup_and_scope_drop() {
    for format in formats() {
        crate::secret::as_test_actor(|_| {
            let input = encode(format, b"hello").unwrap();
            let handle = new_handle(format, 5).unwrap();
            assert_eq!(push_handle(handle, &input), Ok(b"hello".to_vec()));
            assert_eq!(finish_handle(handle), Ok(()));
            assert_eq!(push_handle(handle, &input), Err(INVALID_HANDLE));
            assert_eq!(finish_handle(handle), Err(INVALID_HANDLE));

            let handle = new_handle(format, 4).unwrap();
            assert_eq!(push_handle(handle, &input), Err(OUTPUT_LIMIT));
            assert_eq!(finish_handle(handle), Err(INVALID_HANDLE));

            let handle = new_handle(format, 5).unwrap();
            crate::secret::mesh_resource_destroy(handle.cast());
            crate::secret::mesh_resource_destroy(handle.cast());
            assert_eq!(finish_handle(handle), Err(INVALID_HANDLE));

            let handles: Vec<_> = (0..MAX_DECODERS)
                .map(|_| new_handle(format, 1).unwrap())
                .collect();
            assert!(new_handle(format, 1).is_err());
            for handle in handles {
                assert_eq!(finish_handle(handle), Err(TRUNCATED));
            }
            let replacement = new_handle(format, 1).unwrap();
            assert_eq!(finish_handle(replacement), Err(TRUNCATED));
            let process = crate::actor::current_process().unwrap();
            assert!(process.lock().codec_decoders.entries.is_empty());
        });
    }
}

#[test]
fn decoder_handles_are_actor_local_and_forced_exit_clears_slots() {
    use crate::actor::process::ExitReason;
    crate::secret::as_test_actor(|_| {
        let pointer = new_handle(Format::Gzip, 1).unwrap();
        let actor = crate::actor::current_process().unwrap();
        let mut foreign = Process::new(
            crate::actor::process::ProcessId::next(),
            actor.lock().priority,
        );
        assert!(!destroy_for_process(&mut foreign, pointer));
        assert!(handle_id(&foreign, pointer).is_none());

        let mut process = actor.lock();
        assert_eq!(process.codec_decoders.entries.len(), 1);
        process.mark_exited(ExitReason::Killed);
        assert!(process.codec_decoders.entries.is_empty());
    });
}

#[test]
fn normal_actor_exit_releases_live_decoders_before_process_drop() {
    use crate::actor::{process::ExitReason, scheduler::Scheduler};

    extern "C-unwind" fn leave_decoders(_args: *const u8) {
        let actor = crate::actor::current_process().unwrap();
        for format in formats() {
            let handle = new_handle(format, 5).unwrap();
            let input = encode(format, b"hello").unwrap();
            assert_eq!(push_handle(handle, &input), Ok(b"hello".to_vec()));
            // Deliberately return with a live decoder, without finish or destroy.
        }
        let process = actor.lock();
        assert_eq!(process.state, ProcessState::Running);
        assert_eq!(process.codec_decoders.entries.len(), 2);
    }

    // Let a real scheduled actor return normally. Retain its Process so
    // removing it from the table cannot hide missing exit cleanup behind
    // the final Process drop.
    let scheduler = Scheduler::new(1);
    let pid = scheduler.spawn(leave_decoders as *const u8, std::ptr::null(), 0, 1);
    let actor = scheduler.get_process(pid).unwrap();
    scheduler.signal_shutdown();
    scheduler.run();

    assert_eq!(scheduler.active_count(), 0);
    assert!(scheduler.get_process(pid).is_none());
    let process = actor.lock();
    assert_eq!(process.state, ProcessState::Exited(ExitReason::Normal));
    assert!(process.codec_decoders.entries.is_empty());
}

#[test]
fn independently_encoded_small_vectors() {
    // "hello mesh" from Python gzip.compress(mtime=0) and libzstd's encoder.
    let gzip = [
        0x1f, 0x8b, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0xff, 0xcb, 0x48, 0xcd, 0xc9, 0xc9,
        0x57, 0xc8, 0x4d, 0x2d, 0xce, 0x00, 0x00, 0xbd, 0x0c, 0x54, 0x04, 0x0a, 0x00, 0x00, 0x00,
    ];
    let zstd = [
        0x28, 0xb5, 0x2f, 0xfd, 0x20, 0x0a, 0x51, 0x00, 0x00, 0x68, 0x65, 0x6c, 0x6c, 0x6f, 0x20,
        0x6d, 0x65, 0x73, 0x68,
    ];
    for (format, compressed) in [
        (Format::Gzip, gzip.as_slice()),
        (Format::Zstd, zstd.as_slice()),
    ] {
        assert_eq!(decode(format, compressed, 10), Ok(b"hello mesh".to_vec()));
    }
}

#[test]
fn compressed_input_budget_uses_all_calls() {
    for format in formats() {
        let compressed = encode(format, b"hello").unwrap();
        let mut decoder = Decoder::new(format, 5).unwrap();
        // Shorten the internal budget instead of allocating a large fixture.
        decoder.budget.input_remaining = compressed.len() - 1;
        assert!(decoder.push(&compressed[..1]).is_ok());
        assert_eq!(decoder.push(&compressed[1..]), Err(INPUT_LIMIT));
    }
}
