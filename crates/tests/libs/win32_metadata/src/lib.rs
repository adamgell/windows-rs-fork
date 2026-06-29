#![allow(
    dead_code,
    non_snake_case,
    non_camel_case_types,
    non_upper_case_globals,
    clippy::upper_case_acronyms,
    clippy::missing_transmute_annotations
)]

// Compile-check the bindings generated from the in-house `metadata/win32` corpus.
// The module is produced by `build.rs` from `expected/slice.rs`, which the
// `tests/win32.rs` harness regenerates.
include!(concat!(env!("OUT_DIR"), "/compile_fixtures.rs"));

// #3761: CONTEXT layout/alignment correctness. The committed corpus is x64, so the
// generated slice is x64; on x86_64 CONTEXT must be 1232 bytes / align 16 (the
// alignment inherited from its M128A members). These asserts fail to compile if a
// scrape regression drops M128A's `align(16)` or mis-sizes the union.
#[cfg(target_arch = "x86_64")]
const _: () = {
    assert!(size_of::<slice::CONTEXT>() == 1232);
    assert!(align_of::<slice::CONTEXT>() == 16);
    assert!(align_of::<slice::M128A>() == 16);
};
