use std::path::PathBuf;
use windows_clang::*;
use windows_rdl::*;

/// The committed, canonical WDK winmd. Like the Win32 winmd this is checked in as
/// `windows-bindgen`'s default WDK metadata (alongside the `metadata/wdk` RDL corpus)
/// so downstream `tool_bindings` filters can point `--in` at a stable in-repo winmd
/// without re-running this tool. Re-derived from the RDL on every run; treat it as
/// generated output.
const WINMD: &str = "crates/libs/bindgen/default/Windows.Wdk.winmd";

/// Where the WDK RDL snapshot is written (committed, human-reviewable). This scrape is a
/// single namespace (`Windows.Wdk`) written to one file per source header — today just
/// `wdm.rdl` for the handful of ntdll routines the WDK exposes that the user-mode SDK
/// headers do not declare (`RtlGetVersion`).
const RDL: &str = "metadata/wdk/wdm.rdl";

/// The in-house Win32 winmd, fed as a *reference* so the WDK routines' parameter and
/// return types (`OSVERSIONINFOW`, `NTSTATUS`, …) resolve to qualified
/// `Windows.Win32.*` references instead of being re-emitted here. This is the same
/// faithful metadata `tool_win32` produces.
const WIN32_WINMD: &str = "crates/libs/bindgen/default/Windows.Win32.winmd";

/// Root namespace for the scrape. The WDK surface is kept in its own namespace so it is
/// clearly separable from the user-mode Win32 API.
const NAMESPACE: &str = "Windows.Wdk";

/// Symbol allowlist. The WDK's `wdm.h` declares ~2000 functions and ~1700 types; scraping
/// the whole header would drag in the entire kernel-mode driver surface to deliver a
/// handful of routines that happen to be exported from `ntdll.dll` and are missing from the
/// user-mode SDK headers. The allowlist carves out exactly those symbols (their transitive
/// type/const closure still resolves against the Win32 reference). `RtlGetVersion` is the
/// one `windows-version` needs; add siblings here as other crates require them.
const SYMBOLS: &[&str] = &["RtlGetVersion"];

/// The DLL these routines are exported from. `ntdll.lib` records the faithful
/// symbol → DLL mapping the header does not carry.
const LIBRARY: &str = "ntdll.dll";

/// Pinned WDK version. The corpus is generated against the `Microsoft.Windows.WDK.x64`
/// NuGet package at this exact version, restored into the NuGet global cache. The WDK
/// marketing version (`10.0.26100.0`) tracks the SDK but its servicing build lags, so it
/// is pinned independently of [`SDK_VERSION`].
const WDK_VERSION: &str = "10.0.26100.6584";

/// Pinned Windows SDK version, shared with `tool_win32` (its `um`/`shared`/`ucrt` headers
/// and `ntdll.lib` complete the WDK translation unit). Must match `tool_win32`'s
/// `SDK_VERSION`.
const SDK_VERSION: &str = "10.0.26100.8249";

/// The marketing SDK folder nested inside both package `c/Include` trees.
const INCLUDE_DIR: &str = "10.0.26100.0";

/// Pinned libclang version the corpus is generated against, matching `tool_win32`. clang's
/// capture behavior drifts across versions, so it is asserted at startup.
const LIBCLANG_VERSION: &str = "18.1.1";

/// Clang arguments: parse as C++ (for `extern "C"`, `__declspec`, SAL) targeting x64.
/// The kernel-mode headers never pull `windows.h`, so `ntdef.h` errors "No Target
/// Architecture" without the arch selection macros the SDK build normally sets — define
/// them explicitly. `NTDDI_VERSION` gates the API level.
const CLANG_ARGS: &[&str] = &[
    "-x",
    "c++",
    "--target=x86_64-pc-windows-msvc",
    "-D_AMD64_",
    "-DAMD64",
    "-D_WIN64",
    "-DNTDDI_VERSION=0x0A000010",
];

/// The WDK source headers, in include order. `ntifs.h` comes *before* `wdm.h`: it defines
/// `_NTIFS_INCLUDED_` and the `PEPROCESS`/`PETHREAD` opaque typedefs first, so including it
/// second would collide with `wdm.h`'s own forward declarations of the same names.
///
/// This list drives both the translation unit (the `#include` order) and the emission
/// filter. The filter is load-bearing: the scraper only walks cursors from the main input
/// (the synthetic `#include` prelude) or from a *filtered* header, so a symbol declared in a
/// header not listed here is never reached — even with the allowlist. Add a header here (not
/// just to `SYMBOLS`) when carving out a symbol it declares.
const SOURCE_HEADERS: &[&str] = &["ntifs.h", "wdm.h"];

