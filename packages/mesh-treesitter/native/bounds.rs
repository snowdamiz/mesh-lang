//! Dependency-free caps and output budget. The bounds are inclusive.

use std::io::{self, Write};
use std::time::{Duration, Instant};

pub const MAX_INPUT: usize = 1024 * 1024;
pub const MAX_DEPTH: usize = 512;
pub const MAX_NODES: usize = 100_000;
pub const MAX_OUTPUT: usize = 8 * 1024 * 1024;
pub const MAX_TIMEOUT_MS: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    InvalidLanguage,
    InvalidLimits,
    InvalidInput,
    InvalidUtf8,
    InputLimit,
    DepthLimit,
    NodeLimit,
    OutputLimit,
    Deadline,
    Grammar,
    NativeFailure,
}

impl Error {
    pub const fn code(self) -> &'static str {
        match self {
            Self::InvalidLanguage => "invalid_language",
            Self::InvalidLimits => "invalid_limits",
            Self::InvalidInput => "invalid_input",
            Self::InvalidUtf8 => "invalid_utf8",
            Self::InputLimit => "input_limit",
            Self::DepthLimit => "depth_limit",
            Self::NodeLimit => "node_limit",
            Self::OutputLimit => "output_limit",
            Self::Deadline => "deadline",
            Self::Grammar => "grammar_unavailable",
            Self::NativeFailure => "native_failure",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub(crate) input: usize,
    pub(crate) depth: usize,
    pub(crate) nodes: usize,
    pub(crate) output: usize,
    pub(crate) timeout: Duration,
}

impl Limits {
    pub fn checked(
        input: i64,
        depth: i64,
        nodes: i64,
        output: i64,
        timeout_ms: i64,
    ) -> Result<Self, Error> {
        fn cap(value: i64, hard_max: usize, min: usize) -> Result<usize, Error> {
            let n = usize::try_from(value).map_err(|_| Error::InvalidLimits)?;
            if n < min || n > hard_max {
                return Err(Error::InvalidLimits);
            }
            Ok(n)
        }
        Ok(Self {
            input: cap(input, MAX_INPUT, 0)?,
            depth: cap(depth, MAX_DEPTH, 1)?,
            nodes: cap(nodes, MAX_NODES, 1)?,
            output: cap(output, MAX_OUTPUT, 1)?,
            timeout: Duration::from_millis(cap(timeout_ms, MAX_TIMEOUT_MS as usize, 1)? as u64),
        })
    }

    pub(crate) fn check_input(self, len: usize) -> Result<(), Error> {
        if len <= self.input {
            Ok(())
        } else {
            Err(Error::InputLimit)
        }
    }

    pub(crate) fn check_node(self, depth: usize, index: usize) -> Result<(), Error> {
        if depth > self.depth {
            return Err(Error::DepthLimit);
        }
        if index >= self.nodes {
            return Err(Error::NodeLimit);
        }
        Ok(())
    }
}

/// Measure elapsed time instead of adding a duration to an Instant.
pub(crate) struct Deadline {
    started: Instant,
    timeout: Duration,
}

impl Deadline {
    pub(crate) fn new(timeout: Duration) -> Self {
        Self {
            started: Instant::now(),
            timeout,
        }
    }

    pub(crate) fn expired(&self) -> bool {
        self.started.elapsed() >= self.timeout
    }

    pub(crate) fn check(&self) -> Result<(), Error> {
        if self.expired() {
            Err(Error::Deadline)
        } else {
            Ok(())
        }
    }
}

/// A single bounded result buffer. Each write either fits completely or fails.
/// A failed operation must discard the buffer, never return partial JSON.
pub(crate) struct Output {
    bytes: Vec<u8>,
    cap: usize,
}

impl Output {
    pub(crate) fn new(cap: usize) -> Self {
        Self {
            bytes: Vec::new(),
            cap,
        }
    }

