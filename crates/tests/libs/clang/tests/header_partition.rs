#![cfg(target_pointer_width = "64")]

// Per-header partitioning end-to-end test.
//
// `a.h` and `b.h` both `#include "shared.inl"`. With `write_by_header` the canonical
// RDL is partitioned by each declaration's *defining header*, with no reference winmd,
// header filter, or claims:
//   * `shared.inl` → `Test.Shared`: owns the opaque handle `HFOO` and the pointer
//     alias `PSHARED` (every type defined there lands here, exactly once).
//   * `a.h` → `Test.A`: `AThing(PSHARED)` — resolves `PSHARED` to `Test.Shared`.
//   * `b.h` → `Test.B`: `BThing(HFOO, PSHARED)` — both resolve to `Test.Shared`.
//
// This is the faithful, source-expressed partitioning that replaced the editorial
// namespace machinery: ownership and cross-references both come from the clang
// cursor's defining header.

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

    // The shared header owns both shared types, emitted exactly once.
    assert!(
        shared.contains("type HFOO = *mut void"),
        "Shared.rdl:\n{shared}"
    );
    assert!(shared.contains("type PSHARED"), "Shared.rdl:\n{shared}");

    // The function partitions never re-emit the shared types.
    assert!(!a.contains("type HFOO"), "A.rdl:\n{a}");
    assert!(!a.contains("type PSHARED"), "A.rdl:\n{a}");
    assert!(!b.contains("type HFOO"), "B.rdl:\n{b}");
    assert!(!b.contains("type PSHARED"), "B.rdl:\n{b}");

    // The functions are emitted in their own header partitions.
    assert!(a.contains("fn AThing"), "A.rdl:\n{a}");
    assert!(b.contains("fn BThing"), "B.rdl:\n{b}");

    // Cross-header references resolve to the shared partition.
    assert!(a.contains("Shared::PSHARED"), "A.rdl:\n{a}");
    assert!(b.contains("Shared::HFOO"), "B.rdl:\n{b}");
    assert!(b.contains("Shared::PSHARED"), "B.rdl:\n{b}");

    // A scalar typedef stays faithful in per-header mode: emitted as a named type in
    // its defining header and referenced by name, never collapsed to the primitive.
    assert!(
        shared.contains("type LRESULT = i32"),
        "Shared.rdl:\n{shared}"
    );
    assert!(b.contains("-> super::Shared::LRESULT"), "B.rdl:\n{b}");
    assert!(!b.contains("type LRESULT"), "B.rdl:\n{b}");
}
