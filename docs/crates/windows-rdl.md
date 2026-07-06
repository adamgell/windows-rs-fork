# windows-rdl

> A parser for RDL (Rust Definition Language) and an ECMA-335 metadata generator.

- 📦 [crates.io](https://crates.io/crates/windows-rdl)
- 📖 [docs.rs](https://docs.rs/windows-rdl)
- 🚀 [Getting started](../../crates/libs/rdl/readme.md)
- 📁 [Source](https://github.com/microsoft/windows-rs/tree/master/crates/libs/rdl)

`windows-rdl` is the front of the metadata-authoring pipeline. It parses **RDL**
(Rust Definition Language) — a compact, Rust-like syntax for describing Windows
APIs — and compiles it into the same ECMA-335 `.winmd` metadata that
[`windows-bindgen`](windows-bindgen.md) consumes. It also runs the pipeline in
reverse (`.winmd` → canonical RDL). When an API ships only as a header and has no
metadata of its own, the companion [`windows-clang`](windows-clang.md) crate scrapes
the C/C++ headers into RDL that this crate then compiles.

Where `windows-bindgen` answers *"I have metadata, generate Rust"*,
`windows-rdl` answers *"I don't have metadata yet — produce some"*. The two are
designed to be used together: `windows-rdl` manufactures a `.winmd`, then
`windows-bindgen` turns it into `bindings.rs`.

## Getting started

Add `windows-rdl` as a build dependency (it is typically run from a small
codegen tool or `build.rs`, not shipped at runtime):

```toml
[build-dependencies]
windows-rdl = "0.3"
```

The crate exposes three builders, one per direction of the pipeline:

- `reader()` — RDL source → `.winmd` metadata.
- `writer()` — `.winmd` metadata → canonical RDL source.
- `clang()` — C/C++ headers → RDL source.

### RDL → winmd, and back

Use the `reader` to compile `.rdl` into a `.winmd`, and the `writer` to
regenerate canonical `.rdl` from a `.winmd`:

```rust,no_run
// RDL source -> winmd metadata.
windows_rdl::reader()
    .input("example.rdl")
    .output("example.winmd")
    .write()
    .unwrap();

// winmd metadata -> canonical RDL source.
windows_rdl::writer()
    .input("example.winmd")
    .output("example.rdl")
    .write()
    .unwrap();
```

RDL can reference types it does not define (for example `HRESULT` or
`Windows::Win32::System::Com::IUnknown`). Add the standard metadata as an extra
`reader` input so those references resolve — the bundled metadata lives in
`crates/libs/bindgen/default`:

```rust,no_run
windows_rdl::reader()
    .input("example.rdl")
    .input("crates/libs/bindgen/default")
    .output("example.winmd")
    .write()
    .unwrap();
```

### C/C++ headers → RDL

When an API ships only a C/C++ header, the [`windows-clang`](windows-clang.md)
crate's `clang()` parses it into RDL, which the `reader` then compiles to
metadata. Each header is parsed as its own translation unit — only its own
top-level declarations are emitted, not the things it `#include`s — so list every
header you need as a separate `input`:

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

## RDL syntax

RDL looks like a stripped-down Rust module. A top-level `mod` is a metadata
namespace, tagged `#[winrt]` or `#[win32]` to choose the type system. Attributes
map to metadata attributes, and the item keywords mirror the metadata kinds.

```text
#[win32]
mod Example {
    #[repr(i32)]
    enum Color {
        Red = 1,
        Green = 2,
        Blue = 3,
    }

    struct Point {
        x: i32,
        y: i32,
    }

    const MAX: u32 = 42;

    #[library("example.dll")]
    extern fn GetPoint() -> Point;

    #[guid(0x00000001_0002_0003_0004_000000000005)]
    interface ICustom : Windows::Win32::System::Com::IUnknown {
        fn Method(&self, value: i32) -> i32;
    }
}
```

WinRT types use the `#[winrt]` namespace flavor and add runtime-class and
property syntax:

```text
#[winrt]
mod Robotics {
    #[Activatable(1)]
    class Robot {
        IRobot,
    }

    #[ExclusiveTo(Robot)]
    interface IRobot {
        fn Speak(&self, message: String);
        Name: String;
    }
}
```

The `crates/tests/libs/rdl/input` directory has a small, focused `.rdl` file for
each construct (`struct_nested.rdl`, `enum_flags.rdl`, `delegate.rdl`,
`interface_generic.rdl`, `union.rdl`, and so on) and doubles as a syntax
reference.

## How it fits with windows-bindgen

`windows-rdl` and `windows-bindgen` are complementary halves of one pipeline:

```text
C/C++ headers ──clang()──►  .rdl  ──reader()──►  .winmd  ──bindgen()──►  bindings.rs
 (windows-rdl)                       (windows-rdl)            (windows-bindgen)
```

When metadata already exists you skip straight to `windows-bindgen`. You reach
for `windows-rdl` when you need to *create* the metadata first — either by
hand-authoring RDL for types that have no metadata, or by lifting them out of a
C/C++ header. Two in-repo tools show both shapes:

- **`tool_webview`** runs the full path. WebView2 ships only a C/C++ header, so
  `clang()` produces `WebView2.rdl`, `reader()` compiles it to `WebView2.winmd`,
  and `windows_bindgen::bindgen` turns that into the bindings for the
  [`windows-webview`](windows-webview.md) crate.
  (`crates/tools/webview/src/main.rs`.)

- **`tool_reactor`** hand-authors the small set of COM interfaces and bootstrap
  functions that the WinUI/WinAppSDK metadata omits in
  `crates/tools/reactor/src/extras.rdl`, compiles it with `reader()` alongside
  the in-house Win32 winmd (`crates/libs/bindgen/default/Windows.Win32.winmd`) into `extras.winmd`, and feeds that
  to `windows_bindgen::bindgen` together with the standard metadata to generate the
  [`windows-reactor`](windows-reactor.md) bindings.
  (`crates/tools/reactor/src/main.rs`.) The reactor filter files
  (`base.txt`/`test.txt`) use the flat `Windows::Win32::<Name>` namespace.

In both cases the `reader` is given the standard metadata as an additional input
so that references from the authored RDL (Win32 handles, `IUnknown`, structs,
and the like) resolve against the canonical definitions.

---

## Internal documentation

The remainder of this page covers how the crate is built and maintained. It is
for contributors and is **not needed to use `windows-rdl`**.

### How it's built

The RDL grammar is parsed with `syn`/`quote`/`proc-macro2`, reusing Rust's own
tokenizer so the syntax stays Rust-shaped. The `reader` lowers that syntax tree
to ECMA-335 and emits a `.winmd` through
[`windows-metadata`](windows-metadata.md); the `writer` walks metadata read back
through the same crate to regenerate canonical RDL. The `clang` path uses
`clang-sys` to parse C/C++ translation units and project their declarations into
the RDL syntax tree, so the header and reader paths converge on the same
lowering code. A `formatter` module pretty-prints generated RDL.

### Testing

Verified by the dedicated test crates `test_rdl` (RDL ↔ winmd round-trips, with
the `input/*.rdl` fixtures) and `test_clang` (header → RDL goldens under
`expected/*.rdl`), plus the `rdl_roundtrip` tool. Downstream, `test_bindgen`
covers the `.winmd` → Rust step that consumes this crate's output. Run
`cargo test -p test_rdl` and `cargo test -p test_clang`.

## The in-house Windows.Win32.winmd

`windows-rdl` is also the front of an in-repo pipeline that builds a **faithful,
in-house** `Windows.Win32.winmd` directly from the Windows SDK headers, replacing
the reference `Windows.Win32.winmd` from
[win32metadata](https://github.com/microsoft/win32metadata) for the hand-authored
library crates. The scrape (`tool_win32`) reads the SDK headers, SAL annotations,
and import libs and commits a browsable RDL snapshot under `metadata/win32/`, from
which the winmd is built. This section documents that pipeline and the small,
explicitly-tracked set of places where the scrape deviates from a literal reading
of the headers.

The migration is complete for every maintained crate. Every hand-authored library
crate that needs Win32 metadata — including `windows-reactor` — is on the in-house
winmd (see the [migration scoreboard](#migration-scoreboard) below). The only
remaining consumers of the reference winmd are the frozen monolithic `windows` /
`windows-sys` crates and the intentional parity probes.

#### Migration scoreboard

The strategic goal was to quarantine the reference win32metadata winmd so nothing
*maintained* consumes it. **That goal is now met, and the file layout makes it
explicit:** the in-house winmd *is* the bundled `default/`, and the reference
winmd has been moved out to `crates/tools/package/reference/` (see [The winmd
layout](#the-winmd-layout) below).

| Consumer | Resolves against | Status |
| --- | --- | --- |
| 13 minimal-binding crates (`core`, `result`, `strings`, `numerics`, `collections`, `reference`, `time`, `registry`, `services`, `version`, `threading`, `window`, `canvas`, `animation`) + `webview` | `default/Windows.Win32.winmd` (in-house) | ✅ in-house |
| `tool_reactor` (`windows-reactor` bindings) | `default/Windows.Win32.winmd` (in-house) | ✅ in-house |
| `windows-bindgen` bundled `"default"` bindings | `default/*.winmd` (in-house Win32/Wdk + reference WinRT) | ✅ in-house |
| `tool_package` → monolithic `windows` / `windows-sys` | `tools/package/reference/*.winmd` (explicit `--in`) | ⏹ frozen legacy (see [Frozen](#frozen-not-planned)) |
| `tool_features` (monolith feature taxonomy) | `tools/package/reference/*.winmd` | ⏹ serves the frozen monoliths |
| parity/coverage/delegate/arch probes in `test_metadata` | in-house *vs* `tools/package/reference/` | ✅ intentional comparison |

No *maintained* crate resolves against the reference winmd; only the frozen
monoliths and the deliberate parity probes still reference it, and it now lives
next to its sole consumer (`tool_package`).

#### The winmd layout

- `crates/libs/bindgen/default/Windows.winmd` — reference **WinRT** metadata (kept;
  there is no in-house WinRT scraper).
- `crates/libs/bindgen/default/Windows.Win32.winmd` — **in-house** Win32 metadata,
  written by `tool_win32`. This is what the bundled `"default"` bindings resolve to.
- `crates/libs/bindgen/default/Windows.Wdk.winmd` — **in-house** WDK metadata,
  written by `tool_wdk`.
- `crates/tools/package/reference/Windows.Win32.winmd` /
  `Windows.Wdk.winmd` — the frozen **win32metadata reference** winmd, used only by
  `tool_package`, `tool_features`, and the parity probes.

### Design principle: faithful, source-expressed metadata

The design departs deliberately from win32metadata's. win32metadata aims to be
*higher level* than the headers — it synthesizes friendly constructs (loose
constants promoted to enums, handle lifetimes, struct-size fields) encoded with a
large vocabulary of custom attributes, backed by an enormous body of hand-curated
configuration (`libMappings.rsp`, `enums.json`, `documentationMappings.rsp`, …,
tens of thousands of lines each). We reproduce **none** of that curation. The goal
is metadata *faithful to the original source* — emitting only what is **directly
expressed in the source language**:

- **SAL** — `_In_`/`_Out_`/`_Inout_`/`_opt_` (direction, optionality),
  `_In_reads_`/`_Out_writes_`/`_..._bytes_` (sizing), `_Reserved_`,
  `_COM_Outptr_`, `_Ret_*`, the `_z_` string forms.
- **`__declspec`** — `uuid(...)`, `noreturn`, `align(n)`, `dllimport`, `deprecated`.
- **Language constructs** — `const`, scoped enums, `#pragma pack` / declared
  alignment, unions, bitfield widths, `typedef`, calling conventions.
- **Header signal macros** — `DEFINE_ENUM_FLAG_OPERATORS(E)` (a genuine flags-enum
  signal, not a guess).
- **IDL attributes** (COM) — `[in]`/`[out]`/`[retval]`/`[size_is]`/`[iid_is]`/… .

Anything *not* in the source — handle disposal, struct-size auto-fill, doc URLs,
OS-version availability, `SetLastError` behaviour, loose-constant→enum promotion —
is **out of scope for the metadata**. Where such ergonomics are valuable (RAII
handle wrappers) they belong in the hand-written `windows` projection layer, not
smuggled into the metadata as synthetic attributes.

### Partitioning: by defining header, not editorial namespace

The Windows SDK is a **flat C namespace**: symbol names are globally unique (a
probe over the reference winmd found only 8 of 34,552 type names — 0.02% — in more
than one namespace, all genuinely distinct COM interfaces). Namespaces are an
**editorial overlay** win32metadata invented, with no source signal to recover, so
re-deriving that taxonomy from source is a category error.

The canonical RDL therefore lives in a **single flat namespace** (`Windows.Win32`),
split **one file per defining header** — the one faithful, mechanical routing
signal:

- **clang-native** — every cursor carries its source location, so the defining
  header is intrinsic and total; it selects the output *file* (`winnt.rdl`, …), not
  a namespace.
- **Stable** — a symbol's defining header barely moves across SDK versions (clean
  git diffs); DLLs drift (forwarders, API sets), so per-DLL keying would churn the
  layout.
- **USR-deduped** — clang's USR gives each entity one identity across every
  redeclaration, so each is emitted exactly once and cross-file references are bare
  names resolving within the flat namespace (a probe confirms zero names appear in
  two files).

The exporting **DLL is kept as a faithful per-function attribute**
(`#[library("…")]`, recovered from the import libs), so per-DLL truth survives as
*data*. Any friendlier grouping (the legacy `windows` module layout, per-DLL views)
becomes an optional downstream map over the flat namespace.

### The pipeline — `tool_win32`

```text
   Windows SDK ──► clang / libclang ──► one RDL file per header ──► Reader ──► per-arch winmd
   • headers          (windows-rdl)      (metadata/win32/*.rdl)                      │
   • SAL              parse shared TU once, walk once, USR-dedup, flat namespace     ▼ merge
   • import libs      (+ hand-authored attribute seed metadata.rdl)         Windows.Win32.winmd
     (symbol → DLL)                                                                  │
                                                                                     ▼ windows-bindgen ──► Rust
```

`cargo run -p tool_win32` builds the in-house winmd. A small manifest
(`crates/tools/win32/src/win32.toml`) lists the SDK headers, satellite rules, and
import libs — deliberately **no type-level curation**. The driver builds one shared
translation unit per target arch (`windows.h` prelude + every manifest header),
emits it via a single `clang.write_by_header` call (parsed once, USR-deduped, no
upstream reference), reads the per-arch RDLs to winmd, and coalesces the arches with
the multi-arch merge. The RDL snapshot (`metadata/win32/*.rdl`) is committed like
the generated `windows` crates, so every scrape change is a readable `git diff`; the
merged binary winmd is git-ignored. The only non-scraped input is the small
hand-authored attribute-vocabulary seed (`metadata.rdl` — the
`Windows.Win32.Foundation.Metadata` attribute types that no C header declares; *not*
Foundation scalars like `BOOL`/`HANDLE`, which are header-derived). Regenerate after
touching the manifest, seed, or scraper, and commit the diff.

### Editorial deviations from source (the ledger)

The scrape is deliberately **faithful to the C headers** — but a small, explicitly-tracked set of
places *tip the scales* to recover the semantics the SDK authors clearly intended (but that decades of
C typedef/`#define` conventions erased at the type level). This ledger is the single source of truth
for **every** such bias. The rule: keep this list short, keep each entry justified by original intent
(not by matching win32metadata for its own sake), and add nothing here silently. If a change makes the
metadata diverge from a literal reading of the headers, it belongs in this table with a rationale.

| # | Deviation | Rule (automatable — no per-symbol list) | Preserve-set (the only curation) | Where | Rationale |
|---|-----------|------------------------------------------|-----------------------------------|-------|-----------|
| 1 | **Non-negative integer constants → `u32`/`u64`** | A `#define` literal's suffix (`L`/`LL`) encodes *width*, not *signedness*; default unsigned, negated → `i32`/`i64`, explicit keyword/named cast wins. | — | `clang/const.rs` | `L` means "at least `long`", never "signed value". Win32 flag/id constants are unsigned domains. |
| 2 | **`_HRESULT_TYPEDEF_(x)` etc. → typed `HRESULT`** | A hardcoded 3-macro map of the canonical SDK error-typedef cast macros routes through `parse_named_cast`. | 3 SDK macros (`_HRESULT_TYPEDEF_`, `_NDIS_ERROR_TYPEDEF_`, …) | `clang/const.rs` | The macro *is* the author's type annotation; `E_FAIL` is an `HRESULT`, not a bare `i32`. |
| 3 | **`LSTATUS` → `WIN32_ERROR` (`type WIN32_ERROR = u32`)** | `error_code_typedef` remaps the one canonical error-code typedef at both its definition and every reference. | 1 typedef (`LSTATUS`) | `clang/cx.rs`, `clang/typedef.rs` | `LSTATUS` is definitionally an unsigned `ERROR_*` domain despite its signed `LONG` spelling. Plain `u32` typedef, **not** win32metadata's synthetic enum. |
| 4 | **Pointer const-ness follows SAL direction (parameters)** | `_In_`/`_In_opt_`/`_Reserved_` (read-only) pointer param → `*const`; `_Out_`/`_Inout_` (writable) → `*mut`. Overrides the C typedef's own mutability. A string wrapper flips its *named* const variant instead (`PWSTR`↔`PCWSTR`, `PSTR`↔`PCSTR`). | — | `clang/cx.rs` (`apply_sal_constness`), applied from `clang/fn.rs`, `clang/interface.rs` | SAL is the author's read/write contract; `_In_ LPWSTR` is a *read-only* string despite `LPWSTR` being `*mut`. Matches the reference. Parameters only — struct fields keep their C const-ness. |
| 5 | **`LP*`/`P*` pointer aliases collapse to raw pointers (parameters only)** | At a parameter site, a typedef whose one-level underlying type is a pointer is inlined to the raw pointer it spells, keeping the *named* pointee (`LPDWORD`→`*mut DWORD`, `PHKEY`→`*mut HKEY`, `LPSECURITY_ATTRIBUTES`→`*const SECURITY_ATTRIBUTES`). The string wrappers are the exception — they are normalised *everywhere*, not just parameters (see #9). | Kept named: string wrappers (normalised per #9); **`BSTR`** (a length-prefixed, `SysAllocString`-owned COM string — not a plain `OLECHAR*`, so it is never collapsed to `*const OLECHAR`); handles — a `void*` handle (`HANDLE`) or a `DECLARE_HANDLE` tag (`HWND`=`struct HWND__*`); function-pointer aliases (`FARPROC`); and non-pointer aliases (`DWORD`, records, enums). | `clang/cx.rs` (`collapse_pointer_alias_param`; name-keyed cases in `alias_policy`) | These aliases are pure portability spelling (`LPDWORD`=`DWORD*`); the pointer *is* the ABI, and SAL const (#4) cannot be expressed while it is hidden inside an opaque `*mut` alias. Collapsing **only at parameter sites** keeps the change surgical — fields, returns and constants keep their named `LP*` aliases, so no `type LP* = …` definition is ever left dangling — and reproduces the reference's registry signatures. The pointee keeps its Win32 name (`*mut DWORD`, not the reference's canonical `*mut u32`): ABI-identical, and consistent with the rest of the corpus. |
| 6 | **Fixed-width portability scalar aliases → primitive** (`DWORD`→`u32`, `WORD`→`u16`, `LONG`→`i32`, `WCHAR`→`u16`, the `INTn`/`UINTn` and C99 `intN_t`/`uintN_t`) | A curated name list ([`fundamental_scalar`]) collapses only the pure width spellings to their primitive at every use site (no `type DWORD = …` is emitted); the list is *shared* with the const-cast collapse so a typedef and any constant typed by it never disagree. Preserve-by-default. | The collapse-list **is** the curation — every other scalar stays named: domain types `HFILE`/`ATOM`/`COLORREF`/`LANGID`/`LCID`/`BOOL`/`BOOLEAN`/`NTSTATUS`/`HRESULT`, and the pointer-sized aliases (`ULONG_PTR`/`SIZE_T` → `usize`, via `pointer_sized_abi`) which stay named. | `clang/cx.rs` (`fundamental_scalar`), `clang/typedef.rs`, `clang/const.rs` | `DWORD`=`unsigned long` is pure C portability spelling carrying no domain meaning, and `HFILE`(`int`)/`DWORD`(`unsigned long`) are *identical* at the type level — only the **name** separates a domain concept from width noise, so the curation must be name-keyed, not structural. Collapsing the width spellings matches the reference (which has no `DWORD`); the preserved domain names stay faithful to the header. |
| 7 | **Floating-point typedefs → `f32`/`f64`** (`FLOAT`, `DOUBLE`, `DATE`, `REFTIME`, the OLE/GL/SQL float aliases, chained `UI_ANIMATION_SECONDS`→`DOUBLE`) | **Structural, no name list**: a typedef whose *canonical* kind is `float`/`double`/`long double` collapses to the primitive at every use site and its definition is suppressed ([`floating_typedef`]). | — (none — the float side has no domain/noise split to preserve) | `clang/cx.rs` (`floating_typedef`), `clang/typedef.rs` | The reference metadata contains **zero** floating `NativeTypedef`s (verified: 22 in-house vs 0 reference before the fix) — win32metadata drops *every* floating typedef. Unlike the integer side (#6), where `HFILE`/`COLORREF` are byte-identical to `DWORD` and only the name marks a domain type worth keeping, the float side is uniform, so the rule is **structural** (by canonical kind) rather than a curated name list — self-maintaining as the SDK grows. Chained aliases resolve through clang's canonical type. |
| 8 | **`MAKEINTRESOURCE`-family ordinal constants → `PWSTR`/`PSTR` carrying the id** (`IDC_*`, `IDI_*`, `RT_*`, `*_MANIFEST_RESOURCE_ID`, …) | A curated 3-name map ([`makeintresource_macro`]) recognises `#define X MAKEINTRESOURCE(n)` from the *raw* `#define` body and emits `EnumValue(PWSTR/PSTR, n)` so the constant survives; bindgen projects the const spelling (`IDC_ARROW: PCWSTR = PCWSTR(32512 as _)`). | 3 macro names (`MAKEINTRESOURCE`/`MAKEINTRESOURCEW`→`PWSTR`, `MAKEINTRESOURCEA`→`PSTR`) | `clang/const.rs` (`makeintresource_macro`, `parse_body`) | The macro expands to a *string pointer that holds an integer id* (`((LPWSTR)((ULONG_PTR)((WORD)(i))))`), so the batch evaluator drops it as pointer-valued and the id is lost. The macro name *is* the author's intent ("this is a resource ordinal named as a string"); mapping it to `PWSTR` reproduces the reference constant. Bare `MAKEINTRESOURCE` is treated as wide (the scrape runs without `UNICODE`, matching the reference convention) rather than following its `…A`/`…W` expansion. |
| 9 | **String-pointer aliases → canonical `PWSTR`/`PCWSTR`/`PSTR`/`PCSTR` (universal, flat scrape)** (`LPWSTR`/`LPCWSTR`/`LPSTR`/`LPCSTR`, the OLE `LP*OLESTR`/`P*OLESTR`, and the bare `P*`/`PC*` spellings) | A string-wrapper alias normalises to its canonical variant at **every** site — struct field, return, *and* parameter — via [`normalize_string_alias`] in `to_type` (const-ness follows the spelling: `LPCWSTR`→`PCWSTR`, `LPWSTR`→`PWSTR`; SAL then re-selects the variant for parameters, #4). The redundant `LP*`/`*OLESTR` alias *definitions* are suppressed ([`string_alias_canonical`], `typedef.rs`); the four canonical wrappers are kept as the projection targets. Cast constants (`((LPCSTR)2222)`) are normalised in `const.rs` too. **Both the reference-site normalization and the definition suppression are gated to the flat per-header scrape (`parser.header_root.is_some()`)** — see the namespaced-scrape carve-out below. | Kept: the four canonical `PWSTR`/`PCWSTR`/`PSTR`/`PCSTR` (`canonical == name`); **`BSTR`** (kept named, #5). | `clang/cx.rs` (`normalize_string_alias`, `string_alias_canonical`, `alias_policy`), `clang/typedef.rs`, `clang/const.rs` | bindgen's core string projection recognises **only** the four canonical spellings, so an `LPCWSTR` *field* would degrade to a raw `*const u16` while an `LPCWSTR` *parameter* (already collapsed, #5) became an ergonomic `PCWSTR` — an accidental asymmetry. Normalising all string wrappers to the canonical name everywhere removes it, matches the reference metadata (which carries no `LP*`/`*OLESTR` types, only the canonical wrappers), and — since the wrappers are all pure spelling of the same `wchar_t*`/`char*` — is faithful. Unlike the general pointer collapse (#5) this is done at *every* site because the target stays a named core type (no `type LP* = …` is left dangling; the alias def is suppressed instead). **Flat scrape only** (see carve-out below): the faithful in-house metadata defines all four canonical wrappers locally (`winnt.rdl`), so they always resolve; a namespaced scrape resolves against a reference winmd that lacks the const wrappers, so it keeps its verbatim `LP*` locals instead. |
| 10 | **Raw null-terminated string parameters → canonical `PWSTR`/`PCWSTR`/`PSTR`/`PCSTR` (from the `_z_` SAL bit)** | A *bare* string pointer with no named alias (`_In_z_ WCHAR const*`, `_Out_z_ char*`, …) is promoted to the canonical wrapper via [`promote_null_terminated_string`] in `param_metadata_type`: a single-level `*const`/`*mut` of `u16`→`PCWSTR`/`PWSTR`, `i8`/`u8`→`PCSTR`/`PSTR`, with const-ness taken from the post-SAL pointer variant (#4). The `null_terminated` flag is captured (`annotation.rs`, `apply_sal_string` + the COM bare-token scan) for the **five pure `_z_` variants only** (`_In_z_`, `_In_opt_z_`, `_Out_z_`, `_Inout_z_`, `_Inout_opt_z_`). Flat scrape only (`header_root.is_some()`). | Excluded — stays a raw pointer: the **counted** `_z_` variants (`_In_reads_z_`, `_Out_writes_z_`, `_Inout_updates_z_`, `_Outptr_*_result_z_`), which carry a `NativeArrayInfo`/`MemorySize` and must remain a sized buffer (e.g. `IDWriteFactory::CreateTextLayout(string …)` stays `*const u16`). | `clang/cx.rs` (`promote_null_terminated_string`), `clang/annotation.rs` (`null_terminated` field, `apply_sal_string`, `scan_method_param_annotations`) | Recovers the ergonomic string projection for parameters the SDK spells as a raw `WCHAR const*` rather than a named `LP*` alias (#9 only fires on the alias). `IDWriteFactory::CreateTextFormat`'s `fontFamilyName`/`localeName` were `PCWSTR` under the reference winmd but degraded to `*const u16` under the faithful scrape; the `_z_` SAL bit *is* the author's null-terminated-string contract, so promoting on it — and never on pointee width alone — is faithful and restores parity. Gating on `_z_` + no count keeps counted buffers (which need their length metadata) as raw pointers. |
| 11 | **Direct2D 1.1 `D2D1_X` compatibility synonyms → shared `D2D_X` base (flat scrape)** (`D2D1_POINT_2F`/`D2D1_MATRIX_3X2_F`/`D2D1_RECT_F`/`D2D1_SIZE_F`/`D2D1_COLOR_F`/`D2D1_VECTOR_*`/…, the 16 `typedef D2D_X D2D1_X` re-exports from `dcommon.h`/`d2d1_1.h`) | A `D2D1_`-prefixed compatibility synonym collapses to its shared `D2D_` base at **every** reference — field, return, or parameter — via [`d2d_compat_alias`] in `resolve_typedef` (curated name-map, like [`guid_alias`]/[`void_pointer_alias`]). The redundant `type D2D1_X = D2D_X` alias *definitions* are suppressed ([`d2d_compat_alias`] in `typedef.rs`). Flat scrape only (`header_root.is_some()`). | Kept: every `D2D1_` type without a shared `D2D_` base (the enums, `D2D1_PIXEL_FORMAT`, `D2D1_TAG`, …). | `clang/canon.rs` (`d2d_compat_alias`, `resolve_typedef`), `clang/typedef.rs` | The Direct2D 1.1 headers re-export the shared `D2D_*` geometry/colour primitives under a `D2D1_`-prefixed spelling with no distinct ABI; the reference metadata carries no such alias layer. Keeping them left struct fields spelled `D2D1_POINT_2F`/`D2D1_MATRIX_3X2_F`, so bindgen's numerics substitution (keyed on the base `D2D_*`, see item 7) never fired and the alias passed through verbatim (canvas showed `D2D1_MATRIX_3X2_F` instead of `Matrix3x2`). Collapsing to the base makes the numerics-mapped members reach the one substitution table (`D2D_POINT_2F`→`Vector2`, `D2D_MATRIX_3X2_F`→`Matrix3x2`, …) and the plain ones (`D2D_RECT_F`/`D2D_SIZE_F`) resolve to the shared struct — matching the reference-generated canvas bindings exactly. |

Guard-rail (#8): the macro is matched by *name* from the raw body — a function-like `#define` of the same name is skipped (only the object-like `X MAKEINTRESOURCE(n)` invocation shape hits), so the three macro *definitions* never leak in as bogus constants.


Guard-rails: entries #4–#5 are the only ones that touch *every* pointer parameter in the corpus, so they
are validated by re-scraping and by compiling the bootstrap consumer (`windows-registry`) against the
in-house winmd — a `*mut`/`*const` mismatch there is the signal that a rule has strayed. The preserve-sets
are the entire curated surface; everything else is derived from the header text. Scalar handling splits by
whether the reference is *selective* or *uniform*, which decides name-keyed vs structural: **integers**
(deviation #6) are selective — only the curated pure-width spellings (`DWORD`, `WORD`, …) collapse, while
every domain scalar (`HFILE`, `ATOM`, `COLORREF`, …) stays named — so the curation *must* be a name list
because `HFILE` and `DWORD` are byte-identical and only the name tells them apart. **Floats** (deviation #7)
are uniform — the reference keeps *no* floating typedef at all — so there is nothing to disambiguate by
name and the rule is structural (`floating_typedef`, keyed on canonical kind), self-maintaining as new
float aliases appear. This "structural whenever the behaviour is uniform, name-keyed only where structure
genuinely can't disambiguate" split is the core discipline that keeps the editorial surface auditable — the
same reason the pointer-alias handling below is deliberately divided into structural classifiers and a
single name-keyed policy table.

#### One name-keyed policy table, structural rules kept separate

The alias handling that deviations #4/#5 describe is deliberately split into **two kinds of
rule**, because conflating them is what makes external mapping files unmaintainable:

- **Structural classifiers** — *interface* (walks the base chain, `has_interface_base`),
  *handle* (`void*` / `struct X__*`), *function-pointer*. These are decided from the type's
  shape alone, need no name list, and are self-maintaining as the SDK grows.
- **One name-keyed policy table** — `alias_policy(name) -> Option<AliasPolicy>` in
  `clang/cx.rs` is the *single source of truth* for the small set of aliases that structure
  **cannot** disambiguate: `BSTR` and `LPCWSTR` are both `wchar_t*`. The `AliasPolicy` enum has
  exactly two cases — `String { canonical, mut_name, const_name }` (the string wrappers, kept
  named for the projection; SAL flips the const variant) and `KeepNamed` (`BSTR`).
  `collapse_pointer_alias_param` and `apply_sal_constness` both consult this one table instead of
  the previous scattered `normalize_string_alias` / `string_const_variant` / inline
  `if name == "BSTR"` predicates. The generic void-pointer aliases (`PVOID`/`LPVOID`/…) are a
  third name-keyed list, `void_pointer_alias`, but they collapse *everywhere* (in `to_type`, like
  `fundamental_scalar` / `guid_alias`), not just at parameter sites, so they are handled before
  the param-only policy table rather than inside it — a `void*` handle (`HANDLE`) is still
  distinguished from a `void*` data pointer, but structurally (the handle stays named; only the
  listed data-pointer spellings collapse).

Adding a future opinionated alias (e.g. `VARIANT_BOOL`, `SAFEARRAY`) is now a single new row
in `alias_policy`, and the audit of "where are we tipping the scales by name?" is that one
function — not a hunt across the file.

### Namespaced scrapes and the convergence path

Deviations #9/#10 (universal string normalization) are gated to the **flat**
per-header scrape (`parser.header_root.is_some()`). A *namespaced* scrape —
`tool_webview`, which scrapes `WebView2*.h` into a small `WebView2` namespace and
resolves external Win32 types against a winmd via `ref_map` — must not apply them,
because it would rewrite references to a canonical while suppressing the local
definition, leaving the reference dangling ("type not found").

`tool_webview` has cut over to the **in-house** winmd: it feeds both
`crates/libs/bindgen/default/Windows.Win32.winmd` (Win32) and `Windows.winmd` (WinRT — WebView2 needs
`Windows.Foundation` types) to the clang scrape, reader, and bindgen `--in`. Because
the in-house winmd defines `Windows.Win32.PCWSTR` locally, string **parameters**
resolve to the `windows_core::PCWSTR`/`PWSTR` newtypes, while returns / out-params
keep the local raw `*mut u16` alias. A latent namespace bug (a local canonical
string alias re-qualified to `WebView2`, dangling) is fixed by
`requalify_string_alias` (`clang/cx.rs`), which re-qualifies a canonical string
alias present in `ref_map` to the `ref_map` namespace. `test_clang` exercises
**both** modes so the carve-out gating cannot silently regress (`flat_string_alias.h`
vs `string_alias_normalize.h`).

The endgame is **reached**: the bundled bindgen `default/` is now the in-house
Win32 + Wdk winmd (`crates/libs/bindgen/default/Windows.Win32.winmd` +
`Windows.Wdk.winmd`, re-derived by `tool_win32`/`tool_wdk`) paired with the
reference `Windows.winmd` (WinRT). So anyone who requests the bundled `"default"`
bindings from `windows-bindgen` now resolves against the in-house metadata. The
win32metadata `Windows.Win32.winmd` / `Windows.Wdk.winmd` were moved out of
`default/` to `crates/tools/package/reference/`, where they serve only
`tool_package`'s frozen monoliths (which now point `--in` at them explicitly) and
the parity probes (see [Outstanding work](#frozen-not-planned)).

### Validation

The in-house winmd is validated by: full **multi-arch struct-layout** comparison
across x64/arm64/x86 (proving the `CONTEXT` alignment bug — issue #3761,
win32metadata#1044 — is fixed); **nested-type** round-tripping (#4167); an N-type
**litmus** against win32metadata for coverage parity; and by compiling the migrated
library crates (`windows-strings`, `windows-registry`, `windows-result`, canvas, …)
against it under `-D warnings`. Regenerate and validate with `cargo run -p
tool_win32`, then `cargo test -p test_clang` / `test_rdl` / `test_bindgen`.

## Type remapping — one canon surface

Every place a faithful type is rewritten is split across **two layers**. Keeping
them straight — and consolidating Layer A into one ordered module — is what keeps
the editorial surface auditable.

**Layer A — `windows-rdl` (headers → winmd).** The faithfulness rules, folded out of
a long implicit-precedence `if`/`else` chain into a single `clang/canon.rs` with one
declared precedence order. Universal rules (`resolve_typedef`, every site) then a
parameter-only overlay (`param_metadata_type`):

| # | Rule | Helper (`canon.rs`) | Example | Sites |
|---|------|---------------------|---------|-------|
| 1 | String-wrapper normalise | `normalize_string_alias` | `LPCWSTR` → `PCWSTR` | all |
| 2 | Win32 error domain | `error_code_typedef` | `LSTATUS` → `WIN32_ERROR` | all |
| 3 | Fixed-width scalar collapse | `fundamental_scalar` | `DWORD` → `u32` | all |
| 4 | Floating collapse | `floating_typedef` | `FLOAT`/`DATE` → `f32`/`f64` | all |
| 5 | Pointer-sized collapse | `pointer_sized_abi` | `ULONG_PTR` → `usize` | all |
| 6 | GUID synonym collapse | `guid_alias` | `IID`/`CLSID` → `GUID` | all |
| 7 | Void-pointer collapse | `void_pointer_alias` | `PVOID` → `*mut c_void` | all |
| 8 | D2D compat synonym | `d2d_compat_alias` | `D2D1_POINT_2F` → `D2D_POINT_2F` | all |
| 9 | Pointer-alias collapse | `collapse_pointer_alias_param` | `LPDWORD` → `*mut DWORD` | param |
| 10 | SAL const flip | `apply_sal_constness` | `_In_ LPWSTR` → `PCWSTR` | param |
| 11 | `_z_` string promotion | `promote_null_terminated_string` | `_In_z_ WCHAR const*` → `PCWSTR` | param |
| 12 | Namespace requalify | `requalify_string_alias` | canonical string in namespaced scrapes | param |

Definition suppression (`clang/typedef.rs`) must always stay paired with the
reference-site collapse, or a use-site dangles. Each ledger row maps onto a
precedence rank, so a new special case is one entry at a declared rank — not a splice
into a chain — with its suppression counterpart called out by the same rank.

**Layer B — `windows-bindgen` (winmd → Rust).** Two kinds of rewrite live here, and
only one is permanent:

- **Genuine gen-time projection — stays.** `Type::remap` swaps the faithful C type
  for an ergonomic Rust one the winmd deliberately keeps real: the **D2D →
  `windows-numerics`** mapping (`D2D_MATRIX_3X2_F` → `Matrix3x2`, `D2D_POINT_2F`/
  `D2D_VECTOR_2F` → `Vector2`, `D2D_VECTOR_4F` → `Vector4`, `D3DMATRIX`/
  `D2D_MATRIX_4X4_F` → `Matrix4x4`), `HSTRING` → `String`, `IInspectable` → `Object`,
  the WinRT system-type projections. Correct against *both* winmds.
- **Faithfulness duplication — gated for deletion.** `to_const_type`/`to_const_ptr`
  re-derive string const-ness and mut→const flips — a second copy of Layer A rule 10,
  needed only because the *reference* winmd still lacks the const wrappers. Dead once
  `tool_package` retires the reference winmd; removed only in lockstep, never before.

The D2D→numerics mapping is why ledger deviation #11 (collapse the `D2D1_*` compat
synonyms to their `D2D_*` base) exists: without it the numerics substitution — keyed
on the base name — never fired, and canvas fields showed `D2D1_MATRIX_3X2_F` instead
of `Matrix3x2`.

## Outstanding work

Consolidated forward-looking list. Everything above this point is settled and
landed.

### Parsing fidelity
- ~~**Callback SAL/MIDL annotations**~~ — *done.* `clang/callback.rs` now routes callback
  params through the shared `parse_params`, so callbacks are treated identically to functions
  and COM methods: `In`/`Out`/`opt` direction, `NativeArrayInfo`/`MemorySize` sizing, the
  `param_metadata_type` overlay (pointer-alias collapse per ledger #5, string const-ness,
  `ComOutPtr` promotion), and `param{idx}` naming for unnamed params. It resolves the
  ParmDecl-bearing cursor once (the typedef for single-level, the `TypeRef` base decl for
  two-level typedefs) and reuses it for the MIDL scan, `parse_params`, *and* the calling-
  convention detection — collapsing the previous duplicate `TypeRef` walks. `write` emits the
  param attrs via `param_attrs_for_annotation` (same as `fn.rs`). Re-scrape touched **109 files**:
  415 `param_0`→`param0` renames plus 539 callback params gaining SAL attrs / const-ness.
  **Downstream:** only two minimal-binding crates changed — `windows-window`'s `WNDPROC`
  (`param_0`→`param0`) and `windows-threading`'s `PTP_SIMPLE_CALLBACK` (`instance` collapsed
  `PTP_CALLBACK_INSTANCE`→`*mut TP_CALLBACK_INSTANCE`, matching the *already-collapsed*
  function param `CallbackMayRunLong(pci: *mut TP_CALLBACK_INSTANCE)`; the now-unused
  `PTP_CALLBACK_INSTANCE` alias was dropped). One hand-written site updated to match
  (`threading/src/lib.rs`). All downstream crates build.
- **Remaining SAL bypasses (lower priority).** After the callback pass, two surfaces still
  bypass `parse_params`: (1) **struct fields** — `_Field_size_`/`_Field_size_bytes_` are not
  mapped to `NativeArrayInfo`/`MemorySize` (parity-only: bindgen never consumes field
  array-sizing); (2) **callback return attributes** — the reader calls `encode_return_attrs`
  for callbacks but the scraper never populates them (no `retval` detection on callbacks,
  which is moot since a callback's caller, not the callback, owns any return-value contract).
- ~~**Callback calling convention**~~ — *done.* `clang/callback.rs` now recovers an
  explicit `__cdecl`/`__fastcall` convention from the declaration's source tokens
  (`detect_callback_calling_convention` in `fn.rs`, mirroring the function path; clang
  erases the convention from the type on 64-bit targets) and spells it `extern "C"` /
  `extern "fastcall"`. The platform default (`CALLBACK`/`WINAPI`/`__stdcall`) stays a bare
  `extern fn`, which the reader already encodes as `CallingConvention.Winapi` — faithful on
  every architecture. Two-level typedefs (`typedef RET (CONV *NAME)(...); typedef NAME PNAME;`)
  follow the `TypeRef` child to read the convention off the base declaration. Re-scrape
  flipped **46 `__cdecl` callbacks** (ICU `U*` in `icu.rdl`, `PFN_COMPRESS_*` in
  `compressapi.rdl`, `QUERYHANDLER`/`PQUERYHANDLER` in `winreg.rdl`, `RPC_SETFILTER_FUNC` in
  `rpcdcep.rdl`, plus `t2embapi`/`winldap`) from `extern fn` to `extern "C" fn`; no fastcall
  callbacks exist in the corpus. Verified against the SDK headers; zero downstream bindings
  diff (none of these are referenced by the minimal-binding crates).
  - **In-practice `windows-bindgen` behaviour (tested).** Verified end-to-end via the
    `test_bindgen` `callback` fixture (its `expected/*.rs` is compiled as a module, so this
    is a real compile test): an `extern "C"` callback emits
    `Option<unsafe extern "C" fn(...)>` and **compiles on stable Rust**. An `extern "fastcall"`
    callback, however, is *silently downgraded* to `extern "system"` by
    `cpp_delegate.rs` (`CallingConvention::FastCall(5)` → `"system"`), because Rust's
    `extern "fastcall"` function-pointer ABI is nightly-only (`feature(abi_fastcall)`). So the
    winmd can faithfully record `FastCall`, but bindgen cannot project it faithfully today —
    it becomes `system`. Moot for the current corpus (zero fastcall callbacks), but if one
    ever appears the projection is lossy and would need a policy decision (emit the nightly
    ABI, keep the `system` downgrade, or drop the callback).
- **COM-method calling conventions** — *resolved as a non-issue.* No metadata
  representation exists or is needed: bindgen hard-codes `unsafe extern "system"` for
  every COM interface method (`cpp_interface.rs`/`interface.rs`), because the COM ABI is
  always `__stdcall`. There is nothing to emit.
- ~~**Carry more IDL/SAL attribute *names* in RDL**~~ and ~~**collapse the
  pseudo-attribute mapping into one table**~~ — *done.* The full-path
  `Windows::Win32::Foundation::Metadata::*` spellings are now naturalized to short
  source-style pseudo-attributes — `#[reserved]` (← `_Reserved_`), `#[len_param(N)]` /
  `#[len_const(N)]` / `#[size_param(N)]` (← `NativeArrayInfo(CountParamIndex/CountConst)` /
  `MemorySize(BytesParamIndex)`, the index/const carried as a single positional arg),
  `#[noreturn]` (← `[[noreturn]]`/`_Analysis_noreturn_`), `#[scoped]` (← `enum class`),
  `#[encoding(...)]` (← narrow/wide string consts) — joining the pre-existing
  `#[retval]`/`#[iid_is]`. The short ↔ metadata mapping is one table (`PSEUDO_ATTRS` in
  `lib.rs`, each row optionally naming the metadata property a positional arg binds to)
  driving both the reader (`emit_pseudo_attribute` in `encode_attrs`/`encode_params`) and the
  writer (`write_custom_attributes_except`); the winmd is byte-identical. The `#[arch(...)]`
  short form is now also wired into the enum and interface reader/writer, so the last 56
  full-path `SupportedArchitecture` occurrences (42 enums, 14 COM interfaces) are naturalized
  too — no `Windows::Win32::Foundation::Metadata::*` spelling remains anywhere in the corpus.

### Downstream binding regressions to investigate

Three regressions spotted in generated bindings after the in-house cutover, each
suggesting a scraper/canon fidelity gap (or, for the third, a toolchain workaround
worth revisiting). All three are *investigate-and-fix* items — confirm against the
reference winmd, then fix at the source (windows-clang / canon) and regenerate.

- **`windows-animation` — MIDL opaque-handle placeholder surfaced on by-value params — DONE.**
  `UI_ANIMATION_KEYFRAME` is an IDL handle typedef; MIDL backs it with a one-off opaque
  struct at interface-file scope (`typedef struct __MIDL___MIDL_itf_UIAnimation_0000_0002_0003
  { int unused; } *UI_ANIMATION_KEYFRAME`). The scraper collapsed a by-value use to the raw
  pointee — `startKeyframe: *const __MIDL___MIDL_itf_UIAnimation_0000_0002_0003` — surfacing
  the `__MIDL*` compiler-internal name (out-params spelled `*mut UI_ANIMATION_KEYFRAME` in
  source kept the alias, hence the split within one vtable). MIDL-synthesised `__MIDL*` tags
  must never be surfaced. **Fix:** the DECLARE_HANDLE handling (`struct X__ *` → opaque
  `*mut void`, tag dropped) now also recognises the MIDL file-scope placeholder
  (`is_midl_placeholder_tag` = `__MIDL___MIDL_itf_*`, gated on the handle shape
  `is_handle_shape` = empty / single-`int` field), applied additively at three sites:
  `Type::is_handle_tag` (cx.rs — typedef → `*mut void`), `is_handle_tag_struct` (lib.rs —
  drop the tag), and `collapse_pointer_alias_param` (canon.rs — keep the alias named on
  by-value params). Result: `type UI_ANIMATION_KEYFRAME = *mut void`, params spell
  `UI_ANIMATION_KEYFRAME`, the `__MIDL*` struct is gone; matches the reference (which also
  omits the `__MIDL___MIDL_itf_UIAnimation` tag). Regression: `test_clang` fixture
  `midl_handle.h`. Diff is contained to `uianimation.rdl` + regenerated winmd/bindings;
  `test_clang` (62 goldens) and `windows-animation` unchanged/pass.
- **`windows-strings` — `SysAllocStringLen` param is `*const OLECHAR`, not `PCWSTR` — RESOLVED
  (intentional divergence, no code change).** `crates/libs/strings/src/bindings.rs` links
  `fn SysAllocStringLen(strin: *const OLECHAR, ui: u32) -> BSTR` (`OLECHAR = u16`); the
  reference projects `PCWSTR`. The SDK header (`oleauto.h`) is genuinely **counted**
  (`_In_reads_opt_(ui) const OLECHAR * strIn`), *not* null-terminated, so the `_z_` promotion
  correctly does not fire and `*const OLECHAR` is the *more faithful* spelling — the reference's
  `PCWSTR` (which implies null-termination) is an over-normalisation here. The scraper already
  promotes genuinely null-terminated `OLECHAR`/`LPCOLESTR` params to `PCWSTR` elsewhere, so the
  counted-stays-raw distinction is principled and consistent. Decision (per maintainer): keep
  the faithful `*const OLECHAR`; this is an intentional, documented divergence from the
  reference, not a bug.
- **`windows-core` — `#[allow(deprecated)]` on `AtomicIsize::fetch_update` — DONE (via
  `master`).** `weak_ref_count.rs` previously suppressed the `deprecated` lint because
  `fetch_update` was renamed to `try_update` on newer toolchains. PR #4678 (`windows-reactor-setup`
  case mismatch) is the proper fix: it bumps the affected crates' MSRV `1.85 → 1.95` and switches
  the three call sites to `try_update`, so no `#[allow(deprecated)]` is needed. Merged into
  `rdl-future`; the blunt workaround (and its stale comment) are gone. (Not an RDL/scraper item,
  tracked here per request.)

### Robustness

The scrape's guiding invariant: **every type, constant, and function in the corpus is
derived from the SDK headers.** The single exception is
`metadata/win32/metadata.rdl` — the hand-authored attribute vocabulary
(`NativeTypedefAttribute`, `SupportedArchitectureAttribute`, `NativeEncodingAttribute`,
`DoesNotReturnAttribute`, `RetValAttribute`, …). Those attribute *types* exist only in
metadata — no C header declares them — so the scraper cannot derive them; they are
seeded so the merged winmd is self-contained without an upstream reference winmd. Nothing
else is hand-authored. Semantic scalars survive not through a hand-listed seed but because
scalar-collapse is *opt-in*: `fundamental_scalar()` / `pointer_sized_abi()`
(`crates/libs/rdl/src/clang/canon.rs`) are curated allowlists of names that collapse to a
Rust primitive (`DWORD` → `u32`); everything else is preserved as a distinct
`NativeTypedef`. `BOOL`/`HRESULT`/`NTSTATUS`/`LPARAM`/… are not on those lists, and
`HANDLE` is recognized structurally (`Cursor::is_handle_tag`), so all come from headers.

- ~~`foundation_seed.rdl` is dead/misleading — wire it in or delete it.~~ — *done: deleted.*
  It hand-authored `Windows.Win32.Foundation.{BOOL,HANDLE,HRESULT,…}` on the premise that
  scalar-collapse would erase them. That premise is false under the current opt-in collapse
  model (above): all eight types are header-derived (`type BOOL = i32;` in `minwindef.rdl`,
  `HANDLE`/`HRESULT` in `winnt.rdl`, etc.) and the file was referenced by no code. The
  `crates/tests/libs/clang/*/foundation_seed.*` fixtures are unrelated — they are the
  scraper regression test proving headers alone produce these types correctly, and stay.
- ~~SAL shim under-covers some forms (`_Outptr_result_buffer_`, `_Out_writes_z_`,
  `_Inout_updates_z_`)~~ — *fixed.* `crates/tools/win32/src/sal.h` now maps all three (the
  parser's `apply_sal_string` already recognized them); the regen added the missing
  `#[len_param]`/`#[in]`/`#[out]` to 19 buffer params (`dwrite`, `dwrite_3`, `mfidl`, `sapi`,
  `winbase`, `winnls`). Regression: the three forms added to `clang/input/sal_params.h`.
- ~~Arch allowlist is silently permissive (an unknown arch passes through instead of erroring).~~
  — *fixed.* `main.rs` now asserts every `manifest.archs` name matches a known `ARCHES` entry.
- ~~`item_refs` misses nested-record and typed-constant edges (reachability closure can
  under-count).~~ — *fixed.* `Item::Struct` now recurses into `Field::nested` (`collect_field_refs`)
  and `Item::Const` collects `Value::{TypeName,EnumValue}` names (`collect_value_refs`). No corpus
  change (latent-correctness hardening — the sweep only ever *removes* out-of-scope noise). Unit
  tests in `clang/mod.rs`.
- Round-trip asymmetries remain (raw-ident, GUID-const, delegate ABI).
- `ntddstor.h` is double-listed in `win32.toml` (lines 149 and 367); harmless only because
  names dedup globally by clang USR after collection — the list should still be deduplicated,
  and ideally validated so a future accidental duplicate is caught rather than absorbed.

### Performance
- **Direct-to-winmd in-memory scrape** — build the winmd without the intermediate
  per-header `.rdl` write, keeping RDL as the committed source-of-truth /
  regeneration path.
- Import libs are re-resolved per-arch — resolve once and cache.
- PCH / preamble caching for the shared translation unit.

### Toolchain provisioning
- ~~**On-demand provisioning of libclang + the Windows SDK** for `tool_win32` (à la
  `windows-reactor-setup`), so a fresh checkout can regenerate without a manual
  `LIBCLANG_PATH` / SDK setup.~~ — *done.* `tool_win32` now self-provisions both
  dependencies before the scrape, so `cargo run -p tool_win32` works on a fresh
  checkout with nothing pre-installed:
  - **libclang** — `ensure_libclang()` respects an explicit `LIBCLANG_PATH` when set
    (offline / custom builds); otherwise it downloads the pinned host-arch
    `libclang=={LIBCLANG_VERSION}` wheel from PyPI, caches it under
    `target/win32/libclang/<ver>`, and points `LIBCLANG_PATH` at the extracted
    `native` payload. It runs before the first libclang load, since `clang-sys`
    reads `LIBCLANG_PATH` at load time.
  - **Windows SDK** — `pinned_package()` still prefers a restored NuGet package
    (global-cache or `packages.config` flat layout); on a miss it fetches the pinned
    nupkg from nuget.org into the global-cache layout via `fetch_nuget_package()`.
  - Both fetchers are `curl` + `tar` glue — resolved to their `%SystemRoot%\System32`
    absolute paths (matching `windows-reactor-setup`, and avoiding a shadowing `tar`
    on `PATH` whose `bsdtar` semantics differ) — and panic with the failing command
    plus the manual fallback. Verified end-to-end with
    `LIBCLANG_PATH` unset and the libclang cache cleared: the wheel downloads, loads,
    and reproduces the committed corpus byte-for-byte.
  - **CI simplification** — because the tool self-provisions, the `gen` workflow's
    `win32` matrix leg no longer needs its manual `nuget restore` + `pip install
    libclang` / `LIBCLANG_PATH` steps; they were removed. The `win32` leg is now just
    checkout → toolchain → cache → `cargo run -p tool_win32` → diff-check, fetching
    libclang and the SDK packages on demand. (The `webview` leg still installs LLVM
    itself — `tool_webview` is not yet self-provisioning.)
- ~~**`tool_wdk` does not self-provision — it should share `tool_win32`'s layer.**~~ —
  *done.* The provisioning is now shared, not duplicated: the whole libclang layer
  (`ensure_libclang`/`fetch_libclang`/`libclang_native_dir`/`assert_libclang_version`/
  `version_is_pinned`/`clang_resource_dir`/`fetch_clang_resource_headers` + the pinned
  `LIBCLANG_VERSION`/wheel URLs/resource URL) plus a generic NuGet helper
  (`nuget_package(id, version)` — global/flat/fetch-on-miss, with the `TempFile`/
  `system_tool` `curl`+`tar` glue) live in [`windows-clang`](windows-clang.md)'s
  `provision` module, beside `clang()`/`clang_version()`. Both `tool_win32` and
  `tool_wdk` now call `ensure_libclang()` + `assert_libclang_version()` and resolve
  their SDK/WDK packages via `nuget_package(id, version)` (the version pins stay
  per-tool). The download cache is keyed by version under `target/windows-clang/`, so
  the two tools share one libclang wheel and one resource-header extract. Result:
  `cargo run -p tool_wdk` now "just works" on a fresh checkout like `tool_win32`, and
  the two drivers differ only in *what* they scrape, not in *how* they bootstrap.
  (`tool_webview` can adopt the same `windows-clang` provisioning next.) Verified: the
  Win32 corpus regenerates byte-identically (pure code move) and `tool_wdk` runs
  end-to-end reusing the shared libclang cache.

### Strategic
- ~~**Finish the reference-winmd quarantine — migrate `tool_reactor`.**~~ — *done.*
  `tool_reactor` was the last *live* consumer of the reference winmd. Its
  `extras.winmd` build and both bindgen invocations (reactor + selftest) now resolve
  against `crates/libs/bindgen/default/Windows.Win32.winmd` + `Windows.winmd` explicitly (the reference
  win32metadata winmd is no longer bundled in `default/`). `appmodel.h` was
  added to `win32.toml` so `PACKAGE_VERSION` is now scraped into the in-house corpus
  (faithful shape byte-identical to the previously hand-authored packed union, so the
  reactor bindings diff was zero); `extras.rdl` now references
  `Windows::Win32::PACKAGE_VERSION`. The reactor filters were flattened to the
  `Windows::Win32::<Name>` namespace. Regenerating produced a faithful bindings diff
  — the in-house winmd drops win32metadata's synthesized flag-enum typedefs
  (`MONITOR_FROM_FLAGS`/`SET_WINDOW_POS_FLAGS`/`SYSTEM_METRICS_INDEX` → plain `u32`/`i32`)
  and names `MONITORINFOEXW`'s C++ base field `Base` (not `monitorInfo`); three
  hand-written sites were updated to match (`host.rs`, `pointer_input.rs`). All
  reactor unit tests + 125 selftest fixtures pass. No maintained crate resolves
  against the reference winmd now.
- **IDL as the COM source of truth** — parse `.idl` (or `midl` output) directly for
  COM to recover the pointer-shape attributes the headers don't express as SAL
  (`[unique]`/`[length_is]`/`[iid_is]`), keeping the header path for flat C APIs.

### Tooling & structure
- ~~**Split the clang scraper into a `windows-clang` crate.**~~ — *done.* `clang/`
  is ~6,700 lines — half of `windows-rdl` — and is a self-contained C/C++ →
  `windows-metadata` scraper the RDL reader/writer never touch. It now lives in the
  [`windows-clang`](windows-clang.md) crate, which **depends on `windows-rdl`**
  (clang is a *producer* of RDL text: it reuses `windows-rdl`'s `emit` primitives,
  `formatter`, `implib` reader, and `Error`). This is the opposite of the direction
  first sketched here — the reverse would have kept `clang-sys` in every
  reader/writer build, defeating the goal. The shared surface was larger than just
  `Error`: the RDL-emission primitives (`write_ident`/`write_type`/`write_value`/
  `uuid_to_u128_literal`) are used by *both* the winmd→RDL writer and the header
  scraper, so they were promoted to `windows_rdl::emit`. Reader/writer-only
  consumers (`tool_reactor`, `rdl_roundtrip`, `test_rdl`, `test_metadata`,
  `test_bindgen`, `test_win32_metadata`) now build without libclang; the scrape
  corpus is byte-identical (pure code move)
  ([#4195](https://github.com/microsoft/windows-rs/issues/4195)).
- **Comment pass.** Prune redundant rationale comments in the scrape while preserving
  the faithfulness-rule "why" the ledger depends on.
- ~~**Naturalize the `#[arch]` stragglers on enums and interfaces.**~~ — *done.* The 56
  full-path `SupportedArchitecture` occurrences (42 enums in `winhvplatformdefs`, 14 COM
  interfaces `IDebugControl*` in `dbgeng`, arch-split as whole TypeDefs) now use the
  `#[arch(...)]` short form. Root cause was that — unlike the fn / const / delegate /
  callback / struct / typedef paths — neither the enum nor interface reader called
  `read_arch` and neither writer emitted `write_arch_attr`, so they fell back to the generic
  full-path custom-attribute path. Fixed by wiring `read_arch` + `emit_arch_attribute` into
  `encode_enum`/`encode_interface` (emitted at a fixed position after `encode_attrs` — before
  the derived guid on interfaces — to preserve the winmd attribute order) and
  `write_arch_attr` + a `SupportedArchitectureAttribute` exclusion into `write_enum`/
  `write_interface`. Winmd byte-identical; downstream bindings unchanged.
- **Make `tool_wdk` work exactly like `tool_win32` (whole-header, add-as-needed) — PLAN.**
  *Decision (maintainer):* `tool_wdk` should mirror `tool_win32`'s model — scrape whole WDK
  headers and let downstream `tool_bindings` filters emit only what they
  reference — rather than its current symbol allowlist (`SYMBOLS = ["RtlGetVersion"]` carved out
  of `wdm.h`, `crates/tools/wdk/src/main.rs:26-34`). The allowlist rests on the reasoning that a
  full-header scrape would "drag in the entire kernel-mode driver surface", but that is the same
  cost argument the `appmodel.h` decision rejected for `tool_win32`: the winmd is metadata, not
  code, so unused defs cost only winmd bytes. Adopting the whole-header model means new WDK APIs
  are added the same way as Win32 ones — **just list the header** in a `wdk.toml`-style manifest
  and regenerate, no per-symbol allowlist edit.

  **Key simplification — keep the WDK metadata in the same flat `Windows.Win32` namespace.**
  In this metadata `Windows.Win32` is really just *the global, "not-WinRT" namespace* — the Win32
  API has no namespaces. There is no semantic reason for WDK types to live under a separate
  `Windows.Wdk` namespace; doing so is what would force cross-namespace reference resolution (WDK
  types referencing `Windows.Win32.NTSTATUS` etc. by qualified name). If instead the WDK scrape
  emits into the **same flat namespace**, then a WDK entity referencing `LIST_ENTRY` / `NTSTATUS` /
  `GUID` just names it — and bindgen resolves it by bare name once **both** winmds are loaded
  together (as `tool_bindings` already does: `--in metadata/windows.wdk.winmd
  metadata/windows.win32.winmd`). The `.rdl` still lives in a separate `metadata/wdk/` directory
  and compiles to a separate `Windows.Wdk.winmd`; only the *internal namespace string* is shared.
  With that, the two tools differ **only in their inputs** (which NuGet packages / headers / libs
  they pull) and can run the *same* `write_by_header` engine and driver.

  **What the two tools actually share today vs. don't.** After the provisioning refactor they
  share *one* layer — toolchain provisioning (`windows_clang::ensure_libclang` /
  `assert_libclang_version` / `nuget_package`, see "Toolchain provisioning" above). They still
  **diverge on everything else**: (a) config — `tool_win32` reads an external `win32.toml`
  `Manifest` (headers, satellite-headers, import-libs, profiles, scope, archs); `tool_wdk`
  hardcodes `const`s in `main.rs`. (b) Arch — `tool_win32` scrapes x64+arm64+x86 and arch-merges;
  `tool_wdk` is x64-only. (c) DLL mapping — `tool_win32` recovers per-function DLLs from the
  `import-libs` profile; `tool_wdk` hardcodes one `LIBRARY = "ntdll.dll"` for every symbol.
  (d) Output engine — see below.

  **The one thing that is NOT free: duplicate suppression across the two winmds.** The downstream
  reader does **not** auto-dedup identical `(namespace, name)` type defs across input winmds:
  `Index::iter()`/`items()` yield *every* duplicate and `Index::expect()`/`expect_item()`
  **panic** on more-than-one match (`crates/libs/metadata/src/reader/index.rs:152,211,315`). Today
  `tool_wdk` sidesteps this because its `write` engine excludes anything already in the Win32
  reference (`parser.ref_map.contains_key(name)` skip, `crates/libs/clang/src/lib.rs:1311`), so the
  WDK winmd holds only WDK-net-new types. `write_by_header` has **no** such exclusion, so a naive
  whole-header WDK scrape would re-emit the shared closure (`LIST_ENTRY`, `GUID`, `NTSTATUS`, …
  reachable from the `km` headers via `shared`/`um`) and those would collide with Win32 at bindgen
  time. So the whole plan reduces to **porting the existing exclusion concept to
  `write_by_header`** — and because the namespace is shared, it is a *name-based* skip, **not** the
  cross-namespace qualification machinery: build a `HashSet<String>` of names from an optional
  Win32 winmd and don't emit collected entities whose name is in it (they resolve externally by
  bare name).

  **Effort: moderate, not a large refactor — attainable.** No cross-namespace resolution is needed
  (the hard part is designed away by the shared namespace). Concretely:
  1. **Small engine addition** — give `write_by_header` an optional exclusion winmd: reuse
     `load_reference` to collect its names into a set, and skip emitting any collected entity whose
     name is in the set (mirrors the `write` engine's `ref_map` skip). Gate on the optional input
     so the `tool_win32` path (no exclusion) stays **byte-identical**. ~small, plus a `test_clang`
     golden.
  2. **Mechanical driver sharing** — extend the `Manifest` (or add a sibling) with the fields that
     currently differ as `const`s (NuGet package IDs, include-root segments, lib-root segments,
     prelude, extra clang args, optional SAL shim, optional exclusion winmd, output dir + winmd
     path), then extract `tool_win32`'s orchestration (parse manifest → per-arch parallel scrape →
     arch-merge → `write_by_header` → final winmd) into a driver both tools call. `tool_win32` and
     `tool_wdk` become thin `main.rs` loading `win32.toml` / `wdk.toml`. (Open: driver lives in
     `windows-rdl` or a small shared tool crate — not `windows-clang`, which is the clang engine.)
  3. **Author `wdk.toml` + port `tool_wdk`.** Same flat `root`, `exclude = Windows.Win32.winmd`,
     `headers = ["ntifs.h", "wdm.h", …]` (grow as needed), `scope = [the WDK-specific include
     roots]`, `import-libs = ["ntdll.lib", …]`. Drop `SYMBOLS` and the single hardcoded `LIBRARY`.
     Emit one `metadata/wdk/<stem>.rdl` per header.
  4. **Arch + library-recovery parity.** Decide the WDK arch matrix (start x64-only, or wire the
     same arch-merge — the WDK NuGet ships per-arch `microsoft.windows.wdk.<arch>` packages).
     Replace the hardcoded `ntdll.dll` with per-function DLL recovery from the WDK/SDK import libs.
  5. **Validate + document.** `RtlGetVersion` binding **byte-identical**; `windows-version` still
     builds; `test_clang` goldens unchanged; regen deterministic; update this ledger,
     `windows-clang.md` (the new exclusion capability), and the `tool_wdk` docs.

  **Open questions / risks:** winmd-size of the full `km` closure (`wdm.h` alone ≈ 2000 fns /
  1700 types + `ntifs.h`) — acceptable under "headers are cheap", but measure; **divergent
  duplicates** — the WDK sometimes defines a shared-named type *differently* than the user-mode
  SDK (kernel vs. user struct layout), and the name-based exclusion would silently defer to
  Win32's copy; the reader's `expect` panic is a useful safety net here (a genuinely divergent,
  non-excluded duplicate fails loudly rather than miscompiling), but the excluded ones need a
  spot-check that Win32's definition is right for kernel consumers (same hazard the arch-merge
  `type_sig` fix addressed); whether any `km` headers need satellite-TU handling like the Win32
  device-driver families; and the per-arch WDK NuGet package wiring.
- **Review open issues for missing-API coverage gaps.** The in-house `tool_win32` corpus only
  covers the headers listed in `win32.toml`, so APIs developers actually use can be silently
  absent (whereas the reference winmd scraped a broader surface). Open issues on
  [`microsoft/windows-rs`](https://github.com/microsoft/windows-rs/issues) and
  [`microsoft/win32metadata`](https://github.com/microsoft/win32metadata/issues) are a good
  signal for *which* APIs matter — they indicate what people are reaching for. Periodically
  triage them for coverage gaps and add the defining header to `win32.toml`. Known examples:
  `IVssBackupComponents` (VSS backup — [#4659](https://github.com/microsoft/windows-rs/issues/4659),
  [win32metadata#2270](https://github.com/microsoft/win32metadata/issues/2270)) — **DONE**: added
  `um/vswriter.h` + `um/vsbackup.h` to `win32.toml` (the VSS interfaces live there, not in the
  already-listed `vss.h`), regenerated. Adding `vsbackup.h` surfaced a scraper bug (see below).
  The closure is automatic once the defining header is listed, so most gaps are a one-line
  `win32.toml` addition plus a regen. (`VhfStart` in `shared/vhf.h` was one such gap — the header
  is now listed, so the VHF types and functions are in the corpus; `test_just_core` was switched
  off `VhfStart` because it is an unresolved-library function, see next item.) Not every requested
  API is reachable: **DISM** (`DismOpenSession`,
  [win32metadata#2265](https://github.com/microsoft/win32metadata/issues/2265)) ships `dismapi.h`
  and `dismapi.lib` in the **Windows ADK**, not the pinned Windows SDK NuGet packages, so it is
  out of scope for this SDK-based scrape.
- **GUID-less marker interfaces were dropped — DONE.** The definition emit gate
  (`process_cursor`, `crates/libs/clang/src/lib.rs`) only emitted a C++ `class`/`struct` as an
  interface when it had pure-virtual methods *or* a `__declspec(uuid(...))`. A GUID-less *marker*
  interface — one that derives from a COM interface base but declares no methods of its own
  (`IVssWriterComponentsExt : public IVssWriterComponents`, `DebugBaseEventCallbacks`,
  `CFunctionDiscoveryNotificationWrapper`) — matched neither, so it was silently dropped even
  though the *usage* site already recognizes it as an interface (`is_interface()` walks the base
  chain via `has_interface_base()`). That left dangling type references that failed the arch-merge.
  Fix: add `has_interface_base()` to the emit gate, guarded by `!has_data_fields()` so a genuine
  data struct that inherits an interface base but carries fields (`MFASYNCRESULT`,
  `RTWQASYNCRESULT`) stays a `struct` with a leading `Base:` field. Regression fixture
  `interface_marker_no_guid` covers both arms.
- **Pointer-to-function-*type*-typedef fields collapsed to `*mut u8` — DONE.** A struct field or
  parameter declared as a pointer to a function-*type* typedef (`typedef R NAME(args); … NAME *field;`
  — the SSP `SECPKG_FUNCTION_TABLE`/`LSA_SECPKG_FUNCTION_TABLE` idiom, ICU's `UCharIterator`, RPC's
  `RPC_CLIENT_ALLOC`/`RPC_CLIENT_FREE`, `LDAP_REFERRAL_CALLBACK`, `DNS_SERVICE_CANCEL`,
  `EFFECTIVE_POWER_MODE_CALLBACK`) rendered as opaque `*mut u8`, losing the callback reference.
  Root cause: `clang_getPointeeType` *canonicalizes* the pointee of such a pointer, collapsing the
  named function-type typedef to a bare `CXType_FunctionProto` and dropping the sugar, so the
  pointer branch in `to_type` (`crates/libs/clang/src/cx.rs`) hit its anonymous-function-pointer
  fast-path (`*mut u8`). A function-*pointer* typedef field (`typedef R (*PNAME)(args); … PNAME f;`)
  was unaffected because its field type is the typedef directly (no extra `*`), so it resolves by
  name to the delegate. Fix: when the pointee is a function proto, recover the typedef name from the
  *pointer's own* type spelling (which still reads `"NAME *"`) via `named_function_typedef_pointer`
  and emit the bare named delegate — the same implied-pointer convention that a function-pointer
  typedef field already uses (`p: PNAME`, no `*`). Only the exact `<identifier> *` shape is recovered;
  anonymous function pointers (`int (*)(int)`) and multi-level pointers still map to `*mut u8`, and a
  `NAME **` field correctly becomes `*mut NAME` (one indirection absorbed by the delegate). Corpus
  ripple: 9 files, 118/118 symmetric type-swaps (`ntsecpkg`, `icu`, `rpcndr`, `rpcdce`, `rpcdcep`,
  `sapi`, `windns`, `winldap`, `powersetting`); zero downstream `bindings.rs` diff. Regression fixture
  `fn_type_typedef_field` (flat mode, as `tool_win32` scrapes).
- **Pinned SDK version — consider a tracked bump to 25H2 (`10.0.28000.x`).** The scrape is pinned to
  `SDK_VERSION = "10.0.26100.8249"` (`crates/tools/win32/src/main.rs`), the newest *stable 24H2
  (build 26100)* servicing SDK. NuGet already ships a full generation newer —
  `Microsoft.Windows.SDK.CPP` `10.0.28000.x` (25H2 / "Germanium", latest `10.0.28000.2270`). A bump
  is deliberately *not* required to close the current triage gaps: several reported-missing symbols
  (`PF_ARM_V82_FHM`/`PF_ARM_V83_FCMA` [win32metadata#2250], `EnumEnabledLayoutOrTip`
  [win32metadata#2245]) were validated to be **absent from the `28000.2270` headers too**, so
  updating the pin would not surface them — those issues are stale/insider-only relative to the
  public SDK. Bumping is therefore its own reviewable "target 25H2" change, not part of coverage
  triage: bump all three `Microsoft.Windows.SDK.CPP{,.arm64,.x86}` packages to a matching `28000.x`,
  update `SDK_INCLUDE_DIR` (`10.0.26100.0` → the 28000 include folder), regenerate, and review the
  (large) corpus diff of newly-added and changed APIs.
- **`UNICODE` is deliberately NOT defined in the scrape — keep it that way (measured).** The
  translation unit is built with `CLANG_ARGS = ["-x", "c++"]` and a prelude that defines only
  `SECURITY_WIN32` (`crates/tools/win32/src/main.rs`) — crucially **not** `UNICODE`/`_UNICODE`. This is
  intentional. A one-off experiment defining `-DUNICODE -D_UNICODE` and re-scraping measured the exact
  trade-off: it **drops 71 real exported functions and adds 0**. The dropped set is every family whose
  *bare, unsuffixed name is the ANSI export* guarded by a `#define name nameW` alias — the entire
  winldap `ldap_*` family (`ldap_open`, `ldap_add`, `ldap_bind`, `ldap_search`, … ≈ 60) plus bare-ANSI
  wininet functions (`DeleteUrlCacheEntry`, `InternetDial`, `InternetGetConnectedStateEx`,
  `InternetTimeFromSystemTime`, `SetUrlCacheEntryGroup`, …). With `UNICODE` defined the bare name
  macro-expands to the `…W` symbol at every occurrence, so clang never sees a declaration named
  `ldap_open` and the ANSI export is lost. The *only* upside is that generic text-mapped **typedef
  aliases** flip Unicode-first (`type LPTSTR = PWSTR`, `LPCTSTR = PCWSTR`, `DOC_INFO_1 = DOC_INFO_1W`,
  `LPOSVERSIONINFO = LPOSVERSIONINFOW`, …) — `type X = Y` alias changes only, **no new symbols**.
  Because the no-`UNICODE` scrape already captures *both* the bare-ANSI declaration *and* the explicit
  `…W` declaration as two distinct symbols, it is strictly higher-coverage. Defining `UNICODE` is
  therefore a **net regression** and is rejected. The reference win32metadata achieves Unicode-first
  *without* the loss by scraping ANSI and Unicode in **separate passes and merging** — a much larger
  architectural change than a compile flag; not worth it for the minor generic-alias cosmetics. The
  latent consequence (a single-variant generic-typed API like `CfGetPlaceholderStateFromFindData`
  resolving to the ANSI struct, [win32metadata#2252](https://github.com/microsoft/win32metadata/issues/2252))
  is accepted; the current corpus has **zero** such leakage (audit: no non-`A` function references an
  ANSI struct).
- **Cloud Filter API (`cfapi.h`) — DONE (added).** `cfapi.h` + `cldapi.lib` are now in `win32.toml`;
  the rescrape emits a new `cfapi.rdl` with 37 `Cf*` functions (`CfGetPlaceholderStateFromFindData`,
  `CfConnectSyncRoot`, `CfExecute`, …) all mapped to `cldapi.dll`, with **zero** ripple to other `.rdl`
  files and **zero** downstream `bindings.rs` diff. As expected under the (correctly) undefined `UNICODE`,
  the single-variant `CfGetPlaceholderStateFromFindData(const WIN32_FIND_DATA *)` resolves its param to
  the `WIN32_FIND_DATA` alias (→ `WIN32_FIND_DATAA`) — accepted as the faithful no-`UNICODE` reading,
  matching how every other generic single-variant declaration is handled.
- **Internet Shortcut COM (`IntShCut.h`) — DONE (added).** `IntShCut.h` is now in `win32.toml`; the
  rescrape emits a new `intshcut.rdl` capturing the `IUniformResourceLocatorA`/`IUniformResourceLocatorW`
  interfaces (`SetURL`/`GetURL`/`InvokeCommand`), the `URLINVOKECOMMANDINFO[AW]` structs, and the
  `IS_E_*`/`URL_E_*` error constants (win32metadata#2260). The 7 exported dialog functions
  (`TranslateURL[AW]`, `URLAssociationDialog[AW]`, `MIMEAssociationDialog[AW]`, `InetIsOffline`) land with
  an empty `#[library("")]` because `url.dll`'s `url.lib` is not shipped in the pinned SDK lib tree — the
  documented empty-library limitation; the COM interfaces are the valuable part. Zero ripple to other
  `.rdl` files, zero downstream `bindings.rs` diff.
- **WinRT per-feature interop headers (`windows.ui.interop.h`, `windows.graphics.display.interop.h`) —
  latent, deferred (win32metadata#2186).** `GetWindowFromWindowId` (in `windows.ui.interop.h`) takes an
  `ABI::Windows::UI::WindowId` parameter — a WinRT *projection* type — so it cannot be scraped without
  dragging in the `ABI::Windows::*` projection surface the manifest deliberately excludes (see the WinRT
  interop note above). `IDisplayInformationStaticsInterop` derives from `IInspectable` and returns via
  `riid`/`void**`, so it *could* be added cleanly, but it opens a per-feature `*.interop.h` expansion that
  is a scope decision rather than a bug. Left out of the flat COM/C interop set for now.
- **Recover missing `#[library("")]` function → DLL mappings — DONE (per-DLL libs).** An empty
  `#[library("")]` is emitted when no import library in the `desktop` profile (`win32.toml`
  `import-libs`) claims the symbol, so the faithful function → DLL mapping cannot be recovered.
  Bindgen would emit such a function as `link!("" …)`, a hard `E0454 "link name must not be empty"`
  error if a consumer ever filtered one into a build (this is what broke `test_just_core` on
  `VhfStart`). The risk is latent — no in-tree `bindings.rs` emits `link!("")` because the flat
  crates only filter in already-resolved functions — but it blocked any future filter reaching an
  unmapped symbol and left the metadata incomplete.

  **Fix applied:** cross-referencing the empty names against the DLL each gets in the
  reference-winmd-derived `windows-sys` bindings showed the recovery is overwhelmingly **just more
  per-DLL import libs**, not a new mechanism. Appended **32 per-DLL libs** to the `desktop`
  `import-libs` list (`icuuc`, `icuin`, `esent`, `webservices`, `odbc32`, `icu`, `clfsw32`,
  `msacm32`, `usp10`, `wsdapi`, `hlink`, `icm32`, `credui`, `mspatcha`, `schannel`, `comsvcs`,
  `gpedit`, `scarddlg`, `cryptnet`, `wcmapi`, `rpcproxy`, `slcext`, `compstui`, `query`,
  `msctfmonitor`, `shdocvw`, `vertdll`, `icmui`, `normaliz`, `dflayout`, `wlanui`, `mmdevapi`) and
  re-scraped (`cargo run -p tool_win32`, ≈ 242 s). Empty count dropped **2739 → 757** (−1982). The
  diff is *purely* `#[library(...)]` attribute changes across 41 rdl files (1982 insertions + 1982
  deletions, zero other lines) plus the regenerated bundled `Windows.Win32.winmd`. `tool_bindings`
  regen is byte-identical (no `bindings.rs` filters a re-mapped function) and `windows-bindgen`
  tests pass. Ordering `icuuc`→`icuin`→`icu` recovers ICU as the reference's split
  `icuuc.dll`/`icuin.dll` (the combined `icu.lib` catches the rest).

  **Append-only is zero-regression:** import-lib resolution is first-wins (`win32.toml` comment:
  "the most specific library that claims a symbol keeps it"), so appending libs at the *end* can
  only fill previously-empty mappings — it never re-claims an already-resolved symbol.

  **Remaining 757 residue is by-design / not lib-fixable:**
  - **609** aren't in the reference winmd at all — in-house-only surface (callbacks, inline/macro,
    non-exported) that genuinely has no import library; these correctly stay empty.
  - **94** are `api-ms-win-*` API-set exports, left empty in the committed `desktop` corpus **by
    design** — they resolve only under the opt-in `--profile onecore`/`onecoreuap` overlay
    (`win32.toml [profiles]`), which is never applied to the committed base.
  - **28** map (in the reference) to a lib we *already* list (`kernel32` 13, `advapi32` 8, `ole32`
    2, `version` 2, `wlanapi`/`shlwapi`/`gdi32` 1 each) but the symbol isn't in our SDK's import lib
    for that DLL — a manual-override case, not fixable by adding libraries.

  Follow-up (optional, low priority): a `win32.toml` manual-override map for the ~28 + `vhfum.dll`
  hand-authored-string cases, and a decision on whether to ship the onecore api-set mappings in the
  base corpus.
- **Move the root `winmd/` directory into the `tool_reactor` crate — DONE.** The repo-root
  `winmd/` directory held the WinUI / Windows App SDK input winmds
  (`Microsoft.UI.Xaml.winmd`, `Microsoft.Web.WebView2.Core.winmd`, the `Microsoft.Windows.*`
  app-runtime winmds, …) plus the generated `extras.winmd`. Just as `tool_package` owns its
  unique reference winmd under `crates/tools/package/reference/`, these 27 files now live under
  `crates/tools/reactor/winmd/` (`git mv`, tracking preserved), making the dependency explicit
  and de-cluttering the repo root. Consumers updated: `tool_reactor`
  (`crates/tools/reactor/src/main.rs` — `MetadataResolver::load`, `.output(...)`, and both
  `--in` args; tests in `metadata.rs`/`toml_parser.rs` — `../../../winmd` → `winmd`) **and**
  `tool_webview` (`crates/tools/webview/src/reactor.txt` — `--in winmd` → `--in
  crates/tools/reactor/winmd`; webview's `reactor.txt` filter shares these WinUI winmds for its
  reactor-integration bindings). No CI / workspace references to the old path.
- **`__MIDL__*` synthetic parameter names leaked into the RDL — DONE.** When IDL method
  parameters have no name, the MIDL compiler synthesises one of the form
  `__MIDL__<Interface>NNNN` (e.g. `__MIDL__IHolder0000`, `__MIDL__ContextInfo20000`). These
  compiler-internal names surfaced as parameter names in `metadata/win32/*.rdl` (21 cases
  across `comsvcs`, `imapi2`, `mfidl`, `strmif`). **Fix:** `parse_params`
  (`crates/libs/clang/src/annotation.rs`) now treats a name matching
  `is_midl_synthetic_param_name` (`__MIDL__` prefix, cx.rs) the same as an empty name and
  falls back to its positional `param{idx}` naming; real parameter names are untouched.
  Regression: `test_clang` fixture `midl_param_name.h`. Diff is contained to the 4 rdl files
  above + regenerated winmd (no downstream `bindings.rs` change — none of those interfaces
  are in a minimal filter). Distinct from the `__MIDL___MIDL_itf_*` file-scope *type*
  placeholders handled by `is_midl_placeholder_tag`.
- **Reference-winmd retirement follow-ups** (gated on the frozen item below): once
  nothing consumes the reference winmd, bindgen's `to_const_type`/`to_const_ptr` and
  the `PWSTR` → `PCWSTR` reconstruction become dead and can be removed.

### Frozen (not planned)
- **`tool_package` and the monolithic `windows` / `windows-sys` crates** stay on the
  win32metadata reference winmd as **frozen legacy**. They are not migrating
  to the flat in-house winmd: the reference winmd's 337 editorial sub-namespaces map
  1:1 to 337 Cargo features, and a flat swap would collapse the published surface into
  one feature-less module — a catastrophic breaking change. Fixing the monoliths for
  the new metadata is not worth it; the reference winmd is retained at
  `crates/tools/package/reference/` (moved out of the bindgen `default/` bundle, which
  is now in-house) and `tool_package` points `--in` at it explicitly to serve them.

---

## Deep branch review — `rdl-future` vs `master` (2026-07-04)

> Snapshot review of the 145-commit `rdl-future` branch (merge-base `4fdf2bc2`). Scope: the
> in-house Win32 metadata scrape (`crates/libs/rdl`, `crates/tools/win32`, `crates/tools/wdk`),
> the `windows-metadata` arch-merge, `windows-bindgen` projection changes, core hand-code, docs,
> and tests. Reviewed by parallel deep-review passes over each subsystem plus direct spot-checks.
> Findings are recorded here (not yet actioned) — the maintainer reviews before any change.

### Overall assessment
The branch is in good shape: **all `test_core` / `test_clang` / `test_rdl` / `test_bindgen`
suites pass (39 tests)**, the reader/writer round-trip is symmetric, `implib.rs` binary parsing
is fully bounds-checked, the arch-merge is deterministic (`BTreeMap` / insertion-ordered `Vec`,
no `HashMap` reaches output), and test coverage is strong (69 clang input/expected fixtures plus
metadata roundtrip/parity, implib, and the `win32_metadata` golden-slice test). Docs — especially
the editorial-deviation ledger — are thorough and accurate. The findings below are mostly
latent/low-severity; **one is a High-severity latent ABI bug** worth fixing.

### Findings by area

#### `windows-metadata` arch-merge (`crates/libs/metadata/src/merge/mod.rs`)
- ~~**[High] `type_sig()` omits `AlignmentAttribute` — arch-divergent forced alignment can silently
  collapse.**~~ — *fixed.* `type_sig` now folds the `AlignmentAttribute` value into the signature
  (`format!("{:?}", a.value())` for `find_attribute("AlignmentAttribute")`), so two per-arch copies
  identical in fields/layout but differing only in `__declspec(align(N))` raised alignment (the sole
  winmd encoding of which is that attribute — `ClassLayout` can only *lower* alignment) no longer
  collapse to one arch-neutral copy that drops the other arch's `#[repr(C, align(N))]`. The stale doc
  comment claiming the sig already covered "any forced over-alignment" was corrected. Regression:
  `arch_divergent_forced_alignment_splits` in `arch_roundtrip.rs` (align 16 vs 32 → split 2 + 4).
- ~~**[Medium] Subset-present divergent types collapse to `copies[0]`.**~~ — *fixed.* The merge loop
  no longer has a separate `present_mask != all_arches_mask` branch that emitted a subset type
  unconditionally from `copies[0]`. Value types now always go through the `type_sig`/`by_sig`
  structural split (each shape-group tagged with its arch union, `Some(0)` only when the group spans
  every arch in the run), so a type present on a subset of arches that *diverges* across that subset
  is split per arch instead of collapsing to `copies[0]`. The apis container (`Class`) still takes
  the member-union path. Regression: `subset_present_divergent_type_splits` (CTX on x64+arm64 only,
  divergent → split 2 + 4).
- ~~**[Low] `type_sig()` ignores enum member constant values.**~~ — *fixed.* The field portion of the
  signature now includes `f.constant()` (`{name}:{ty}={value}`), matching the apis-container member
  key, so an enum whose members hold different per-arch values splits instead of collapsing and
  dropping the divergent values. Regression: `arch_divergent_enum_constant_values_split` (A=1,B=2 vs
  A=10,B=20 → split 2 + 4).
- **REGENERATED:** the committed in-house Win32 winmd (now
  `crates/libs/bindgen/default/Windows.Win32.winmd`) was re-derived via `tool_win32`
  (libclang 18.1.1 + the pinned SDK NuGet packages, both already provisioned locally — see the
  [Toolchain provisioning](#toolchain-provisioning) note) and the diff **confirms real cases in the
  current corpus** — every change is a previously-collapsed arch-divergent type now split correctly:
  - **Subset-present divergence (the biggest impact):** the whole `winhvplatformdefs` Hyper-V
    namespace (present on X64+Arm64 only) plus `winnt`'s SEH surface (`DISPATCHER_CONTEXT`,
    `RUNTIME_FUNCTION`, `SCOPE_TABLE`, `GET_RUNTIME_FUNCTION_CALLBACK`, `PEXCEPTION_FILTER`,
    `PTERMINATION_HANDLER`, …) were emitted from `copies[0]` (the x64 shape) with **no `type_sig`
    check**, so Arm64 was silently getting x64 enum members / union layout / struct layout /
    callback signatures. Now each splits into `#[arch(Arm64)]` + `#[arch(X64)]` copies.
  - **Forced alignment:** `clfs.rdl`'s `CLS_SCAN_CONTEXT` splits into `#[align(8)] #[arch(X86)]` +
    `#[arch(X64 | Arm64)]` — x86's forced over-alignment was previously dropped.
  - **Redundant all-arch tags normalized:** duplicate same-named all-arch defs in `d3dkmthk`
    (`OBJECT_ATTRIBUTES`) and `ntsecapi` (`STRING`/`UNICODE_STRING`/`PSTRING`/`PUNICODE_STRING`) now
    drop their explicit `#[arch(X86 | X64 | Arm64)]` for the arch-neutral form (`Some(0)`).
  Downstream `tool_bindings` output is **byte-identical** (none of these namespaces are referenced by
  the maintained minimal-binding crate filters), so the fix corrects the winmd/RDL corpus without
  disturbing any generated bindings.
- Sound: determinism, the method-signature fix (delegate/callback Invoke-only divergence +
  `HSTRING_HEADER` nested recursion), the bindgen `minimal_type_map` arch-sibling fan-out, and the
  `USize`/`ISize` constant round-trip were all reviewed and found correct.

#### RDL reader / writer (`crates/libs/rdl/src/{reader,writer,implib,lib}.rs`)
- ~~**[Low] `merge_arch_rdl` uses a fixed process-shared scratch path.**~~ — *fixed.* The scratch
  dir is now uniquely named (`win32-arch-merge-<pid>-<nanos>`) so concurrent merges never collide,
  and a `ScratchDir` `Drop` guard removes it on every return path — including the `?` early-returns
  the previous end-of-function `remove_dir_all` skipped. Kept dependency-free (no `tempfile`), in
  keeping with the crate's minimal-dependency footprint.
- ~~**[Low] Writer can emit a multi-arg pseudo-attribute the reader rejects.**~~ — *fixed.* A
  property-bound pseudo (`len_param`/`len_const`/`size_param`) is now only chosen when its property
  is the attribute's *sole* argument (`pseudo_for_metadata` requires `arg_names == [prop]`); a
  hypothetical multi-valued `NativeArrayInfo`/`MemorySize` instance falls back to the fully-qualified
  named spelling, which round-trips. Behaviour-preserving for the single-value corpus (winmd
  byte-identical); regression `prop_bound_pseudo_requires_sole_argument` in `lib.rs`.
- Sound: `implib.rs` binary archive parsing is genuinely well-bounded (every offset via
  `checked_add`/`.get()`/length-filtered slices; member walk always advances) — no truncated input
  can panic. Reader/writer align/arch/packed symmetry and nested-anon inline round-trip verified.

#### Tool drivers (`crates/tools/win32`, `crates/tools/wdk`)
- ~~**[Low] Shared clang-resource temp/cache path.**~~ — *fixed.* The three download archives
  (libclang wheel, SDK nupkg, clang-resource tarball) now use a per-process `TempFile` helper
  (`%TEMP%\<pid>-<nanos>-<name>`) that is removed on `Drop`, so concurrent runs never share an
  in-flight download and nothing is left behind. The `target/win32/clang-resource/<ver>` *cache*
  dir is still shared, but is content-addressed by version and only written once. (Same theme as
  the `merge_arch_rdl` temp path; kept dependency-free — no `tempfile`.)
- **[Perf] Import libs re-resolved per-arch.** `win32/src/main.rs:417-420` — each of the 3 arch
  workers re-runs the import-lib `resolve()` filesystem scan. Known backlog item ("resolve once and
  cache"); a clear cache-once opportunity in the ~220s×3 scrape.
- ~~**[Low] `ntddstor.h` duplicated** in `win32.toml`~~ — *fixed.* `ntddstor.h` was listed in both
  `headers` and `satellite-headers`; it is definitionally a satellite device-driver header (sibling to
  `ntddcdrm`/`ntddtape`), so the stray `headers` entry was removed. A new `assert_no_duplicate_headers`
  fails fast if any name recurs across the two lists, so a future accidental duplicate is caught rather
  than silently absorbed by USR-dedup. Regenerating confirmed the corpus is **byte-identical** (the
  header's content still comes wholly from the satellite TU).
- **[Low] Hard panics on missing env / NuGet layout.** `wdk/src/main.rs:208-209` +
  `win32/src/main.rs:499-500` panic if both `NUGET_PACKAGES` and `USERPROFILE` are unset;
  `main.rs:513-527` / `wdk:216-233` panic if the pinned NuGet restore layout is absent. Acceptable
  for a dev tool but unfriendly in sandboxed CI.
- Sound: the 3-arch parallel scrape is data-race safe (each job writes its own `rdl_dir`/winmd;
  resource dir resolved before the parallel section) and output ordering is deterministic
  (`rdl_paths` sorted before merge).

#### Core hand-code (`crates/libs/core`)
- Sound *(verified)*: `guid.rs::new()` correctly uses the faithful `RPC_STATUS = i32` — inline
  `HRESULT_FROM_WIN32` (`status <= 0 ? status : (status & 0xFFFF) | 0x80070000`) exactly matches the
  Win32 macro, success preserved on `0`/`1824` (`RPC_S_UUID_LOCAL_ONLY`). `imp/bindings.rs` changes
  (FARPROC x86 `i32` / else `isize` arch-split, flag-enum→`u32`, `*mut` `CoTaskMemFree`,
  `HMODULE = HINSTANCE`) are all faithful projections.

#### Docs & plan
- `docs/crates/windows-rdl.md` is accurate and thorough; the editorial-deviation ledger is a
  genuine single-source-of-truth. Stale `foundation_seed`/"Foundation seed" references were
  corrected this session (the seed is deleted; `metadata.rdl` is attribute-only).
- `plan.md` "In review (uncommitted)" items 1–2 (callback SAL, tool_reactor/appmodel) are now
  committed (`6fa0fcd1d`, `8364afa6a`) — the section should move to "Landed".

### Cross-cutting themes
1. **Fixed shared temp/scratch paths** ~~recur (`merge_arch_rdl` scratch, clang-resource cache) —
   low severity as tools run singly.~~ — *resolved.* The `merge_arch_rdl` scratch dir and all three
   `tool_win32` download archives now use unique per-process names with `Drop`-guarded cleanup (no
   `tempfile` dependency); the only remaining shared path is the version-content-addressed
   `clang-resource` *cache* dir, which is written once.
2. **Import-lib resolution is repeated 3× per arch** — the main standing perf item in the scrape.
3. **Dev-tool robustness**: ~~several hard panics on missing SDK/NuGet env; fine for local use, worth
   friendlier diagnostics for fresh checkouts / CI (ties into the "on-demand toolchain provisioning"
   backlog item).~~ — *largely addressed.* `tool_win32` now self-provisions libclang and the SDK on a
   miss (see [Toolchain provisioning](#toolchain-provisioning)), and the remaining fetch failures panic
   with the failing command plus a manual fallback.

#### Clang scraper (`crates/libs/rdl/src/clang/*`)
The ~4000-line scraper diff (`canon.rs`, `mod.rs`, `const.rs`, `cx.rs`, `annotation.rs`, `fn.rs`,
`struct.rs`, `typedef.rs`, `interface.rs`, `enum.rs`, `field.rs`, `callback.rs`, `collector.rs`) is
**unusually high quality and defensively written**: checked-sub token scans, poison-macro isolation
in the const evaluator, USR-keyed dedup with definition-outranks-forward-decl, deterministic
AST-value gating instead of diagnostic parsing. The scalar-collapse allowlists, the
definition-suppression/reference-collapse pairing, the SAL capture, the calling-convention backward
token scans, and the bitfield/alignment layout math (matches MSVC) were all cross-checked and found
correct. Two low-severity findings:
- **[Low] Subtraction overflow on a locationless error diagnostic.** *(verified)* `mod.rs:908`
  (also pre-existing at `:1216`) computes `(diag.column - 1).try_into().unwrap()` where
  `diag.column` is `u32` (`cx.rs:1012`). A clang error diagnostic with no source location (driver /
  command-line errors, some fatal errors) reports `column == 0`, so `0u32 - 1` panics with "attempt
  to subtract with overflow" in debug/test builds — turning a real, reportable header/argument error
  into a confusing overflow panic on the exact path meant to surface it. Fix:
  `diag.column.saturating_sub(1)`.
- **[Low, non-issue for current production] SAL buffer-size capture only on the `AnnotateAttr`
  path.** `annotation.rs:152-183` — `capture_sal_size` (populating `NativeArrayInfo`/`MemorySize`
  from `_*_reads_(n)`/`_*_writes_(n)`) is called only in the `CXCursor_AnnotateAttr` arm; the
  `CXCursor_UnexposedAttr` arm only runs `apply_sal_string` per token, dropping the size argument.
  The production scrape feeds SAL via `sal.h`'s `__attribute__((annotate("…")))` stubs — the
  `AnnotateAttr` path — so sized-buffer metadata is captured correctly today. This only becomes a
  bug if the `UnexposedAttr` (real-`sal.h` + `--target=…-msvc`) path is ever made the one carrying
  sized SAL. Worth a doc note or a guard so it can't silently regress.

### Review complete
All four subsystem passes plus direct spot-checks are done. Net: **one High-severity latent ABI
bug** (`type_sig` alignment omission), a handful of Low/Medium latent or robustness items, and no
correctness issues in the hot paths that current tests exercise. The branch is sound; the High item
is the one worth fixing before this metadata becomes the canonical foundation.
