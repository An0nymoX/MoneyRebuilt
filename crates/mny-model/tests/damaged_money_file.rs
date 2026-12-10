//! A damaged Money file is refused or read, never a crash: copies of the
//! sample file with a few random bytes changed go through `money::open`
//! (needs Money 2005's sample.mny: run with `--include-ignored`).
//!
//! A small, fixed-seed guard against regressions; the full fuzz runs (3 seeds
//! x 10,000 files) were done once with a throwaway program.

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};

use common::SAMPLE;
use mny_model::money;

/// How many damaged copies one run reads (about 4 s in a debug build).
const COPIES: usize = 300;

/// xorshift64: a fixed sequence, so a failure is reproducible.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

#[test]
#[ignore = "needs Money 2005 sample.mny"]
fn damaged_copies_of_the_sample_file_never_crash_the_reader() {
    let original = std::fs::read(SAMPLE).expect("Money 2005's sample.mny is installed");
    let mut rng = Rng(0x5EED_2026_1210);
    let mut crashes = Vec::new();
    let mut opened = 0;
    for copy in 0..COPIES {
        let mut bytes = original.clone();
        for _ in 0..1 + rng.below(64) {
            let at = rng.below(bytes.len());
            bytes[at] ^= 1 << rng.below(8);
        }
        let read = catch_unwind(AssertUnwindSafe(|| {
            if let Ok(db) = mny_jet::Database::from_bytes(bytes, None) {
                return money::open(&db).is_ok();
            }
            false
        }));
        match read {
            Ok(true) => opened += 1,
            Ok(false) => {}
            Err(_) => crashes.push(copy),
        }
    }
    assert!(crashes.is_empty(), "copies that crashed the reader: {crashes:?}");
    // Most damage lands in pages the reader still gets through.
    assert!(opened > COPIES / 2, "only {opened} of {COPIES} damaged copies opened");
}
