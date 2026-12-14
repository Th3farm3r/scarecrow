//! Helpers shared by the proof-of-work tests.

#![allow(dead_code)]

use std::path::PathBuf;

/// The path of a file in `tests/vectors`.
pub fn vector_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("vectors")
        .join(name)
}

/// The lines of a vector file, without blank lines and `#` comments.
pub fn vector_lines(name: &str) -> Vec<String> {
    let text = std::fs::read_to_string(vector_path(name)).expect("read a vector file");
    text.lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

/// Decodes hex. A lone `-` is the empty byte string.
pub fn hex(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    assert!(text.len().is_multiple_of(2), "hex text has an odd length");
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).expect("a hex digit pair"))
        .collect()
}

/// One RandomX vector: a name, a key, an input and the expected hash.
pub struct RandomxVector {
    pub name: String,
    pub key: Vec<u8>,
    pub input: Vec<u8>,
    pub hash: [u8; 32],
}

/// Reads a file of RandomX vectors.
pub fn randomx_vectors(name: &str) -> Vec<RandomxVector> {
    vector_lines(name)
        .iter()
        .map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            assert_eq!(fields.len(), 4, "a vector line has four fields");
            RandomxVector {
                name: fields[0].to_owned(),
                key: hex(fields[1]),
                input: hex(fields[2]),
                hash: hex(fields[3]).try_into().expect("a 32-byte hash"),
            }
        })
        .collect()
}
