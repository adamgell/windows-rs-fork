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
