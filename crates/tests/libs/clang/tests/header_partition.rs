#![cfg(target_pointer_width = "64")]

// Flat-namespace, per-header-file partitioning end-to-end test.
//
// `a.h` and `b.h` both `#include "shared.inl"`. With `write_by_header` the canonical
// RDL is the single flat root namespace (`Test`); each entity is emitted exactly once,
// in the file named after its defining header, and cross-header references resolve by
// bare name:
//   * `shared.inl` → `shared.rdl`: owns the opaque handle `HFOO`, the pointer alias
//     `PSHARED`, and the scalar typedef `LRESULT` (each canonically deduplicated, so the
//     copy `b.h` also sees is never re-emitted).
//   * `a.h` → `a.rdl`: `AThing(PSHARED)` — references `PSHARED` by bare name.
//   * `b.h` → `b.rdl`: `BThing(HFOO, PSHARED)` and `BReturn() -> LRESULT` — all by name.
//
// This is the faithful, source-expressed metadata that replaced the editorial namespace
// machinery: one flat namespace, ownership from the clang cursor's defining header (which
// only selects the file), and duplicates weeded out by USR.

fn read(dir: &str, leaf: &str) -> String {
    std::fs::read_to_string(format!("{dir}/{leaf}.rdl")).unwrap()
}

#[test]
fn partition_by_defining_header() {
    let scratch = format!("{}/header_partition", env!("OUT_DIR"));
    std::fs::create_dir_all(&scratch).unwrap();

    let mut clang = windows_rdl::clang();
    clang
        .args([
            "-x",
            "c++",
            "--target=x86_64-pc-windows-msvc",
            "-fms-extensions",
        ])
        .library("test.dll")
        .input("partition_input/a.h")
        .input("partition_input/b.h");

    clang.write_by_header("Test", &[], &scratch).unwrap();

    let shared = read(&scratch, "shared");
    let a = read(&scratch, "a");
    let b = read(&scratch, "b");

    // Every file emits the single flat root namespace.
    assert!(shared.contains("mod Test {"), "shared.rdl:\n{shared}");
    assert!(a.contains("mod Test {"), "a.rdl:\n{a}");

    // The shared header owns all shared types, emitted exactly once.
    assert!(
        shared.contains("type HFOO = *mut void"),
        "shared.rdl:\n{shared}"
    );
    assert!(shared.contains("type PSHARED"), "shared.rdl:\n{shared}");

    // The function files never re-emit the shared types (canonical dedup).
    assert!(!a.contains("type HFOO"), "a.rdl:\n{a}");
    assert!(!a.contains("type PSHARED"), "a.rdl:\n{a}");
    assert!(!b.contains("type HFOO"), "b.rdl:\n{b}");
    assert!(!b.contains("type PSHARED"), "b.rdl:\n{b}");

    // The functions are emitted in their own header files.
    assert!(a.contains("fn AThing"), "a.rdl:\n{a}");
    assert!(b.contains("fn BThing"), "b.rdl:\n{b}");

    // Cross-header references resolve by bare name in the flat namespace — never a
    // `super::<Header>::` qualified path.
    assert!(a.contains("PSHARED"), "a.rdl:\n{a}");
    assert!(b.contains("HFOO"), "b.rdl:\n{b}");
    assert!(!a.contains("super::"), "a.rdl:\n{a}");
    assert!(!b.contains("super::"), "b.rdl:\n{b}");

    // A scalar typedef stays faithful: emitted as a named type in its defining header
    // and referenced by bare name, never collapsed to the primitive nor re-emitted.
    assert!(
        shared.contains("type LRESULT = i32"),
        "shared.rdl:\n{shared}"
    );
    assert!(b.contains("-> LRESULT"), "b.rdl:\n{b}");
    assert!(!b.contains("type LRESULT"), "b.rdl:\n{b}");

    // Pointer-sized ABI typedefs are emitted architecture-neutral: the base
    // `ULONG_PTR` becomes `usize` (not the `u64` its canonical 64-bit integer would
    // suggest), while the chained `SIZE_T` keeps its faithful `= ULONG_PTR` alias and
    // is referenced by bare name.
    assert!(
        shared.contains("type ULONG_PTR = usize"),
        "shared.rdl:\n{shared}"
    );
    assert!(
        shared.contains("type SIZE_T = ULONG_PTR"),
        "shared.rdl:\n{shared}"
    );
    assert!(b.contains("SIZE_T"), "b.rdl:\n{b}");
    assert!(!b.contains("type SIZE_T"), "b.rdl:\n{b}");
}
