#![no_main]

use libfuzzer_sys::fuzz_target;
use mesh_treesitter::{parse, Error, Language, Limits};
use serde_json::Value;

fuzz_target!(|data: &[u8]| {
    let Some((&selector, source)) = data.split_first() else {
        return;
    };
    if source.len() > 4096 {
        return;
    }
    let language = Language::from_code(i64::from(selector % 5)).unwrap();
    let limits = Limits::checked(4096, 128, 4096, 524_288, 1000).unwrap();
    match parse(source, language, limits) {
        Ok(output) => {
            assert!(output.len() <= 524_288);
            assert!(std::str::from_utf8(source).is_ok());
            let json: Value = serde_json::from_slice(&output).unwrap();
            assert_eq!(json["language"], language.name());
            assert_eq!(json["source_bytes"].as_u64().unwrap(), source.len() as u64);
            let nodes = json["nodes"].as_array().unwrap();
            assert!(!nodes.is_empty() && nodes.len() <= 4096);
            assert!(nodes[0]["parent"].is_null());
            let mut depths = vec![1usize];
            for (index, node) in nodes.iter().enumerate() {
                let start = node["start_byte"].as_u64().unwrap();
                let end = node["end_byte"].as_u64().unwrap();
                assert!(start <= end && end <= source.len() as u64);
                if index > 0 {
                    let parent = node["parent"].as_u64().unwrap() as usize;
                    assert!(parent < index);
                    assert!(nodes[parent]["start_byte"].as_u64().unwrap() <= start);
                    assert!(end <= nodes[parent]["end_byte"].as_u64().unwrap());
                    depths.push(depths[parent] + 1);
                    assert!(depths[index] <= 128);
                }
            }
        }
        Err(
            Error::InvalidUtf8
            | Error::DepthLimit
            | Error::NodeLimit
            | Error::OutputLimit
            | Error::Deadline,
        ) => {}
        Err(other) => panic!("unexpected parser failure: {}", other.code()),
    }
});