fn main() {
    let time = std::time::Instant::now();

    assert_libclang_version();
    let include_args = include_args();
    let ntdll_lib = sdk_lib_dir()
        .join("ntdll.lib")
        .to_string_lossy()
        .replace('\\', "/");

    if let Some(parent) = std::path::Path::new(RDL).parent() {
        std::fs::create_dir_all(parent)
            .unwrap_or_else(|e| panic!("failed to create `{}`: {e}", parent.display()));
    }

    let mut clang = clang();
    let source: String = SOURCE_HEADERS
        .iter()
        .map(|h| format!("#include <{h}>\n"))
        .collect();
    clang
        .args(CLANG_ARGS)
        .args(include_args.iter().map(String::as_str))
        .input_str(&source)
        .input(WIN32_WINMD)
        .namespace(NAMESPACE)
        .library(LIBRARY)
        .filters(SOURCE_HEADERS.iter().copied())
        .symbols(SYMBOLS.iter().copied())
        .output(RDL);

    clang
        .import_library(&ntdll_lib)
        .unwrap_or_else(|e| panic!("failed to read import library `{ntdll_lib}`: {e}"));

    clang
        .write()
        .unwrap_or_else(|e| panic!("failed to generate `{RDL}`: {e}"));

    reader()
        .input(RDL)
        .input(WIN32_WINMD)
        .output(WINMD)
        .write()
        .unwrap_or_else(|e| panic!("failed to compile `{RDL}` into `{WINMD}`: {e}"));

    println!("generated `{RDL}` and `{WINMD}` in {:?}", time.elapsed());
}

/// Asserts the loaded libclang matches the pinned [`LIBCLANG_VERSION`]; an unpinned
/// libclang silently produces a different corpus.
fn assert_libclang_version() {
    let version = clang_version().unwrap_or_else(|e| {
        panic!(
            "failed to load libclang: {e}\n\
             Install the pinned libclang and point `LIBCLANG_PATH` at it:\n  \
             pip install libclang=={LIBCLANG_VERSION}"
        )
    });
    assert!(
        version_is_pinned(&version, LIBCLANG_VERSION),
        "libclang version mismatch: the corpus is pinned to {LIBCLANG_VERSION} but the loaded \
         libclang reports `{version}`.\nPoint `LIBCLANG_PATH` at the pinned build:\n  \
         pip install libclang=={LIBCLANG_VERSION}"
    );
}

/// Returns `true` when `reported` contains `pinned` as a whole version token (bounded by
/// non-`[0-9.]`), so `18.1.1` does not spuriously match `18.1.10`.
fn version_is_pinned(reported: &str, pinned: &str) -> bool {
    reported.match_indices(pinned).any(|(i, _)| {
        let before_ok = reported[..i]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_ascii_digit() && c != '.');
        let after_ok = reported[i + pinned.len()..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_digit() && c != '.');
        before_ok && after_ok
    })
}

/// The `-isystem` include arguments: the WDK kernel-mode headers first (`km`, then the
/// WDK's own `shared`), then the shared Windows SDK headers (`shared`, `um`, `ucrt`) that
/// complete the translation unit. Order is fixed so the parse is deterministic.
fn include_args() -> Vec<String> {
    let wdk = pinned_package("microsoft.windows.wdk.x64", WDK_VERSION)
        .join("c")
        .join("Include")
        .join(INCLUDE_DIR);
    let sdk = pinned_package("microsoft.windows.sdk.cpp", SDK_VERSION)
        .join("c")
        .join("Include")
        .join(INCLUDE_DIR);
    let dirs = [
        wdk.join("km"),
        wdk.join("shared"),
        sdk.join("shared"),
        sdk.join("um"),
        sdk.join("ucrt"),
    ];
    dirs.iter()
        .flat_map(|dir| {
            [
                "-isystem".to_string(),
                dir.to_string_lossy().replace('\\', "/"),
            ]
        })
        .collect()
}

/// The pinned SDK x64 import-library directory (`ntdll.lib` lives here). The
/// function → DLL mapping is arch-invariant, so the x64 lib serves the canonical corpus.
fn sdk_lib_dir() -> PathBuf {
    pinned_package("microsoft.windows.sdk.cpp.x64", SDK_VERSION)
        .join("c")
        .join("um")
        .join("x64")
}

/// The NuGet global-packages folder: `NUGET_PACKAGES` if set, else
/// `%USERPROFILE%\.nuget\packages`.
fn nuget_root() -> PathBuf {
    if let Ok(dir) = std::env::var("NUGET_PACKAGES") {
        return PathBuf::from(dir);
    }
    let profile = std::env::var("USERPROFILE")
        .unwrap_or_else(|_| panic!("neither `NUGET_PACKAGES` nor `USERPROFILE` is set"));
    PathBuf::from(profile).join(".nuget").join("packages")
}

/// Asserts a restored package directory exists, accepting either the global-cache layout
/// (`<root>/<id>/<version>/`) or the `packages.config` flat layout
/// (`<root>/<Id>.<Version>/`), and returns its content root.
fn pinned_package(id: &str, version: &str) -> PathBuf {
    let root = nuget_root();
    let global = root.join(id).join(version);
    if global.is_dir() {
        return global;
    }
    let flat = root.join(format!("{id}.{version}"));
    if flat.is_dir() {
        return flat;
    }
    panic!(
        "pinned package `{id}` {version} is not restored under `{}`.\n\
         Restore it from `crates/tools/wdk/packages.config`:\n  \
         nuget restore crates/tools/wdk/packages.config -PackagesDirectory \"{}\"",
        root.display(),
        root.display()
    );
}
