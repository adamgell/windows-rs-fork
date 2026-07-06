# windows-clang

> Generates RDL from C/C++ headers using libclang.

- 📦 [crates.io](https://crates.io/crates/windows-clang)
- 📖 [docs.rs](https://docs.rs/windows-clang)
- 🚀 [Getting started](../../crates/libs/clang/readme.md)
- 📁 [Source](https://github.com/microsoft/windows-rs/tree/master/crates/libs/clang)

`windows-clang` is the header-facing front end of the Win32 metadata pipeline. It
parses C/C++ headers with **libclang** and emits **RDL** (Rust Definition
Language) — the text format that [`windows-rdl`](windows-rdl.md) compiles into
ECMA-335 `.winmd` metadata. The full pipeline is:

```text
headers ──(windows-clang)──▶ .rdl ──(windows-rdl)──▶ .winmd ──(windows-bindgen)──▶ bindings.rs
```

It exists because some Windows APIs ship only as C/C++ headers with no metadata of
their own. Rather than hand-author RDL, `windows-clang` recovers types, functions,
constants, enums, structs/unions, callbacks, and COM interfaces directly from the
headers — faithfully preserving SAL annotations, calling conventions, and the
symbol → DLL mapping recovered from the SDK import libraries.

## Relationship to windows-rdl

`windows-clang` **depends on** `windows-rdl` — it is a *producer* of RDL text and
reuses the reader-side crate's building blocks:

- `windows_rdl::emit` — the RDL-emission primitives (`write_ident`, `write_type`,
  `write_value`, `uuid_to_u128_literal`) shared with the winmd → RDL writer, so the
  scraper and the writer spell identical RDL.
- `windows_rdl::formatter` — pretty-prints the emitted RDL.
- `windows_rdl::implib` — the COFF import-library reader that supplies the faithful
  function → DLL mapping headers don't carry.
- `windows_rdl::Error`, `expand_input_paths`, `write_to_file` — shared plumbing.

The dependency is one-way: `windows-rdl`'s reader/writer never call into clang, so
crates that only compile or emit RDL (`tool_reactor`, `test_rdl`, `test_metadata`,
`test_bindgen`, `test_win32_metadata`, …) build without pulling in `clang-sys` or
libclang.

## Getting started

Add `windows-clang` as a build dependency (it is run from a codegen tool, not
shipped at runtime):

```toml
[build-dependencies]
windows-clang = "0.0.0"
```

Point `clang()` at one or more headers and write the resulting per-header RDL. Each
header is parsed as its own translation unit — only its own top-level declarations
are emitted, not the things it `#include`s — so list every header you need as a
separate `input`, and pass a reference `.winmd` so cross-header type references
resolve:

```rust,no_run
windows_clang::clang()
    .args(["-x", "c++", "--target=x86_64-pc-windows-msvc"])
    .input("Example.h")
    .input("crates/libs/bindgen/default/Windows.Win32.winmd")
    .output("example.rdl")
    .namespace("Example")
    .library("Example.dll")
    .write()
    .unwrap();
```

`clang_version()` returns the loaded libclang's version string; the tooling pins a
specific libclang release so the scrape is deterministic (see `tool_win32`).

## Consumers

- `tool_win32` — scrapes the Windows SDK headers into
  `crates/libs/bindgen/default/Windows.Win32.winmd` (the in-house Win32 metadata
  that backs `windows-bindgen`'s bundled `"default"` bindings).
- `tool_wdk` — scrapes WDK-only symbols (e.g. `RtlGetVersion`) into
  `crates/libs/bindgen/default/Windows.Wdk.winmd`.
- `tool_webview` — scrapes the WebView2 headers into `WebView2.rdl`.
- `test_clang` — golden fixtures that pin the header → RDL behavior.

## Internals

The scraper is organized by declaration kind: `cx` wraps `clang-sys` (the AST
cursor/translation-unit types), `canon` holds the faithful → canonical type
remaps, and per-kind modules (`r#enum`, `r#struct`, `r#const`, `r#fn`, `callback`,
`interface`, `typedef`, `field`, `annotation`) parse a cursor and emit RDL. The
`collector` accumulates items per namespace; `item` dispatches emission. Header
partitioning routes each declaration back to its defining header so the output is a
per-header `<stem>.rdl` file set.

Because `windows-clang` reuses `windows_rdl::emit`, the RDL it produces is spelled
identically to the RDL the winmd → RDL writer produces — the round-trip
`headers → RDL → winmd → RDL` converges, which the golden tests enforce.

## Toolchain provisioning

The `provision` module fetches the pinned libclang and NuGet packages the scrapers
depend on, so a fresh checkout regenerates without a manual `pip install` /
`nuget restore`. It is shared by every consumer (`tool_win32`, `tool_wdk`, …) rather
than duplicated per tool:

- `ensure_libclang()` — respects an explicit `LIBCLANG_PATH`; otherwise downloads the
  pinned host-arch `libclang` wheel and points `LIBCLANG_PATH` at it. Call it once at
  the start of `main`, before the first libclang load.
- `assert_libclang_version()` — fails fast if the loaded libclang does not match the
  pinned `LIBCLANG_VERSION` (clang's capture behavior drifts across versions).
- `clang_resource_dir()` — resolves a `-resource-dir` of version-matched builtin
  headers (needed only for the non-x64 arch passes), fetching them on first use.
- `nuget_package(id, version)` — resolves a restored NuGet package (global-cache or
  flat `packages.config` layout), fetching the pinned nupkg from nuget.org on a miss.
  The SDK/WDK version pins stay in each tool since they diverge.

The download cache is keyed by version under `target/windows-clang/`, so all tools
share one libclang wheel and one resource-header extract.