    pub(crate) fn open_nodes(&mut self) -> Result<(), Error> {
        if self.bytes.pop() != Some(b'}') {
            return Err(Error::NativeFailure);
        }
        self.write_all(b",\"nodes\":[")
            .map_err(|_| Error::OutputLimit)
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

impl Write for Output {
    fn write(&mut self, chunk: &[u8]) -> io::Result<usize> {
        if chunk.len() > self.cap - self.bytes.len() {
            return Err(io::Error::other("output_limit"));
        }
        // Do not request additional logical capacity beyond the output cap.
        if self.bytes.capacity() - self.bytes.len() < chunk.len() {
            let required = self.bytes.len() + chunk.len();
            let next = required.max(self.bytes.capacity().saturating_mul(2).min(self.cap));
            self.bytes.reserve_exact(next - self.bytes.len());
        }
        self.bytes.extend_from_slice(chunk);
        Ok(chunk.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inclusive_hard_caps_and_signed_validation() {
        let limits = Limits::checked(
            MAX_INPUT as i64,
            MAX_DEPTH as i64,
            MAX_NODES as i64,
            MAX_OUTPUT as i64,
            MAX_TIMEOUT_MS as i64,
        )
        .unwrap();
        assert_eq!(limits.check_input(MAX_INPUT), Ok(()));
        assert_eq!(limits.output, MAX_OUTPUT);
        assert_eq!(limits.check_input(MAX_INPUT + 1), Err(Error::InputLimit));
        assert_eq!(limits.check_node(MAX_DEPTH, MAX_NODES - 1), Ok(()));
        assert_eq!(limits.check_node(MAX_DEPTH + 1, 0), Err(Error::DepthLimit));
        assert_eq!(limits.check_node(1, MAX_NODES), Err(Error::NodeLimit));
        assert_eq!(limits.timeout.as_millis(), MAX_TIMEOUT_MS as u128);
        for values in [
            [-1, 1, 1, 1, 1],
            [MAX_INPUT as i64 + 1, 1, 1, 1, 1],
            [0, 0, 1, 1, 1],
            [0, MAX_DEPTH as i64 + 1, 1, 1, 1],
            [0, 1, 0, 1, 1],
            [0, 1, MAX_NODES as i64 + 1, 1, 1],
            [0, 1, 1, 0, 1],
            [0, 1, 1, MAX_OUTPUT as i64 + 1, 1],
            [0, 1, 1, 1, 0],
            [0, 1, 1, 1, MAX_TIMEOUT_MS as i64 + 1],
            [i64::MAX, 1, 1, 1, 1],
        ] {
            let [a, b, c, d, e] = values;
            assert!(matches!(
                Limits::checked(a, b, c, d, e),
                Err(Error::InvalidLimits)
            ));
        }
        assert!(Limits::checked(0, 1, 1, 1, 1).is_ok());
    }

    #[test]
    fn output_never_exceeds_cap_and_refusal_does_not_append() {
        for cap in 1..=256 {
            let mut out = Output::new(cap);
            for n in 0..cap {
                assert_eq!(out.write(&[b'x']).unwrap(), 1);
                assert_eq!(out.bytes.len(), n + 1);
            }
            assert!(out.write(b"y").is_err());
            assert_eq!(out.write(b"").unwrap(), 0);
            assert_eq!(out.finish(), vec![b'x'; cap]);
        }
        let mut out = Output::new(5);
        out.write_all(b"ab").unwrap();
        assert!(out.write_all(b"cdef").is_err());
        out.write_all(b"cde").unwrap();
        assert_eq!(out.finish(), b"abcde");
    }

    #[test]
    fn header_and_suffix_count_against_the_same_output_cap() {
        let header = b"{\"schema\":1}";
        let encoded = b"{\"schema\":1,\"nodes\":[]}";
        let mut exact = Output::new(encoded.len());
        exact.write_all(header).unwrap();
        exact.open_nodes().unwrap();
        exact.write_all(b"]}").unwrap();
        assert_eq!(exact.finish(), encoded);
        let mut short = Output::new(encoded.len() - 1);
        short.write_all(header).unwrap();
        short.open_nodes().unwrap();
        assert!(short.write_all(b"]}").is_err());
    }

    #[test]
    fn already_elapsed_deadline_is_refused() {
        let deadline = Deadline::new(Duration::ZERO);
        assert!(deadline.expired());
        assert_eq!(deadline.check(), Err(Error::Deadline));
        // No timing-dependent success expectation on a loaded CI host.
    }
}
