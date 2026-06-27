#![cfg(target_pointer_width = "64")]

// Multi-partition end-to-end test for the in-house resolution table (roadmap B1)
// and the routing-claim mechanism.
//
// Two partitions are built from a shared set of headers in `partition_input/`:
//   * `Win.A` *claims* the shared DECLARE_HANDLE `HFOO` even though no function
//     in `a.h` references it — proving claims work through the partition driver.
//   * `Win.B` references `HFOO` (must resolve cross-namespace to `Win.A`) and the
//     shared pointer alias `PSHARED` (must stay a local typedef, never qualified).
//
// The upstream reference owns only `HFOO`, so `PSHARED` is pulled and emitted by
// *both* partitions. The single-owner rule therefore drops `PSHARED` from the
// in-house table, keeping it local — this is the regression guard for the bug
// where a shared alias emitted by several namespaces was wrongly qualified to
// whichever namespace happened to emit it first.

use windows_rdl::Partition;

fn read(dir: &str, leaf: &str) -> String {
    std::fs::read_to_string(format!("{dir}/{leaf}.rdl")).unwrap()
}

#[test]
fn partition_in_house_resolution() {
    let scratch = format!("{}/partition", env!("OUT_DIR"));
    std::fs::create_dir_all(&scratch).unwrap();

    // Compile the upstream reference (only `Win.A::HFOO`) to a winmd.
    let upstream_winmd = format!("{scratch}/upstream.winmd");
    windows_rdl::reader()
        .input("partition_input/upstream.rdl")
        .output(&upstream_winmd)
        .write()
        .unwrap();

    let partitions = vec![
        Partition {
            namespace: "Win.A".to_string(),
            headers: vec!["a.h".to_string()],
            library: "test.dll".to_string(),
            libraries: Default::default(),
            claims: vec!["HFOO".to_string()],
        },
        Partition {
            namespace: "Win.B".to_string(),
            headers: vec!["b.h".to_string()],
            library: "test.dll".to_string(),
            libraries: Default::default(),
            claims: vec![],
        },
    ];

    let mut clang = windows_rdl::clang();
    clang
        .args([
            "-x",
            "c++",
            "--target=x86_64-pc-windows-msvc",
            "-fms-extensions",
        ])
        .input("partition_input/a.h")
        .input("partition_input/b.h")
        .input(&upstream_winmd);

    clang.write_partition(&partitions, &scratch).unwrap();

    let a = read(&scratch, "A");
    let b = read(&scratch, "B");

    // A claims HFOO even though no `a.h` function references it.
    assert!(a.contains("type HFOO = *mut void"), "A.rdl:\n{a}");
    // PSHARED is pulled by AThing and emitted locally.
    assert!(a.contains("type PSHARED"), "A.rdl:\n{a}");

    // B resolves the claimed handle cross-namespace to Win.A (in-house owner).
    assert!(b.contains("A::HFOO"), "B.rdl:\n{b}");
    // B must NOT emit its own HFOO — it belongs to A.
    assert!(!b.contains("type HFOO"), "B.rdl:\n{b}");
    // PSHARED is emitted by both partitions, so the single-owner rule keeps it
    // local in B — it must never be qualified to A.
    assert!(b.contains("type PSHARED"), "B.rdl:\n{b}");
    assert!(!b.contains("A::PSHARED"), "B.rdl:\n{b}");
}
