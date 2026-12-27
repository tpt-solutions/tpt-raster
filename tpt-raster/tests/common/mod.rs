// SPDX-License-Identifier: MIT OR Apache-2.0
//! Local test helpers. These were previously stub-crate functions; the real
//! `tpt-testkit` golden API is fixture-file based, so byte comparison is kept
//! here, in the test tree only.
#![allow(dead_code)]

use std::time::{Duration, Instant};

/// Panics with the first differing byte if `actual != expected`.
pub fn assert_bytes_eq(actual: &[u8], expected: &[u8]) {
    assert_eq!(actual.len(), expected.len(), "golden length mismatch");
    if let Some(i) = actual.iter().zip(expected).position(|(a, e)| a != e) {
        panic!(
            "golden mismatch at byte {i}: actual {:#04x}, expected {:#04x}",
            actual[i], expected[i]
        );
    }
}

/// Runs `f` `iters` times and returns the total elapsed wall-clock time.
pub fn time_iters(iters: u32, mut f: impl FnMut()) -> Duration {
    let start = Instant::now();
    for _ in 0..iters {
        f();
    }
    start.elapsed()
}

/// The `u64`-bounded and bit-pattern helpers the pixel tests were written against.
/// The real `tpt_testkit::fuzz::Rng` takes a `usize` bound and has no `f32` helper.
pub trait RngExt {
    /// Any bit pattern as `f32`, including NaN, infinities and subnormals.
    fn next_f32_bits(&mut self) -> f32;
    /// Uniform-ish integer in `0..n`. `n` must be non-zero.
    fn below_u64(&mut self, n: u64) -> u64;
}

impl RngExt for tpt_testkit::fuzz::Rng {
    fn next_f32_bits(&mut self) -> f32 {
        f32::from_bits(self.next_u64() as u32)
    }

    fn below_u64(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
}
