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
reverse (`.winmd` → canonical RDL) and can ingest C/C++ headers (via `clang`)
when an API ships only as a header and has no metadata of its own.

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

When an API ships only a C/C++ header, `clang()` parses it into RDL, which the
`reader` then compiles to metadata. Each header is parsed as its own translation
unit — only its own top-level declarations are emitted, not the things it
`#include`s — so list every header you need as a separate `input`:

```rust,no_run
windows_rdl::clang()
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
  `Windows.Win32.winmd` into `extras.winmd`, and feeds that to
  `windows_bindgen::bindgen` together with the standard metadata to generate the
  [`windows-reactor`](windows-reactor.md) bindings.
  (`crates/tools/reactor/src/main.rs`.)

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

---

## Future work — replacing win32metadata

The long-term goal for `windows-rdl` mirrors what [`windows-reactor`](windows-reactor.md)
is to WinUI/Reactor C# and what [`windows-canvas`](windows-canvas.md) is to Win2D:
a self-contained, idiomatic-Rust alternative to a large external dependency. Here
that dependency is Microsoft's [**win32metadata**](https://github.com/microsoft/win32metadata)
project (and its sibling [**wdkmetadata**](https://github.com/microsoft/wdkmetadata)),
which produces the `Windows.Win32.winmd` and `Windows.Wdk.winmd` files that drive
nearly all Win32/WDK code generation in this repository. Those two `.winmd` files
currently live, pre-built, in `crates/libs/bindgen/default` and are treated as an
opaque upstream input. The aim is to regenerate them ourselves, from the Windows SDK
and WDK headers, using `windows-rdl` — and eventually retire the dependency.

### Design principle: faithful, source-expressed metadata

The intended design departs deliberately from win32metadata's. win32metadata aims
to be *higher level* than the headers: it synthesizes friendly constructs (loose
constants promoted to enums, handle lifetimes, struct-size fields) and encodes them
with a large vocabulary of custom attributes, backed by an enormous body of
hand-curated configuration — in the WinSDK generation folder alone, `libMappings.rsp`
(~27k lines), `supportedOS.rsp` (~17k lines), `documentationMappings.rsp` (~90k lines),
`enums.json` (~37k lines, loose constants → enums), `requiredNamespacesForNames.rsp`,
`WithSetLastError.rsp`, `autoTypes.json`, and the `manual/` overrides.

We do **not** want to reproduce that curation in Rust, and we do **not** want the
higher-level reinterpretation. The goal is metadata that is *faithful to the
original source* — emitting only what is **directly expressed in the source
language**:

- **SAL annotations** — `_In_`/`_Out_`/`_Inout_`/`_opt_` (direction, optionality),
  `_In_reads_(n)`/`_Out_writes_(n)`/`_..._bytes_(n)` (array and buffer sizing),
  `_Reserved_`, `_COM_Outptr_`, `_Ret_*`, `_Analysis_noreturn_`, the `_z_` string
  forms.
- **`__declspec`** — `uuid(...)` (GUIDs), `noreturn`, `align(n)`, `dllimport`,
  `deprecated`.
- **C/C++ language constructs** — `const`, `enum class` (scoped enums), `#pragma pack`
  / declared alignment, unions, bitfield widths (`int x : 3`), `typedef`, function
  calling conventions (`__stdcall`/`__cdecl`).
- **Header signal macros** — `DEFINE_ENUM_FLAG_OPERATORS(E)` marks a flags enum;
  this is a genuine, faithful source signal (not a guess).
- **IDL attributes** (for COM) — `[in]`/`[out]`/`[retval]`/`[size_is]`/`[length_is]`/
  `[unique]`/`[iid_is]`/`[propget]`/`[propput]`. IDL is the *authored* source of truth
  for COM and is richer than the MIDL-generated headers we scrape today.

Anything that is **not** in the source — handle disposal functions, handle
convertibility, struct-size auto-fill, "can return multiple success values",
documentation URLs, OS-version availability, `SetLastError` behaviour, loose-constant
→ enum promotion — is **out of scope for the metadata**. Where such ergonomics are
genuinely valuable (e.g. RAII handle wrappers), they belong in the hand-written
projection layer (the `windows` crate), not smuggled into the metadata as synthetic
attributes.

### Partitioning: by defining header, not editorial namespace

The Windows SDK is a **flat C namespace** — there are no namespaces in the headers, and
every symbol name is **globally unique** (the compiler would reject two `struct FOO`).
A probe over the shipped `Windows.Win32.winmd` confirms it empirically: of **34,552**
distinct type names, only **8 (~0.02%)** appear in more than one namespace, and those are
genuinely distinct COM interfaces that happen to share a name (`IComponent`, `IImageList`,
…) plus `Apis` (win32metadata's synthetic per-namespace function holder — an artifact we
don't even produce). So namespaces are **not** needed for disambiguation; they are an
**editorial overlay** win32metadata invented, with no source signal to recover — `wingdi.h`
nowhere says "I am Gdi", and win32metadata freely overrides physical location anyway
(`ENUMTEXTMETRICA`/`DOCINFOA` live in `wingdi.h` but ship in `Globalization`/`Storage.Xps`).

Trying to *re-derive* that taxonomy from source is therefore a category error. Instead the
canonical RDL lives in a **single flat namespace** (`Windows.Win32`, matching the SDK's own
flat C namespace), split across **one file per defining header** — the one faithful,
mechanical signal for *where to write* each declaration:

- **clang-native.** Every cursor carries its source location, so the defining header is an
  **intrinsic, total, zero-cost** property of *every* declaration. It selects the output
  *file* (`windef.rdl`, `winnt.rdl`, …) so the snapshot stays browsable and diffable; it is
  **not** a namespace. The DLL, by contrast, is invisible to clang (recovered separately from
  import libs) and exists only for *functions* — types have no DLL.
- **Stable.** A symbol's defining header barely moves across SDK versions, so the snapshot's
  *file structure* stays put (clean git diffs). DLLs drift — forwarders (`kernel32`→
  `kernelbase`), API sets, version migration — so per-DLL would churn the layout itself.
- **Canonically deduplicated by clang.** The SDK repeats the same declaration across many
  headers (include-guard idioms, MIDL proxy/stub pairs, shared typedefs). clang's **USR**
  gives each entity one stable identity across every redeclaration, so the closure emits each
  entity **exactly once**, in its defining header's file (a definition outranks a forward
  declaration). Cross-file references are **bare names** that resolve within the one flat
  namespace — no `super::Header::` qualification, no per-namespace owner table, no upstream
  reference, no claims, no filter. A probe over the 168-file, ~40 000-entity closure confirms
  **zero** names appear in two files.

The exporting **DLL is retained as a faithful per-function attribute** (`#[library("…")]`,
already recovered from the import libs), so per-DLL truth is preserved as *data* without
making the unstable, partial DLL the structural key. Any friendlier grouping — matching the
legacy `windows` module layout, a per-DLL view, coarser subsystems — becomes an **optional
downstream map over the flat namespace**: deferred, swappable, and never contaminating the
canonical snapshot. This supersedes both the earlier per-namespace routing experiment (claims
+ the in-house resolution table) *and* the interim per-header-*namespace* model: per-header
namespaces manufactured spurious cross-namespace differences (synonymous typedef aliases like
`ULONG`/`DWORD`/`u32`, differing param names, `super::` qualification of the same target) that
hid the fact a repeated declaration is one canonical entity. A flat namespace forces
one-definition-per-name, which *is* canonical metadata.

### Evidence: our own consumer needs very little

The strongest validation of this direction comes from the only consumer that matters
here — [`windows-bindgen`](windows-bindgen.md). A survey of every attribute bindgen
actually reads shows it depends on a *small* set, and almost all of it is
source-expressed:

| Attribute bindgen reads | Source it comes from | Verdict |
| --- | --- | --- |
| param `In`/`Out`/`Optional` flags | SAL `_In_`/`_Out_`/`_opt_`, IDL `[in]`/`[out]` | **keep** (faithful) |
| `NativeArrayInfo` | SAL `_reads_`/`_writes_`, IDL `[size_is]` | **keep** (faithful) |
| `MemorySize` | SAL `_..._bytes_` | **keep** (faithful) |
| `Const` | C `const` | **keep** (faithful) |
| `RetVal` | IDL `[retval]` | **keep** (faithful) |
| `Reserved` | SAL `_Reserved_` | **keep** (faithful) |
| `ComOutPtr` | SAL `_COM_Outptr_` | **keep** (faithful) |
| `DoesNotReturn` | `__declspec(noreturn)`, `_Analysis_noreturn_` | **keep** (faithful) |
| `ScopedEnum` | C++ `enum class` | **keep** (faithful) |
| `Flags` | `DEFINE_ENUM_FLAG_OPERATORS` | **keep** (derive from macro) |
| `SupportedArchitecture` | scrape per-arch + `merge()` | **keep** (already works) |
| `RAIIFree` | curated table | **drop** (synthetic) |
| `AlsoUsableFor` | curated table | **drop** (synthetic) |
| `InvalidHandleValue` | curated table | **drop** (synthetic) |
| `CanReturnMultipleSuccessValues` | curated table | **drop** (synthetic) |

So the editorial attributes bindgen still reads reduce to a handful of handle/HRESULT
embellishments — `RAIIFree`, `AlsoUsableFor`, `InvalidHandleValue`,
`CanReturnMultipleSuccessValues`. These are exactly the synthetic constructs we are
choosing not to emit. **Consequence:** bindgen must be adjusted so it no longer
*requires* them. Concretely, handle detection is already structural (a single-field
struct named `Value` of primitive type — no `NativeTypedef` attribute needed), so the
typedef shape survives; what changes is that the RAII close-function, handle
convertibility, and invalid-value plumbing move to the hand-written projection layer
or are dropped. This is a bounded, well-understood bindgen change, not new metadata
config.

Equally important is what bindgen **does not** read at all: `StructSizeField`,
`AssociatedEnum`, `AssociatedConstant`, `Documentation`, `SupportedOSPlatform`,
`NativeBitfield`, `MetadataTypedef`. Bitfields, for example, are consumed purely as
their `_bitfieldN` backing fields; we therefore only need to emit the backing field
(faithful to the struct's actual layout), not a `NativeBitfield` descriptor. Every one
of these can simply be omitted.

### First cutover — `windows-strings` on the in-house winmd

The scrape is now wired into the build as a committed artifact. The merged winmd is
re-derived from the RDL corpus on every `cargo run -p tool_win32` and published to
`metadata/windows.win32.winmd` (checked in alongside the `metadata/win32` RDL text;
the per-arch intermediates stay under the untracked `target/win32`). A `tool_bindings`
filter opts into it with an explicit `--in metadata/windows.win32.winmd` (otherwise the
bundled `crates/libs/bindgen/default` reference winmds are used). `windows-strings` is
the first crate flipped over — it builds under `-D warnings` and passes its tests. The
diff versus the reference-winmd output is entirely cosmetic and ABI-identical, and
illustrates the "faithful, not curated" stance in miniature:

| Reference (win32metadata) | In-house scrape | Why |
| --- | --- | --- |
| `dwflags: HEAP_FLAGS` | `dwflags: u32` | no synthetic `HEAP_FLAGS` flag-enum; faithful `DWORD` |
| `HeapFree(lpmem: *const c_void)` | `*mut c_void` | source `LPVOID lpMem` is non-`const` — in-house is *more* faithful |
| `SysAllocStringLen(strin: PCWSTR)` | `*const OLECHAR` | source is `const OLECHAR*`; `OLECHAR = u16` |

None of these change the ABI, and the hand-written `windows-strings` code compiles
against the more faithful names unchanged. (`HeapAlloc`'s `dwbytes: SIZE_T` originally
stayed a named `SIZE_T`→`ULONG_PTR` arch-`cfg` alias chain here, but the pointer-sized
collapse described above subsequently aligned it to `usize`, matching the reference —
and removed the arch-split `ULONG_PTR = u32`/`usize` typedefs from the bindings.
Likewise `HeapAlloc`'s `-> LPVOID` return originally kept the named `type LPVOID =
*mut c_void` alias, but the generic void-pointer collapse subsequently erased it to a
bare `-> *mut c_void`, matching the reference.) This is the template for porting the
remaining `tool_bindings` filters one crate at a time.

### Cutover status — which crates are on the in-house winmd

Filters opt in by replacing `--in default` with an explicit pair — the reference
`crates/libs/bindgen/default/Windows.winmd` (for WinRT types the scrape does not cover) plus
the in-house `metadata/windows.win32.winmd` (for Win32). A crate that consumes only WinRT
(`windows-numerics`/`-time`/`-collections`/`-future`) produces a byte-identical diff and needs
no cutover — it never depended on win32metadata in the first place.

**Ported (build under `-D warnings`, tests pass):** `windows-strings`, `windows-result`,
`windows-registry`, `windows-services`, `windows-threading`, `windows-canvas`, `windows-animation`,
`windows-core`, `windows-window`, `windows-metadata`, and `windows-future` (its `--sys` impl bindings). Each diff is the same faithful-vs-curated
shape: flag-enum newtypes collapse to `u32` (`HEAP_FLAGS`, `REG_SAM_FLAGS`→`REGSAM`,
`FORMAT_MESSAGE_OPTIONS`, `LOAD_LIBRARY_FLAGS`, `REG_VALUE_TYPE`, …), `WIN32_ERROR`/`RPC_STATUS`
consts become `u32`/`i32`, header typedefs are preserved verbatim (`LPWSTR`/`REGSAM`/
`PTP_POOL = *mut TP_POOL` vs the curated `PWSTR`/`isize`), generic void-pointer aliases
(`LPVOID`/`PVOID`) collapse to a bare `*mut c_void`, and opaque handles keep their real
`*mut _TAG` shape. All ABI-identical. `windows-services` needed a one-line hand-code edit
(`service_main`'s ignored `_args: *mut PWSTR` → `*mut LPWSTR`, the faithful spelling).
`windows-metadata`'s PE-header consts (`IMAGE_*`) similarly lose their curated newtype aliases
(`IMAGE_FILE_MACHINE`/`IMAGE_DLL_CHARACTERISTICS`→ plain `u16`, and the `#define` values become
`u32`), so its hand-written PE reader/writer gained `as u16` casts where it composes those
constants into the `u16` header fields — plus the CLR `ELEMENT_TYPE_*` split-out described in
item 6.

**Cutover blockers — all RESOLVED (each tracked with its resolution below). In rough priority order:**

1. **COM `[out, retval]` / `com_out_ptr` ergonomics — RESOLVED.** win32metadata tags COM out-params so
   bindgen projects the ergonomic `Resolve<T>() -> Result<T>` form; the faithful scrape originally
   carried no such attribute, so bindgen emitted the raw `Resolve(riid, *mut *mut c_void) -> HRESULT`,
   breaking the hand-written `agile.rs`/`weak.rs`/canvas wrappers. Fixed in the scrape by three
   cooperating pieces: (a) MIDL block-comment `[iid_is]` on an `out` param now maps to the `ComOutPtr`
   marker (`apply_midl_param_comment`, matching the `_COM_Outptr_` SAL path); (b) `ComOutPtr` outputs
   normalise to `*mut *mut void` even when the header declares a concrete interface type (the
   `IWeakReference::Resolve` `IInspectable**` quirk); and (c) the `GUID`-synonym collapse
   (`IID`/`CLSID`/`FMTID`/`UUID`→`GUID`) so the riid companion is the literal `*const GUID` the
   projection keys off. `IAgileReference::Resolve<T>()` and `IWeakReference::Resolve<T>()` now project
   byte-identically to the reference.

   **Follow-up (DXGI/D2D abstract-vtable methods) — RESOLVED.** The `[iid_is]` MIDL comment is present
   on *some* corpus methods but many real SDK vtables (DXGI `GetParent`/`GetBuffer`, `CoCreateInstance`,
   …) carry only the `_COM_Outptr_` SAL and a bare `[out]`/`[retval]` comment. clang does **not** expose
   `_COM_Outptr_` as a `ParmDecl` `AnnotateAttr` on abstract-virtual methods (the SDK's own `sal.h`
   expands it to inner annotations clang drops), so it survived only as a bare **source token**.
   `scan_method_param_annotations` now recognises that token and `parse_params` promotes it to
   `ComOutPtr` **only when the pointee is `void**`** (the caller-chosen-type idiom): a concrete pointee
   such as `IDXGIFactory::EnumAdapters` → `IDXGIAdapter**` has no sibling `REFIID` to select the type and
   stays faithfully typed (`EnumAdapters -> Result<IDXGIAdapter>` vs the generic `GetParent<T>`). The
   full `tool_win32` regen is a clean diff — pure `#[iid_is]` insertions on `void**` out-pointers
   (`iid_is` count 192 → 351), no concrete out-ptr erased. Guarded by `test_clang com_outptr_token`. **Note:** `windows-core` is **now fully cut over** (commit `core`, `core.txt` gained `--in metadata/windows.win32.winmd`): its former blockers
   (`RPC_STATUS`, `LOAD_LIBRARY_FLAGS`, an over-eager `FARPROC` arch-gate, and the `HINSTANCE`/`HMODULE` alias chain)
   are all resolved — see item 2 for the `RPC_STATUS` mechanism — and the crate builds under `-D warnings`.
2. **Void-pointer aliases (`LPVOID`/`PVOID`) — RESOLVED; `RPC_STATUS` — RESOLVED (`windows-core` cut over).**
   The reference erases `LPVOID`/`PVOID`→`*mut c_void` (like `DWORD`→`u32`) and maps `RPC_STATUS` to a
   core intrinsic. The void-pointer half is now handled by the same name-keyed everywhere-collapse:
   `void_pointer_alias` maps `PVOID`/`LPVOID`/`PVOID64`→`*mut void` and `LPCVOID`/`PCVOID`/`LPCTVOID`
   →`*const void` at every site (param, return, field, nested pointer), and the `type LPVOID = …`
   definition is suppressed — matching the reference exactly (`HeapAlloc`/`CoTaskMemAlloc`/`EncodePointer`
   now return a bare `*mut c_void`, and `SECURITY_ATTRIBUTES.lpSecurityDescriptor` is `*mut c_void`). A
   `void*` *handle* (`HANDLE`) is excluded structurally and stays named (`type HANDLE = *mut void`),
   preserving the semantic/noise distinction. Guarded by `test_clang void_alias`. `RPC_STATUS` is now
   **resolved**: the faithful scrape keeps the plain integer status (`UuidCreate` returns a bare
   `i32`/`u32`, not a newtype), and `windows-core`'s hand-written `guid.rs` consumes it directly —
   success is `status == 0 || status == 1824`, and errors map via an inline `HRESULT_FROM_WIN32`
   (`(status as u32 & 0xFFFF) | 0x8007_0000`) instead of `RPC_STATUS(...).to_hresult()`. The public
   `RPC_STATUS`/`WIN32_ERROR`/`NTSTATUS` newtypes are hand-authored in `windows-result`, so no bindgen
   remap is needed.
3. **Flag-enum sign — LANDED; unblocked `windows-animation`.**
   *Bindgen half — FIXED.* A filter pulling in one *member constant* (`CLSCTX_INPROC_SERVER`) used to emit
   `pub const … : CLSCTX = 1` **without** the `CLSCTX` type in `--minimal` mode: non-scoped enum variants
   surface as standalone `CppConst`s, and `CombineMinimal for CppConst` pulled *nothing*, so the enum's
   `pub type CLSCTX = …` alias was never dragged in and the const dangled. The reference only resolved
   *by luck* — its editorial `CoCreateInstance(dwClsContext: CLSCTX)` param pulled the enum in incidentally;
   our faithful `u32` (`DWORD`) param removes that accident. Fixed in `minimal_type_map.rs` by having
   `CppConst` pull its declared field type into the closure (regenerating every committed binding produced
   a **zero diff**; 30 bindgen tests green).
   *Editorial sign decision — LANDED (maintainer-approved).* With the alias emitted, animation still hit
   **one** mismatch: our scrape faithfully typed `CLSCTX` as `#[repr(i32)]` (MSVC keeps the enum `int`-backed
   and wraps `CLSCTX_PS_DLL = 0x80000000` to `-2147483648`), while the hand-written crate passes
   `CLSCTX_INPROC_SERVER` into a faithful `u32` (`DWORD`) param → `i32` vs `u32`. Flag enums are *logically*
   unsigned — their members are bit masks (`0x8000_0000`-style values) combined with bitwise operators; C's
   default `int` backing only signs them by accident of its heritage. So we now editorially type **flag
   enums as unsigned** (matching win32metadata): `enum.rs::write()` promotes a `#[flags]` enum's signed
   backing to the same-width unsigned type (`i8`→`u8` … `i32`→`u32`), re-encoding a high-bit member's stored
   `-2147483648` to `2147483648`. This is an editorial bias (LSTATUS-class) that flipped **47 `metadata/win32`
   files** (pure `#[repr(i32)]`→`#[repr(u32)]` on `#[flags]` enums) and **cut `windows-animation` over** (it
   compiles, tests, clippy clean; regenerating the 5 already-cut-over crates produced a **zero diff**).
   Regression guard: `crates/tests/libs/clang/{input,expected}/enum_flags.{h,rdl}` now includes a
   `HighBitFlags` enum with a `0x80000000` member (`#[repr(u32)]`, `HighBitFlags_High = 2147483648`).
4. **WDK surface — RESOLVED (unblocked `windows-version`).** `RtlGetVersion` lives in the WDK headers, which
   the Win32 scrape does not read. `tool_wdk` (`crates/tools/wdk/`) now scrapes it from `wdm.h` into
   `metadata/windows.wdk.winmd` via a **symbol-allowlist** (`Clang::symbols`), referencing the Win32 winmd for
   its `OSVERSIONINFOW`/`NTSTATUS` types; `windows-version`'s `--in` points at both winmds and the emitted
   `RtlGetVersion` binding is byte-identical to the win32metadata-era one. See the WDK section below for the
   full recipe. (`windows-metadata`, item 6, remains out of scope by design.)
5. **`MAKEINTRESOURCE` ordinal string constants — RESOLVED (unblocked `windows-window`).** `IDC_ARROW` &co. are
   `MAKEINTRESOURCE(32512)` — an integer reinterpreted as a `PCWSTR`. The reference emits
   `PCWSTR(32512 as _)`; the scrape now models the ordinal-as-string constant (commit `MAKEINTRESOURCE`):
   `makeintresource_macro` in `clang/const.rs` emits `IDC_ARROW: PWSTR = 32512` (`…W`/bare → `PWSTR`, `…A` →
   `PSTR`), which bindgen projects as `PCWSTR(32512 as _)`. Guarded by `test_clang const_makeintresource`.
   With this plus the calling-convention fix (`DefWindowProcW` → `system`, commit `calling`),
   `windows-window` is fully cut over and builds under `-D warnings`.
6. **CLR `corhdr.h` `ELEMENT_TYPE_*` (blocked `windows-metadata`'s own bindings) — RESOLVED.** The
   CLR signature element-type codes (`CorElementType`, `ELEMENT_TYPE_VOID` … `ELEMENT_TYPE_CMOD_OPT`)
   live in `corhdr.h`, which ships with the **.NET SDK, not the Windows SDK**, so the Win32 header
   traverse cannot reach them. They are a frozen part of the ECMA-335 metadata ABI, so rather than
   scrape an out-of-corpus header they are now **hand-authored** in `crates/libs/metadata/src/clr.rs`
   (28 consts + the `CorElementType = u8` typedef) and dropped from `metadata.txt`'s filter. The PE
   `IMAGE_*` half was already faithfully in the in-house winmd (`winnt.rdl`), so `metadata.txt` now
   points `--in metadata/windows.win32.winmd` and `windows-metadata` is fully cut over — the last
   library crate off the reference winmd. (The IMAGE_* newtype-alias collapse required the `as u16`
   PE-reader/writer casts noted in the Ported list; the crate-level `#![expect(non_camel_case_types)]`
   was dropped because the collapsed aliases were its only trigger.) **The reference
   `Windows.Win32.winmd` now has exactly one remaining consumer: `tool_package` — see the dedicated
   future-work item below.**
7. **D2D/DXGI math types → `windows-numerics`.** win32metadata editorially retypes the D2D geometric
   primitives to `Windows.Foundation.Numerics`: `D2D_POINT_2F`→`Vector2`, `D2D_MATRIX_3X2_F`→`Matrix3x2`,
   `D2D_MATRIX_4X4_F`/`D3DMATRIX`→`Matrix4x4`, `D2D_VECTOR_4F`→`Vector4`, so `D2D1_BEZIER_SEGMENT.point1`
   projects as `Vector2` and canvas's hand-written wrappers (`self.center: Vector2`, `SetTransform`) key
   off those types. **Resolved in `windows-bindgen`, not rdl.** This substitution already lived in
   `Type::remap()` (`crates/libs/bindgen/src/types/mod.rs`) and was already exercised by the published
   `windows` crate against the *reference* winmd — the winmd (reference **and** in-house) faithfully keeps
   the real C struct; the swap to `Vector2` is an **ergonomic gen-time projection**, not a metadata fact.
   The only reason it did not fire for the in-house metadata was that the 6 entries were keyed on the
   sub-namespace (`Windows.Win32.Graphics.Direct2D.Common`) while the in-house metadata is flat
   `Windows.Win32`; they were generalised to the same `Windows.Win32*` name-match block that already
   handles `GUID`/`HRESULT`/`BOOL`, so both inputs now hit with **one** shared list (verified zero-diff on
   the reference-generated `windows-canvas`). Doing it here rather than collapsing in rdl avoids a **second
   source of truth** (rdl would duplicate a list bindgen must keep anyway for the `windows` crate).

   > **Revisit — is the numerics/floats/scalars split really principled?** The current articulation is
   > "faithfulness fixes (DWORD/FLOAT/LPVOID) live in rdl because the reference already stripped them, so
   > rdl is sole owner; ergonomic projections (D2D→Vector2) live in bindgen because the reference keeps the
   > struct and the `windows` crate already remaps it." That draws the line by *who else owns the rule*,
   > not by a deep semantic difference — and DWORD→`u32`, FLOAT→`f64`, and D2D_POINT_2F→`Vector2` are all,
   > at bottom, "swap a faithful spelling for a nicer one." The layering (rdl = faithful metadata, bindgen =
   > projection) is a useful default but may not be the final word. A more holistic, better-articulated
   > model (e.g. a single declared remap surface, or explicit "faithfulness vs projection" tiers spanning
   > both layers) is worth designing before the list of special cases grows further. Captured here so the
   > distinction is challenged, not assumed.
   >
   > **Design direction (maintainer):** if the in-house `metadata/win32` rdl — and the
   > `windows.win32.winmd` produced from it — becomes the **canonical foundation** for the Windows API,
   > then discrepancies should be resolved in **one place, the canon**, rather than arbitrarily solving
   > some in the metadata (rdl) and some in the projection (bindgen). The pragmatic reason numerics landed
   > in bindgen today is that `Type::remap()` is *already* shared with the published `windows` crate
   > (generated from the reference winmd), so moving it to rdl now would create a second source of truth
   > *while the reference is still in play*. But that is a transitional constraint, not the end state: once
   > the in-house winmd is the sole input, the goal is a **single canonicalization surface** (in rdl / the
   > winmd) that owns every faithful-spelling→nicer-spelling decision — scalars, floats, void pointers,
   > and the numerics substitution alike — with `windows-bindgen` reduced to a faithful projector of an
   > already-canonical metadata. Track this so each new special case is added with the eventual
   > consolidation in mind, not as permanent scattered logic.
   >
   > **Concrete follow-up — retire the bindgen `PWSTR`↔`PCWSTR` projection.** `windows-bindgen`
   > still flips `PWSTR`→`PCWSTR` (and `*mut`→`*const`) from the `ConstAttribute` / `In` param
   > direction: `Type::to_const_type()` / `to_const_ptr()`, called from
   > `tables/method_def.rs` (params + return) and `tables/field.rs`. That predates the rdl doing
   > SAL-driven const at the *source* (ledger #4) and normalising the string wrappers universally
   > (ledger #9) — so for the in-house winmd the const variant is already baked into the metadata
   > type and the bindgen flip is a redundant no-op. It **cannot be removed yet** because the same
   > code path still projects the *reference* winmd (whose params are `PWSTR` + `ConstAttribute`,
   > relying on the flip). Once the in-house winmd is the sole input, delete the `to_const_type`/
   > `to_const_ptr` param/field passes and let the metadata's own `PCWSTR`/`*const` stand — the
   > canonical example of "bindgen reduced to a faithful projector."

   The `windows-canvas` cutover is now **complete** (ported, above). It hit ~11 compile errors from
   faithful-vs-curated gaps beyond numerics, resolved as follows: the `_COM_Outptr_` token recovery
   above (DXGI `GetParent<T>`/`GetBuffer<T>`); and small hand-code adjustments to the wrappers for the
   faithful signatures — pass raw `*const u16` for `_Out_`/`In_` string params instead of `PCWSTR(...)`
   (`CreateTextFormat`), `std::ptr::null()` for a non-optional `*const GUID` (`CreateDecoderFromFilename`),
   `as u32` on the `i32`-backed `D3D11_CREATE_DEVICE_FLAG` (no `DEFINE_ENUM_FLAG_OPERATORS`), drop `.ok()`
   where the in-house `Present` already returns `Result<()>`, and a local `Send`/`Sync` wrapper around the
   process-wide `IDWriteFactory` `OnceLock` (the faithful winmd omits the `[agile]` attribute).

**Systemic note — SAL `const` on `_Out_` string buffers.** Several ported functions show an output
buffer typed `PCWSTR`/`*const` where the header's `_Out_ LPWSTR` is mutable (`FormatMessageW`'s
`lpBuffer`, `RegEnumKeyExW`'s `lpName`, …). It is ABI-identical and the callers coerce (`*mut`→`*const`
is implicit; call sites already `as _`-cast), so nothing breaks, but the scrape appears to over-apply
`apply_sal_constness` to `_Out_` pointer params. Worth auditing as its own fidelity pass — the const
should track the SAL direction, not just the presence of an annotation.



A discerning study of win32metadata (it is a large, organically-grown system) separates
the genuinely-hard problems it solved from the editorial machinery we deliberately reject:

| Mechanism | win32metadata | Our stance |
| --- | --- | --- |
| **Partition model** (`--traverse <headers>` + `--namespace`, 323 partitions) | Core driver; one `settings.rsp` per partition | **Adopt** — our manifest's header-set → namespace map is the same idea, minus the `.rsp` sprawl. |
| **Import-lib → DLL mapping** (`libMappings.rsp`, ~27k lines) | Generated, then committed and hand-patched | **Adopt the source, drop the file** — read the SDK import libs directly (§4 `implib` reader). |
| **Shared-header type ownership** (`requiredNamespacesForNames.rsp`, 2.6k lines + other editorial paths) | Per-symbol overrides | **Adopt minimally as `claims`** — only for prelude-defined types with *no* source owner signal (e.g. `HMONITOR`); not a general per-symbol table. |
| **Loose consts → enums** (`enums.json`, ~37k lines) | Synthesizes flag/enum groupings | **Avoid** — emit faithful bare `const`s; grouping is higher-level reinterpretation. |
| **Synthetic attributes** (`RAIIFree`, `AlsoUsableFor`, `AutoType`, `WIN32_ERROR` groupings) | Encodes ergonomics into metadata | **Avoid** — move handle/RAII ergonomics to the projection layer; keep metadata source-faithful. |
| **RecompiledIdlHeaders** (3,442 hand-massaged headers) | Pre-processed IDL to feed the scraper | **Avoid if possible** — parse real SDK headers; revisit only if a header genuinely cannot be parsed as-is. |

The irreducible residue win32metadata cannot escape and neither can we is the **namespace
taxonomy** itself (which API belongs to which namespace) — there is no complete source signal
for it. We minimize it to one mechanical rule (defining-header → namespace) plus a tiny
`claims` list for shared-header types, rather than tens of thousands of lines of per-symbol
configuration.

### What we already have

- **RDL ↔ winmd round-trip** with generic custom-attribute support: any
  `#[Namespace::Name(args)]` attribute survives the round-trip, so the reader/writer
  are not the bottleneck — the question is only *which* attributes the scraper emits.
- **`clang` header scraper** for structs, unions, nested types, enums, typedefs, COM
  interfaces, callbacks, GUIDs, and `#define` constants (token parser plus a libclang
  enum-evaluation fallback for arithmetic / cross-macro expressions).
- **SAL → direction**: `_In_`/`_Out_`/`_Inout_`/`_opt_` and MIDL `/* [in] */` comments
  already lower to `#[in]`/`#[out]`/`#[opt]`/`#[retval]`.
- **Cross-arch merge** via `metadata::merge().arch_input(...)`, emitting
  `SupportedArchitectureAttribute` only where a type is arch-specific.
- Focused tests (`test_rdl`, `test_clang`) and the `rdl_roundtrip` tool.

### Gaps to close — ordered for a faithful bootstrap

These are scoped to the source-expressed model above; the large editorial subsystems
of win32metadata are intentionally absent.

#### 1. Capture SAL *arguments*, not just the macro name — *implemented for function/method params*

The scraper originally recorded only the boolean direction of a SAL annotation and
discarded its arguments. The quantitative data is the whole point: `_In_reads_(count)`
carries the array length, `_..._bytes_(n)` the buffer size.

**Done (function and COM-method parameters).** The portable `annotate` SAL stubs now
preserve the argument expression verbatim (e.g. `annotate("_In_reads_(count)")`).
`clang/annotation.rs` splits the macro name from its argument, classifies the macro
family (`_reads_`/`_writes_`/`_updates_`, with a `_bytes` variant flag), and captures
the first argument as either an integer literal or a bare identifier. After a function
or method's parameters are collected, `resolve_param_array_info` maps identifier
references to 0-based parameter indices and lowers them to:

- `NativeArrayInfo(CountParamIndex = N)` — element count from another parameter,
- `NativeArrayInfo(CountConst = N)` — fixed element count,
- `MemorySize(BytesParamIndex = N)` — byte count from another parameter.

Faithful by construction: complex expressions (e.g. `cb * 2`), unresolved names, and
constant byte counts (no bindgen sink) emit nothing rather than guessing. The size
attribute is emitted before the direction attributes so the
clang → RDL → winmd → RDL round-trip is stable. Covered by the `sal_params` fixture in
`test_clang` (count param-index, byte param-index, const count, `_Inout_updates_`,
and the unrepresentable-expression case).

**The SAL capture shim — why the real scrape saw *zero* SAL.** The capture logic
above only fires on `__attribute__((annotate("…")))`, which is the *only* SAL form
clang surfaces to libclang (as a `CXCursor_AnnotateAttr`). The real SDK `<sal.h>`,
under our `x86_64-pc-windows-msvc` target, never produces it: with `_MSC_EXTENSIONS`
defined (and `_PREFAST_` not), `sal.h` disables both its `__declspec` and
`[SAL_annotes]` forms, so every SAL macro expands to nothing; forcing the
`[SAL_annotes]` form instead (`-D_USE_ATTRIBUTES_FOR_SAL=1`) preserves the friendly
name and size but clang **parses and silently drops** those Microsoft attributes —
no cursor, no tokens. The net effect was that the entire committed corpus carried
**zero** `NativeArrayInfo`/`MemorySize` and almost no direction/`opt` markers (the few
present came from MIDL `/* [in] */` comments on COM methods, not SAL on flat
functions). The fix is a force-included shim (`crates/tools/win32/src/sal.h`, passed
as `-include`): it pulls in the real `<sal.h>` once to trip its include guard (so the
long tail of SAL macros keeps its harmless real definitions and later
`#include <sal.h>` is a no-op), then redefines just the high-value macros as friendly
`annotate` stubs the existing capture path reads. With the shim, SAL capture jumps
from 0 to ~440 `NativeArrayInfo`, ~370 `MemorySize`, ~2,000 `#[opt]`, ~1,900 `#[out]`,
and ~1,200 `#[r#in]` across the closure. The four metadata-seed attribute types this
unlocks (`NativeArrayInfoAttribute`, `MemorySizeAttribute`, `ReservedAttribute`,
`ComOutPtrAttribute`) had to be added to `metadata/win32/metadata.rdl` — they were
absent precisely because nothing ever used them before. End-to-end coverage: the
`win32_metadata` slice now includes `Polyline` (a `NativeArrayInfo(CountParamIndex)`
array param) so bindgen's array-lowering path is compile-checked against the in-house
metadata.

**Remaining.** Struct-field array sizing — `_Field_size_`/`_Field_size_bytes_` →
`NativeArrayInfo(CountFieldName = "field")` — is not yet wired up: `clang/field.rs`
carries no annotation, so struct fields need the same capture path before this can
land. IDL `[size_is]`/`[length_is]` is covered by gap §6.

#### 2. The remaining directly-expressed attributes *(high)*

Each is a small, independent addition with a clear source trigger:

- `ComOutPtr` ← `_COM_Outptr_` (and `_opt_`/`_result_maybenull_` variants) — **done**.
  Emitted as a marker on the parameter; bindgen reads it at `cpp_method.rs` to refine
  COM out-pointer handling.
- `Reserved` ← `_Reserved_` — **done**. Emitted as a marker; bindgen reads it at
  `param.rs` to force the reserved default. Asserts no direction (type-inferred).
- `DoesNotReturn` ← `__declspec(noreturn)` / `_Analysis_noreturn_` — **done** (free
  functions). `__declspec(noreturn)` / `[[noreturn]]` fold into the function type
  spelling; `_Analysis_noreturn_` appears as an annotate child. `detect_does_not_return`
  in `annotation.rs` handles both; `fn.rs` emits the marker before `#[library]`. bindgen
  lowers it to `-> !`. COM-method-level no-return is not yet wired (vanishingly rare in
  Win32), and would need the same emission on the `interface.rs` method writer.
- `ScopedEnum` ← C++ `enum class` — **done**. Detected via `clang_EnumDecl_isScoped`
  (`cx.rs::is_scoped_enum`); `enum.rs` emits the marker after `#[flags]`, matching the
  writer's ordering. bindgen reads it at `cpp_enum.rs` to scope the enum's constants.
- `Flags` ← `DEFINE_ENUM_FLAG_OPERATORS(E)` — **already implemented** (pre-existing).
  Detected as a `CXCursor_MacroExpansion` in `mod.rs`, recorded in `flag_enums` /
  `collector.mark_flags`, emitted as `#[flags]` (→ `System.FlagsAttribute`). bindgen
  reads it at `cpp_enum.rs`.
- `Const` ← C `const` — **done, structurally (no synthetic attribute)**. Pointer-to-const
  and reference-to-const are captured in the type itself: `clang/cx.rs::to_type` emits
  `PtrConst` / `RefConst`, which the metadata writer lowers to the `IsConst` modreq in the
  signature blob (`metadata/.../writer/file/mod.rs`) and bindgen reads back via
  `reader/blob.rs`. So `const WCHAR*` round-trips to `*const WCHAR` end-to-end with no
  `ConstAttribute` — emitting that marker would be exactly the higher-level duct-tape we
  avoid. (win32metadata needs `[Const]` only because its C# projection cannot express
  const pointers; we can.) Covered by the `const_ptr` fixture (const field, const return,
  `const T**`) and the pre-existing `fn_params` fixture (`const void*`, `LPCSTR`).
- Calling convention ← `__stdcall` / `__cdecl` / `__fastcall` — **done** for free functions.
  On a 64-bit target clang erases the convention from both the function type and its
  spelling (one x64 convention), so it is recovered from the declaration's *source tokens*:
  the convention token directly precedes the function name (anchoring there ignores a
  callback parameter's own convention), and macros (`WINAPI`, `CALLBACK`,
  `STDMETHODCALLTYPE`, ...) are resolved transitively to the underlying keyword via a
  translation-unit macro-definition map (`clang/mod.rs::collect_macro_defs`). `fn.rs` maps
  `__stdcall`→`extern "system"` (`CallConvPlatformapi`, the arch-neutral Win32 default),
  `__cdecl`→`extern "C"`, `__fastcall`→`extern "fastcall"`; a function with no stated
  convention keeps its linkage default. Covered by the `calling_convention` fixture.
  `__thiscall`/`__vectorcall` have no winmd encoding and are faithfully omitted. COM-method
  conventions (`STDMETHODCALLTYPE`) are not yet emitted (RDL interface methods carry no ABI
  string); a follow-up if any non-`__stdcall` COM methods surface.

With `Const` and calling convention complete, the directly-expressed-attribute chapter is
closed. The SAL-on-parameter markers (`ComOutPtr`, `Reserved`) and the no-return / enum
markers share the `metadata_marker_attr` / `metadata_attr_path` helpers in `annotation.rs`
(also used by `const.rs`'s `NativeEncoding`), so any future marker is a one-line emission.
The structural work below is the remaining critical path: §3 (struct layout) and
§4 (DLL mapping) have landed, leaving §5 (namespace assignment) as the main open
item before a full bootstrap.

#### 3. Struct layout fidelity *(landed)*

Layout must match the source exactly: `#pragma pack` / declared alignment, bitfield
backing fields, nested anonymous unions, and flexible array members. See
[#3761](https://github.com/microsoft/windows-rs/issues/3761) (`CONTEXT` alignment) for
a concrete fidelity-bug class to guard against with tests.

**Done so far:**

- *Packing* — `#[packed(N)]` is emitted when the struct's reported alignment is
  strictly less than its largest field's natural alignment (`#pragma pack(N)`),
  via `clang_Type_getAlignOf`.
- *Nested anonymous struct/union* — promoted to flat helper types (`Outer_0`,
  `Outer_1`, …) matching the bindgen naming scheme.
- *Bitfield coalescing* — the winmd format has no bit-field concept, so
  consecutive bit-fields are merged into backing integer fields by a
  bit-accumulation pass in `clang/struct.rs`: a new backing field opens when the
  next field's width exceeds the bits left in the current storage unit, or its
  declared type size changes; a zero-width bit-field (`int : 0`) flushes the
  unit; anonymous padding bit-fields consume bits but emit no member; a regular
  member closes the run. The backing field keeps the bit-field's own (possibly
  signed) declared type (`int:4` → `i32`, `UCHAR:1` → `u8`). Naming matches the
  shipped output: a lone backing field is `_bitfield`, multiple are
  `_bitfield1`, `_bitfield2`, … numbered globally in declaration order. This is
  the *coalesce-only* representation — deliberately **not** emitting a
  `NativeBitfield`-style per-member attribute, since bindgen does not consume one
  and the shipped metadata carries none. Covered by `bitfields.h`
  (single/multi-unit, signed, size-change boundary, zero-width, padding, union
  overlap, packed).
- *Flexible array members* — a trailing unsized array (`T field[];`,
  `CXType_IncompleteArray`) is captured faithfully as a zero-length fixed array
  (`[T; 0]`) instead of panicking or guessing a placeholder length, with no
  synthetic `FlexibleArray` marker. Covered by `flexible_array.h`.
- *Forced over-alignment* — `__declspec(align(N))` / `alignas(N)` that raises a
  type's alignment *above* its natural field alignment (the `CONTEXT` / #3761
  class) is now represented end-to-end. clang detects it as the inverse of
  packing (reported align > max natural field align) and emits `#[align(N)]`;
  the reader encodes it as `[AlignmentAttribute(N)]`
  (`Windows.Win32.Foundation.Metadata`) — a 1:1 mirror of the C declaration,
  since the winmd `ClassLayout` can only *lower* alignment via its packing size;
  the writer round-trips it back to `#[align(N)]`; and bindgen reads the
  attribute to emit `#[repr(C, align(N))]` and folds it into `CppStruct::align()`
  so dependents inherit it. Only the type that *declares* the raised alignment
  carries the attribute — a struct that merely *contains* an over-aligned field
  (like `CONTEXT` via `M128A`) needs nothing, since the alignment is derived from
  the field and Rust propagates it. This fixes the long-standing #3761 /
  win32metadata#1044 bug that win32metadata structurally cannot represent (it
  round-trips through C# `[StructLayout(Pack=…)]`, which has no forced-align
  slot). Covered by `forced_align.h` (test_clang), `struct_aligned.rdl`
  (test_rdl round-trip), and `struct_aligned.rdl` (test_bindgen, asserting the
  `repr(C, align(16))` / inherited-`repr(C)` split).

The `#[align(N)]` attribute and its `AlignmentAttribute` winmd encoding are the
new end-to-end alignment path; combined with packing and bitfield coalescing,
struct layout fidelity (§3) is now complete. A struct cannot be both packed and
force-aligned (the two conditions are mutually exclusive by construction), and
Rust forbids combining `repr(packed)` with `repr(align)`, so no precedence rule
is needed.

#### 4. DLL mapping from import libraries *(landed — orchestration pending)*

The exporting DLL for a function is **not** in the header — but it *is* faithfully
recorded in the SDK import libraries (`kernel32.lib`, …). We now derive the
function → DLL mapping by reading the import-lib archive members directly (the same
source win32metadata's `libMappings.rsp` is generated from), rather than maintaining
a curated list. This is the one piece of non-header truth we still need, and it has a
real source of truth.

Landed:

- **`implib` reader** (`crates/libs/rdl/src/implib.rs`) — a pure COFF import-library
  parser: `implib::read(&bytes) -> Vec<Import { symbol, dll }>`. It walks the
  `!<arch>\n` member table, identifies short-import members by their
  `00 00 FF FF` signature, and reads the symbol + DLL strings that follow the
  20-byte `IMPORT_OBJECT_HEADER`. It is DLL-agnostic (preserves archive order and
  duplicates) — *which* libraries to read is a policy decision left to the caller.
  Covered by `crates/tests/libs/rdl/tests/implib.rs` (5 synthetic + 1 real
  `kernel32.lib` integration test).
- **Builder wiring** — `Clang::import_library(path)` ingests a `.lib` and
  `Clang::libraries(iter)` feeds a `symbol → dll` map directly; `clang/fn.rs`
  consults this map per function and falls back to the run-wide `library` when a
  symbol is absent. `import_library` uses first-wins (`or_insert`), so earlier (more
  specific) libraries take precedence over later umbrella libraries. Exercised
  end-to-end by the `fn_library_map` test_clang fixture (the new `//! map sym=dll`
  directive).

Remaining orchestration (policy, not parsing):

- **Lib strategy is a selectable `--profile`, not per-symbol curation.** Across all
  `um/x64` libs, ~5.8k of ~31k symbols appear in more than one lib because the
  umbrella/apiset libraries (OneCore, mincore, …, 17 of them) export virtual
  `api-ms-win-*.dll` apiset names while the per-DLL libs (`advapi32.lib` →
  `ADVAPI32.dll`) give the real DLL. Resolution is **first-wins** (the most specific
  library that already claims a symbol keeps it), so the *order* of the lib list is the
  policy. `win32.toml` expresses this as named profiles selected with
  `tool_win32 --profile <name>`:
  - **`desktop`** (default, and the only profile committed to `metadata/win32`) — the
    per-DLL host libraries, read most-specific-first, so classic exports resolve to their
    real host DLL (`KERNEL32.dll`, `USER32.dll`, `GDI32.dll`) matching today's
    `windows`/`windows-sys` bindings. Apiset-only modern APIs stay correctly-empty.
  - **`onecore` / `onecoreuap`** — overlays appended *after* the desktop base. First-wins
    means they never re-home a classic export (verified: `CreateFileW` stays
    `KERNEL32.dll`); they only fill the residue no host library claims. With the overlay,
    `CreateFileMapping2` resolves to the faithful `api-ms-win-core-memory-l1-1-7.dll`
    contract it actually records (not a synthesized host DLL), and the empty-link set
    drops to zero. These are opt-in developer runs for a OneCore / OneCoreUAP target
    surface; the committed corpus is unaffected.
- **Apiset remapping decision — RESOLVED (faithful: keep the apiset name; never
  synthesize a host DLL).** Probing the SDK settles it: a modern API like
  `CreateFileMapping2` is *not* in `kernel32.lib` at all — it is exported only by the
  umbrella/apiset libs (`mincore`, `OneCore`, …), which name an `api-ms-win-core-*`
  contract DLL. win32metadata re-homes such exports to a curated host DLL (`KERNEL32.dll`);
  that re-homing is precisely the editorial curation this scrape rejects. So the faithful
  rule is: record exactly the DLL the chosen profile's lib names — host DLL from the
  desktop per-DLL libs, the literal `api-ms-win-*` contract from an umbrella overlay,
  never a synthesized host DLL.
- Integrating the lib set + ordering into the package/bindings driver alongside the
  namespace manifest (§5).

#### 5. Partitioning by defining header *(decided — see [Partitioning](#partitioning-by-defining-header-not-editorial-namespace))*

Win32 headers have no namespace concept, and the taxonomy is editorial with no source signal
to recover, so the canonical RDL lives in a **single flat `Windows.Win32` namespace**, with one
**file per defining header** (clang-native, total, stable) rather than a hand-authored header →
namespace table or win32metadata's per-*symbol* `requiredNamespacesForNames` overrides. Ownership
(which file an entity is written to) and cross-header resolution both come from the parse — the
defining header of each declaration, deduplicated by clang USR — so **no upstream `--reference`,
claims, or per-namespace filter is needed**, and within the one flat namespace references are bare
names. The exporting DLL is kept as a per-function attribute; any friendlier namespace/DLL grouping
is a deferred *downstream* map.
Issues [#4300](https://github.com/microsoft/windows-rs/issues/4300) and
[#4194](https://github.com/microsoft/windows-rs/issues/4194) track the orchestration shape.

**Status — flat engine landed.** `Clang::write_by_header(root, partitions, output_dir)` implements
this: it parses the configured headers once and emits the single flat `root` namespace
(`Windows.Win32`), writing one `<header-stem>.rdl` file per defining header. Each entity is
**canonically deduplicated by clang USR** — a declaration repeated across headers is emitted exactly
once, in the file of the header that *defines* it (a definition outranks a forward declaration);
macro constants and opaque placeholders are likewise deduplicated globally. Cross-file references are
**bare names** resolved within the one flat namespace (`Parser::header_root` signals flat mode), so
there is no `super::Header::` qualification, no two-pass ownership table, and no `ref_map`
suppression. `DECLARE_HANDLE` tag structs (`<name>__`) are dropped. `partitions` is an allowlist of
emitted file stems — references still resolve globally, but only the listed files are written. The
`partition_by_defining_header` test (`crates/tests/libs/clang/tests/header_partition.rs`) proves it on
a shared-include fixture: `shared.inl`'s types land in `shared.rdl` exactly once and `a.h`/`b.h`
reference them by bare name (`PSHARED`, `HFOO`, `-> LRESULT`), never re-emitting them and never
emitting a `super::` path. The legacy `write()` path is untouched and still passes.

**Faithful scalars (decided).** Flat mode **preserves scalar typedefs by default** and collapses
only a *curated list* of pure fixed-width portability aliases. `HRESULT`/`BOOL`/`LRESULT`/`HFILE`/
`ATOM`/`COLORREF`/… are emitted as `type HRESULT = i32`, `type HFILE = i32`, `type ATOM = u16` in
their defining header and referenced by bare name, so the hand-authored Foundation *seed* is retired
for the *canonical* snapshot (the rich Foundation types become a downstream concern, like the
namespace taxonomy). Only the meaningless width spellings collapse to their primitive — `DWORD`→`u32`,
`WORD`→`u16`, `LONG`→`i32`, `WCHAR`→`u16`, the fixed-width `INTn`/`UINTn`, the C99 `intN_t`/`uintN_t`,
… — via [`fundamental_scalar`], a name list *shared* with the const-cast collapse so a typedef and any
constant typed by it never disagree (`const HFILE_ERROR: HFILE`, `INVALID_ATOM: ATOM` both resolve).
The determination is necessarily name-based, not structural: `HFILE` (`typedef int`) and `DWORD`
(`typedef unsigned long`) are identical at the type level, so only the *name* separates a domain
concept from portability noise. The legacy `--reference` path instead keeps `collapse_scalar_typedef`
(structural, gated on the reference metadata). The fixture's `LRESULT` locks the preserve side in. The
reader's
core-type bare-name remaps (`GUID`→`System.Guid`, `HRESULT`→`Windows.Foundation.HResult`,
`Type`→`System.Type`) are now applied **only as a fallback** when the name is not defined in the
closure, so the faithful `Windows.Win32.GUID`/`HRESULT` win for win32 while the COM/WinRT editorial
pipeline (which does not define them locally) still gets the WinRT mapping.

**GUID-synonym collapse (decided).** The universal `GUID` synonyms `IID`, `CLSID`, `FMTID`, and
`UUID` — each literally `typedef GUID X`, carrying no distinct ABI and only a documentation name —
collapse to `GUID` itself, exactly as `DWORD`→`u32` collapses via [`fundamental_scalar`]. The
redundant `type IID = GUID` alias is dropped and every reference (including the `const *` forms
`REFIID`/`REFCLSID`/`REFGUID`) resolves straight to `GUID`, matching the reference metadata (which
carries no such types). This is a *deliberately minimal, name-keyed* list ([`guid_alias`]): the many
**domain** GUID aliases (`KNOWNFOLDERID`, `CATID`, `DEVPROPGUID`, `SENSOR_ID`, `CRM_PROTOCOL_ID`, …)
are *meaningful* types and stay preserved by name — the same domain-vs-noise judgement `fundamental_scalar`
makes for `HFILE` vs `DWORD`. Collapsing the synonyms is also what unlocks bindgen's ergonomic
`QueryInterface<T>()` / `Resolve<T>() -> Result<T>` COM projection, which keys off a literal
`*const GUID` riid companion (`*const IID` would not match) — see the ComOutPtr note below.

**`ComOutPtr` outputs normalise to `void**` (decided).** An `[iid_is]` / `_COM_Outptr_` interface
out-pointer (the `QueryInterface` / `Resolve` / `CoCreateInstance` idiom) is always modelled as
`*mut *mut void` in the canonical Win32 metadata, because the concrete pointee type is redundant with
the sibling `REFIID` and bindgen's ergonomic `Resolve<T>()` projection keys off the generic slot. Most
SDK vtable declarations already spell these `void**`, but a few are declared with a *concrete*
interface type — notably `IWeakReference::Resolve`, declared `IInspectable**` in the header but really
a generic `void**` (a long-standing SDK-header quirk). When the scrape applies the `ComOutPtr` marker
(driven by the `[iid_is]`/`_COM_Outptr_` annotation) it therefore erases the pointee to `void**`, so
`IWeakReference::Resolve` and `IAgileReference::Resolve` both project to `Resolve<T>() -> Result<T>`
identically to win32metadata.

**Empirical scoping (validated on real SDK headers).** Emitting the *API* headers
(`wingdi.h`/`shellscalingapi.h`/`tlhelp32.h`) is clean and demonstrably more faithful than
win32metadata — e.g. `DISPLAY_DEVICE_TYPE`/`SHELL_UI_COMPONENT`/`SCALE_CHANGE_FLAGS` stay in
`shellscalingapi.rdl` (win32metadata re-homed them to `Shell`). The *foundational* headers those
references point to (`winnt`, `windef`, `minwindef`, `basetsd`, `guiddef`, `winscard`) **also emit
cleanly** — they surfaced converter gaps the filtered path never reached, all since fixed: `long
double` (→ `f64`), bare function-type typedefs (→ callbacks via `function_pointee`, plus a defensive
opaque `to_type` arm), and the form libclang uses for an anonymous tag defined inside a macro
expansion — `"struct (unnamed at <file>:<line>:<col>)"` (the `TYPE_ALIGNMENT`/`FIELD_OFFSET`
alignment helper in `winnt.h`). That tag-keyword spelling slipped past `is_anonymous_name` (which only
checked the `(`-prefixed form), so the throwaway helper struct leaked as a top-level type named after
its raw spelling; `is_anonymous_name` now also recognises the `struct (unnamed …)`/`union (unnamed
…)`/`(anonymous …)` forms and the helper is dropped (`macro_anon_struct` fixture guards it).

**The full `windows.h` closure now merges into one flat winmd.** Emitting *every* defining-header
file (empty allowlist) over the whole `windows.h` closure plus the manifest headers produces **168
files** that merge into a single `Windows.Win32.winmd` — **zero** of the ~40 000 entity names appear
in two files (USR dedup), the proof the flat namespace is collision-free. Reaching this surfaced a
tail of *reader*-side const-encoding gaps (the converter emits faithful values; the reader rejected
several valid ones), all now fixed in `reader/mod.rs::encode_value` and covered by the `test_rdl`
`integer_constants_reinterpret_bits_across_partitions` test:

- **Bit-pattern reinterpretation for fixed-width integer consts.** A `(UINT)-1` sentinel
  (`MCI_ALL_DEVICE_ID`) and an `HRESULT` (`i32`) macro that evaluates to a positive literal beyond
  `i32::MAX` (`OLE_E_FIRST` = `0x8004_4000`) are now encoded as the two's-complement bit pattern
  rather than rejected as *"value not valid"*. New `encode_lit_uint`/`encode_lit_sint` helpers mask
  and sign-extend to the target width, so `-1` → `0xFFFF_FFFF`, and an out-of-range positive →
  the negative it represents. This is faithful C cast semantics (the underlying type defines the
  interpretation of the bits).
- **Enum-typed consts** (`SIID_INVALID: SHSTOCKICONID = -1`) resolve their underlying integer type
  from the enum's `#[repr(iN)]` attribute (`rdl_underlying_type` gained an `Item::Enum` arm).
- **Cross-file typedef underlying resolution.** A const typed by a typedef defined in *another* file
  (`INVALID_ATOM: ATOM`, where `type ATOM = WORD`) resolves the typedef's bare body (`WORD`) within
  the flat namespace and recurses through pointer bodies, so `(LPCSTR)2` (the MAKEINTRESOURCE
  pointer-constant idiom, where `type LPCSTR = *const CHAR`) also resolves.
- **Token-based const casts** (`((ATOM)0)`) are purely token-based — they have the spelled type
  *name* but no clang cursor. They resolve against the flat namespace; fundamental scalars
  (`(DWORD)0x42`) still collapse to primitives.

**`tool_win32` runs the emit-all flat closure.** The driver passes an *empty allowlist* to
`write_by_header`, so every defining-header file reachable from the manifest's `headers` (behind the
`windows.h` prelude) is emitted — **168 files** committed under `metadata/win32/`, merging into a
single `Windows.Win32.winmd`. The only inputs are the API `headers` to bring into scope (an
irreducible "what is in scope" choice — `windows.h` does not transitively include e.g.
`shellscalingapi.h`/`tlhelp32.h`) and the `import-libs` for the function→DLL map. The driver clears
previously generated files before each run (preserving the hand-authored `metadata.rdl` seed) and
merges by globbing the snapshot dir, so a file that stops being emitted cannot linger. Regeneration is
idempotent (the `gen` CI check requires no diff). `header_stem_of` returns `None` for the synthetic
top-level buffer (parsed as `.h`, an empty stem) so it cannot create a stray file.

**Editorial multi-namespace partition engine retired.** The superseded `Clang::write_partition` +
the `Partition` type + the `claims` routing mechanism (claim-builder, `find_claimed_cursor`, and the
single-owner two-pass table they fed) have been removed — they were the editorial-namespace approach,
proven dead with the flat closure as the canonical path, and had no production caller (only the
old `partition.rs` test, now deleted along with its `upstream.rdl` fixture and the `claims.h`
snapshot). **The `write()` path stays:** it is *not* legacy — it is the live single-namespace
"C/IDL header → RDL with a reference winmd" pipeline that `tool_webview`, `tool_reactor`, and
`tool_rdl_roundtrip` use to project COM/WinRT headers (`parse_and_emit`/`process_tu`/`build_ref_map`/
`build_resolution_map` are load-bearing for those crates). `Clang::import_library`/`libraries` are
likewise shared — the flat pipeline uses them for the function→DLL map.

**Next:** grow the `headers` surface in `win32.toml` toward the full Win32 API and begin shrinking the
upstream `--reference` fallback toward zero (feed the in-house `Windows.Win32.winmd` back as the
reference for the COM/WinRT `write()` tools).

##### Flat-namespace pivot + downstream validation

The interim per-header-*namespace* model was reversed in favour of a **single flat `Windows.Win32`
namespace** (one file per defining header, canonical USR dedup) after a duplicate-analysis pass: of
**217** cross-header duplicate names in the closure, **none** were truly-distinct entities — they were
the same declaration seen through different header vantages (synonymous aliases `ULONG`/`DWORD`/`u32`,
differing param names, `super::` requalification, MIDL proxy/stub pairs). Per-header namespaces were
*manufacturing* those differences and hiding that the duplicates are one canonical entity. Going flat
forces one-definition-per-name and lets clang's USR eliminate the redeclarations outright.

Feeding the resulting in-house `Windows.Win32.winmd` through `windows-bindgen --sys --flat` (the flat
shape `windows-sys` consumes) confirms the win: the **~219 cross-header duplicate-name collisions are
gone** (USR dedup), and the GUID `Copy`/conflicting-impl cascade collapsed. The bindings compile down
to a small, well-understood residue:

- **Empty `link!("" …)`** — functions that resolve to no DLL. Growing `import-libs` has driven this set
  down to ~1.16 k of 6.8 k functions (~28 import libs), but the remainder is now dominated by symbols that
  are **correctly empty** — genuinely unexported, with no `.lib` that could resolve them. There are two
  distinct categories, and only the first shrinks by adding libs:
  - *Lib-pending* — a real exported function whose import `.lib` is not yet in the dev manifest. Adding the
    lib flips `#[library("")]` → `#[library("REAL.dll")]`. (e.g. this batch added `msimg32`/`opengl32`/
    `glu32`/`lz32`, resolving `AlphaBlend`/`GradientFill`/`TransparentBlt`, the `wgl*` calls, and lzexpand:
    1195 → 1161.)
  - *Correctly empty* — symbols that have no exporting DLL at all and never will: the **C runtime**
    (`malloc`, `strcpy`, the `corecrt_*`/`stdlib`/`string`/`vcruntime` headers, pulled into the closure
    transitively by `windows.h`), the **MIDL marshalers** (~128 `*_UserMarshal`/`*_UserFree`/`*_UserSize`/
    `*_Unmarshal` helpers in `objidl`/`oaidl` — generated into each consumer's proxy/stub, never exported),
    and **CPU intrinsics / unresolved `Rtl*`** in `winnt`. These are kept **faithfully**, not excluded:
    faithful capture of what the headers declare is the guiding principle, a CRT header also defines types
    the OS surface depends on (`size_t` in `vcruntime.h`, `va_list` in `vadefs.h`, `wchar_t`) so a blanket
    header-exclude would dangle those references, and an empty `link!("")` is harmless (it never links
    unless called). Not a metadata defect — preferable to dropping or re-homing source-declared symbols.
  - *Apiset-only modern APIs* — APIs like `CreateFileMapping2`/`MapViewOfFile3` (in `memoryapi`/
    `fileapifromapp`) have **no host-DLL import lib at all**: they are exported only by the umbrella/apiset
    libs under an `api-ms-win-*` contract name. Under the default `desktop` profile they stay
    correctly-empty (no host DLL to name); selecting `--profile onecore`/`onecoreuap` appends the umbrella
    overlay and stamps them with the faithful contract DLL (`api-ms-win-core-memory-l1-1-7.dll`) without
    re-homing any classic export. See the lib-strategy/`--profile` note above.
- **Two long-standing converter edges** (not flat-pivot regressions, previously masked by the
  duplicate noise) — **now fixed, with regression coverage**: a `typedef void MENUTEMPLATE` used to be
  emitted as a struct wrapping `c_void` by value (can't derive `Copy`/`Clone`/`Default`); it now renders
  as `pub type MENUTEMPLATE = core::ffi::c_void` (recursive through typedef chains), guarded by the
  `typedef_void` test_bindgen golden. And `SHELLDETAILS` (`#[repr(C, packed(1))]` transitively
  containing `STRRET`) used to fail because `STRRET` carried a spurious `#[align(8)]` — the converter
  undercounted natural alignment when the highest-aligned member was an *anonymous* aggregate; the
  `struct.rs` anonymous-record branch now counts the member's `align_of()`, removing 66 spurious
  `#[align]` attrs across the closure while retaining genuine `__declspec(align)` types. Guarded by the
  `NaturalAnon` case in the `forced_align` test_clang fixture.

**Core-type collisions resolved (bindgen remap loosened).** The remaining core-type intrinsics
(`GUID`, `HRESULT`, `PSTR`/`PWSTR`/`PCSTR`/`PCWSTR`, `BSTR`, `HSTRING`, `IInspectable`, `IUnknown`,
`CHAR`, `BOOLEAN`, `BOOL`, `EventRegistrationToken`) used to collide because `Type::remap`
(`crates/libs/bindgen/src/types/mod.rs`) only recognised the win32metadata *full* names
(`Windows.Win32.Foundation.HRESULT`, `Windows.Win32.System.Com.IUnknown`, …) that exist *only* in the
editorial winmd. The faithful flat scrape emits them in the single `Windows.Win32` namespace
(`Windows.Win32.HRESULT`), so the old remap missed them, the faithful definition was emitted *and*
bindgen emitted its own intrinsic → duplicate. `remap` now matches these C-spelled core names **by
name** for any `Windows.Win32`-family namespace (the WinRT/.NET `System.Guid`/`System.Type`/
`Windows.Foundation.HResult` projections keep full-name matching, since their casing differs and is
ambiguous; the Direct2D/Direct3D numeric aliases stay namespace-qualified because the same C shape is
reused under many names). Because the names are unambiguous, the namespace they live in no longer
matters — both the win32metadata and the flat faithful winmd map to the same hard-coded core type, so
the faithful definition is skipped (`winmd/reader.rs` drops remapped definitions) and every reference
substitutes the core type. Regenerating the official `windows`/`windows-sys` packages from the bundled
win32metadata winmd produces **no diff**, confirming the loosening is behaviour-preserving for the
existing path while unblocking the flat one. One latent inconsistency surfaced and was fixed: the
inline `--sys` `GUID` (`Type::write_no_deps`) derived only `Clone, Copy`, while the `--package` `GUID`
and `can_derive_default` both assume `Default`; the inline `GUID` now derives `Default` too. With
these in place the **only** flat-consumer residue is the import-lib `link!("")` set and the two
converter edges above — the core-type class is **eliminated, not deferred**. (The dual win32metadata
+ flat matching in `remap` is transitional; once `tool_win32` is the source of truth the
win32metadata-specific entries can collapse to one path.)

**Automated downstream guard (`test_win32_metadata`).** A small test crate
(`crates/tests/libs/win32_metadata`) closes the loop: it compiles the committed
`metadata/win32/*.rdl` corpus to one winmd (pure RDL — no libclang or SDK needed,
so it runs in normal CI), runs `windows-bindgen --sys --flat` over a bounded,
self-contained slice, and writes the result to `expected/slice.rs`, which
`build.rs` then compile-checks. The slice is deliberately narrow: the full closure
contains ~4.5 k functions whose exporting `.lib` is not in the dev `import-libs`
set and so get an empty `link!("")` (E0454) *by design*, which a whole-namespace
filter would not compile. The chosen names instead resolve to a listed import lib
(`gdi32`/`user32`) and exercise the converter paths most prone to regression —
forced over-alignment (`M128A` keeps `#[repr(align(16))]`), `packed` + nested
`align` (`SHELLDETAILS`/`STRRET`, the E0588 edge), `typedef void` (`MENUTEMPLATEA`
→ `c_void`), a callback typedef embedded in a struct (`WNDCLASSEXA::lpfnWndProc:
WNDPROC`), a nested struct (`MSG` embeds `POINT`), opaque handles, and `link!`
lowering. Regeneration is idempotent, so a scrape change that breaks lowering
surfaces as a golden diff and a failing compile-check. Growing the slice as the
header surface grows keeps the guard honest.

**Delta probe — in-house winmd vs bundled win32metadata (the displacement gap).**
Generating the *same* small `--flat --sys` slices (the `version` and `registry` crate
filters) from both `default/Windows.Win32.winmd` (bundled) and the in-house
`Windows.Win32.winmd`, then diffing, characterizes exactly what would change if the
in-house metadata replaced the bundled one. The headline result: **the two are
ABI-identical** — every struct has the same layout and field order, every function the
same parameter arity and exporting DLL. There is no missing field, no wrong type width,
no signature drift. All deltas are *nominal* (different spelling of the same primitive),
and they cluster into three patterns, all consequences of the **faithful-capture**
principle:

1. **Typedef preservation vs collapse.** The in-house scrape keeps the SDK's typedef
   chain verbatim (`DWORD`, `WORD`, `BYTE`, `WCHAR`, `LONG`, `LPCWSTR`, `LPDWORD`,
   `PHKEY`, `SIZE_T → ULONG_PTR → usize`, `LSTATUS → LONG → i32`), whereas win32metadata
   collapses each to its primitive (`u32`/`u16`/`u8`/`usize`/…) and renames the pointers
   (`PWSTR`/`PCWSTR`/`PCSTR`). This is why the in-house slice emits ~13 % more lines —
   they are extra `pub type` aliases, not extra surface. Pointer-sized typedefs are the
   one place the chain is *not* frozen to its 64-bit canonical: the base aliases
   (`ULONG_PTR`/`UINT_PTR` → `usize`, `LONG_PTR`/`INT_PTR` → `isize`, and the C-runtime
   `size_t`/`uintptr_t`/`intptr_t`/`ptrdiff_t`) are recognised by their ABI-defined name
   and emitted architecture-neutral, so every alias that chains through them (`SIZE_T`,
   `DWORD_PTR`, `SSIZE_T`, `rsize_t`) inherits `usize`/`isize` and matches win32metadata.
   This is the only signal available on a single 64-bit parse — the name — and it keeps
   the metadata correct on arm64/x86 rather than freezing it to `u64`/`i64`
   (`clang/typedef.rs` + `pointer_sized_abi` in `clang/cx.rs`; `header_partition` and
   `scalar_ptr` fixtures).
2. **Faithful real typedefs vs synthetic semantic types.** Where a *real* typedef exists
   the in-house metadata uses it (`LSTATUS` for the `Reg*` return, `REGSAM` for
   `samdesired`); win32metadata replaces it with an invented type (`WIN32_ERROR`,
   `REG_SAM_FLAGS`). And where the headers only have loose `#define`s, win32metadata
   *groups* them into a named flag/enum type (`REG_VALUE_TYPE`, `REG_OPEN_CREATE_OPTIONS`,
   `REG_CREATE_KEY_DISPOSITION`, `HEAP_FLAGS`) and types the constants and parameters with
   it; the in-house metadata leaves the constants as their faithful integer type and the
   parameters as the raw `DWORD`. These synthetic groupings are a genuine win32metadata
   *value-add* for the high-level `windows` projection (type-safe flags) — irrelevant to
   `windows-sys`, but a real ergonomics question for the full projection.
3. **Faithful C constant typing.** Plain `#define` macros become `i32` (the C
   integer-literal type) in-house — `ERROR_INVALID_DATA: i32`, `KEY_READ: i32`,
   `VER_NT_WORKSTATION: i32` — while win32metadata stamps them with the synthetic flag
   type. Unsigned-suffixed macros (`REG_BINARY`/`REG_DWORD`/`REG_SZ`, defined `1ul`/`3ul`/
   `4ul`) come through as `u32` in both. (A related nuance: `CHAR` collapses to `i8`
   in-house, so `LPCSTR` is `*const i8` vs win32metadata's `PCSTR = *const u8` — a char
   *signedness* spelling difference, still one byte and ABI-identical.)

**Coverage gaps found (distinct from the nominal deltas), two clean patterns:**
- **Handle-typed macro constants — RESOLVED.** `HKEY_LOCAL_MACHINE`/`HKEY_CLASSES_ROOT`/… and
  `INVALID_HANDLE_VALUE` are `#define`s that *cast an integer literal to a pointer/handle
  type* (`((HKEY)(ULONG_PTR)((LONG)0x80000002))`, `((HANDLE)(LONG_PTR)-1)`). The const
  scraper matched only single casts and dropped these nested forms. `parse_nested_cast`
  (`clang/const.rs`) now treats an unrecognised body as a chain of casts wrapping one
  optionally-negated integer literal: the outermost (pointer/handle) type becomes the const's
  type and the **innermost** scalar cast determines the faithful value — `(LONG)0x80000002` is
  the signed `i32` `-2147483646`, so the pointer's `as _` sign-extends correctly (using the
  outer unsigned `ULONG_PTR` reading would zero-extend and be wrong). The reader already
  handles pointer-typed constants (the `((LPCSTR)2)` MAKEINTRESOURCE idiom), so this is a
  pure scraper fix. Result: `winreg.rdl` now carries all ten `HKEY_*` roots, `handleapi.rdl`
  `INVALID_HANDLE_VALUE`, plus `TVI_*` (commctrl) and `MEMORY_*_PARTITION_HANDLE` (winnt) —
  the latter two were previously mis-captured as bogus `i32 = 0`. The validation harness slice
  compile-checks `pub const HKEY_LOCAL_MACHINE: HKEY = -2147483646 as _;` end-to-end, matching
  the committed `windows-registry` bindings. test_clang fixture: `const_handle.h`.
- **Named GUID constants (`DEFINE_GUID`/`DEFINE_OLEGUID`) — RESOLVED.** The dominant form of a
  named GUID — `DEFINE_GUID(GUID_DEVINTERFACE_CDROM, 0x53f56308, 0xb6bf, 0x11d0, 0x94, …)` —
  expands (without `INITGUID`) to a *valueless* `extern const GUID name` declaration, so the
  value exists only in the macro arguments and was entirely missing from the scrape (only
  `__declspec(uuid(...))` IIDs and initialized `IID_<Name>` vars were captured). A new
  `CXCursor_MacroExpansion` arm (`clang/mod.rs`) recognizes the two macros and `parse_define_guid_tokens`
  reads the name (first identifier) and field literals from the invocation tokens;
  `DEFINE_OLEGUID` appends the fixed `{ 0xC0, 0, 0, 0, 0, 0, 0, 0x46 }` OLE tail. Emitted as a
  `GuidConst` → a `GUID`-typed field carrying a `GuidAttribute` blob (the win32metadata
  representation bindgen reads), *not* an ECMA `Constant`. The faithful closure defines its own
  `struct GUID` (guiddef.h), so the const resolves to `…Win32.GUID`; `encode_const`
  (`reader/const.rs`) was broadened to take the GUID-blob path for both `System.Guid` and a bare
  `GUID` struct. Result: **291** named GUID constants across the corpus (`GUID_DEVINTERFACE_*`,
  `CLSID_*`, `IID_*`). The validation harness slice compile-checks `GUID_DEVINTERFACE_CDROM`
  lowering to a `GUID { data1: 0x53f56308, … }` initializer end-to-end. test_clang fixture:
  `guid_const.h`.
- **Interface IID association from `DEFINE_GUID(IID_<Interface>)` — RESOLVED.** A COM interface declared
  without an inline `__declspec(uuid(...))` (the `DECLARE_INTERFACE_` idiom) gets its IID from a separate
  `DEFINE_GUID(IID_<Interface>, …)`. Previously that association only worked when an *initialized*
  `IID_<Interface>` variable existed (INITGUID definition mode); without it the interface emitted
  `#[no_guid]`. The `CXCursor_MacroExpansion` arm now also populates the `iid_vars` map from the macro
  arguments when the GUID name strips the `IID_` prefix, so `apply_iid_vars` associates it regardless of
  definition mode. This recovered the IIDs of **58** interfaces (`IDirectSound` →
  `279afa83-4981-11ce-a521-0020af0be560`, D3D10/DirectDraw/DirectSound, …) with no regression to the
  wrapper-macro path (`vfw.h` interfaces keep their initialized-variable IIDs). test_clang fixture:
  `iid_var_macro.h`.
- **C++ base-class structs (`struct tagFOOEX : public tagFOO`) — RESOLVED.** The Win32 SDK builds
  its `*EX`/`*2`/`*3` extension structs by C++ inheritance — `MONITORINFOEXA : public MONITORINFO`,
  `MOUSEHOOKSTRUCTEX`, `BIND_OPTS2`/`BIND_OPTS3`, `TOUCHPAD_PARAMETERS_V2`. Because the scrape parses
  as C++ (needed for `__declspec(uuid)`), the base appears as a `CXCursor_CXXBaseSpecifier`, not a
  `FieldDecl`, and the struct walk (`clang/struct.rs`) silently skipped it — the derived struct lost
  its entire base subobject and was *too small* (wrong ABI). The walk now emits the base as a leading
  field of the base type (`Base`, `Base2`, …, matching the canonical metadata's own `Base` field for
  these structs — `MONITORINFO`'s special-cased `monitorInfo` name is a win32metadata curation we
  deliberately do not mirror). This both restores the missing fields *and* corrects the alignment: the
  spurious `#[align(4)]`/`#[align(8)]` previously stamped on `MONITORINFOEXA`/`MOUSEHOOKSTRUCTEX` were
  artifacts compensating for the dropped base (whose `DWORD`/`ULONG_PTR` members are the real source of
  the 4-/8-byte alignment), and they disappear once the base is present. The harness slice
  compile-checks `MONITORINFOEXA { Base: MONITORINFO, szDevice: [i8; 32] }` end-to-end. test_clang
  fixture: `struct_base.h`.
- **Headers outside the `windows.h` closure** — `RtlGetVersion` (WDK / `ntdll`) and
  `CommitTransaction`/`CreateTransaction` (KTM, `ktmw32.h`) are simply not reachable from
  the `windows.h` prelude. These are resolved by adding the header to the manifest (KTM) or
  by the separate WDK winmd story (`RtlGetVersion`), not a converter fix.

**Systematic intersection diff — quantifying the whole-corpus delta.** Beyond hand-diffing the
`registry`/`version` slices, a programmatic intersection diff (read both winmds with
`windows_metadata::reader::Index`, key by name since the in-house namespace is flat, compare every
type/function/constant) was run across the entire **47 445-item** in-house corpus against bundled
win32metadata. The result confirms the hand-probe at scale: **no structural fidelity regression** —
every delta reduces to the three documented nominal patterns plus the known COM gap, and the diff was
the tool that surfaced the C++ base-class bug above. The remaining buckets:
- **Param count off-by-one (5 038 of 6 820 fns), benign.** win32metadata emits an ECMA Sequence-0
  *return-value* `Param` row for every function (15 359 of them); the in-house writer emits none. This
  is pure ceremony for the `--sys` path: bindgen (`tables/method_def.rs`) keys params on `sequence()`
  and only reads the Sequence-0 row for a return `ConstAttribute`, so its absence aligns names/types
  correctly. The only lost detail is return-pointer `const`-ness, which `--sys` discards anyway.
- **Kind mismatches (34), all faithful encoding.** A faithful typedef alias (`type STGFMT = DWORD`,
  `RPC_STATUS = i32`, `LPTHREAD_START_ROUTINE = …`) lowers to a one-field alias *struct* in the winmd,
  whereas win32metadata synthesizes an `enum`/`delegate`; three (`IContext`, `IImageList`,
  `IEnumContextProps`) are COM interfaces captured as opaque structs (the §6 gap).
- **In-house-only names (18 183), the documented +13 % expansion.** Extra `pub type` aliases (4 976
  structs, the preserved typedef chains) and faithful constants (12 112) win32metadata collapses or
  renames — surface-neutral.
- **DLL mismatches (123), mostly expected.** The bulk are functions exported only from apiset DLLs
  outside the desktop `--profile` (empty in-house link by design); a handful name a different real
  export lib (`lz32.dll` vs `kernel32.dll`, `ntdll.dll` vs `ntdllk.dll`) where the in-house import-lib
  is arguably the more faithful record of where the symbol actually resolves.

The takeaway for displacement: fidelity is already there; the work is a *policy* decision
about the nominal layer — whether a downstream step should re-collapse aliases and
re-synthesize the flag/enum groupings to keep `windows`/`windows-sys` diffs small, or
whether the faithful spelling becomes the new baseline (a large but mechanical one-time
diff). With the handle-constant, GUID-constant, and C++ base-class gaps now closed, the
remaining deltas are all nominal or the known COM (§6) gap.

#### 6. IDL as the COM source of truth *(medium, strategic)*

COM interfaces are authored in `.idl`, which carries `[in]`/`[out]`/`[retval]`/
`[size_is]`/`[unique]`/`[iid_is]`/`[propget]`/`[propput]` *directly* — richer and more
faithful than the MIDL-generated headers we scrape today (where these survive only as
fragile block comments). Evaluate parsing IDL directly (or `midl`'s output) for COM,
while keeping the header path for flat C APIs. This is a fork worth a focused study
before committing.

**COM exploration findings.** The windows.h closure captures 244 COM interfaces (all
with GUIDs, 243 with a base) faithfully — pure-virtual methods, `__declspec(uuid)`,
base chain, SAL/MIDL param annotations, `#[special]` for propget/propput. Two issues
surfaced:

- **MIDL proxy/stub over-capture — RESOLVED.** Reading the post-MIDL header (rather
  than the IDL) pulls in the per-method marshaling thunks MIDL emits into the `*_p.c`
  proxy file (`IDispatch_Invoke_Proxy`/`_Stub`, the `_Remote*` variants, …): 374 free
  functions, RPC plumbing the IDL never declares. They are filtered in
  `clang/mod.rs::is_midl_proxy_stub` by the MIDL naming convention (`_Proxy`/`_Stub`
  suffix) plus the generated explicit `This` first parameter a flat C API never has,
  *and* the absence of an exporting DLL — a faithful discriminator, since three of them
  (`IUnknown_QueryInterface_Proxy`, `IUnknown_AddRef_Proxy`, `IUnknown_Release_Proxy`)
  are genuine `RPCRT4.dll` exports and are kept. Net: 371 thunks dropped, 3 real exports
  retained, zero false positives. Fixture `midl_proxy_stub.h`.
- **Thin IDL-attribute coverage — narrowed by the SAL shim.** `[retval]` survives, and
  buffer sizing (`[size_is]`/`_reads_`/`_writes_`) now reaches COM **method** params too:
  the generated headers spell these as `__RPC__*` RPC-SAL macros, which route through the
  force-included SAL shim (see §1) and land as `NativeArrayInfo`/`MemorySize` on interface
  methods, not just flat functions. What remains genuinely IDL-only is the *pointer-shape*
  attributes — `[iid_is]`/`[unique]`/`[length_is]` — which the headers do not express as
  SAL. Closing those is still the IDL-vs-header decision above (parse the `.idl` directly,
  or improve MIDL block-comment parsing), deferred pending that study.

#### 7. Language/round-trip prerequisites *(medium)*

Real headers won't round-trip cleanly until RDL can express: overloads and
arch-specific duplicate symbols ([#4186](https://github.com/microsoft/windows-rs/issues/4186)),
the `#[overload(NAME)]` form ([#4166](https://github.com/microsoft/windows-rs/issues/4166)),
and nested-type reconstruction ([#4167](https://github.com/microsoft/windows-rs/issues/4167)).
Separately, make libclang optional so the reader/writer build without it
([#4195](https://github.com/microsoft/windows-rs/issues/4195)).

### Bootstrap strategy: a vertical slice first, not orchestration first

Do **not** start with full namespace orchestration. The fastest way to surface real
gaps is an end-to-end *vertical slice*:

1. Pick one small, self-contained namespace (or a single header).
2. Scrape it with `clang()`, compile to `.winmd` with `reader()`, passing the upstream
   `Windows.Win32.winmd` as `--reference` so cross-namespace types resolve.
3. Run `windows-bindgen` over the result and **compile the generated bindings**,
   comparing against the corresponding module in the `windows` crate.

Because we are *intentionally* diverging from win32metadata's higher-level output, the
acceptance gate is **not** a byte-diff against the upstream `.winmd`. It is: *does
`windows-bindgen` produce bindings that compile and pass the existing tests?* The
upstream `.winmd` is a useful reference for spotting omissions, but parity with it is a
non-goal where it encodes synthetic attributes. A separate, still-valuable check is a
self-hosting round-trip — run `writer()` over the upstream `.winmd`, recompile the RDL
with `reader()`, and confirm stability — which isolates reader/writer fidelity from
scraper gaps.

Once one slice compiles cleanly, generalize: more namespaces, then the fan-out/merge
orchestration (§5), progressively replacing the upstream `--reference` with our own
output until `crates/libs/bindgen/default` is produced entirely in-house.

#### First vertical-slice probe: `Windows.Win32.UI.HiDpi` *(landed)*

`ShellScalingApi.h` (flat `STDAPI` shell-scaling functions, several enums, SAL
out-params, cross-namespace handle deps) was run end-to-end: `clang()` → `reader()`
→ `windows-bindgen --sys --flat` → **the generated bindings compile**. Our shcore
functions emit with the correct `api-ms-win-shcore-scaling-l1-1-1.dll` apiset library,
`"system"` convention and `HRESULT` returns, and even `GetDpiForShellUIComponent`
(which win32metadata drops) is generated faithfully. `DEFINE_ENUM_FLAG_OPERATORS`
flag-enum detection and cross-namespace resolution via `--reference` both worked
unchanged. The probe surfaced three concrete parser gaps, all fixed with test coverage:

- **Unnamed parameters** — C allows type-only prototypes (`STDAPI_(UINT)
  GetDpiForShellUIComponent(_In_ SHELL_UI_COMPONENT)`). RDL emission used to panic on
  the empty ident. Now synthesized as `param{index}` (0-based), matching the shipped
  Win32 metadata convention. Fixture: `fn_unnamed_params`.
- **`STDAPI_(type)` calling convention** — `STDAPI_(type)` is a *function-like* macro,
  so its closing `)` (not a convention token) sits before the function name and the
  detector defaulted to `extern "C"`. Function-like convention macros are now collected
  (with their parameter list stripped) and the detector walks back across the macro's
  argument list to resolve the real convention (`__stdcall` → `"system"`). Fixture:
  `calling_convention` (`StdapiFunc`, `StdapiTypedFunc`).
- **`__declspec`-prefixed export macros** — an export macro whose replacement list
  leads with a storage-class specifier before the convention token
  (`#define DWRITE_EXPORT __declspec(dllimport) WINAPI`,
  `#define CERTBCLI_API __declspec(dllimport) __stdcall`) tokenises to *five* tokens
  (`__declspec ( dllimport ) WINAPI`), overflowing `collect_macro_defs`'s small-macro
  length gate (`body.len() <= 4`). The macro was dropped from the table, so
  `resolve_convention` could not see its `WINAPI`/`__stdcall`, and the function fell back
  to its `EXTERN_C` linkage — mis-typed `extern "C"` (`__cdecl`). On x86 that is a real
  bug: calling a `__stdcall` export through a `__cdecl` signature mismatches who cleans the
  stack, corrupting it (invisible on x64, where the conventions coincide; on `i686` it
  surfaced as a `STATUS_ACCESS_VIOLATION` crash at process teardown in `test_canvas`).
  `collect_macro_defs` now strips `__declspec( ... )` runs from the body before the gate, so
  the convention token survives (`DWriteCreateFactory`, the 17 `certadm.dll` `CertSrv*`
  exports → `extern "system"`, matching their own `FN*` typedefs). Fixture:
  `calling_convention` (`ExportMacroFunc`).
- **Junk sentinel constants** — empty include-guard macros (`#define DPI_ENUMS_DECLARED`)
  and other non-integer macros were error-recovered to `0` by the synthetic-enum
  evaluator and leaked as `const X = 0`. The evaluator now reads clang diagnostics
  (spelling *and* expansion location) and drops any candidate whose evaluation enum
  errored, so only genuine integer constants are emitted.

Two gaps remained as **§5 design work**, not parser bugs:

- **Scalar typedef collapsing / shared fundamental types** *(landed)* — `DWORD`,
  `UINT`, `BYTE`, `UINT64`, `WCHAR`, the pointer-sized `ULONG_PTR`/`DWORD_PTR`/`SIZE_T`,
  etc. used to leak as one namespace-local `type` alias per namespace. A typedef whose
  fully-resolved canonical type is a builtin scalar — and which the `--reference` does
  *not* preserve as a distinct type — now collapses to the underlying primitive at every
  use site (`DWORD` → `u32`, `BYTE` → `u8`, `UINT64` → `u64`, `WCHAR` → `u16`), exactly
  as the canonical Win32 metadata does (which has no such types). **Two discriminators, one
  per pipeline.** The faithful flat win32 scrape **preserves by default** and collapses only a
  *curated name list* of pure width spellings ([`fundamental_scalar`]: `DWORD`/`WORD`/`BYTE`/
  `LONG`/`UINT`/`ULONG`/the fixed-width `INTn`/`UINTn`/the C99 `intN_t`/`uintN_t`/`WCHAR`/…),
  so domain scalars keep their name — `type HFILE = i32`, `type ATOM = u16`, `type COLORREF =
  u32`, and the pointer-sized `LPARAM`/`LRESULT`/`WPARAM` (via `LONG_PTR`/`UINT_PTR`). The name
  list is *shared* with the const-cast collapse, so a typedef and its typed constants agree.
  The legacy `--reference` pipeline instead uses the reference metadata as the discriminator
  (`collapse_scalar_typedef`, structural): the scalar typedefs the reference carries stay named,
  the rest collapse. Pointer-sized typedefs are `usize`/`isize` in the
  Windows ABI but indistinguishable from `u64`/`i64` on a single 64-bit parse, so a
  small, ABI-defined name set (`ULONG_PTR`/`UINT_PTR`/`DWORD_PTR`/`SIZE_T` → `usize`;
  `LONG_PTR`/`INT_PTR`/`SSIZE_T` → `isize`) maps them ([`pointer_sized_abi`]). Implemented as
  `fundamental_scalar` / `collapse_scalar_typedef` in the
  `CXType_Typedef` branch of `Type::to_type` (`clang/cx.rs`). Verified on the HiDpi probe
  (`*mut u32`, `DWORD_PTR` → `usize`, no leaked aliases) and on the real WebView2 slice
  (removed the `BYTE`/`UINT`/`UINT32`/`UINT64`/`INT64`/`WCHAR` aliases; `windows-webview`
  still compiles).
- **Bootstrap circularity** — *both halves resolved.*
  Passing the full upstream `Windows.Win32.winmd` as `--reference` used to make the
  scraper *dedup the target namespace's own types* (the HiDpi enums resolved to the
  reference instead of re-emitting). The reference index now **excludes the namespace
  under construction** when building its name→namespace map (`ref_map`), so a regeneration
  re-emits that namespace's own types from source while cross-namespace dependencies
  (`Foundation::HRESULT`, `Gdi::HMONITOR`, `Shell::*`) still resolve as qualified
  references. Verified: the HiDpi probe now re-emits `MONITOR_DPI_TYPE` /
  `PROCESS_DPI_AWARENESS` locally and the `--sys` bindings still compile; existing
  `tool_webview` (target namespace `WebView2`, absent from the reference) is unaffected.
  Implemented in `Clang::write` (`clang/mod.rs`); covered by the `namespace_exclude`
  fixture (the harness gained a `//! reference <file>` directive that compiles a sibling
  RDL fixture to a winmd and feeds it as the reference).

  The other half was the scalar-collapse dependency on the reference: collapse keeps
  `HRESULT`/`BOOL` named only because they are in `ref_map`, so a true bootstrap with *no*
  upstream winmd would over-collapse them. This is solved by a small **hand-authored
  Foundation seed** — the irreducible Foundation fundamentals (`BOOL`, `BOOLEAN`,
  `HRESULT`, `NTSTATUS`, `LPARAM`, `LRESULT`, `WPARAM`, and the opaque `HANDLE`) that have no
  structural signal distinguishing them from a universal C type (a `BOOL` is just `typedef int`,
  exactly like `DWORD` is `typedef unsigned long`; `HANDLE` is `typedef void *`, identical to
  `LPVOID`). The seed is the canonical RDL
  definition of those types; it is always present as a reference and is never the excluded
  target, so the universal fundamentals (`DWORD`, `UINT`, …) still collapse while the
  semantic ones stay named. The synthetic win32metadata groupings (`WIN32_ERROR`,
  `*_FLAGS`, `WAIT_EVENT`, …) are deliberately *excluded* — they are higher-level
  reinterpretation, not source truth. Demonstrated end-to-end by the `foundation_seed`
  fixture: a leaf namespace (`Windows.Win32.System.Memory`) built with **no upstream
  winmd**, only the hand-authored seed, resolves `BOOL`/`HRESULT`/`LPARAM`/`HANDLE`/… to named
  `Foundation::*` types and collapses `DWORD`/`UINT` to `u32` (and a raw `void *` to `*mut void`),
  with no leaked aliases.
  The seed lives as the committed manifest input
  `crates/tools/win32/src/foundation_seed.rdl` (the `tool_win32` driver, below), and the
  `foundation_seed` clang fixture continues to demonstrate it end-to-end in isolation.

### The bootstrap pipeline at a glance

```text
   Windows SDK  ──►  clang / libclang  ──►  one RDL file per defining header
   • C/C++ headers        (windows-rdl)       (metadata/win32/*.rdl, committed)
   • SAL annotations   parse shared TU ONCE          │
   • import libs       walk closure ONCE             ▼  Reader::write
     (symbol → DLL)    flat Windows.Win32     Windows.Win32.winmd  (in-house, per-arch)
                       USR-deduped                   │
   metadata.rdl ──►  (Foundation seed)               ▼  merge (multi-arch coalesce)
     (hand-authored BOOL/HANDLE/…)         Windows.Win32.winmd  (in-house, merged)
                                                     │
                                                     ▼  windows-bindgen  ──►  Rust bindings
                                                                                (compile & validate)
```

The only non-scraped input is the small hand-authored Foundation seed (`metadata.rdl`); everything
else comes from the SDK headers, SAL, and import libs. There is **no upstream `Windows.Win32.winmd`
reference** — cross-file references resolve as bare names within the single flat namespace (clang
USR guarantees one definition per name), so the project is already self-sustaining. See
[Partitioning: by defining header](#partitioning-by-defining-header-not-editorial-namespace).

### Orchestration: `tool_win32`

`cargo run -p tool_win32` builds the in-house `Windows.Win32.winmd` from SDK headers:

- **Manifest** (`crates/tools/win32/src/win32.toml`): a small, *mechanical* description — the flat
  `root` namespace (`Windows.Win32`), the SDK headers to parse, per-header satellite rules, and the
  import libs for the faithful function → DLL mapping. There is deliberately **no type-level
  curation** and **no per-namespace routing**; the shape of every API comes from the headers and
  SAL, and each entity is written to the file named for its defining header.
- **Driver** (`crates/tools/win32/src/main.rs`): adds the SDK `INCLUDE` dirs as `-isystem` args,
  seeds the Foundation fundamentals (`metadata.rdl`), builds **one shared translation unit**
  (`windows.h` prelude + every manifest header) per target arch, and emits it via a single
  `clang.write_by_header(root, &[], rdl_dir)` call — parsed once, walked once, USR-deduped, no
  upstream reference / filter / exclude-self. Import libraries (resolved against `LIB`) supply the
  function → DLL mapping. The per-arch RDLs are read to winmd (`Reader::write`) and the arches
  coalesced by the multi-arch merge.
- **Committed RDL snapshot** (`metadata/win32/*.rdl`, one file per defining header): committed like
  the generated `windows` / `windows-sys` crates, so the canonical Win32 surface is browsable and
  every scrape change is a readable `git diff` (the merged `*.winmd` is binary, git-ignored, under
  `target`). Regenerate with `cargo run -p tool_win32` after touching the manifest, seed, or
  scraper, and commit the diff.

- **Fidelity fix — `STDAPI`/`WINAPI` (`extern "C"` single-decl) functions.** A function spelled
  `STDAPI Foo(...)` expands to `extern "C" HRESULT Foo(...)`, which clang surfaces as a
  `CXCursor_LinkageSpec` whose *spelling* location is the `EXTERN_C` macro definition (an
  unfiltered header like `winnt.h`), not the API header. The defining-header routing matches on
  spelling, so every such function was silently dropped — `HiDpi` emitted only its two enums and *no*
  functions. The fix falls back to the LinkageSpec's *expansion* location (where the macro is
  invoked — the API header) when routing, scoped so it never pulls in other
  headers' functions. `HiDpi` now emits its full surface (`GetDpiForMonitor`,
  `SetProcessDpiAwareness`, …), which is also what surfaces the real cross-namespace references
  (`Gdi::HMONITOR`, `Shell::DEVICE_SCALE_FACTOR`, `Foundation::HWND`) that flat-namespace
  resolution relies on. Reproduced and guarded by the `extern_c_fn` fixture. (`tlhelp32.h` was unaffected because
  it uses a braced `extern "C" { … }` block, whose spelling location *is* the API header.)
- **Fidelity fix — typed-cast constants to fundamental scalars collapse.** A `#define` whose value
  is a C cast to a fundamental scalar typedef — `#define BLACKNESS (DWORD)0x00000042` — was emitted
  as a constant typed by a *named* `DWORD` reference that the metadata does not preserve, so the
  merge aborted with `type not found`. The constant path is token-based (it has the cast type's
  *name*, not a clang `Type`), so it cannot reuse the structural `collapse_scalar_typedef`. The fix
  adds a small name→primitive table (`fundamental_scalar`, the same `BYTE`/`WORD`/`DWORD`/… set the
  structural collapse already special-cases) and, when a cast target is a fundamental scalar that the
  reference does not preserve, emits a plain primitive value (`const BLACKNESS: u32 = 66`) instead of
  a named `EnumValue`. A cast to a *real* named type (e.g. a local `enum`) still keeps that type.
  Pointer-sized cast names (`ULONG_PTR`/`DWORD_PTR`/`LONG_PTR`, …) collapse the same way through a
  parallel `pointer_sized_abi` branch, emitting `usize`/`isize` — see the next note. Guarded by the
  `const_cast` fixture (`(DWORD)`/`(LONG)` casts collapse to `u32`/`i32`; `(COLOR_MODE)1` stays
  `COLOR_MODE`) and the `const_ptr_sized_cast` fixture.
- **Fidelity fix — pointer-sized `#define` sentinels collapse to `usize`/`isize` (needs native-int
  winmd constants).** Once the pointer-sized typedefs stopped being emitted (collapsed to `usize`/
  `isize` everywhere, above), the handful of sentinel `#define`s cast to them —
  `#define SSRVOPT_RESET ((ULONG_PTR)-1)`, `WMDRMDEVICEAPP_USE_WPD_DEVICE_PTR`,
  `ITSAT_DEFAULT_LPARAM` (all `-1`) — dangled on a `type ULONG_PTR`/`DWORD_PTR` the metadata no longer
  carries, aborting the merge with `type not found`. `parse_named_cast` now collapses a cast to a
  `pointer_sized_abi` alias to the native-int primitive directly (`const SSRVOPT_RESET: usize =
  18446744073709551615`, the faithful two's-complement `-1` bit pattern). This required teaching the
  **winmd layer** to carry native-int *constants*: `metadata::Value` gained `USize(u64)`/`ISize(i64)`
  variants, `Type::code()` maps them to `ELEMENT_TYPE_U`/`ELEMENT_TYPE_I` (which the signature reader
  already understood), and the Constant reader/writer store them as an 8-byte LE blob (arch-neutral).
  ECMA-335 §II.22.9 does not list native-int in the Constant table, but windows-rs owns both ends of
  this winmd and the native-int width is the whole point of the pointer-sized collapse, so the model is
  extended rather than widened-to-`u64` (which would misrender as a fixed 64-bit literal on x86).
  Guarded by the `const_ptr_sized_cast` fixture.
- **Fidelity fix — reserved-word identifiers are stored unraw.** Win32 names members after C
  keywords that are also Rust keywords — `Gdi`'s `ExtFloodFill`/`GetCurrentObject` take a parameter
  literally named `type`. The RDL *writer* escapes these to `r#type` so the emitted RDL parses, but
  the *reader* stored the escaped `r#type` verbatim as the metadata name, and bindgen then panicked
  building an identifier from the literal string `"r#type"` (it does its own escaping from the raw
  name). The reader now unraws every source-derived identifier — function/parameter, struct field, and
  enum variant names — via `Ident::unraw()` (matching the bare-fn-param path that already did), so the
  winmd carries the raw `type` and bindgen re-escapes it correctly. Surfaced by the `Gdi` slice; the
  `--sys` bindings for `ExtFloodFill` now emit `r#type` and compile.
- **Policy note — apiset vs host DLL — RESOLVED (see the `--profile` lib-strategy note above).**
  Reading `shcore.lib` stamps functions with the *apiset* DLL it records
  (`api-ms-win-shcore-scaling-l1-1-1.dll`), the literal import-library truth; `kernel32.lib`'s
  toolhelp symbols instead resolve to `KERNEL32.dll`. The faithful rule is to record exactly what
  the chosen profile's lib names — host DLL from the desktop per-DLL libs, the `api-ms-win-*`
  contract from a lib that genuinely records one (`shcore.lib`) or from an opt-in umbrella overlay.
  We do *not* normalize apisets to a host DLL the way win32metadata does; matching existing bindings
  is a downstream concern, not a reason to rewrite the source truth.

### Consequences of the faithful direction — what we learned from the two slices

Building two real namespaces surfaced concrete consequences of *faithful, source-expressed*
metadata. Some confirm the direction; some are gaps to close.

- **Confirms the direction — no synthetic flag enums.** win32metadata groups the `TH32CS_*`
  defines into a synthetic `CREATE_TOOLHELP_SNAPSHOT_FLAGS` enum; we emit them as the bare
  `const`s the header actually declares. This is exactly the higher-level reinterpretation we
  set out to avoid, and the faithful output is simpler and truer.
- **Fixed — constant signedness (faithful C integer-constant typing).** `#define TH32CS_INHERIT
  0x80000000` is `unsigned int` in C (a hex literal that overflows `int`); the scraper previously
  emitted `const … : i32 = -2147483648`. The literal parser now follows the C integer-constant
  typing rules under LLP64 (`int`/`long` = 32-bit): a hex/octal literal that overflows `int` takes
  the unsigned type of the next width tier, while a decimal literal never selects an unsigned type
  and a `u`/`ll` suffix constrains the candidates accordingly. So `TH32CS_INHERIT` is now
  `u32 = 2147483648`, `0xFFFFFFFF` is `u32`, and decimal `2147483648` is `i64`, while small flags
  (`0x1`…`0xF`) stay `i32`. Macros that reach the libclang *expression* evaluator (cross-macro
  arithmetic) still narrow signed-only; faithful unsigned typing there would require trusting
  clang's enum underlying type, which it picks inconsistently for non-negative enumerators.
- **Partly fixed — the opaque `HANDLE` is now seeded.** `typedef void *HANDLE` has *zero*
  structural signal: it is byte-for-byte identical to `LPVOID`/`PVOID`, so nothing in the source
  marks it as a distinct handle and scalar-collapse would turn it into a bare `*mut void`. It is
  therefore the one handle that genuinely must be hand-authored, and the Foundation seed now
  carries `type HANDLE = *mut void` (an RDL `type` alias becomes a `NativeTypedef` struct with a
  single `Value` field — exactly the shape bindgen recognizes as a handle newtype). A seed-only
  test (`foundation_seed`) proves a function returning `HANDLE` resolves to `Foundation::HANDLE`
  while a raw `void *` parameter stays `*mut void`, i.e. we name `HANDLE` specifically, not every
  void pointer.
- **Fixed — `DECLARE_HANDLE` handles are now detected structurally.** The *specific* handles
  (`HWND`, `HINSTANCE`, `HMENU`, …) are not hand-listed: `DECLARE_HANDLE(X)` expands to
  `typedef struct X__ *X`, so each carries a unique `<typedef>__` tag struct that is the only
  structural signal. `Typedef::parse` recognizes this idiom (`Type::is_handle_tag`: a `typedef`
  whose underlying type is a pointer to a record tagged `<name>__`) and emits an opaque
  `type X = *mut void` — the same `NativeTypedef` handle shape as the seeded `HANDLE`, never a
  pointer to the one-off `X__` tag struct (which is a system-header declaration and so is never
  emitted). The `handle_decl` fixture proves `HWND`/`HINSTANCE` collapse to `*mut void` handles
  while the function signature keeps the named types. This is the faithful, non-curated coverage:
  the `__` tag convention *is* the source's expression of "this is a distinct handle", so no hand
  list is needed.
- **Remaining — semantic char.** Semantic char is deliberately *not* seeded: `typedef char CHAR`
  collapses to `i8`, which is why a *transitional* inconsistency is visible now —
  `PROCESSENTRY32::szExeFile` (`CHAR[]`) shows `Foundation::CHAR` (from the upstream reference)
  while `MODULEENTRY32::szModule` (`char[]`) already collapses to `i8`; both reconcile to `i8`
  once we are seed-only, matching the shipped bindings.
- **Accepted cost — pointer typedef aliases.** We faithfully keep `LPPROCESSENTRY32`,
  `LPHEAPENTRY32`, … (the header's `typedef`s); win32metadata drops them and inlines
  `*mut PROCESSENTRY32`. Keeping them is faithful; the ergonomic hiding (if wanted) belongs in
  the projection layer, not the metadata.

### Scalability & fighting complexity

- **The per-namespace `windows.h` parse was the scaling bottleneck.** Profiling the scraper put
  the `windows.h` translation unit at ~2.8 s cold and ~0.6 s/parse warm, with the AST walk and
  emit cheap by comparison — i.e. parse-dominated. Building each namespace as its own TU re-parsed
  that shared header set every time; across the full SDK (~1700 namespaces) that is ~17 min of
  redundant parsing.
- **Resolved by the flat-namespace pivot — one parse, one walk, one file per defining header.**
  The scaling problem *and* the cross-namespace routing/resolution problem both dissolved once the
  design moved to a single flat `Windows.Win32` namespace (see
  [Partitioning: by defining header](#partitioning-by-defining-header-not-editorial-namespace)).
  `tool_win32` now makes a single `clang.write_by_header(root, &[], rdl_dir)` call: the shared
  headers are parsed **once** into cached translation units, the closure is walked **once**, and
  each entity is emitted into the file named for its defining header. clang's USR dedup guarantees
  one definition per name across the whole flat namespace, so cross-file references are **bare
  names** with no qualification — there is no upstream reference, no per-namespace `filter`, no
  exclude-self map, no claims, and no owner table needed for correctness.
- **Superseded — the per-namespace "Option B" routing machinery.** An earlier design staged a
  parse-once *partition* engine (`Clang::write_partition`) that walked the cached TUs once per
  editorial namespace, with an in-house `name → namespace` resolution table (`build_resolution_map`),
  a single-owner rule to keep namespace-local aliases from being wrongly qualified, and manifest
  `claims` (`find_claimed_cursor`) to give shared-header handles like `HMONITOR` an explicit owner.
  All of that existed to *re-derive win32metadata's editorial namespace taxonomy*, which the
  flat-namespace decision abandoned as a category error. **`write_partition`, `claims`, and
  `find_claimed_cursor` have been removed.** The residual `NamespaceSpec`/`build_resolution_map`/
  `ref_map` names surviving in `clang/mod.rs` are now internal plumbing of the single flat
  `write_by_header` walk, not a per-namespace routing layer. (History retained here because it
  motivates why the flat namespace is simpler; do not treat B1/B2/B3 as pending work — they are
  moot.)
- **Keep RDL as the interchange.** The intermediate `.rdl` files could be skipped (clang →
  metadata in memory), but they are cheap and invaluable for debugging and round-trip, so they
  stay. (An in-memory fast path remains a possible perf study — see the future-work section.)



### Suggested sequencing

1. SAL argument capture → `NativeArrayInfo`/`MemorySize` (§1) — **done for function/method
   params**; struct-field `_Field_size_` and the remaining directly-expressed attributes
   (§2) are the next source-faithful parsing work, validated on a single vertical slice.
2. Struct layout fidelity (§3) and DLL-from-import-libs (§4), so a whole namespace can
   be emitted faithfully.
3. The bindgen adjustment to stop requiring synthetic handle/HRESULT attributes (move
   RAII handle ergonomics to the projection layer).
4. Orchestration and merge (§5) — **landed as `tool_win32`**: the full SDK builds end-to-end
   (clang → reader → bindgen `--sys` compiles) through the flat-namespace
   [`write_by_header`](#partitioning-by-defining-header-not-editorial-namespace) engine (shared
   headers parsed once, one file per defining header, single `Windows.Win32` namespace, USR dedup,
   no upstream reference / filter / exclude-self / claims). The per-namespace "Option B"
   (B1/B2/B3) staging is **retired** — the flat namespace removed the routing/resolution problem it
   was solving. Structural handle detection for `DECLARE_HANDLE` types lands
   (`Type::is_handle_tag` → opaque `*mut void`) alongside the seeded opaque `HANDLE`; constant
   signedness (`0x80000000`→`u32`) is fixed; the apiset-vs-host DLL question is resolved via the
   selectable `--profile` lib strategy (faithful: record what the chosen libs name).
5. IDL study for COM fidelity (§6) and the round-trip/language prerequisites (§7) as
   they gate broader coverage.

### Deep review — findings ledger & current-state corrections

A full-PR audit (whole diff vs. `master` across `windows-rdl`, `tool_win32`, `windows-metadata`,
`windows-bindgen`) surfaced the items below. Each is tagged **[verified]** (confirmed against the
code during this review) or **[reported]** (raised by a review pass, structurally plausible, not yet
independently reproduced). Nothing here blocks the committed corpus (it is byte-identical and
`arch_roundtrip`/`test_clang`/`test_win32_metadata`/`test_metadata` are green) — these are fidelity,
robustness, dead-code, and simplification opportunities to work through deliberately.

**Current architecture, stated once (the authoritative TL;DR).** The scrape is a **single flat
`Windows.Win32` namespace**, emitted **one file per defining header**, produced by one
`clang.write_by_header(root, &[], rdl_dir)` call: shared headers parsed **once**, the closure walked
**once**, clang USR guaranteeing one definition per name so cross-file references are bare names. No
upstream `--reference`, no per-namespace `filter`, no exclude-self map, no `claims`. Several older
doc sections still narrate the retired per-namespace "Option B" model (`write_partition`, claims,
resolution table, B1/B2/B3) — those are now flagged **⚠ stale** in place and should be read as
history: *The bootstrap pipeline at a glance*, *Orchestration: `tool_win32`*, and the former
*Scalability & fighting complexity* Option-B staging. `write_partition`, `claims`, and
`find_claimed_cursor` no longer exist in the code; `NamespaceSpec`/`build_resolution_map`/`ref_map`
survive as shared plumbing of both the flat `write_by_header` walk and the single-namespace
`write()` path that `tool_webview`/`tool_reactor` use to project COM/WinRT headers (see *Editorial
multi-namespace partition engine retired*, above).

#### Correctness / fidelity

- **[verified — not a bug] `apply_sal_constness` tracks SAL *direction* correctly.** An earlier review
  pass claimed it over-applied `const` to `_Out_` pointer params (e.g. `FormatMessageW`'s `lpBuffer`
  surfacing as `PCWSTR`). Re-verified against the corpus: `apply_sal_constness` (`clang/cx.rs`) already
  branches on direction — `out_param` → `*mut`/`PWSTR`, `in_param`/`reserved` → `*const`/`PCWSTR`, no
  direction → C const-ness intact — and both `FormatMessageW` (`lpBuffer: PWSTR`) and `RegEnumKeyExW`
  (`lpName: PWSTR`) emit the mutable form. No fix needed; the ledger entry was out of date.
- **[verified — fixed] bindgen native/void-typedef alias branches omitted the package `#cfg`.**
  `cpp_struct.rs` write() branches for void/native typedef emitted `#arches` but not
  `self.write_cfg(config)` (only the fallthrough struct path did). Both branches now emit
  `#arches #cfg`. Latent `--package` bug (aliases to feature-gated types referencing unavailable
  modules); dormant for today's published crates (win32metadata strips `IID`/`LPVOID`/…) so the
  committed bindings are unchanged, but correct once the in-house winmd drives `--package`.
- **[reported] SAL/MIDL size arguments are dropped.** `clang/annotation.rs` applies `_In_reads_`/
  `_Out_writes_`/`[size_is(...)]` as bare identifiers, losing the count expression → `NativeArrayInfo`/
  `MemorySize` under-populated. This is exactly §1/§2's "next source-faithful parsing work."
- **[reported] callbacks skip SAL/MIDL and always emit `extern fn`.** `clang/callback.rs` uses raw
  `to_type`, no `param_metadata_type`, and never detects the typedef calling convention — cdecl
  callbacks and pointer-alias constness can be misrepresented. Folds into the param-parsing
  unification below.
- **[reported] `item_refs` misses nested-record and typed-constant edges.** `clang/mod.rs` reachability
  only inspects `field.ty`; inline nested records carry real refs in `field.nested` (`ty: Void`) and
  `EnumValue(TypeName, …)` constants contribute none — under-counts the dependency graph.
- **[reported] raw-ident leakage / GUID-const & delegate attribute paths.** prop/event names keep
  `r#` (`reader/interface.rs`), GUID-const emit/read drops non-`Guid` custom attrs
  (`reader/const.rs` + `writer/mod.rs`), and delegate ABI can be written (`delegate "system" fn`) but
  not re-parsed (`reader/delegate.rs`). Narrow but real round-trip asymmetries.

#### Robustness

- **[verified — fixed] `implib.rs` panicked on malformed short-import members** (<16 bytes): the
  `SIZE_OF_DATA_OFFSET..+4` slice `.unwrap()` is now a checked `get(..)` returning a clean error.
- **[reported] merge edge cases** (`metadata/src/merge/mod.rs`): subset-present types (on a proper
  arch subset) are emitted from `copies[0]` without a per-signature structural split; `type_sig`
  omits field constants/flags and `AlignmentAttribute`; `FieldLayout` offsets aren't re-emitted for
  `ExplicitLayout` unions; the `Apis`-container path keys off any `Class`. Latent for the current
  corpus (it round-trips byte-identically and `arch_roundtrip` passes) but worth hardening before
  arch-divergent surface grows. NB: `type_sig` **already** hashes fields + method signatures +
  layout + recurses nested types — so the "fields-only" characterization is partly out of date.
- **[verified — fixed] libclang version pin was a prefix match.** `tool_win32` `main.rs`
  `version.contains(LIBCLANG_VERSION)` with `LIBCLANG_VERSION = "18.1.1"` also accepted `18.1.10`.
  Replaced with a `version_is_pinned` token-boundary check (the pinned version must be bounded by
  non-`[0-9.]` on both sides).
- **[reported] SAL shim under-covers supported forms** (`tool_win32/sal.h`): e.g.
  `_Outptr_result_buffer_`, `_Out_writes_z_`, `_Inout_updates_z_` aren't shimmed, so clang drops
  them. Shim coverage should track the scraper's SAL support (add a pinned-SDK scan/test).
- **[reported] arch allowlist is silently permissive** (`tool_win32` `main.rs:225`): unknown/typo'd
  `archs` values are ignored rather than rejected.

#### Duplication / dead code / hygiene

- **[verified — fixed] duplicate manifest entries.** `win32.toml` listed these headers twice —
  `codecapi.h`, `dxva2api.h`, `msxml6.h`, `portabledeviceapi.h`, `structuredquery.h`,
  `wmcodecdsp.h` — and these import libs twice — `hid.lib`, `urlmon.lib`. The second occurrences
  were removed (output-neutral: the header list is include-guarded and USR-deduped, lib resolution
  is idempotent). **Still open:** `ntddstor.h` appears in **both** `headers` and `satellite-headers`
  — a semantic overlap (the satellite mechanism parses device headers in isolation for the
  `DEFINE_GUID`-outside-include-guard collision), not a pure duplicate, so it was left in place
  pending a scrape-verified decision on which list should own it.
- **[verified — fixed] `tool_win32` unused direct deps.** `Cargo.toml` declared `windows-bindgen`
  and `windows-metadata`, but only `windows_rdl` is referenced. Removed (confirmed by a clean
  `cargo check -p tool_win32` under `-D warnings`).
- **[reported] `foundation_seed.rdl` is dead/misleading** — the tool reads only `metadata.rdl`; the
  scoped seed is never consumed. Wire it in or delete it.
- **[verified — fn/interface unified] param-parsing was triplicated** (`clang/fn.rs`,
  `clang/interface.rs`, `clang/callback.rs`) — flagged independently by two review passes. The
  free-function and COM-method loops (near-identical: name fallback → SAL/MIDL merge →
  `param_metadata_type` → array resolution) are now one shared helper `parse_params`
  (`clang/annotation.rs`); both `Fn::parse` and `Interface::parse` call it. The helper applies the
  `com_out_ptr` → `void**` erase **universally** (free functions previously did not); this is
  byte-identical today (the sole free-function `[iid_is]` param, `IUnknown_QueryInterface_Proxy`, is
  already `void**` in the header) and matches win32metadata's `ComOutPtr` semantics. `Callback::parse`
  is intentionally left out of the merge — it reads `fn_type.arg_type(i)` (no ParmDecl cursors, no
  SAL/MIDL, no calling convention) and folding it in would change output; that fidelity gap is tracked
  separately below. The pseudo-attribute mapping (`#[retval]`/`#[iid_is]`) is still hand-coded across
  `reader/param.rs`, `reader/attribute_ref.rs`, `writer/mod.rs` (+ emission in `clang/annotation.rs`);
  collapsing it into one table remains open and unblocks the planned
  `Reserved`/`size_is`/`_reads_`/`_writes_` attribute family.
- **[investigated — deferred] why not sort winmd `CustomAttribute` rows?** Idea: every pseudo-attribute
  refactor (retval/iid_is, the size family) coordinates the *emission order* of a param's custom-attribute
  rows between `clang/annotation.rs`, `reader/param.rs`, `writer/mod.rs` — the recurring "emit X before Y"
  fragility. Sorting the winmd `CustomAttribute` table by `Parent` would be *more* ECMA-335 compliant
  (II.24.2.6 lists it as a required-sorted table; `rec.rs` currently sorts only `MethodSemantics`), and
  bindgen reads attributes by name (order-independent), so **parsers would not notice**. But two things
  sink it: (1) the winmd→RDL decompiler emits attributes straight from `param.attributes()` /
  `attr.attributes()` in winmd **row order** (`writer/mod.rs:591`, `:544`), so reordering the rows *would*
  reorder attributes across the committed `metadata/win32/*.rdl` corpus — a one-time visible RDL diff, not
  invisible; (2) there is **no actual reproducibility bug** — the scrape is deterministic and the winmd is
  already byte-stable run-to-run. The "fragility" is purely code-coordination when adding a pseudo-attribute,
  already handled cleanly by the exclude-list pattern. Net: touches the shared `windows-metadata` writer,
  regenerates the committed 12 MB winmd + reorders the whole RDL corpus, buys only marginal future
  maintainability. **Not worth the blast radius — skip unless a concrete repro bug or strict-reader
  rejection appears.**
- **[reported] duct-tape string surgery.** Whole-file `#[in]`↔`#[r#in]` and `//!`→`//` replacements
  (`reader/mod.rs`, `writer/mod.rs`) can corrupt string literals/comments; the proxy/stub drop is a
  brittle suffix + first-param-name + missing-DLL heuristic (`clang/mod.rs`). Prefer structural
  handling.

#### Performance

- **[verified — fixed] `collect_macro_defs(tu)` re-scanned the whole TU per header bucket.** In the
  flat walk, `Parser::new` was constructed once per defining-header bucket (~168/arch) and each
  rebuilt `macro_defs` by scanning the entire TU and cloned `tag_rename`. Both are now computed once
  per TU and **borrowed** by every `Parser` (`macro_defs`/`tag_rename` fields are `&'a`) — a concrete
  win on the ~300 s/arch scrape, behavior-preserving (`test_clang` green).
- **[reported] import libraries are re-resolved/re-parsed every arch** (`tool_win32` `main.rs:417`):
  the x64-identical import-lib set is resolved per-arch; pre-resolve/cache the symbol map once.
- **[open study] in-memory clang→metadata fast path.** RDL stays as the interchange (cheap,
  invaluable for diffing/round-trip), but skipping the intermediate `.rdl` write/parse for the winmd
  build remains a possible perf study — noted, not scheduled.

#### Allowlist ordering (reachability)

- **[reported] header allowlist applied before collection** (`clang/mod.rs:906`): an allowlisted
  header can emit dangling references to declarations in skipped dependency headers. The intended
  contract (comment @902) is "allow limits which files are *written*, never which references
  resolve" — collect/sweep all headers, apply `allow` only when building outputs. (Not triggered by
  the full-SDK run where `allow` is empty; matters for sliced builds and `test_clang` fixtures.)

### Status review — 2026-06

**Update 2026-06-30 (post arch-coalesce + nested-arch suppression).** Re-measured after the merge
coalesce and the nested-`#[arch]` suppression landed and the corpus was regenerated (idempotent).
- **win32metadata#1044 proven fixed on every arch.** See *CONTEXT — full multi-arch layout
  validation*: clang ground truth (x64 1232/16, x86 716/4, arm64 912/16) is reproduced byte-exact
  through the full RDL → winmd → bindgen → Rust pipeline, locked by cross-compiled `const` asserts
  in `test_win32_metadata` for `x86_64`/`i686`/`aarch64` (negative control confirms they are live).
- **Type-kind structural parity is essentially complete: 33,244 vs 33,264 types (99.94%).**
  `coverage_probe`: ours names=161,442 (types 33,244 / funcs 14,397 / consts 114,290); theirs
  names=208,076 (types 33,264 / funcs 18,312 / consts 156,832); overlap 140,691 = **67.6% of theirs**,
  ours-only=20,751. The name gap is *breadth* (funcs ~79%, consts ~73%) — headers we do not yet
  traverse and enum members win32metadata folds — not a scraper fidelity defect.
- **`parity_probe` (name-keyed, ns-agnostic, 19,771 common types):** the 33,731 struct-field
  "type mismatches" and 11,858 function-signature "mismatches" are **almost entirely benign and by
  design** — we faithfully preserve the source typedef names (`DWORD`, `GUID`, `LPCWSTR`,
  `SQLRETURN`, `MMRESULT`, `JET_COLUMNID`, `GLenum`) where win32metadata canonicalizes to primitives
  (`U32`, `Guid`, `PWSTR`, `I16`, `F64`). This is the intended "faithful to the source" direction.
- **The 66 *kind* mismatches break down into three groups, only one of which is actionable.**
  1. **Delegates — not a defect (verified 2026-07).** Function-pointer typedefs *are* correctly emitted
     as `delegate`s (`System.MulticastDelegate` + `Invoke` + `UnmanagedFunctionPointerAttribute`) — this
     is what `extern fn NAME(...)` *without* `#[library]` encodes to (`reader/callback.rs`). `WNDPROC`,
     `DLGPROC`, `FARPROC`, `PFIBER_START_ROUTINE`, etc. all match win32metadata. The 21 names the probe
     still flags as `theirs=delegate ours=struct` are **not** structs-instead-of-delegates; they are:
     (a) **NativeTypedef aliases to a delegate** — `type LPTHREAD_START_ROUTINE = PTHREAD_START_ROUTINE`,
     `FONTENUMPROCA = OLDFONTENUMPROCA`, `WAITORTIMERCALLBACK = WAITORTIMERCALLBACKFUNC`, … (11 names),
     where the *target* is a correct delegate; we faithfully keep the header's two-level typedef while
     win32metadata flattens it (a NativeTypedef renders as a struct, hence the probe's "struct"); and
     (b) **NativeTypedef pointers to a delegate** — `type PGET_RUNTIME_FUNCTION_CALLBACK = *mut GET_RUNTIME_FUNCTION_CALLBACK`,
     `PINSTALLUI_HANDLER_RECORD`, `LPINTERNET_STATUS_CALLBACK`, … (6 names), pointer-to-function-pointer
     preserved faithfully. The only genuine defect is **2 variadic function-pointer typedefs** (`DBGPRINT`,
     `PWINDBG_OUTPUT_ROUTINE`, both `(..., ...)`): metadata delegates cannot express a `...`, so
     `Callback::parse` skips them and `typedef.rs` emits an ABI-faithful pointer-sized opaque `*mut u8`
     (same convention as an inline function-pointer field). win32metadata emits a delegate; ours is
     size-correct but loses the (metadata-inexpressible) variadic signature. Two obscure debug callbacks —
     not worth a variadic-delegate encoder + bindgen lowering.
  2. **Enum folding (policy, not a bug).** Integer typedefs win32metadata promotes to named `enum`s
     (`ALG_ID`, `INTERNET_SCHEME`, `SECURITY_DESCRIPTOR_CONTROL`, `ADDRESS_FAMILY`, …) we emit as the
     faithful underlying integer typedef. This is a deliberate divergence from win32metadata's editorial
     style; adopting it needs a policy decision, not a scrape fix.
  3. **COM interfaces captured as `struct`** (`IPrintDocumentPackageTarget`, `ID3DBlob`, `IContext`,
     `IEnumContextProps`, `IRowsetExactScroll`, `MFASYNCRESULT`, `RTWQASYNCRESULT` — 7 names). These are
     the genuinely actionable kind mismatches: a handful of interfaces the COM detection still misses.

Pipeline proven end-to-end: `clang → rdl → winmd → bindgen --sys → compiles`. Roadmap §1–§5
landed; §6 (IDL/COM) partial via the SAL shim; §7 (round-trip) untouched. No structural
fidelity regression on the covered surface — every delta is one of the patterns above.

**Self-sustaining verdict: close in fidelity, far in breadth, and the design scales.** Within
scraped headers we match or beat win32metadata (incl. CONTEXT/#3761), and already emit **20,975 names
they lack**. The last open *architectural* question — whether the single-TU model has a scaling
ceiling — is now measured and answered: it does not (the entire-surface enum-collision set is 9
names; see *Single-TU scaling*). So the remaining gap is mostly *breadth*: **67.5% name coverage**
(140,421 overlap vs 208,076; we emit 162,172 names, 21,751 ours-only). This figure counts enum
*members* on both sides (see the metric note below) — win32metadata groups ~67k constants as enum
fields that we emit flat in `Apis`, so an `Apis`-only comparison badly understates parity. The major
scrape bugs that
blocked whole header families are fixed (dwrite alias, winsock ordering, CONTEXT, multi-arch, CRT
over-capture, unnamed COM params, function-like-macro-as-const, `enum class`/ScopedEnum, MIDL
`<name>__` value-struct drop, variadic function-pointer typedef, the device-driver `DEFINE_GUID` wall
via a satellite TU); the remaining gap is simply that we
traverse **~110 entry headers** (plus the `windows.h` closure) versus win32metadata's **~1,565 unique
headers / 323 namespaces**.
Closing it is a header-breadth campaign: add umbrella headers in API-family batches, fix whatever new
scrape bug each family surfaces, re-measure. **Proven:** the campaign has lifted coverage to **67.5%**
across batches (DirectX, shell, Media Foundation, DirectShow, compositing, security, WMI, devices,
CNG crypto, RPC, UI Automation, text services, WFP, kernel streaming, BDA broadcast, WebAuthn/APPX/
FSRM/PLA, spatial audio, transactional NTFS, NTSTATUS, ODBC, ESE/JET, VDS, NVMe, MSXML, Windows Media
Player, OpenGL, Web Services, DXVA2, MF capture/CDM/spatial-audio, portable devices, debugger
extensions, LAN Manager, IIS), each umbrella family yielding ~0.3–6%. We are on
track to **exceed** win32metadata parity on a design that is ~125 manifest lines + automatic closure
rather than 336 config/`.rsp`/manual-`.cs` files. To be precise about the fidelity claim: on the
headers we have scraped — including the hard cases win32metadata gets wrong or omits (CONTEXT/#3761,
multi-arch shape, struct layout/alignment) — our metadata is faithful and we additionally emit ~22k
names they drop. We have **not** asserted blanket field-by-field parity across all ~140k overlapping
names; the intersection diffs (below) show only the documented *nominal* deltas, but the honest scope
is "high fidelity on the scraped surface", and that surface is now ~67% of theirs.

**Diminishing-returns tail — the remaining gap is increasingly low-value.** Once the modern,
high-relevance families are captured, the residual theirs-only names cluster in three buckets that are
*not* worth grinding through purely for a higher percentage:

- **Huge old / deprecated APIs — exclusion candidates (the "MSHTML class").** windows-rs already
  excludes `Web.MsHtml` in `crates/tools/package/src/windows.txt`; we dropped `mshtml.h` to match.
  The same treatment applies to the other large, obsolete families that still inflate the theirs-only
  count: **Tapi** (~2,098), **DirectShow.Tv** (~1,738), **AllJoyn** (~1,147, a deprecated IoT bus),
  **DirectShow** (~1,041), **DirectDraw** (~902), and **InternetExplorer** — and **MSXML** is in the
  same class (huge, old; windows-rs currently still ships it, so we *keep* it for now but flag it as a
  future pruning candidate). Excluding these on *both* sides (manifest drop + `coverage_probe`
  namespace exclusion, as already done for MSHTML) *raises* the honest metric rather than lowering it,
  because we stop being charged for surface neither projection wants.
- **C++-heavy headers.** **GdiPlus** (~1,936) is C++ classes, not flat C; faithful capture needs the
  flat `gdiplusflat` entry points and is comparatively risky/low-yield.
- **Thin spread + interface-method-dense families.** Search, MediaFoundation, UI.Controls,
  EnhancedStorage, Display, etc. — the residual here is spread across many small headers and COM
  interface methods, so each new header yields fractions of a percent.

The practical read: pure-breadth grinding past ~67% trades steeply increasing effort for
decreasing, lower-value surface. This is the natural point to **pivot to stabilising and validating
the in-house winmd against real `windows`/`windows-sys` crate generation**, and to revisit the
exclusion list (Tapi / DirectShow.Tv / AllJoyn / MSXML) as a deliberate scope decision rather than a
coverage chase.

**Validation — the in-house winmd drives real crate codegen and compiles (the pivot delivered).**
Textual identity with win32metadata's output is the *wrong* success criterion — we are deliberately
*more* faithful. The right criteria are: **(a)** every needed symbol is present, **(b)** the generated
Rust compiles, **(c)** it is semantically equivalent. All three were exercised:

- **Crate-gen harness.** Regenerating the small pure-Win32 `--sys` crates (`strings`, `registry`,
  `threading`, `services`) from the in-house winmd (`bindgen --in target/win32/Windows.Win32.winmd …`)
  produces bindings that **compile clean against `windows-link`** (only `snake_case` lint warnings,
  zero errors). The faithful typedef closure is self-contained and resolves to primitives
  (`OLECHAR = WCHAR = u16`, `SIZE_T = ULONG_PTR = usize`, `LPVOID = *mut c_void`).
- **Structural parity (`test_metadata::parity_probe`, `#[ignore]`d, name-keyed, namespace-agnostic).**
  Of ~19,685 shared types, the genuine residuals are small: **~436 struct fields**, **50 enum members**,
  **71 interface methods** missing on our side. These cluster into (i) SDK-version skew (newer D3D12
  video-encoder flags in the reference winmd), (ii) **composite `#define` flag members** (`CLSCTX_ALL`,
  `CLSCTX_SERVER` = an `OR` of other `CLSCTX` values) that our integer-only macro-eval cannot fold, and
  (iii) closure gaps (defining header not yet in the manifest) — **not scrape bugs**. The large counts
  (`type-mismatch ≈ 33,630`, `kind-mismatch = 66`, `signature-mismatch ≈ 11,807`) are **100% the
  intended faithful-typedef divergence**: we preserve real C typedefs (`DWORD`, `WCHAR`, `LPWSTR`,
  `LSTATUS`, `REGSAM`, `DXGI_USAGE`) and emit `pub type DWORD = u32;`, while win32metadata inlines them
  to primitives *and* synthesizes flag-enums (`HEAP_FLAGS`, `REG_SAM_FLAGS`) that do not exist in the
  headers. Both are layout-identical; ours is more faithful. (Our `type X = Y` is encoded as a 1-field
  `NativeTypedef` struct, so the reader's `category()` returns `Struct` — hence the 66 kind-mismatches
  are all our faithful aliases vs their synthesized/inlined forms.)
- **Delegate (function-pointer) parity (`test_metadata::delegate_probe`, `#[ignore]`d).** win32metadata
  emits **2,988** function-pointer typedefs as `delegate`; a full breakdown against our corpus confirms
  **zero genuine mis-emissions**: **1,186** direct callbacks match as delegates; **19** are faithful
  `type X = <delegate>` / `type PX = *mut <delegate>` aliases (e.g. `FONTENUMPROCA = OLDFONTENUMPROCA`,
  `WAITORTIMERCALLBACK`, `PGET_RUNTIME_FUNCTION_CALLBACK`) — the base callback is a delegate and we keep
  *both* source names, where win32metadata collapses the alias/pointer into a single delegate; **2** are
  faithfully opaque because they are **variadic** (`DBGPRINT`, `PWINDBG_OUTPUT_ROUTINE` — `(…, ...)`
  cannot be a metadata delegate); and the remaining **1,781** are pure breadth (defining header not yet
  scraped — `BCrypt*Fn`, `AVRF_*`, `APPLET_PROC`, …). The probe asserts our "real struct" bucket is
  empty, so a future regression that drops a callback to a plain struct fails loudly. No scraper change
  is warranted: converging the 19 aliases into delegates would *reduce* faithfulness (the source genuinely
  declares two names).
- **Known scope boundaries (expected, not bugs).** `RtlGetVersion` (the `version` crate's only Win32
  symbol) is declared in **no `um` SDK header** — it is a WDK/`km` symbol (`wdm.h`/`ntddk.h`) that
  win32metadata cherry-picks into Win32; it will arrive only from a future **Windows.Wdk.winmd** scrape,
  so the `version` gap is out of `um`-scope, not a scrape defect. The **WinRT C-ABI interop** surface
  lives in `winrt\` (e.g. `roerrorapi.h`, `winstring.h`, `weakreference.h`, `roapi.h`, `activation.h`,
  `inspectable.h`, `robuffer.h`, `memorybuffer.h`), which is **outside** the `scope = ["um", "shared"]`
  directory set, so its free functions were dropped (only types survive cross-reference; bare functions
  never do). **RESOLVED** via the `scope_headers` mechanism (below): the WinRT interop headers
  win32metadata maps to `Windows.Win32.System.WinRT[.Metadata]` are named in the manifest and so become
  in-scope roots, while the bulk of `winrt\` (the winmd-generated C++ projection headers `windows.*.h`,
  plus the C++ template libraries `wrl.h`/`WinRTBase.h` and the whole `cppwinrt\` dir) stays excluded.
  `winternl.h` was added as a
  **satellite-header** (it collides with `ntsecapi`'s `_LSA_STRING` in the main TU) and contributes the
  NT-internal surface (`NtClose`, `RtlInitUnicodeString`, PEB/TEB).

**`scope_headers` — explicitly-named headers are in-scope regardless of directory.** `scope = ["um",
"shared"]` classifies a partition as a sweep *root* (keep everything) by matching directory components;
out-of-scope partitions keep only declarations transitively referenced by an in-scope decl, so bare
functions in `winrt\` are always dropped. But the manifest `headers`/`satellite-headers` lists are the
*deliberate* opt-in for "API surface I want," so a header named there should be a root even outside
`um`/`shared`. `Clang::scope_headers(...)` (wired in `tool_win32` from `manifest.headers` +
`satellite_headers`) OR-es the named-header stems into the scope classification. Only `winrt\`-named
headers change behavior (`um`/`shared` ones are already in-scope → no-op); transitively-pulled
projection headers (`windows.*.h`) stay out of scope unless also named.

**WinRT C-ABI interop header set.** The named `winrt\` interop headers are
`roerrorapi.h`, `activation.h`, `corewindow.h`, `hstring.h`, `inspectable.h`, `memorybuffer.h`,
`roapi.h`, `robuffer.h`, `shcore.h`, `weakreference.h`, `winstring.h` (System.WinRT) and
`rometadata.h`, `roparameterizediid.h` (System.WinRT.Metadata) — the `winrt\` set win32metadata
`--traverse`s, **minus** three deliberate omissions: (i) `rometadataresolution.h`, which `#include`s
the C++ projection (`windows.foundation.h`/`windows.storage.streams.h`) and so cannot parse in our flat
`-x c++` TU; (ii) `roregistrationapi.h`, whose closure (`activationregistration.h`) references the
`ABI::Windows::Foundation::AsyncStatus`/`IAsyncInfo` **projection** types (members of `Windows.winmd`,
out of scope) — its headline `RoGetActivatableClass` APIs are low-value (win32metadata itself
`--exclude`s `RoGetActivatableClassRegistration`); and (iii) `RoMetadataApi.h`, which `#include`s
`cor.h`, the CLR unmanaged-metadata header that ships **only** in the NETFXSDK — *not* the pinned
Windows SDK NuGet. Pulling it in made the scrape silently depend on a system-autodetected header
(found locally via libclang's MSVC toolchain detection at `NETFXSDK\…\um\cor.h`) that is absent on the
hermetic CI runner, so the gen job failed with `'cor.h' file not found`. `RoMetadataApi.h`'s
`IMetaData*` reader interfaces are low-value CLR plumbing, so the header is dropped rather than dragging
the .NET metadata surface (and its non-hermetic dependency) into the corpus. The C++ template libraries
(`wrl.h`/`WinRTBase.h`/`WinRTRTTI.h`) and the `cppwinrt\` projection are never named.

**Namespaced interop interfaces are flattened.** Two of these interop interfaces are declared inside
hand-authored C++ namespaces rather than the global scope — `Windows::Storage::Streams::IBufferByteAccess`
(robuffer.h) and `Windows::Foundation::IMemoryBufferByteAccess` (memorybuffer.h). `flatten_decls`
(`clang/mod.rs`) recurses into a `CXCursor_Namespace` only when it is (or is nested under) a non-`ABI`
`Windows` namespace, emitting the interface under the **flat** root with its real IID and discarding the
WinRT namespace placement (these are COM interop types that were only editorially filed under WinRT;
win32metadata likewise re-homes them to `Windows.Win32.System.WinRT`). The `ABI` projection namespace and
every other top-level namespace (`std`/`Concurrency`/`Microsoft` C++ support) are left alone, so the
projection tree is never walked. Net: the interop set adds partitions to the closure.

**SAL-wrapped handle collapse.** Making the interop headers roots pulled `HSTRING`, which exposed a latent
`is_handle_tag` bug: the `DECLARE_HANDLE` idiom `typedef struct X__ *X` collapses to `*mut void` (and
the dummy `struct X__` is dropped), but `HSTRING` uses the SAL-wrapped split form `typedef
__RPC_unique_pointer HSTRING__* HSTRING`, where `__RPC_unique_pointer` → our SAL shim's
`__attribute__((annotate(...)))` makes the typedef underlying a `CXType_Attributed` (not
`CXType_Pointer`), so the old early-return missed it — yet the dummy `HSTRING__` struct was still
dropped, leaving a dangling `*mut HSTRING__`. Fixed `is_handle_tag` (`clang/cx.rs`) to canonicalize
first (`self.canonical_type()`), stripping the attribute/elaboration/typedef sugar so `struct X__ *` is
visible. Now `HSTRING → *mut void` while `HWND` etc. are unchanged. Guarded by `test_clang`
`handle_sal` (a raw `__attribute__((annotate))`-wrapped handle that must still collapse to `*mut void`).

**Metric note — count enum members on both sides.** `coverage_probe` treats every constant-valued
field of a non-`Apis` type as a name (not just `Apis` methods/fields). This matters because the two
projections place constants differently: win32metadata folds thousands of `#define`s into typed
enums (e.g. `FILE_ATTRIBUTE_NORMAL` is a member of `FILE_FLAGS_AND_ATTRIBUTES`), while we emit many of
the same constants flat in `Apis`. An `Apis`-only name set would count ours but not theirs, so a
categorization of the raw `Apis`-only "ours-only" names showed **12,705 of them are in fact
win32metadata enum members** — real, matched constants, not divergence. Counting members symmetrically
gives the honest figure and shrinks true ours-only to ~21k (dominated by **~7,700 pointer-type
aliases** `type PFOO = *mut FOO` that win32metadata inlines, plus A/W struct variants, versioned
structs, and real enum tags they rename — all faithful, not noise). Genuine junk is negligible (~8
`WINAPI_FAMILY` version macros); the scope/reachability sweep already removed the CRT/internal noise.
One faithful gap remains on the *theirs* side: string-valued `#define`s (e.g. `REGSTR_*`, some `WPD_*`)
that our integer-only macro-eval path cannot fold — a separate, lower-priority string-const recovery
task, not noise.

| Axis | In-house (`tool_win32`) | win32metadata |
| --- | --- | --- |
| Entry headers | ~250 → 606 partitions (rest pulled via `windows.h` closure) | ~1,565 headers / 323 namespaces |
| Coverage | 162,381 names; 140,515 overlap (**67.5%**); 21,866 ours-only | 208,076 |
| Curation | `win32.toml` ~110 lines, no allowlist | 336 config/`.rsp`/manual-`.cs` |
| Synthetic attrs | dropped | RAIIFree / AlsoUsableFor / … |

**Decisions.** Nominal-layer → adopt faithful spelling (Option B), **deferred** until breadth
parity proven. **Single-TU model → keep** (the enum-collision ceiling is a measured 9 names, not a
re-architecture trigger — see *Single-TU scaling* below). **CI gate landed:** `tool_win32` in the
`gen` matrix (idempotent-regen). Two `#[ignore]`d probes against the reference winmd
(`crates/libs/bindgen/default/Windows.Win32.winmd`): `test_metadata::coverage_probe` (name-overlap %) and
`test_metadata::collision_probe` (the bounded single-TU enum-collision set). Run with
`--test <probe> -- --ignored`.

**Reproducible toolchain — PINNED.** The committed `metadata/win32` corpus is a function of two
floating inputs that must be pinned for the `gen` gate (`git diff --exit-code` after regeneration) to
pass on any machine:

- **Windows SDK headers + import libs.** The marketing folder name (`10.0.26100.0`) hides *servicing*
  differences — two boxes with "the same" SDK installed can ship headers that differ in content (a
  newer 26100 serviced build adds constants like `EXTENDED_ERROR_CODES` an older one lacks). So
  `tool_win32` does **not** read whatever SDK is installed under `C:\Program Files`; it resolves
  headers and libs from the `Microsoft.Windows.SDK.CPP`(+`.x64`/`.x86`/`.arm64`) NuGet packages pinned
  in `crates/tools/win32/packages.config` at an exact version (`SDK_VERSION` in `main.rs`, the single
  source of truth). This mirrors win32metadata, which likewise pins `Microsoft.Windows.SDK.CPP` rather
  than trusting the system SDK. The package layout is self-contained (`c/Include/...`, `c/<arch>/...`),
  so the scrape needs no Visual Studio dev environment — `assert_libclang_version` and the package
  resolvers run before a single header is parsed.
- **libclang.** clang's macro-capture behavior shifts across major versions, so the corpus is pinned to
  libclang **18.1.1** (`LIBCLANG_VERSION`), installed from the reproducible PyPI `libclang` wheel
  (`pip install libclang==18.1.1`). `main()` asserts the loaded libclang matches before scraping.

Bumping either pin is a deliberate, reviewable change: update the version, restore/install, regenerate,
and the diff shows exactly what moved. **Local regen:** restore the packages
(`nuget restore crates/tools/win32/packages.config -PackagesDirectory "$env:USERPROFILE\.nuget\packages"`),
`pip install libclang==18.1.1`, point `LIBCLANG_PATH` at the wheel's `clang/native` dir, then
`cargo run -p tool_win32`. The `gen` workflow's `win32` job does exactly this (NuGet restore + pinned
`pip` libclang) instead of the system-SDK + `install-llvm-action` path the `webview` job still uses.
`pinned_package` accepts either the global-cache layout (`<id>/<version>/`, what a local cache or
`dotnet restore` produces) or the `packages.config` flat layout (`<Id>.<Version>/`, what CI's `nuget
restore -PackagesDirectory` produces), so both reproduce byte-for-byte.

**Dependency loading — manual restore today, auto-fetch tomorrow (the `windows-reactor-setup`
pattern).** The pinned packages above are *dependencies the scraper tools consume*, but nothing fetches
them automatically: `tool_win32` and `tool_wdk` resolve headers/libs from the NuGet global cache
(`%USERPROFILE%\.nuget\packages`, via `pinned_package`) and **panic with a `nuget restore` instruction**
when a package is absent. That is a manual step and an implicit tool dependency — the developer needs
`nuget.exe` or `dotnet` on `PATH` before a fresh clone can regenerate the corpus. `windows-reactor-setup`
solves the same "acquire a pinned NuGet package on this machine" problem *without* either: its build
helper (`crates/libs/reactor-setup/src/lib.rs`) downloads the `.nupkg` straight from the NuGet v2 flat
API (`https://www.nuget.org/api/v2/package/{name}/{version}`) with `%SystemRoot%\System32\curl.exe`, then
unpacks it with `%SystemRoot%\System32\tar.exe` — both ship in Windows 10+ — into a `%LOCALAPPDATA%`
cache (`stage_pkg`/`dl_nupkg`/`extract_tar`), reusing an already-extracted copy so it is idempotent and
offline-friendly after the first run. **Obvious improvement:** teach `pinned_package` to fall back to the
same curl-`.nupkg`→tar-extract-into-`.nuget\packages` flow (a `.nupkg` *is* a zip; `tar.exe` reads it)
before panicking, so `cargo run -p tool_win32` / `tool_wdk` self-bootstraps from a bare checkout with no
`nuget.exe`, no `dotnet`, and no Visual Studio — exactly the zero-external-tooling story
`windows-reactor-setup` already delivers. The flat-cache layout it would write
(`<Id>.<Version>/`) is one `pinned_package` already accepts, so this is additive and changes no committed
output. (CI keeps its explicit `nuget restore` step regardless — the auto-fetch is a developer-ergonomics
fallback, not a replacement for the reproducibility pin.)

**Scrape performance — union-batched macro evaluation.** Profiling the full `windows.h`-closure
scrape showed the libclang *parse* is cheap (~0.7 s for the whole closure); the wall time was
dominated (~85%) by the macro **second pass**. The scraper cannot fold complex `#define`s (`(A|B)`,
casts, …) from tokens alone, so it builds a synthetic TU (the header closure plus three
`enum`s per candidate macro — `enum { __rdl_eval_NAME = (NAME); }` for the value,
`enum { __rdl_ok_NAME = ((NAME) & 0) + 1; }` as a *type* gate, and
`enum { __rdl_nc_NAME = __RDL_NARG(NAME); }` as a *shape* gate) and reads the evaluated
enumerator values.
The original design did this **per defining-header partition** — a few hundred *full re-parses* of
the closure. Because a macro's value is partition-independent (the synthetic TU always embeds the
whole closure), the partition split only decides *which file owns* the constant, never its value. So
`evaluate_macros_parallel` now evaluates the **deduplicated union** of every partition's pending
macros, split into one contiguous chunk per worker (`std::thread::scope`, `available_parallelism`
workers; no new dependency), i.e. just `num_workers` synthetic TUs total instead of one-per-partition.
Each `Const` is then routed to its first-owning partition by draining a `name → Const` map in
input-position order (`map.remove`), so the deterministic **first-owner-wins** merge is preserved and
the corpus is idempotent (stable MD5 across repeated regenerations, verified by an empty `git diff`).
Each worker owns its own libclang `Index` and loads `libclang` into its thread (clang-sys keeps the
handle in thread-local storage), since a `CXIndex` must not be shared across threads but independent
indexes parse safely in parallel. End-to-end scrape time dropped a further ~2× (≈390 s → ≈193 s on an
8-thread box) on top of the earlier parallelisation.

**Validity is read from the AST, not from diagnostics — the key to cross-environment
reproducibility.** A macro that is not a valid integer constant expression (a function-style alias
like `#define SetEntriesInAcl SetEntriesInAclW`, a wide-string `#define`, an empty include guard)
makes its `__rdl_eval_` enum fail; under `CXTranslationUnit_KeepGoing` clang error-recovers the
enumerator to `0`, which — undetected — would leak as a bogus `const X = 0`. The scraper detects this
**structurally**: the paired `__rdl_ok_NAME = ((NAME) & 0) + 1` enum evaluates to `1` for *any*
valid integer constant on *every* architecture (`x & 0` is `0` for every integer value, so the
enumerator is a fixed `1`), and error-recovers to `0` (the first enumerator of its own, independent
enum) whenever `NAME` is not an integer constant. The `& 0` is deliberate — bitwise-and requires
*integer* operands, so a macro that expands to a **pointer** (`MAKEINTRESOURCE(n)` → `(LPWSTR)…`, the
`&global` protocol-control blocks `SCARD_PCI_*`) or a floating/string value makes the gate ill-typed
and is rejected. A naive `(NAME) - (NAME) + 1` gate accepted those, because pointer *subtraction*
(`ptr - ptr == 0`) is itself a valid integer expression. GUID initializer lists (`#define STATIC_X
0x17f89cb3, 0xc38d, …`) are caught by the **shape gate**: `__rdl_nc_NAME = __RDL_NARG(NAME)` counts
the top-level, comma-separated elements `NAME` expands to (`1` for a scalar, `> 1` for a list). Because
`NAME` is passed as a *macro argument* it is fully expanded first, so the count catches both raw
comma lists **and** helper-macro GUIDs (`DEFINE_WAVEFORMATEX_GUID(x)` → `(USHORT)(x), 0x0000, …`) that
a raw-token scan would miss; wrapping such a list in `(NAME)` would otherwise let the C comma operator
fold it to its last element and leak as a bogus integer. A candidate is kept only when its `__rdl_ok_`
enumerator reads `1` **and** its `__rdl_nc_` enumerator reads `1`, taking the value from `__rdl_eval_`.
Because all three signals are read from recovered enum **values** — never from
clang diagnostics — the keep/drop decision is a deterministic function of the AST for the pinned
libclang version. The earlier design instead matched clang error-diagnostic *line numbers* to
per-macro enum lines under `-ferror-limit=0`; diagnostic emission is environment-dependent (clang may
cap or reorder it), so a handful of valid arithmetic `#define`s in constant-dense headers (the IIS
metabase `MD_*` ids in `iiscnfg.h`, the `U_GC_*_MASK` general-category masks in `icu.h`) were dropped on
one architecture but not another, and the arch-merge then stamped them with **spurious
`#[arch(...)]`** tags — a corpus that reproduced locally but not in CI, breaking the `gen` check. The
AST-value gate removes the diagnostic dependency entirely. It drops exactly the same non-integer
macros as before (the ~4,578 function-alias + wide-string `#define`s clang never evaluates as
integers — a fidelity improvement, not a loss: win32metadata emits the function aliases as
*functions*, and the wide-string `#define`s remain a separate, lower-priority *string-const* recovery
task), now without any error-limit dependency.

**Poison-macro swallowing — the balanced-delimiter pre-filter and the bisection safety net.** Packing
hundreds of probe enums into one synthetic TU exposes a second determinism hazard. A candidate whose
replacement list expands to an **unbalanced** `{` or `(` (a raw `#define …_MAP_END }, };`, or a
scalar-looking `#define POISON OPENBRACE` that only expands to `{`) opens a delimiter inside its
`enum { __rdl_eval_NAME = (NAME); }` that consumes the following enum declarations up to a matching
delimiter — silently dropping *every* candidate emitted after it in that TU. Which constants fall
victim depends on how the union was chunked, so this reintroduces the exact CI-vs-local divergence the
AST-value gate was designed to remove (it dropped the 274 `commctrl.h` `(WM_USER+N)` button/animate
message ids). Two independent, deterministic mechanisms guard against it. First, a cheap **balanced-
delimiter pre-filter** at candidate collection (`tokens_balanced`) rejects any object-like macro whose
*raw* replacement list has unbalanced `()[]{}` — such a body is never a valid integer constant
expression anyway — counting delimiter characters while skipping string/character literals and
comments so a delimiter glued to a line-continuation (`"\\\r\n}"`) is still counted and a valid
multi-line scalar is never mis-rejected. Second, because the raw scan cannot see a macro that only
becomes unbalanced *after* expansion, `collect_eval_results` reports which candidates were **fully
present** in the recovered AST (all three probe enums parsed); any that were swallowed are re-evaluated
in progressively halved sub-batches (`Const::evaluate_names`) until the poison is isolated to a
singleton batch (where it evaluates to nothing and is dropped) while its victims are recovered. Both
signals are pure functions of the AST, so the final constant set is **independent of the chunk count**
(`available_parallelism`) and of the environment — the property CI requires. The
`macro_poison_swallow` clang fixture locks this in: a `#define POISON OPEN_BRACE` (balanced raw tokens,
expands to `{`) precedes several `AFTER_POISON_*` constants, and the golden `.rdl` asserts the victims
are recovered while the poison and the bare-`{` macro are dropped.

**Scrape cost & scalability — now bounded by worker count, not partition count.** With union-batching
the closure is re-parsed only `num_workers` times per scrape regardless of how many partitions carry
macros, so total second-pass time no longer grows linearly with breadth — only each worker's macro
block lengthens as more umbrella headers are added. Two facts bound the residual cost: (1) a **release
build does not help** — the scrape is libclang(native)-bound, not Rust-bound (a release `tool_win32`
measured within ~1% of debug), so the only Rust-side lever (parallelism) is already taken; (2) the
cost is still well inside win32metadata's own baseline (below). The next perf lever, if the second
pass becomes the bottleneck again, is to **cache the closure parse as a clang preamble/PCH and reparse
only the small per-worker macro block** — promising (PCH reuse was ~17× faster per stem in a probe)
but it changed clang's diagnostic results vs a full reparse, so it must be re-validated against the
idempotency gate before adoption. It is recorded as a future optimization, not a committed plan.
One concrete data point on the closure-parse term: adding `mshtml.h` (the HTML DOM, the single
heaviest umbrella header — it pulled in ~6,200 `DISPID_` constants and the full HTML interface set for
a +5.8% coverage jump) raised the local scrape from ~193 s to ~250–320 s. That is a worthwhile
trade for the coverage, but it is the clearest example of the closure-parse cost (not the macro pass)
being the term that grows with breadth, and the first candidate to revisit if CI wall time becomes a
concern.

**Baseline — win32metadata's own build is 25–30 min.** For calibration: win32metadata's
`CONTRIBUTING.md` states a full build takes **25–30 minutes**, its Azure/GitHub pipelines set
**60-minute** timeouts, and it splits work across **three** per-architecture scrape jobs
(`scrape_x64`/`_x86`/`_arm64`), each running ClangSharp **per-partition** (`Parallel.ForEach` over
323 partition `.rsp`s) before a separate `EmitWinmd` job. So our single `tool_win32` job — which scrapes
in ~25 min on CI (one clang parse per requested arch + a parallel macro pass, then a winmd-level
arch-merge) — is at parity on wall time while doing in one job what they spread across three, with ~90
manifest lines instead of 323 partition configs. (The committed corpus is currently x64-only; the extra
per-arch passes are opt-in.) The practicality goal is therefore not "beat 25 min" but "keep it
off the critical path for the ~95% of PRs that don't touch the scraper."

**CI practicality — path-gate the `win32` gen job (recommended; policy decision).** The `gen`
workflow currently runs the `win32` matrix entry on *every* non-docs PR, so unrelated changes (UI
crates, core, samples) pay the full scrape. The committed corpus is a pure function of a small,
in-repo input set — `crates/tools/win32/**` (manifest, SAL shim, `main.rs` pins), `crates/libs/rdl/**`
(the scraper), `metadata/win32/**` (the output, so hand-edits still get caught as drift), and the
workflow file — so the job only needs to run when one of those changes. Splitting `win32` into a
dedicated workflow with an `on.pull_request.paths:` filter would skip the 25-min job for most PRs
with no loss of determinism. The one caveat is branch-protection: a *required* check that is skipped
shows as pending and can block merges, so this is a maintainer policy decision (either drop it from
required checks, or add a trivial always-run "skipped-ok" companion). Flagged here rather than changed
unilaterally.

**Is it "all breadth" now? Mostly — with two non-breadth tracks.** Coverage % is driven by breadth,
but two gaps are *not* solved by adding more headers:
- **Device-driver GUID collisions — RESOLVED via a satellite TU.** The `ntdd*` / `*class.h` /
  `usbiodef.h` device-driver headers deliberately place `DEFINE_GUID` blocks **outside** their include
  guards (so a downstream TU can `#include <initguid.h>` then re-include to *instantiate* the GUIDs).
  The main TU runs `DEFINE_GUID` in its *definition* mode (an included header — `winusb.h` via
  `initguid.h` — turns `INITGUID` on and never turns it off), so pulling these headers in produces
  `redefinition of 'GUID_DEVINTERFACE_DISK'`-class `__declspec(selectany)` errors; clang accepts no flag
  to dedupe identical `selectany` definitions in one TU (`-fms-compatibility`/`-fms-extensions`/
  `-Wno-everything` all still error). **Forcing the *whole* main TU to declaration mode is not the
  answer**: it would lose the GUID values of *wrapper* macros (`vfw.h`'s `DEFINE_AVIGUID`, the media/
  Bluetooth wrappers — 9 across the SDK) whose values exist only in the expanded initializer and use
  token-paste/arithmetic that no faithful textual re-expansion can recover. Instead these headers are
  parsed in their own **satellite TU** (`satellite-headers` in `win32.toml`), in isolation with
  `INITGUID` held off, so each `DEFINE_GUID` block is a harmless repeated *declaration* and the values
  come from the macro arguments; clang's USR deduplicates the shared `windows.h` closure against the
  main TU so only the new device partitions (`ntddstor`, `usbiodef`, `poclass`, `hidclass`, …) are
  added. This is the first realized satellite TU (see *Single-TU scaling*). The unscoped-**enumerator**
  collision class (`devicetopology.h`'s `Network`) is a *separate* trigger for the same satellite
  mechanism and remains deferred until a header worth its own satellite needs it.
- **Function→DLL mapping fidelity.** Several families had functions emitted with empty
  `#[library("")]` because the relevant import lib wasn't listed (e.g. KS funcs without `ksuser.lib`,
  cert-admin funcs without `certadm.lib`). Adding the lib resolves them to the real DLL
  (`ksuser.dll`, `certadm.dll`). Worth a sweep: cross-check every emitted `extern` function against the
  import-lib set and report empty mappings.

**Triage workflow — clang first, scrape second.** A full scrape is ~6 min; a `clang -fsyntax-only`
of the whole concatenated header set is seconds. New breadth batches are now pre-validated by
compiling `prelude + existing-headers + candidate-headers` with the pinned clang before committing a
scrape, and failing combinations are bisected the same way. This caught the device-driver GUID wall,
the `devicetopology` enum collision, and `tapi3.h` transitively pulling the deferred `tapi.h`
(`#if WIN32`) without burning scrape cycles.

**Breadth campaign — IN PROGRESS.** Add big umbrella headers per API family (each pulls a large
closure, like `windows.h` did) and fix the new scrape bug each surfaces. **Landed batches** (23.0%
→ 36.6%, 316 partitions): DirectX (`d3d12`/`dxgi1_6`/`d3d11_4`/`d3d9`/`dxcore`), shell
(`shobjidl`/`shlobj`/`shellapi`/`shlwapi`), Media Foundation (`mfapi`/`mfidl`/`mfreadwrite`),
DirectShow + DirectDraw (`dshow`/`ddraw`/`dsound`), compositing (`dcomp`/`dwrite_3`/`d2d1_3`),
security (`sspi`/`schannel`/`ntsecapi`), WMI, HTTP, device/PnP families. Each batch: add
header(s) + import-libs → scrape → confirm no `type not found` → re-run coverage probe → slice-test.

**Breadth blockers (in priority order).**
1. **dwrite cross-header typedef alias — FIXED.** `dwrite.h` does `typedef interface
   ID2D1SimplifiedGeometrySink IDWriteGeometrySink;`. `collect_typedef_renames`
   (`build_tag_rename_map`) treated this like the `typedef struct _T {} T;` private-tag idiom and
   adopted the alias as the canonical name, emitting the interface as `IDWriteGeometrySink` and
   orphaning d2d1's `: ID2D1SimplifiedGeometrySink` base → `type not found`. Fix: only collapse
   tag→typedef when the typedef *defines* the record/enum inline, or aliases a private `_`/`tag`
   prefixed tag; a typedef aliasing an already-public tag from elsewhere keeps the tag's name and
   emits a distinct `type Alias = Tag`. This is strictly more faithful — canonical names now match
   the defining typedef (ID3DInclude over ID3D10Include, DOT11_EXTSTA over DOT11_EXTAP,
   IMAGE_ARM64_RUNTIME_FUNCTION_ENTRY over ARM64_RUNTIME_FUNCTION). d2d1/d3d11/wincodec/dwrite all
   merge clean (191 partitions). Guarded by `test_clang typedef_struct` (`PublicAlias`).
2. **winsock2 ordering — FIXED.** Prelude now `#include <winsock2.h>` before `windows.h`
   (guard suppresses legacy winsock); networking headers (`ws2tcpip`/`iphlpapi`) land
   (157→190 partitions, 20.7%→22.9%).
3. **Unnamed COM parameters — FIXED.** Old DirectDraw-style headers declare
   `STDMETHOD(X)(THIS_ DWORD, LPFOO*, …)` with no parameter names; `clang/interface.rs` used
   `param.name()` directly (empty → `write_ident` panics). Fix: `param{idx}` fallback mirroring
   `fn.rs`. Unblocked `ddraw.h`/`dsound.h` (pulled by `dshow.h`).
4. **Function-like macro mis-scraped as const — FIXED.** `#define ASSERT(exp) ((VOID)0)` —
   `clang_Cursor_isMacroFunctionLike` unreliably returns false, so the const scraper parsed `exp`
   as a type → `const ASSERT: exp = 0` → `type not found`. Fix: source-adjacency backstop
   (`cx.rs::macro_is_function_like_by_source`) — function-like iff the token after the macro name is
   `(` with no intervening whitespace. Unblocked `mswsockdef.h` (netmgmt).
5. **C++ `enum class` / ScopedEnum — FIXED.** Modern headers (`dxcore_interface.h`) use
   `enum class`; the writer emits `#[…Foundation::Metadata::ScopedEnum]`, but the hand-authored
   seed `metadata/win32/metadata.rdl` lacked `ScopedEnumAttribute` → `attribute type not found`.
   Fix: add the marker attribute to the seed. Writer path covered by `test_clang enum_scoped`.
   (`uint32_t`/`uint64_t` from `<cstdint>` are NOT leaks — they emit as faithful `type uint32_t =
   u32` aliases referenced by name, exactly like `DWORD`/`WORD` in flat mode.)
6. **MIDL `<name>__` value-struct wrongly dropped — FIXED.** `is_handle_tag_struct` dropped *any*
   struct definition whose tag ends in `__`, assuming the `DECLARE_HANDLE(X)` idiom
   (`struct X__ { int unused; }; typedef struct X__ *X`). But MIDL-generated headers tag real *value*
   structs the same way (`typedef struct IKEEXT_PRESHARED_KEY_AUTHENTICATION0__ { FWP_BYTE_BLOB …; }
   IKEEXT_PRESHARED_KEY_AUTHENTICATION0;`), so those vanished corpus-wide → `type not found` on the
   unions that reference them (`fwpmu.h`/`iketypes.h`/WFP). Fix: only treat a `__` tag as a handle
   dummy when it has the macro's shape — empty or a single primitive-`int` field; structs with a
   record/typedef/multi field are kept under their de-underscored public name. Guarded by `test_clang
   handle_decl` (`THING_INFO0`). +1.7% coverage and unblocked WFP.
7. **Inline anonymous enum as a field type — FIXED.** `wsdxmldom.h`'s `_WSDXML_NODE` types a member
   as an inline unnamed enum (`enum { ElementType, TextType } Type;`). The converter tried to emit the
   field by the enum's name, but an anonymous enum has none → the synthetic `"(unnamed enum at …)"`
   spelling reached `write_ident` and panicked (`is not a valid Ident`), aborting the whole scrape and
   blocking the WSD family. Fix is two faithful halves: (a) in `to_type`, an anonymous enum reaching a
   value position resolves to the enum's *underlying integer type* (`enum_repr`); (b) `process_nested_types`
   lifts the nested anonymous enum's enumerators to top-level constants, exactly as a file-scope
   anonymous enum is — matching win32metadata, which emits `ElementType`/`TextType` as constants.
   Guarded by `test_clang anon_enum_field`. Unblocked the wsdapi/searchapi/wia batch.
8. **Variadic function-pointer typedef wrongly dropped — FIXED.** `winldap.h` declares
   `typedef ULONG (*DBGPRINT)(PCCH Format, ...);` and `ldap_set_dbg_routine(DBGPRINT)`. A variadic
   function pointer cannot be a metadata delegate, so `Callback::parse` skips it — but `Typedef::parse`
   *also* skipped every function-pointer typedef (its comment wrongly assumed Callback always handled
   them), so `DBGPRINT` was emitted by neither and `ldap_set_dbg_routine` dangled → `type not found`,
   aborting the merge. Fix: `Typedef::parse` now emits a faithful opaque alias `type DBGPRINT = *mut u8`
   for the variadic case (matching the inline function-pointer convention in `to_type`); non-variadic
   typedefs stay delegates. Guarded by `test_clang callback` (`DbgPrint`). Unblocked the
   LDAP/MSMQ/Hyper-V/WebSocket batch.
9. **`char16_t` / `char32_t` unhandled type kind — FIXED.** ICU's `UChar` is `char16_t` (and some
   headers use `char32_t`). The converter had no arm for `CXType_Char16` / `CXType_Char32`, so the
   first such field reached the `rest => panic!("{rest:?}")` fallback in `to_type` and aborted the whole
   scrape (the panic prints the raw kind number `6`). Fix is purely additive: map `Char16 → U16` and
   `Char32 → U32` at all three type-mapping sites in `cx.rs` (the main `to_type` match, the
   scalar-collapse `matches!` list, and `scalar_kind_to_type`) — the same fixed-width treatment as
   `WCHAR`. Guarded by `test_clang char16_field`. Unblocked the ICU header.
10. **WDK winmd** — **DONE.** `tool_wdk` scrapes `RtlGetVersion` from `wdm.h` into
    `metadata/windows.wdk.winmd`; `windows-version` is cut over. See below.

**WDK / `Windows.Wdk.winmd` — DONE via a symbol-allowlist.** A handful of valuable user-mode symbols
(`RtlGetVersion`, and future `Rtl*`/`Nt*` helpers such as `NtReadFile`/`NtWriteFile`/
`NtQueryInformationFile`/`NtQueryDirectoryFileEx`) are declared only in WDK headers (`wdm.h`/`ntifs.h`,
under `km\`) and in no `um` SDK header, so they cannot be captured from the Win32 closure. The WDK ships
as NuGet packages — `Microsoft.Windows.WDK.x64` (+`.arm64`/`.x86`), versioned in **lockstep with the SDK
marketing version** (`10.0.26100.x`, though the *servicing* build differs — SDK `.8249`, WDK `.6584`),
km headers under `c\Include\<sdk>\km\`. They restore like the pinned SDK packages, so the build stays
hermetic. `tool_wdk` (`crates/tools/wdk/`) is the implementation; `crates/tools/wdk/packages.config`
pins the WDK + SDK packages.

*How it works:*
- **km headers parse under the pinned libclang** (target `x86_64-pc-windows-msvc`, `-x c++`) with the
  arch macros the kernel headers don't set themselves: `-D_AMD64_ -DAMD64 -D_WIN64
  -DNTDDI_VERSION=0x0A000010` (they never pull `windows.h`, so `ntdef.h` errors "No Target
  Architecture" without these). Include order: WDK `km`+`shared`, then SDK `shared`/`um`/`ucrt`.
- **Header include order matters:** `#include <ntifs.h>` **before** `<wdm.h>`. `ntifs.h` defines
  `_NTIFS_INCLUDED_` before pulling `wdm.h`, and `wdm.h` keys opaque typedefs (`PEPROCESS`/`PETHREAD`
  → `_KPROCESS*` vs `_EPROCESS*`) off it; including `wdm.h` first binds the non-ntifs variant and then
  collides with `ntifs.h`'s redefinition.
- **Cross-winmd references.** `tool_wdk` uses the scraper's `write` (namespaced) mode with the in-house
  `metadata/windows.win32.winmd` as a reference input, so `Windows.Wdk` **references** Win32 foundation
  types (`OSVERSIONINFOW`, `NTSTATUS`, …) rather than duplicating the copies the km headers redeclare —
  exactly as the upstream `Windows.Wdk.winmd` references `Windows.Win32.winmd`. The same winmd is passed
  again to the `reader()` (rdl → winmd) step so the qualified `Windows.Win32.*` references resolve at
  compile time. Verified output: `RtlGetVersion(*mut super::Win32::OSVERSIONINFOW) -> super::Win32::NTSTATUS`.
- **Symbol-allowlist selector (`Clang::symbols`).** A whole-header scrape of `wdm.h`+`ntifs.h` would make
  `Windows.Wdk` **own ~1992 functions + ~1760 types + ~4320 consts** to deliver a handful of gems (and it
  wouldn't compile — deep driver-internal type refs dangle). Instead `Clang::symbols([...])` seeds the
  scrape from the named symbols: `process_cursor` emits a `CXCursor_FunctionDecl` only when its name is in
  the set, and when the set is active suppresses **all** type/const/macro/GUID roots. The gems' transitive
  type/const closure still arrives via the existing `pending_typedefs` drain, which already skips names the
  reference owns (`ref_map`) — so the reference dedup is automatic and the shelved `exclude_reference_types`
  prune the old prototype imagined is **not needed**. The allowlist is gated on a non-empty set, so the
  `write_by_header` (flat) win32 corpus scrape — which passes an empty set — is byte-for-byte unaffected.
  Regression: `test_clang symbol_allowlist`.
- **Zero cutover divergence for `RtlGetVersion`:** its param resolves to Win32's `OSVERSIONINFOW` (the km
  `RTL_OSVERSIONINFOW` shares that struct's layout + public name), so the emitted `windows-version` binding
  is byte-identical to the win32metadata-era one. (The other `version` symbols — `RegGetValueA`,
  `RRF_RT_REG_DWORD` — pick up the usual faithful-scalar differences: `REG_ROUTINE_FLAGS`/`REG_VALUE_TYPE`
  newtypes collapse to `u32`, since the headers don't define those editorial enum wrappers.)

*Adding more WDK symbols:* extend `SYMBOLS` in `crates/tools/wdk/src/main.rs`, re-run `tool_wdk`, then add
the names to the relevant crate's `--filter`. Re-homing these symbols into `Windows.Win32` (what
win32metadata does) is the curation we reject — they belong in the `Windows.Wdk` namespace they are
declared in. **Known `pending_typedefs` gap:** the closure pulls *typedef'd* dependencies but **not** bare
`struct`/`enum` *tag* references, so a symbol whose closure needs an undefined-elsewhere tag type would
require scheduling those too (for `RtlGetVersion` the closure is entirely Win32, so this does not arise).

#### Go / no-go: when to retire win32metadata

The flip is **not** textual identity with `Windows.Win32.winmd` — we are deliberately more faithful
(real typedefs, no synthetic attrs/enums). The decision rests on three measurable criteria, applied
crate-by-crate over the windows-rs consumers:

1. **Symbol-complete** — every symbol a target crate's bindgen filter names is present in the in-house
   winmd (checked by the `result`-crate-style filter audit: all filter names resolve to a partition).
2. **Compiles** — bindgen `--sys` (and `--package`, with namespace mapping) over the in-house winmd
   produces Rust that compiles against `windows-link`/`windows-core` (the `test_win32_metadata` harness
   pattern, extended per crate).
3. **Semantically equivalent** — `parity_probe` shows no genuine missing fields/members/methods (the
   intended faithful-typedef divergence is expected and excluded); ABI layout matches.

**Remaining blockers to a full flip** (tracked above): (i) WDK symbols (`RtlGetVersion` et al.) need
the WDK winmd or a supplemental; (ii) genuine parity residuals (~436 struct fields / ~50 enum members /
~71 interface methods — SDK-version skew + composite-`#define` flag members our integer macro-eval
can't fold + closure gaps); (iii) namespace mapping for the `windows`/`windows-sys` umbrella crates (the
in-house winmd is flat `Windows.Win32`; consumers expect the editorial 323-namespace taxonomy — a
downstream grouping map, deferred). The small leaf crates (`strings`/`registry`/`threading`/`services`/
`result`) already pass criteria 1–2 today; they are the natural first crates to flip.


**Deferred headers (prerequisite/parse quirks, not yet worth the fix).**
- `dxva.h` — a video-transfer-function enum builds its value with `DXVAColorMask(…)`, a `<<` that
  shifts into the sign bit; rejected as a non-integral constant expression under our `-x c++` parse
  (legal in C/MSVC). **Investigated and ruled out a clang-args fix:** `-fms-compatibility` is already
  implied by the default `*-windows-msvc` target and does *not* relax it, and neither does `-fwrapv`,
  `-Wno-shift-negative-value`, nor any `-std=c++NN` — clang firmly rejects signed-shift UB in a C++
  constant expression. Only `-x c` accepts it, which cannot be applied to the shared TU (it would
  break the entire C++ COM surface: `__declspec(uuid)`, interfaces, `enum class`/ScopedEnum). So
  `dxva.h` is a **satellite-TU** case (see "Single-TU scaling" below), not a flag tweak — the same
  overflow mechanism as the enum-collision ceiling, triggered here by a C++-constexpr-hostile C header.
- `vsbackup.h` / `vswriter.h` (VSS writer/backup SDK) — `vss.h` (core VSS enums/types) emits clean and
  is **included**, but the writer/backup headers are C++ *abstract-base-class* SDK headers meant to be
  subclassed, not flat COM. They define interfaces by **multiple inheritance with no own members**
  (`class IVssWriterComponentsExt : public IVssWriterComponents, public IUnknown {};`) and concrete
  C++ base classes (`CVssWriter`/`CVssWriterEx`); our COM model emits a class as an interface only when
  it has its own pure-virtual methods or a `uuid`, so these methodless multiple-inheritance interfaces
  are dropped and then orphan the references to them (`type not found`). The faithful fix is to also
  treat a class deriving (transitively) from a COM interface as an interface and pick its primary COM
  base — a worthwhile future enhancement, but deferred as low-value (the VSS *writer* SDK is C++-only).

**Single-TU scaling — measured, NOT a re-architecture trigger.** The tool parses one translation
unit per arch: `PRELUDE` + every manifest header concatenated and parsed once (`main.rs:121`), then
each declaration is routed to its defining-header partition. The known failure mode is that C
enumerators live in the *TU-global* scope, so two distinct plain-C enums that declare the same
enumerator name are a hard clang redefinition error (e.g. `Network` in `NTSecAPI.h`'s
`SECURITY_LOGON_TYPE` vs `devicetopology.h`'s `EndpointFormFactor`). The open question was whether
this scales — does parity mean hundreds of irreconcilable header pairs?

**It does not.** `test_metadata::collision_probe` (`#[ignore]`d) measures the *entire*
win32metadata reference surface: of **7,789 enum types / 67,595 distinct enumerator names, only 9
names collide across 2+ enums, implicating 20 enum types** (worst fan-out: `None` in 8). That is the
complete population of potential single-TU enum collisions at full parity — a bounded, enumerable
handful, not a combinatorial wall. The collision count does **not** grow with breadth; it is a fixed
property of the SDK. Therefore the single-TU automatic-closure backbone stays — adopting
win32metadata's 323-partition multi-TU model (its `.rsp`-per-partition sprawl) to dodge 9 names would
trade our core simplicity advantage for nothing.

**Chosen design — minimal "satellite TU" overflow (now realized for the device-driver GUID family).**
For the bounded set of headers that genuinely cannot join the main TU — the device-driver `DEFINE_GUID`
families (`ntddstor`/`usbiodef`/`poclass`/… — the `selectany` redefinition wall described above); the
~9 enum-collision groups; the harder long-tail of *mutually-exclusive preprocessor state* (headers that
`#error`/redefine when co-included; we already manage the benign cases via prelude ordering +
`SECURITY_WIN32`); and *C++-constexpr-hostile C headers* like `dxva.h` (legal-in-C enum arithmetic that
the shared `-x c++` TU rejects, and which no clang flag relaxes — see the deferred-headers note above) —
parse each in its own isolated satellite TU (in the appropriate language mode, e.g. `-x c` for `dxva.h`)
and keep only *its own* defining-header partitions (the shared closure is already emitted by the main
TU; the winmd merge dedups by clang USR). N satellites is single-digit and fully data-driven:
`collision_probe` enumerates the enum-collision set, and the other triggers surface one header at a time.
This is strictly simpler than 323 partitions and scales to full parity. **Realized:** the device-driver
GUID family is now a satellite TU (`satellite-headers` in `win32.toml`; `Manifest::satellite_headers` →
a second `input_str` parsed in declaration mode). The remaining triggers — the audio-endpoint headers
(`endpointvolume`/`audiopolicy`/`devicetopology`, over the single name `Network`) and `dxva.h` — reuse
the *same* multi-TU plumbing (`parse_and_emit_by_header` already iterates every `input_str` and merges
by USR); each just needs its own satellite source string when it earns one.

**Done (don't revisit):** scope sweep, multi-arch merge (type+member), CRT over-capture,
pointer-sized typedefs, CONTEXT. Tool already clears non-seed rdl each run. bindgen's 4
synthetic attrs only matter for the full `windows` projection, not `--sys`.

**Key risk:** clang "parses then silently drops" (SAL-dead, C++ base, dwrite base were all
this). Defensive habit: corpus-level non-zero asserts (e.g. every COM interface has a base).

#### Reachability-scope (CRT/compiler over-capture)

The sweep was first evaluated against the **committed corpus** (`metadata/win32/*.rdl`,
47,857 names) using the real path-based predicate — every partition classified by the SDK
directory its defining header lives in (`um`/`shared` → in-scope; `ucrt`/MSVC `include` →
out-of-scope) — then a conservative reachability mark from the in-scope roots:

| Metric | Simulation | Live (`tool_win32`) |
| --- | --- | --- |
| In-scope names (roots) | 47,256 (`um` 37,345 + `shared` 9,911) — untouched | identical, no line lost |
| Out-of-scope names | 601 (`ucrt` 550 + MSVC 51) | — |
| Dropped | 595 | **597** |
| Genuine survivors | `size_t`, `va_list`, `EXCEPTION_DISPOSITION` | same three |

The simulation kept three extra survivors (`system`, `u16`, `_abnormal_termination`) that
were **false positives of its text heuristic** — a calling-convention string
(`extern "system"`), the `u16` primitive keyword, and a callback whose *parameter* is named
`_abnormal_termination`. The shipped implementation walks the precise type-reference graph
(`item_refs`/`collect_type_refs` over `metadata::Type`), so it keys on real type edges, not
strings/primitives/param-names, and drops all three — which is why the live run drops
**597**, leaving exactly `va_list` (→ `*mut i8`), `EXCEPTION_DISPOSITION` (an enum), and
`size_t` (→ `usize`) in their out-of-scope partitions, everything else in `ucrt`/MSVC swept.

**Implementation** (`clang/mod.rs`): a `scope` predicate on the `Clang` builder (driven by
`win32.toml`'s `scope = ["um", "shared"]`) classifies each partition by its defining-header
directory (`header_in_scope`, component-based so a `..`-relative include can't false-match);
`sweep_unreferenced` then marks from every in-scope declaration through the type graph and
retains only marked out-of-scope declarations. Empty partitions are no longer written, which
also retired 16 always-empty pragma/SAL/umbrella files (`poppack`, `pshpack*`, `sal`,
`specstrings`, `unknwn`, `windows`, …): 168 → **135** partition files.

**Validation:** regeneration is idempotent; a dangling-reference scan confirms **0** dropped
names are still referenced anywhere (the extractor is complete); the `test_win32_metadata`
slice still lowers and compiles; `test_clang` covers it headlessly with
`scope_sweeps_unreferenced_out_of_scope` (an in-scope API keeps a referenced out-of-scope
type while its unreferenced siblings are swept). The same predicate generalizes to 3rd-party
targets (e.g. WebView2.h as the scope; the in-house `Windows.Win32.winmd` as a `--reference`
rather than re-emitted).

#### Breadth probe: COM automation set + collision baseline

Added the classic COM automation headers (`objidl`, `oaidl`, `ocidl`) to the manifest to
stress the flat-namespace strategy with interface-heavy, nested-union, propget/propput
surface. `objidl`/`oaidl` were already in the `windows.h` closure transitively; only
`ocidl` was net-new (135 → 136 partitions). A precise top-level cross-file collision scan
(brace-depth-aware, counting only depth-2 definitions in the `Win32` body — interface
*methods* live at depth 3 and are correctly ignored) reports **39,996 top-level defs, 0
cross-file collisions**. USR dedup eliminates redeclarations and the flat namespace forces
one-definition-per-name, so the anticipated #4186-class arch-duplicate collisions do **not**
manifest in a single-arch scrape — they are strictly a *multi-arch merge* concern. The
corpus stays idempotent and the slice harness compiles. Conclusion: breadth scaling is safe
to continue; the real next blocker is multi-arch merge (gap 2), not name collisions.

#### Multi-arch merge

`tool_win32` accepts `archs = ["x64", "arm64", "x86"]`. x64 is canonical: it writes the
committed `metadata/win32/*.rdl` snapshot and the base winmd. Each extra arch is scraped to a
throwaway RDL dir + winmd (its own clang triple — `aarch64-…`, `i686-…`), then all are folded
with `metadata::merge().arch_input(path, bits)`, which tags any type present on only a subset
of arches with `SupportedArchitecture` and de-dups the rest. The committed corpus never grows
per-arch — multi-arch is a *build-time winmd* concern. Whole-corpus x64↔arm64 delta at the
current breadth is **one file** (`winnt.rdl`): CPU `CONTEXT`/`DISPATCHER_CONTEXT` shapes,
`ARM64_*` registers, and ~30 `CONTEXT_*` values. A x64+arm64 run tags **12** type-level
deltas. **Known limitation:** the Merger annotates only TypeDefs, so arch-divergent *constants*
(apis fields, e.g. `CONTEXT_ALL`) silently keep the x64 value — matching win32metadata's
practical behaviour, but a true-fidelity gap to revisit if windows-sys needs per-arch consts.

**Update — member-level arch tagging landed.** The Merger now unions the members of types
present on all arches: apis-class fields/methods are keyed by `(name, type/sig, value)` across
copies, so arch-divergent constants (`CONTEXT_ALL`'s x64 and arm64 values) and arch-only
functions are each emitted once with a `SupportedArchitecture` tag rather than collapsing to
x64. A x64+arm64 run tags ~193 fields. Regression-tested by `test_metadata::merge`.

**Update — x86 landed, committed corpus is post-merge, scrape is parallel.** The committed
`metadata/win32/*.rdl` is now the *merged* multi-arch corpus (`archs = ["x64","arm64","x86"]`):
each item is routed back to its defining-header `<stem>.rdl` with `#[arch(...)]` on anything
arch-divergent, and the unified winmd is re-derived from that corpus (the source of truth). A
full 3-arch run tags **1,954** `#[arch]` sites (vs 431 for x64+arm64), the extra ~1,500 being
the pointer-width-sensitive structs that diverge on x86's 4-byte pointers (they show up as
`#[arch(X64 | Arm64)]`, i.e. identical on the two LLP64 arches but different on x86). Adding x86
closes the ~287 `arch-mismatch` deltas the reference-comparison flagged (the reference is a
3-arch winmd; ours was 2-arch). `tool_win32` now scrapes every arch **in parallel** via
`windows_threading::for_each` — each worker calls `write_by_header`, which loads libclang into
its own thread-local and uses its own index, so independent arch parses run concurrently (they
write to separate RDL dirs + winmds, no shared mutable state). It prints per-phase timing
(per-arch scrape wall-clock, the parallel scrape wall, arch-merge, final winmd).

**Coalesce structurally-identical per-arch definitions (DONE).** The arch-merge previously emitted one
arch-tagged copy *per arch that produced a distinct byte-image* but did not detect when two arches
produced a *byte-identical* definition, so it left duplicate copies that differed only in their arch
bit. The clearest case is `ARM64_NT_CONTEXT` in `winnt.rdl`: the **X64 and X86 struct bodies are
character-for-character identical** (both `V: [ARM64_NT_NEON128; 32]`), while only the Arm64 copy
genuinely differs (`V: [NEON128; 32]`, the native NEON type). The reference win32metadata winmd carries
**one** `ARM64_NT_CONTEXT` TypeDef tagged `SupportedArchitecture(X86 | X64)` (arch bits `3`); the old
merge emitted **three** separate copies. `metadata::merge` now groups a name's per-arch definitions by
structural equality (`type_sig`) and emits one copy per *unique* shape with the **union** of the arch
bits — reducing three copies to two here (Arm64 distinct; X64+X86 coalesced into `#[arch(X64 | X86)]`),
and a set of all-identical copies to a single untagged definition. Regression-tested by
`test_metadata::arch_roundtrip::structurally_identical_arch_copies_coalesce` (x64+x86 identical, arm64
divergent → `[X64|X86, Arm64]`).

**Nested types omit the redundant `#[arch]` (DONE).** A nested type structurally *cannot* diverge in
architecture from its enclosing type, so carrying `#[arch(...)]` on an inline nested record in the RDL
is redundant noise (it was appearing e.g. on the `Anonymous` member of the x64 `CONTEXT`). The winmd,
however, *must* keep the arch on nested types: `windows-bindgen` hoists them to flat `{Outer}_{n}`
helpers gated by their own `write_arches`, and two arch-divergent parents produce identically-named
helpers that must be `#[cfg]`-gated to avoid a duplicate-definition error. The split: the **writer**
omits `#[arch]` on inline nested records (`writer/struct.rs`); the **reader** re-derives it by
inheriting the enclosing type's effective architecture when a nested record has no explicit `#[arch]`
(`reader/struct.rs`, the `Enclosing` context). The round-trip therefore stays faithful —
winmd(arch on nested) → RDL(no arch on nested) → winmd(arch on nested) — and idempotent.
Regression-tested by `test_metadata::nested_roundtrip::nested_type_inherits_parent_arch` (the winmd
nested type carries the parent's arch; the RDL emits exactly one `#[arch]`, on the top-level type).

#### CONTEXT — full multi-arch layout validation (issue #3761, win32metadata#1044)

`CONTEXT` is the canonical hard case: it is `DECLSPEC_ALIGN(16)`, has a different *shape* per
arch (a 46-field register struct on x64, a 716-byte register struct on x86, a typedef of the
912-byte `ARM64_NT_CONTEXT` on arm64), and the wrong alignment causes `ERROR_NOACCESS` faults in
`GetThreadContext`/`SetThreadContext`/`RtlCaptureContext`. **win32metadata#1044 has been open for
years** — it drops the alignment (emitting a plain `#[repr(C)]`), which has caused projects to stop
using windows-rs. The in-house pipeline fixes it faithfully and this is now *proven end to end on
every architecture*.

**Ground truth (clang `Type.get_size()/get_align()` on the pinned SDK headers, one parse per
target triple):**

| type | x64 | x86 | arm64 |
| --- | --- | --- | --- |
| `CONTEXT` | 1232 / 16 | 716 / 4 | 912 / 16 |
| `M128A` | 16 / 16 | 16 / 16 | 16 / 16 |
| `XSAVE_FORMAT` | 512 / 16 | 512 / 16 | 512 / 16 |
| `ARM64_NT_CONTEXT` | 912 / 16 | 912 / 16 | 912 / 16 |

**How the fix works.** The scrape emits `#[align(16)]` only when a declspec raises alignment *above*
the natural value (`clang/struct.rs`). The key is `M128A`, which is itself `DECLSPEC_ALIGN(16)` and
so carries `#[align(16)]` in the corpus. x64 `CONTEXT` contains `M128A` members, so it *inherits*
align 16 naturally — the generated `#[repr(C)]` struct is 1232/16 with **no redundant attribute and
no lost alignment** (exactly the fidelity win32metadata#1044 lacks). x86 `CONTEXT` has no 16-aligned
member and no declspec, so it is faithfully 716/4. arm64 `CONTEXT` is the `type CONTEXT =
ARM64_NT_CONTEXT` alias (912/16, the alias target carrying the explicit `#[align(16)]`).

**End-to-end proof (RDL → winmd → `windows-bindgen` → Rust).** `test_win32_metadata` regenerates a
bindgen slice containing `CONTEXT`/`M128A`/`ARM64_NT_CONTEXT` (arch-`#[cfg]`-gated three ways) and
`lib.rs` carries `const { assert!(size_of/align_of …) }` blocks for **all three** targets matching
the table above. Cross-compiling the crate for `x86_64-pc-windows-msvc`, `i686-pc-windows-msvc`, and
`aarch64-pc-windows-msvc` evaluates those `const` asserts at compile time — all three build clean, and
a negative control (912 → 999) fails with `E0080`, confirming the asserts are live rather than
`#[cfg]`-ed out. So the layout, alignment, and per-arch shape are byte-exact on x64/x86/arm64 —
**#3761 and win32metadata#1044 are both solved by the in-house pipeline, verified on every arch.**

- **arch merge.** The Merger splits value types whose shape diverges across arches (`type_sig`
  mismatch) and coalesces the ones that are byte-identical: the merged winmd carries the x64 struct
  (`SupportedArchitecture(X64)`), the x86 struct (`X86`), and the arm64 alias (`Arm64`) as distinct
  copies, so bindgen emits the correct per-arch type instead of forcing x64 everywhere.
  Regression-tested by `test_metadata::merge::arch_merge_divergent_struct` and the CONTEXT asserts.

**End-to-end multi-arch scrape — validated.** A full `x64 + arm64 + x86`
run (manifest `archs`) confirms the scrape *and* merge are correct per-arch end to end. Against the
reference winmd (`arch_probe.rs` dumps `CONTEXT`/`ARM64_NT_CONTEXT` per-arch plus an arch-tag
histogram from any winmd): the in-house x64 `CONTEXT` matches the reference exactly (46 fields,
P1Home…Rip); the arm64 scrape — driven by `--target=aarch64-pc-windows-msvc`, which correctly
activates winnt.h's `_ARM64_` path — emits the faithful `type CONTEXT = ARM64_NT_CONTEXT` alias plus
the arm64 `CONTEXT_ARM64_*` constants; and the merge folds them into the expected two arch-tagged
`CONTEXT` TypeDefs. `ARM64_NT_CONTEXT` correctly comes through as *two* arch-tagged copies rather than
one neutral copy — not a merge defect but faithful capture: its `V` member's element type is named
`ARM64_NT_NEON128` on x64 vs `NEON128` on arm64, so the shapes genuinely differ by arch.

**Pipeline shape — winmd-level merge, then `Writer`→RDL (decided).** Two arrangements were possible:
(A) scrape each arch to its own winmd, arch-merge at the *winmd* level (`metadata::merge`), then decompile
the merged winmd back to the committed RDL with the `windows-rdl` `Writer`; or (B) scrape per-arch RDL and
fold it at the *RDL* level. **(A) is chosen** because the arch-fold logic (`type_sig` divergence detection,
`SupportedArchitecture` tagging, per-member Apis-class union) already exists and is proven on winmd; (B)
would re-implement that fold from scratch. So the merged winmd is the source of truth and the committed RDL
directory is its faithful text view — `metadata/win32/*.rdl` become *post-merge* (every arch, with
`#[arch(...)]`), x64 staying the trivial single-arch case.

For (A) to be lossless the `Writer`/`Reader` must agree on the arch attribute form. A round-trip probe
(`test_metadata::arch_survives_winmd_rdl_roundtrip`) found one gap: structs/fns emitted the clean
`#[arch(X64)]` sugar, but **constants** leaked the raw long-form
`#[Windows…Metadata::SupportedArchitecture(N)]`, which the `Reader` then rejected (`attribute type not
found`) — so an arch-tagged constant (the `CONTEXT_ARM64_*` pattern) did not survive winmd→RDL→winmd. Fixed
by making `write_const_value` emit the `#[arch(...)]` sugar from `field.arches()` (excluding the raw
attribute) and teaching the const `Reader` path to map `#[arch]` → `SupportedArchitectureAttribute`, exactly
as struct/union/fn already do. The probe is now a permanent regression test: per-arch winmd → arch-merge →
RDL → winmd preserves every tag (divergent `CTX` → X64+Arm64, split `CTX_ALL` → X64+Arm64, plus the
arch-only constants). Net: the full multi-arch *merge + RDL round-trip* is verified correct; only the
toolchain gap below stops us from turning the per-arch scrape on.

**Every per-arch item kind, end to end.** A category census of the reference winmd shows what actually
carries `SupportedArchitecture`: **509 structs**, **30 delegates** (Win32 callbacks — non-WinRT
`TypeCategory::Delegate`), **153 functions**, and **0 constants/enums/interfaces/classes** (win32metadata
leaves constants arch-neutral; our merge additionally tags arch-*only* constants, which is strictly more
faithful to the headers). Two gaps surfaced and were fixed so all of these round-trip: (1) `write_callback`
and `write_delegate` now emit the `#[arch(...)]` sugar (and the readers parse it), matching struct/fn; and
(2) the merge's `type_sig` — which decides whether arch copies collapse to one neutral type or split into
per-arch copies — only hashed *fields*, so two callbacks/delegates that differ only in their `Invoke`
**signature** (callbacks have no fields) were wrongly seen as identical and collapsed to one untagged copy.
`type_sig` now includes method signatures, so arch-divergent callbacks split correctly. The regression test
covers an arch-divergent callback (`CB` → X64+Arm64) alongside the struct and constants.

**The merged-RDL emitter, validated end to end.** `windows_rdl::merge_arch_rdl()` is the Option-A pipeline
in one call: arch-merge the per-arch winmds (`metadata::merge`), then decompile the merged winmd back into the
committed per-header layout via `Writer::partition(name → header-stem map)`, restoring the hand-authored seed
verbatim. The name→stem map is built by a **pure syntactic parse** of each per-arch `<stem>.rdl`
(`reader::item_names` → `expand_rdl_files` + `Index`, no encoding); compiling a stem in isolation does *not*
work because the reader errors on unresolved cross-stem references, whereas parsing only needs the names a
partition *defines*. Validated on a real x64+arm64 scrape: 607 partitions, the merged RDL recompiles cleanly,
and its arch-tag histogram is **identical** to a direct global `metadata::merge` and to the reference winmd
(263 tagged: 164 x64-only + 99 arm64-only, zero per-name diffs). Surfacing that exact match required two more
round-trip fixes: (1) **GUID constants** — the merged winmd types them as the faithful `Windows.Win32.GUID`
(not `System.Guid`), so `write_const` fell through to the value path and emitted a valueless `const X: GUID;`
plus a raw `#[Guid]` attribute (recompile error). `write_const` now routes any `GUID`-named const with a
`GuidAttribute` to `write_const_guid`, which inlines the `= 0x…` literal (and emits `#[arch]`). (2)
**`NativeTypedef` aliases** (`type X = Y`, pointer aliases) — the alias writer path emitted no `#[arch]`, so
arch-only/divergent aliases (`NEON128`, `XMM_SAVE_AREA32`, the arm64 `CONTEXT` alias copy, the `WHV_*` arm64/x64
structs) silently lost their tag; the writer now prepends `write_arch_attr` and the reader's `encode_typedef`
reads it back. The regression test adds an arch-divergent `type AL` alias (x64 `i32` / arm64 `i64`).

**Nested-struct fidelity — resolved by teaching RDL a nested syntax (#4167).** The RDL grammar originally had
no nested-type syntax, so the clang scraper *hoisted* every anonymous nested struct/union to a top-level
sibling (`{Outer}_{n}`, with the parent carrying an `Anonymous` field of that lifted type); layout stayed
faithful but the structural shape did not. Measured against the reference (`nested_probe.rs`): the reference
keeps **1,461 `NestedClass`** nested types; our corpus previously had **0** (2,941 hoisted siblings). With the
inline nested syntax (below) landed end-to-end — for both C11 anonymous members and the **named-instance**
idiom (`struct { … } field;`) — the in-house corpus now carries **1,277 `NestedClass`** rows (hoisted
siblings down to 1,099). The winmd model *and* the `Writer` already supported true nesting
(`NestedClass`); the fix taught the clang→RDL emit path and the RDL reader/grammar to as well.

The faithful fix is to give `windows-rdl` itself a nested-struct syntax so nesting survives the *existing,
proven* clang→RDL→winmd pipeline and the RDL stays the source of truth. An alternative considered and
**rejected** was a "direct-to-winmd" scraper rewrite (have clang build a `metadata::writer::File` directly,
bypassing RDL text): it would reconstruct the same `NestedClass` output, but at the cost of
**re-implementing the entire reader `Encoder` a second time** against the `clang::Item` model (every
`encode_struct`/`encode_fn`/`encode_const`/…), and it would invert the project's guiding principle that the
RDL is the complete text picture (it would make the winmd the source of truth and the RDL a lossy view).
The nested-syntax route is a far smaller, additive diff and keeps RDL canonical. Note that the multi-arch
post-merge pipeline (per-arch scrape → `metadata::merge` → `Writer`→RDL) needs **neither** rewrite — it runs
on the existing clang→RDL→reader path.

**Implemented (Option B — anonymous inline syntax).** The chosen surface is an inline anonymous
struct/union at the field's type position — no named inner blocks:

```text
struct Outer {
    header: u32,
    Anonymous: struct { x: i32, Anonymous: union { a: i32, b: f32 } },
    tail: u16,
}
```

Landed so far (all on the existing clang→RDL→reader→writer path):

- **Reader grammar** (`reader/field.rs`) — `Field.ty` is now a `FieldType` enum (`Type(Box<syn::Type>)` or
  `Nested(Box<NestedRecord>)`); `Field::parse` peeks `struct`/`union` after the `:` (optionally preceded by
  the nested type's own `#[packed]`/`#[align]`/`#[arch]` attributes) to choose the nested arm.
- **Reader encoder** (`reader/struct.rs` `encode_record`, shared by `union.rs`) — recursively emits the
  three-part recipe: nested `TypeDef` in the **empty namespace** with `NestedPublic`, a `NestedClass(inner,
  outer)` row, and the enclosing field typed by the empty-namespace **leaf name** (`{name}_{index}` — e.g.
  `FOO_0`, `FOO_0_0`), exactly matching what `metadata::merge` already emits. All of a record's own fields
  are pushed contiguously before any nested child's `TypeDef` (the `FieldList` is a contiguous range and
  `NestedClass` requires `inner > outer`).
- **Writer** (`writer/struct.rs` `write_record`) — decompiles a `NestedClass` child that is referenced bare
  by an enclosing field back to inline `Anonymous: struct { … }` syntax; array/pointer-wrapped or
  unreferenced nested types keep the old flat-hoisting fallback (`hoist_subtree`).
- **Formatter** (`formatter/mod.rs`) — inline attributes after the `:` stay on the same line.
- **Tests** — `test_rdl` round-trip fixture `struct_nested_anon.rdl` (single nest, nested-of-nested,
  anonymous-union nest, `#[packed]`+nest) canonicalizes and round-trips idempotently; `test_metadata`
  `nested_roundtrip.rs` asserts (non-ignored) that an inline-nested RDL compiles to real `NestedClass` rows,
  that `merge` preserves them, and that `writer`→RDL→`reader` reproduces the nested structure.

`metadata::merge` needs **no change**: `write_type` already writes a type's own fields before recursing into
`index.nested(def)` and emitting `NestedClass`, referencing nested fields by empty-namespace leaf name — so
once the reader produces `NestedClass`, the arch-merge preserves it.

**Part 3 — the clang scraper (DONE).** `clang/struct.rs` now emits **inline-nested** intermediate RDL for both
inline-record cases. For the C11 anonymous-member idiom (the ~99% path) the clang `Field` carries a
`nested: Option<Box<Struct>>`, the anonymous-record branch of `Struct::parse` recursively parses the inner
record inline, and `Struct::write` emits `Anonymous: struct { … }` / `union { … }`. The **named-instance**
idiom (`struct { … } field;` — an inline anonymous record used directly as one named field's type) is detected
by `is_named_instance_record` (via the record's `semantic_parent`) and emitted the same way, keeping the
field's real name (`field: struct { … }`). `process_cursor` suppresses the old top-level hoisting of both
inlined shapes via the `is_anonymous_record()` / `is_named_instance_record()` guards. Only array/pointer-wrapped
nested definitions (`struct { … } arr[N];` / `*p;`) keep the hoisting path — the RDL grammar cannot express a
nested record inside an array/pointer type — as does win32metadata for those cases.

One encoder-ordering fix was required to make nested types with their own packing merge: `ClassLayout` rows
must be pre-sorted by `Parent` (a `debug_assert` in `writer/file/into_stream.rs`). `TypeDef`s are created
pre-order (parent before nested child), so `reader/struct.rs` `encode_record` now applies a record's
attributes (which emit its `ClassLayout`) **right after** its `TypeDef` is created — before the field loop and
before descending into deferred nested children — keeping the table sorted.

A second fix was required in `metadata::merge` so an **arch-divergent nested type** hoists its `#[arch]` up to
the enclosing type. The enclosing struct's own fields reference a nested type by its arch-invariant leaf name
(`HDR` → `HDR_0`), so the enclosing type looks byte-identical across arches even when the nested type's shape
diverges — and the merge would collapse it to one neutral copy, silently dropping the other arch's nested
shape. The canonical case is `HSTRING_HEADER` (`hstring.h`): its inline union is `char Reserved2[24]` on 64-bit
and `[20]` on x86 (`#if defined(_WIN64)`). `merge::type_sig` now **recurses into `index.nested(def)`**, so such
divergence surfaces in the enclosing type's signature; the merge then splits the enclosing struct per arch —
`#[arch(X64 | Arm64)]` with `[i8; 24]` and `#[arch(X86)]` with `[i8; 20]`, each carrying its own inline nested
union — instead of losing the non-64-bit variant. Regression: `arch_roundtrip.rs`
`arch_divergent_nested_type_hoists_arch_to_enclosing`.

Validated by a full multi-arch (x64 + arm64 + x86) scrape + corpus regeneration: idempotent (byte-identical
across independent re-scrapes), and `nested_probe` reports the in-house corpus now carries **1,277
`NestedClass`** rows (was 0; reference win32metadata has 1,461) with hoisted `_N` siblings dropping from
2,941 → 1,099. The residual gap vs the reference is the array / pointer-wrapped nested definitions that both we
and win32metadata keep hoisted.

**Downstream arch-gating (bindgen).** With x86 in the multi-arch corpus, pointer-sized scalar typedefs
(`LONG_PTR`/`UINT_PTR`) become arch-divergent (`isize` on 64-bit, `i32`/`u32` on x86) and are emitted as
`NativeTypedef` aliases via `write_cpp_handle`. That path (the `emit_bare_typedef` `--sys` form) previously
dropped the `[SupportedArchitectureAttribute]`, so bindgen emitted the divergent copies as un-gated duplicate
`pub type` items (`E0428`). `write_cpp_handle` now emits `write_arches(def)` on the bare typedef, matching how
struct/fn/delegate emission already gates arch-divergent rows; the official (non-arch-divergent) handle
typedefs are unaffected because `write_arches` is empty when no `SupportedArchitecture` attribute is present.

The standalone analysis below (originally `docs/nesting.md`) captures the full recipe and the earlier
`#[nested(...)]`-attribute alternative (Option A), superseded by the inline syntax above.

[issue-4167]: https://github.com/microsoft/windows-rs/issues/4167

### Nested-type round-tripping in `windows-rdl` (#4167)

> Design/investigation notes for making `windows-rdl` preserve nested anonymous struct/union types through a
> `winmd → rdl → winmd` round-trip, so the committed RDL text view is as faithful as the winmd. This makes
> nesting survive the existing clang→RDL→reader pipeline without a direct-to-winmd rewrite. There are two
> consumers of the same encoding core: the rdl **reader** (`rdl → winmd`) and, transitively, the **scraper**
> (which emits `#[nested]` RDL instead of hoisting).

**The problem.** Windows metadata models anonymous inner structs/unions as **nested types**: a `TypeDef` with
`NestedPublic` visibility and an **empty namespace**, plus a `NestedClass` row linking the inner type to its
enclosing type; the enclosing type has a field whose type *is* the nested type. `windows-rdl`'s **writer**
(`winmd → rdl`) flattens each nested type into a sibling helper with a synthesized name (`Outer_0`, `Outer_1`,
`Outer_0_0`, …) and rewrites the enclosing field to reference that flat name (`writer/struct.rs`:
`write_struct_items`/`collect_nested` flatten; `write_field_flat`/`resolve_nested` rewrite refs). The
**reader** (`rdl → winmd`) then re-encodes the helper as an independent, namespace-scoped `Public` `TypeDef` —
there is currently **zero** nested handling in `reader/`, so the `NestedClass`/`NestedPublic` relationship is
lost. This is purely a **metadata-parity** feature, not a projection fix: the flat sibling form projects fine
in windows-rs (`bindgen` represents anonymous nested types as flat siblings anyway).

**Writer support already exists in `windows-metadata`.** `metadata::writer::File` can emit both halves:
`NestedClass(inner, outer)` (`writer/file/mod.rs:418`) and a nested-scoped `TypeRef` via a `/`-separated name
convention — when a `TypeRef` name contains `/`, the writer `rsplit_once('/')`s, emits the leaf with an
**empty namespace** + `ResolutionScope::TypeRef(enclosing)`, and recurses for the parent
(`writer/file/mod.rs:160-202`), so `Outer/Outer_0/Outer_0_0` builds the full enclosing chain. This `/`
convention is currently **writer-side only** — nested-type support (and the direct-to-winmd scraper) would be
its first consumers.

**The enclosing field ref must be empty-namespace + enclosing-scoped.** Two mechanisms require this: the
metadata reader index **skips nested types** from the namespace `types` map (`reader/index.rs:60-61`) — they
are reachable only via the `nested` map keyed by the enclosing `TypeDef` (`reader/index.rs:74-78,226`); and
`windows-bindgen` resolves a nested field **only** when it is decoded with an `enclosing` type present **and**
the field type's namespace is empty, looking it up by leaf in `outer.nested[name]`
(`bindgen/src/types/mod.rs:291-295`, populated in `bindgen/src/winmd/reader.rs:113-125`, threaded in via
`tables/field.rs:7-15`). A field that instead references `{ns: "…", name: "Outer_0"}` **dangles** once
`Outer_0` is moved to an empty namespace.

**The complete fidelity recipe (THREE parts).** To turn flat `Outer` + `Outer_0` back into faithful nested
metadata the reader (and, equivalently, the direct-to-winmd emitter) must do **all three**:

1. **Nested `TypeDef`** — emit the helper with an **empty namespace** + `NestedPublic` (not `Public` + the
   real namespace).
2. **`NestedClass` row** — `output.NestedClass(inner = Outer_0_def, outer = Outer_def)`; needs the outer's
   `TypeDef` id, so the outer must be encoded first.
3. **Field-reference rewrite** — the outer's `Anonymous: Outer_0` field must encode as
   `value_named(ns, "Outer/Outer_0")` so the writer produces the empty-namespace, enclosing-scoped `TypeRef`;
   nested-of-nested uses the full chain `Outer/Outer_0/Outer_0_0`.

The prior proof-of-concept ([#4185][pr-4185]) did parts 1 and 2 but **not** part 3 — which left the enclosing
field pointing at a now-nonexistent namespace-scoped name (a dangling ref `bindgen` cannot resolve through the
`nested` map). Part 3 is the main thing this design adds.

**Ordering is free.** The rdl reader indexes types in a `BTreeMap` and encodes in sorted key order
(`reader/index.rs:10`, `reader/mod.rs:125-153`); a flat helper name is always the outer name plus a `_N`
suffix, and a string sorts strictly before any string that extends it, so `Outer` always precedes `Outer_0`/
`Outer_0_0`. A `typedef_ids: HashMap<String, TypeDef>` recorded as each type is encoded has the outer id
available when a child is encoded.

[pr-4185]: https://github.com/microsoft/windows-rs/pull/4185

**Two RDL surface designs (the metadata-encoding core is identical for both).**

- **Option A — `#[nested(Outer)]` attribute** (PoC direction, made faithful). RDL stays a flat list; each
  helper carries a marker attribute (`#[nested(BTH_INFO_RSP)] union BTH_INFO_RSP_0 { … }`), with the
  enclosing field text unchanged (`Anonymous: BTH_INFO_RSP_0`). Writer: one extra attribute in
  `collect_nested`, excluded from the generic custom-attribute pass. Reader: a `read_nested` helper
  (mirroring the just-landed `read_align`/`read_arch`/`read_packed`), a pre-pass building a `nested_children`
  map, then the three-part recipe; add `"nested"` to the `encode_attrs` exclude lists in `reader/struct.rs`
  and `reader/union.rs`. **Pros:** mirrors the `#[align]`/`#[arch]`/`#[packed]` machinery exactly — small,
  additive, low-risk. **Cons:** two coupled sources of truth (the `_N` name *and* the attribute both encode
  the parent); the flat name leaks as a real identifier (collision risk if a real `Outer_0` exists); needs a
  global pre-pass to rewrite field refs; does not visually express containment.
- **Option B — true nested syntax.** Declare the nested type inside the enclosing body alongside `name: Type`
  fields; the body parses *either* a field (`ident: Type,`) *or* a nested item (`struct`/`union Ident {…}`),
  peeking the keyword to disambiguate and reusing the `Struct`/`Union` parsers recursively. Keeping
  `name: Type` fields intact avoids the `syn` "type-vs-item" friction that made an earlier attempt feel
  overly complicated. **Pros:** single source of truth (structure == nesting), matches the metadata model,
  local field rewrite, most readable. **Cons:** grammar change to the body parser; the encoder's field-type
  resolution must consult body-local nested names; the writer must emit nested blocks instead of a flat list.

**Recommendation:** start with **Option A made fully faithful** (add the part-3 field rewrite the PoC lacked)
— smallest diff, mirrors the existing attribute machinery, fully achieves metadata fidelity, and is
reversible (the encoding core is reused if we later adopt Option B's nicer syntax). The same three-part core
is exactly what the **direct-to-winmd** emitter needs, so building it once serves both the scraper and the
RDL round-trip.

**Test plan:** rdl round-trip goldens (single nest, nested-of-nested, anonymous-union nest, `#[packed]`+nest,
`#[arch]`+nest); a `winmd → rdl → winmd` check that `NestedClass` count and enclosing-field `TypeRef`
resolution scopes match the source; a `bindgen` end-to-end check that the enclosing field resolves to the
inner type via `outer.nested[leaf]`; then `cargo test -p test_rdl` and `-p test_bindgen`.

The **only** blocker to enabling multi-arch is a toolchain gap, not the pipeline. The pinned libclang
PyPI wheel ships only `libclang.dll`, with **no clang builtin resource headers** (`lib/clang/<ver>/include`).
On x64 nothing in the closure needs them; on aarch64, MSVC's `intrin.h` declares
`void __cdecl __prefetch(const void*)`, which conflicts with clang's aarch64 *compiler builtin* of the
same name — and clang's own `intrin.h` (which normally sits ahead of MSVC's via the resource dir and
reconciles this with an identical declaration + `#include_next`) is absent, so the parse aborts with
`conflicting types for '__prefetch'`. This is **not** a clang-version-currency bug (clang 19 declares
`__prefetch` identically; *upgrading* would only break the deterministic 18.1.1 pin) and **not** a
"just add any headers" fix — a *skewed* pair (clang-19 resource headers + libclang 18.1.1) still
conflicts, relocated into clang's own `intrin.h`. It must be a **version-matched** lib+headers pair; a
matched clang-19 pair scrapes arm64 cleanly. The fix is therefore to supply clang 18.1.1's resource
headers, version-matched, **retrieved on demand via a pinned package** (not vendored into the repo) and
passed with `-resource-dir`. Because the committed corpus is x64-only and multi-arch is opt-in, this is
deferred dev-tooling, not a CI blocker.

**Hermeticity note.** Both this `__prefetch` gap and the `cor.h` CI failure (see the WinRT-interop
section) share one root cause: the scrape is only *partially* hermetic. `main.rs` passes `-isystem` for
the pinned NuGet SDK (`um`/`shared`/`winrt`/`ucrt`) but relies on libclang's **MSVC auto-detection** for
the compiler/CRT headers — and that autodetection silently supplies system-only headers (the NETFXSDK
`cor.h`, the MSVC toolset `intrin.h`) that are absent or differ on CI. A future hardening pass would
disable autodetection (`-nostdinc -nobuiltininc`) and provide every include dir explicitly from
pinned/on-demand sources, so a missing header fails loudly *everywhere* (local == CI) instead of only on
the hermetic runner. The Windows SDK (343 MB) stays a NuGet pin; only the small unpinned pieces (clang
builtins; the now-eliminated NETFXSDK) need an on-demand package.

#### Coverage vs win32metadata (litmus)

`test_metadata::coverage_probe` (`#[ignore]`d — needs the reference `crates/libs/bindgen/default/Windows.Win32.winmd`)
diffs names ignoring namespace. Current: 49,434 vs 150,206 = **20.7%**, fidelity high within
covered headers. Adding 8 system/crypto headers grew the corpus only +80 (already in the
`windows.h` closure) — breadth is gated by scrape bugs, not the header list. See the Status
review scoreboard above for the live numbers, blockers, and decisions.

#### Constant typing: signedness and typed error codes

Bootstrapping the windows-rs library crates (`windows-result`, `windows-registry`, …) on the
in-house `Windows.Win32.winmd` surfaced a pervasive class of `expected u32, found i32` (and the
converse) compile errors at ordinary call sites — `LoadLibraryExA(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS)`,
`FormatMessageW(flags)`, `WIN32_ERROR(ERROR_…)`. The root cause was **integer-constant signedness**,
not the projection. Three decisions resolve it; all live in `clang/const.rs`.

**1. Non-negative integer constants default to `u32`/`u64`.** A C `#define` literal's suffix
(`#define ERROR_NO_UNICODE_TRANSLATION 1113L`) encodes *width*, not *signedness* — `L` means "at
least `long`", it does **not** mean the value is a signed quantity. Win32's constants overwhelmingly
denote unsigned domains: `DWORD` flags, bitmasks, and error codes. Honouring the C literal's implied
signedness produced a corpus that was **61,866 `i32` : 1,953 `u32`** — the inverse of the reference
`Windows.Win32.winmd` (**57,287 `u32` : 7,661 `i32`**, e.g. `MAX_PATH: u32 = 260`). So the scraper
now defaults any **non-negative** integer constant to unsigned (`u32`, widening to `u64` only when the
value exceeds `u32::MAX`); an explicitly **negated** constant stays signed (`i32`/`i64`). After the
change the corpus is **55,360 `u32` : 8,461 `i32`**, matching the reference, and `windows-result`
compiles on in-house metadata. This is a domain convention, applied uniformly, with **no curated
list** (`integer_value`, `collect_eval_results`).

  - *Faithfulness is preserved for explicit casts.* A constant written with a keyword cast keeps that
    type: `(int)5` / `(long)x` → `i32`, `(char)` → `i8`, `(short)` → `i16`, `(unsigned)` → `u32`
    (`parse_keyword_cast`/`keyword_scalar`). Only the *implicit* signedness of a bare literal is
    overridden, because that signedness was never a deliberate authoring signal.

**2. Named-cast constants keep their nominal type.** `#define WAIT_OBJECT_0 ((DWORD)0x00000000L)`
already carried a deliberate `(DWORD)` cast; the token parser resolves the cast type through
`parse_named_cast` (`DWORD` → `u32`, a real named type → an `EnumValue` referencing it). This path
predates the signedness work and is what makes the 797 negative `HRESULT` constants
(`OLE_E_FIRST = ((HRESULT)0x80040000L)` → `-2147483648`) render as signed `i32`.

**3. SDK error-code *typedef wrapper macros* are recognised.** The SDK wraps its error-code
constants in single-argument function-like macros that expand to a fixed cast:

  ```c
  #define _HRESULT_TYPEDEF_(_sc)     ((HRESULT)_sc)
  #define _ASF_HRESULT_TYPEDEF_(_sc) ((HRESULT)_sc)
  #define _NDIS_ERROR_TYPEDEF_(_sc)  (DWORD)(_sc)
  #define E_FAIL _HRESULT_TYPEDEF_(0x80004005L)
  ```

  A constant such as `E_FAIL` therefore carries exactly the same deliberate type as a direct
  `(HRESULT)` cast, but on the clang **evaluation** path it would otherwise flatten to a bare integer
  (losing `HRESULT`). `cast_wrapper_macro` maps these three canonical wrappers to their cast type and
  routes the value back through `parse_named_cast`, so `E_FAIL`/`E_UNEXPECTED` → `HRESULT` and the NDIS
  status codes → `DWORD`/`u32`, matching the reference. These are three stable, decades-old SDK
  error-typedef idioms derived from their verified header expansions — not an editorial remap list.
  Regression fixture: `crates/tests/libs/clang/{input,expected}/const_hresult_typedef.*`.

**`LSTATUS` → `WIN32_ERROR` (implemented — error-code remap).** `typedef LONG LSTATUS` is
literally signed 32-bit, and the ~130 functions returning it (registry `Reg*`, `shlwapi`) would come
through faithfully as `i32`. Every Win32 error-code consumer, however, treats these as **unsigned**
`ERROR_*` codes (`u32`), so the faithful `i32` collides with hand-written code such as
`windows-registry`'s `win32_error(result: u32)`. To match that contract we remap `LSTATUS` onto
**`WIN32_ERROR`**, emitting a plain **`type WIN32_ERROR = u32`** typedef (not win32metadata's synthetic
`ENUM`). The remap lives in `error_code_typedef` (`clang/cx.rs`) and fires in two places: the typedef
*definition* (`clang/typedef.rs`, early-returning `WIN32_ERROR`/`u32`) and every typedef *reference*
in flat/faithful mode (`clang/cx.rs`, the `header_root.is_some()` branch). The corpus emits a single
`type WIN32_ERROR = u32` (in `winreg.rdl`) and all 79 `Reg*` returns resolve to it; verified by
regenerating `windows-registry` bindings against the in-house winmd (`-> WIN32_ERROR`, matching the
reference). Definition-remap regression fixture:
`crates/tests/libs/clang/{input,expected}/typedef_lstatus.*` (the reference remap is only exercised in
flat `write_by_header` mode, so it is validated via the full corpus rather than the per-namespace
`clang.rs` harness, which desugars typedef references).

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

#### Generic void-pointer aliases collapse everywhere, like `DWORD` — DONE

`PVOID`/`LPVOID`/`LPCVOID`/… are pure portability spellings of `void*` with no domain
meaning — the pointer-world analog of `DWORD` (deviation #6, a spelling of `unsigned long`).
They now collapse to the raw pointer they spell at **every** site (parameter, return, struct
field, nested pointer), and no `type LPVOID = …` alias is emitted — matching the reference
metadata, which has a bare `*mut c_void` everywhere and no such alias types.

The collapse is name-keyed via `void_pointer_alias(name) -> Option<metadata::Type>` in
`clang/cx.rs`: `PVOID`/`LPVOID`/`PVOID64` → `*mut void`, `LPCVOID`/`PCVOID`/`LPCTVOID` →
`*const void` (the alias name carries the const-ness — there is no pointee to hold SAL const).
It is consulted in both `CXType_Typedef` branches of `Type::to_type` (flat and namespaced),
alongside `fundamental_scalar` / `guid_alias`, and the definition is suppressed in
`clang/typedef.rs` — the same two-site shape every other everywhere-collapse uses. Because the
collapse now happens in `to_type`, the old param-only `CollapseVoid` policy became redundant and
was removed; `collapse_pointer_alias_param` no longer sees these aliases (they arrive already
collapsed to a raw pointer).

The crucial distinction the design draws — a `void*` *handle* (`HANDLE`) is **semantic** and
stays named (`type HANDLE = *mut void`), while a `void*` *data pointer* (`PVOID`) is noise — is
precisely the `HFILE`-vs-`DWORD` judgement `fundamental_scalar` makes: only the generic-void
spellings are listed; handles are excluded structurally. Guarded by `test_clang void_alias`
(param/return/field/nested `LPVOID*` → `*mut *mut void`, plus the `HANDLE` stays-named case).

#### Considered and dropped: move the collapse into `windows-bindgen`

The parameter-alias collapse (#5) and the string-wrapper projection currently happen **in the
scrape**, so the committed RDL already editorialises (`LPDWORD` becomes `*mut DWORD`, the
string wrappers are normalised). It was tempting to argue this "belongs" in `windows-bindgen`
so the RDL stays a byte-for-byte header mirror, with the single `alias_policy` table moving to
the projection layer. **We are not pursuing this** — it buys nothing concrete:

- The winmd is identical either way (the collapse produces the same metadata regardless of
  which layer applies it), so no downstream consumer changes.
- The editorial decisions are already confined to **one reviewable place** — the name-keyed
  `alias_policy` table plus the `fundamental_scalar`/`void_pointer_alias`/`guid_alias` helpers
  in `clang/cx.rs` — and are exhaustively documented in the deviation ledger below. Moving them
  does not make them fewer or clearer.
- It would be a **large, high-risk change to `windows-bindgen`**, whose output also feeds the
  published `windows`/`windows-sys` crates and every downstream generator (`tool_bindings`,
  `tool_package`, `tool_reactor`, `tool_webview`) — a lot of validation surface for a purely
  cosmetic relocation of logic.

##### Namespaced-scrape carve-out (webview) and the convergence path

The universal string normalization (#9) and its definition-suppression are **gated to the flat
per-header scrape** (`parser.header_root.is_some()` in `clang/cx.rs::to_type` and
`clang/typedef.rs`). A *namespaced* scrape — `tool_webview` (and the reactor bindings), which
scrape `WebView2*.h` into a small `WebView2` namespace and resolve external Win32 types against a
**reference winmd** (`crates/libs/bindgen/default/Windows.Win32.winmd`) via `ref_map` — must **not**
apply it, for a concrete reason:

- win32metadata's reference winmd defines only the **mutable** base types `Windows.Win32.Foundation.PWSTR`/`PSTR`. It has **no** `PCWSTR`/`PCSTR` — it models a const string as `PWSTR` + a `Const` attribute, and bindgen *projects* the `PC*` spelling.
- So the namespaced scrape resolves `PWSTR`/`PSTR` externally (via `ref_map`) but emits the const/`LP*` wrappers (`LPWSTR`, `PCWSTR`, …) as **local** `WebView2` typedefs (the `pending_typedefs` path), and the parameter-level `apply_sal_constness` (#4) still yields the ergonomic `PCWSTR`/`PSTR` for in-params.
- Forcing the flat normalization here would rewrite those references to a bare/qualified canonical while *suppressing* the local definition, leaving the reference dangling — the reader fails with **"type not found"** (observed at `WebView2.rdl` `PWSTR`/`PCWSTR` sites).

**Convergence direction.** The clean long-term fix is to retire the win32metadata reference
winmd entirely and have the namespaced scrapes resolve their Win32 types against the **in-house**
`metadata/windows.win32.winmd` (which defines all four canonical wrappers locally, `winnt.rdl`), so
`PCWSTR`/`PCSTR` resolve naturally and the mode split disappears. `tool_webview`/reactor also need
WinRT types (`Microsoft.UI.Xaml`, `Windows.Foundation.IAsyncAction`/`EventRegistrationToken`) that
the Win32-only in-house winmd does not carry, so the endgame input is a **combined pair**: the
in-house `metadata/windows.win32.winmd` (Win32) **+** the reference `crates/libs/bindgen/default/Windows.winmd`
(WinRT). Those two winmds become the *sole* bindgen `default` once every crate has migrated;
win32metadata's `crates/libs/bindgen/default/Windows.Win32.winmd` is then purged.

**Done — `tool_webview` cut over (first realized step).** `tool_webview` now feeds both
`metadata/windows.win32.winmd` and `Windows.winmd` to the clang scrape, the RDL reader, and bindgen
`--in` (`crates/tools/webview/src/main.rs`, `webview.txt`; the Win32 filter names are de-qualified to
bare identifiers). Because the in-house winmd *does* define `Windows.Win32.PCWSTR`, no local `PCWSTR`
def is emitted — which surfaced a latent namespace bug: the namespaced scrape resolves a local
`typedef … LPCWSTR` to the `WebView2` namespace, and `apply_sal_constness` (#4) flips it to `PCWSTR`
while **keeping** the `WebView2` namespace, so a bare `WebView2.PCWSTR` dangled (the reader does no
cross-namespace by-name search). Fixed by **`requalify_string_alias`** (`clang/cx.rs`, called in
`param_metadata_type`): after `apply_sal_constness`, if the param type is a canonical string alias
(`string_alias_canonical(name).is_some()`) that is present in `parser.ref_map`, re-qualify it to the
`ref_map` namespace (`Windows.Win32`), so it resolves to `windows_core::PCWSTR`. Flat mode is
unaffected (the canonical is absent from `ref_map` → no-op). Net effect on the faithful webview
bindings: string **parameters** are the `windows_core::PCWSTR`/`PWSTR` **newtypes** (via the in-house
winmd), while string **returns / out-params** stay the local raw `LPWSTR` (`*mut u16`) alias (the
universal return-position normalization #9 is still flat-only). The hand-written glue was modernized
to match — `crates/libs/webview/src/*.rs` wrap `string::encode(x).as_ptr()` in `PCWSTR::from_raw(…)`
at call sites, `string::{take,take_result,allocate}` operate on raw `*mut u16`, and `mod bindings`
gains `clippy::missing_transmute_annotations` to its `#[expect]` (the newtype `PCWSTR` is
*non-primitive*, so bindgen's impl-thunk emits `transmute(&value)` where the old raw-pointer alias
used `transmute_copy` — the `windows` crate suppresses this wholesale via `#![allow(clippy::all)]`).
`reactor.txt`/`reactor_bindings.rs` are untouched (pure WinRT, still `--in winmd default`).

**Dual-mode test coverage.** `test_clang` now exercises **both** scraper modes so the carve-out
gating cannot silently regress: `input/string_alias_normalize.h` is the *namespaced* fixture (only
params normalize, `LP*` locals kept) and `input/flat_string_alias.h` (`//! flat`) is the *flat*
fixture (fields/returns/params all normalize, `LP*` defs suppressed).

**Future — simplify `windows-bindgen`'s `PWSTR`→`PCWSTR` workarounds.** Now that windows-rdl/metadata
carry the const-ness faithfully (distinct `PCWSTR`/`PCSTR` types selected by SAL, #4/#9), the
historical bindgen logic that reconstructs the `PC*` spelling from `PWSTR` + a `Const` attribute is
redundant for the in-house metadata and can be removed/simplified once the reference winmd is retired.

#### Future study: carry IDL/SAL attribute *names* in RDL, map to metadata later — `#[iid_is]` landed

Today the scrape translates a source annotation **straight to its `windows-metadata` attribute**:
buffer sizing (`[size_is]`/`_reads_`/`_writes_`) becomes `NativeArrayInfo`/`MemorySize`, `_Reserved_`
becomes `Reserved`, and so on (`clang/annotation.rs`). The committed `metadata/win32/*.rdl` therefore
still speaks the *metadata* vocabulary for those, not the header's.

The faithful shape is to have RDL carry attributes named after the **IDL/SAL source spelling** —
`#[iid_is]`, `#[size_is(...)]`, `#[length_is(...)]`, `#[unique]`, `#[retval]`, favouring the IDL/SAL
name over the metadata name — and to move the "which `windows-metadata` attribute does this become?"
mapping down to the **RDL → winmd (reader) layer**. Then the committed corpus reads like a *literal
translation* of the header/IDL, and the metadata-vocabulary policy lives in exactly one place,
consistent with the IDL-as-COM-source-of-truth study (§6).

**Done — `#[iid_is]`:** the COM out-pointer marker is now carried as the pseudo-attribute
`#[iid_is]` (the MIDL/`_COM_Outptr_` source spelling) rather than the pre-mapped
`#[Windows::Win32::Foundation::Metadata::ComOutPtr]`. It rides the *same* rails as the existing
`#[retval]` pseudo-attribute: the scrape emits `#[iid_is]` (`clang/annotation.rs`); the RDL reader
maps it to `ComOutPtrAttribute` in winmd (`emit_com_out_ptr_attribute`, wired in `reader/param.rs`
alongside the `retval`/`iid_is` skip list); and the writer re-emits `#[iid_is]` when it sees
`ComOutPtrAttribute` (`writer/mod.rs`). The winmd is byte-identical (192 `ComOutPtrAttribute` param
usages before and after); only the committed RDL spelling changed (191 lines / 192 attributes across
34 files, e.g. `IShellItemTransferDestination::CreateItem` carries two on one line).

**Next:** fold in `Reserved` (← `_Reserved_`) and the array/size family (← `size_is`/`_reads_`/
`_writes_`) the same way. The pointer-shape IDL attributes the headers do *not* express as SAL
(`[unique]`/`[length_is]`) also motivate parsing `.idl` directly (§6), so the two studies converge.
Net effect: RDL becomes a recognisable mirror of the original IDL/SAL, and the
attribute-name→metadata mapping is a single reviewable table in the reader rather than scattered
through the clang scrape.

### Future study: direct-to-winmd scrape (fewer files, mostly in-memory)

Today the scraper's pipeline is **clang → per-arch RDL text (on disk) → merge → `Windows.Win32.winmd` →
re-derive the committed `metadata/win32/*.rdl`**. That writes ~606 partitions × 3 arches of RDL to
`target/win32/<arch>/` before the merge, plus the ~600 committed files — a lot of disk churn for what is
largely a transformation between in-memory representations.

A worthwhile study is a **direct-to-winmd** shape: scrape each arch straight into an in-memory winmd,
merge the three in memory, and emit RDL text only once (for the committed, reviewable corpus). This would
cut the intermediate per-arch RDL files entirely and keep the hot path in memory.

The tension to weigh before doing this — **RDL is currently the source of truth.** The committed
`metadata/win32/*.rdl` is the human-reviewable, diffable artifact; the winmd is derived from it, and CI
re-derives to prove they agree. A direct-to-winmd path inverts that: winmd becomes primary and RDL a
rendered view. That is the *same* inversion we consciously rejected for nested-type fidelity (keeping the
RDL reader/writer as the authority rather than a bespoke winmd scraper). So the study should be framed as
a **performance restructuring of the scrape's internals** that still emits the committed RDL as the
review surface — not as a decision to make winmd the source of truth. If the two goals genuinely conflict
(e.g. an in-memory merge that no longer round-trips cleanly through RDL), keeping RDL authoritative wins,
and the performance work stops at "scrape to in-memory winmd per arch, merge, then serialise RDL once".

### Future study: on-demand toolchain provisioning for `tool_win32`

Running the scrape today requires the developer to manually install **libclang** (the
scraper loads it via `LIBCLANG_PATH`) plus the matching Windows SDK headers before
`cargo run -p tool_win32` will work. That manual, environment-specific setup is the main
friction to reproducing the corpus on a fresh machine or in CI, and getting the libclang
version wrong silently changes the scrape output.

A worthwhile study is to make `tool_win32` **provision its own dependencies on demand**,
the way [`windows-reactor-setup`](./windows-reactor-setup.md) already stages the WinUI /
WebView2 runtimes: it downloads pinned NuGet packages (`dl_nupkg`/`stage_pkg` in
`crates/libs/reactor-setup/src/lib.rs`) into a cached temp/out directory at build time,
with no global install required. The scraper could do the same for libclang (and,
where licensing allows, the SDK header set), pinning an exact version so the toolchain is
byte-reproducible rather than "whatever clang happens to be on PATH".

Sketch:

- A small `tool_win32` setup step (or a shared `win32-setup` helper crate mirroring
  `reactor-setup`) that resolves a **pinned libclang** package, caches it under `target/`,
  and points the scraper at it — removing the manual `LIBCLANG_PATH` dance.
- Pin the libclang version in one place and record it next to the scrape's other
  reproducibility knobs, so a version bump is a reviewed, deliberate change (libclang
  version is an input to determinism — see the reproducibility notes above).
- Consider the same on-demand model for the SDK headers the scrape reads, so a clean
  checkout can regenerate `metadata/win32` without a separately-installed Windows SDK.

The goal is purely developer-experience / reproducibility: make `cargo run -p tool_win32`
self-provisioning and version-pinned, matching the ergonomics `reactor-setup` already gives
the UI crates.

### Investigation backlog — consolidating canon in `windows-rdl`

An ordered list of open investigations, most tied to the maintainer's direction that once the
in-house `metadata/win32` RDL and `windows.win32.winmd` are the canonical Windows-API foundation,
every faithful→ergonomic decision should live in **one canonicalization surface (the RDL / winmd)**
with `windows-bindgen` reduced to a faithful projector (see item 7 above). Each of these is a
"look into" item, not yet a committed design:

1. **CLR `ELEMENT_TYPE_*` (`corhdr.h`) — DONE (see cutover blocker item 6).** `corhdr.h` ships with
   the .NET SDK (not the Windows SDK), so it is out of the Win32 scrape corpus. Resolved by
   hand-authoring the 28 frozen ECMA-335 element-type consts in `crates/libs/metadata/src/clr.rs`;
   the PE `IMAGE_*` half was already in the in-house winmd, so `metadata.txt` cut `--in` over to
   `metadata/windows.win32.winmd`. `windows-metadata` is now the last **library** crate off the
   reference winmd. Remaining reference-winmd consumer: `tool_package` (item 7) — kept deliberately as
   frozen legacy for the `windows` / `windows-sys` monoliths, not a pending migration.

2. **Consolidate faithful→ergonomic remaps into one canon surface in `windows-rdl` — RDL LAYER
   DONE.** The faithfulness fixes (`DWORD`→`u32`, `FLOAT`→`f32/f64`, `LPVOID`→`*mut c_void`,
   string-alias normalisation, the SAL const-flip, the `_z_` promotion) were scattered across `cx.rs`
   as a long implicit-precedence `if`/`else` chain plus ~14 free helpers. They are now collected in a
   single [`clang/canon.rs`] module with the precedence made an explicit, documented contract and two
   entry points: [`resolve_typedef`] (universal, any site) and [`param_metadata_type`] (parameter
   overlay). Each rule maps 1:1 onto a ledger row. A new special case is now one entry at a declared
   rank in one file. Verified as a zero-diff refactor: full `tool_win32` re-scrape produced a
   byte-identical winmd, and all 62 `test_clang` goldens are unchanged. What remains is bindgen's Layer
   B: the *ergonomic name projections* (D2D→`windows-numerics`, `HSTRING`→`String`, …) stay in bindgen
   (correct against both winmds); the duplicated `to_const_type`/`to_const_ptr` string const-flip stays
   live too — per item 7's retirement decision the reference winmd is **frozen legacy, not retired**, so
   these Layer-B rules keep serving the legacy monolith path and are **not** dead code.

3. **✅ RESOLVED — `windows-numerics` remap not applied to the in-house winmd (canvas showed
   `D2D1_MATRIX_3X2_F`/`D2D1_POINT_2F`).** Root cause was *not* a `Type::remap()` key mismatch but an
   extra alias layer: the faithful scrape kept the Direct2D 1.1 `typedef D2D_X D2D1_X` compatibility
   synonyms (`dcommon.h`/`d2d1_1.h` — `D2D1_POINT_2F`/`D2D1_MATRIX_3X2_F`/`D2D1_RECT_F`/…), which the
   reference win32metadata does not carry. Struct fields spelled the `D2D1_`-prefixed name, so bindgen's
   numerics substitution (keyed on the base `D2D_*`) never fired and the `D2D1_*` alias passed through
   verbatim. **Fix:** a curated `D2D1_* → D2D_*` alias-collapse in the canon ([`d2d_compat_alias`],
   ledger #11) — mirroring [`guid_alias`]/[`void_pointer_alias`] — resolves every reference to the shared
   `D2D_*` base and suppresses the redundant `type D2D1_* = D2D_*` items. Bindgen's existing numerics
   remap then fires on `D2D_POINT_2F`/`D2D_MATRIX_3X2_F`/… (→ `Vector2`/`Matrix3x2`) and the plain members
   (`D2D_RECT_F`/`D2D_SIZE_F`) resolve to the shared struct — canvas bindings now match the
   reference-generated form exactly. The numerics *name projection* stays in bindgen (correct against both
   winmds, per item 2's Layer-B rationale); this change only removed the alias obstruction. Hand-written
   canvas code was updated from `D2D1_COLOR_F` to `D2D_COLOR_F` to follow the collapse.

4. **Audit remaining `windows-bindgen` patch-ups that belong in `windows-rdl`.** Beyond numerics and
   the `PWSTR`↔`PCWSTR` const-flip, enumerate every place bindgen rewrites a faithful metadata type at
   generation time (`Type::remap`, `to_const_type`/`to_const_ptr`, handle ergonomics, …) and classify
   each as "faithfulness fix already moved to the canon (serving the in-house winmd)" vs "genuine
   projection that stays in bindgen". Note per item 7 that both classes now **coexist permanently**: the
   reference winmd is frozen legacy (not retired), so the bindgen Layer-B rules remain live for the
   monolith path even where the canon already handles the in-house path. The goal of the audit is a
   clear map of which rule serves which winmd, not the removal of the bindgen rules.

5. **String-type canonical fixups — patch up completely in RDL — RESOLVED (ledger #10).** The
   string-alias normalisation (`LPCWSTR`→`PCWSTR`, ledger #9) already ran in RDL, but a *raw*
   null-terminated string parameter with no named alias stayed a bare `*const u16`: e.g.
   `IDWriteFactory::CreateTextFormat`'s `fontFamilyName`/`localeName` were `PCWSTR` under the
   reference winmd yet `*const u16` under the in-house winmd, forcing canvas's hand-written wrapper
   to pass raw pointers. Fixed by promoting a bare `_z_`-annotated string pointer to the canonical
   `PWSTR`/`PCWSTR`/`PSTR`/`PCSTR` wrapper directly in RDL (`promote_null_terminated_string`,
   `clang/cx.rs`), gated strictly on the `_z_` SAL bit and the absence of a count (`NativeArrayInfo`),
   so counted buffers like `CreateTextLayout(string …)` stay raw. See ledger #10.

6. **Auto-dependency provisioning à la `windows-reactor-setup`.** `windows-reactor-setup` stages
   pinned WinUI/WebView2 runtimes on demand (`dl_nupkg`/`stage_pkg`) with no global install.
   Investigate applying the same self-provisioning model more broadly — both for `tool_win32`'s
   own toolchain (libclang + SDK headers, see the toolchain-provisioning study above) and for other
   crates that today assume a system-installed dependency — so a clean checkout builds and
   regenerates without manual environment setup.

7. **`tool_package` — the last consumer of the reference `Windows.Win32.winmd`; DECISION: retire the
   monolithic crates rather than migrate them.** With `windows-metadata` cut over, the only remaining
   user of the reference `crates/libs/bindgen/default/Windows.Win32.winmd` is `tool_package`: its
   `sys.txt` and `windows.txt` filters generate the published `windows` / `windows-sys` crates with
   `--in default`, which embeds the three bundled winmds (`Windows.winmd` + `Windows.Win32.winmd` +
   `Windows.Wdk.winmd`, see `bindgen/src/lib.rs` `expand_input`). Two other call sites read the same
   bundle: `bindgen/src/filter_parser.rs` (filter-entry resolution) and `bindgen/src/libraries.rs`
   (import-lib map). `tool_win32` itself does **not** consume the reference winmd — the in-house scrape
   is self-contained (headers + import libs).

   **Investigation (2026-07) — why a swap is not a drop-in.** The blocker is the *namespace taxonomy*,
   not the type shapes:

   | | reference `Windows.Win32.winmd` | in-house `metadata/windows.win32.winmd` |
   |---|---|---|
   | Namespaces | **337** editorial sub-namespaces (`Graphics.Direct2D`, `System.Com`, …) | **1** — flat `Windows.Win32` |
   | Taxonomy source | win32metadata's curation | none (per-header *file* partitioning only, by design — see `win32.toml`) |

   Those 337 sub-namespaces map **1:1 to the 337 Cargo features** in `windows/Cargo.toml`
   (`Win32_Graphics_Direct2D = ["Win32_Graphics"]`) and to the published module tree. `win32.toml` makes
   the flatness a deliberate stance: *"Every declaration lands in the single flat `Windows.Win32`
   namespace… deliberately NO editorial namespace taxonomy."* So pointing `--package` mode at the flat
   in-house winmd would collapse the entire Win32 surface into one giant `Windows::Win32` module with
   **zero feature gates** — a catastrophic breaking change to the published API. Reconciling the two would
   require either re-homing every flat type into an editorial namespace at package time (a taxonomy oracle
   built from the reference winmd — which then survives as a package-time input, so nothing is truly
   deleted) or baking a ~337-entry namespace taxonomy into the scrape (reversing the flat-faithful design).

   **Decision (maintainer):** do **not** try to "fix" `windows` / `windows-sys` to consume the new
   metadata. **Retire** these two monolithic crates instead, and **leave the reference `Windows.winmd` +
   `Windows.Win32.winmd` + `Windows.Wdk.winmd` bundled in `bindgen/default/` as legacy inputs** purely to
   keep `tool_package` (and `filter_parser`/`libraries`) generating the existing published crates
   unchanged. The in-house `metadata/windows.win32.winmd` is the foundation for the *new*, modular,
   flat-mode crates (`windows-canvas`, `windows-reactor`, `windows-webview`, …); the flat namespace is a
   feature there, not a defect. The win32metadata `Windows.Win32.winmd` is therefore *frozen legacy*, not
   deleted — the migration endgame is the new crate family superseding the monoliths, not a re-plumb of
   the monoliths onto the faithful metadata. Consequence for item 4: the bindgen Layer-B projections
   (`Type::remap` numerics, `to_const_type`/`to_const_ptr`) are **not** dead code to be removed — they
   remain live for the legacy monolith path against the reference winmd, and coexist with the canon rules
   that serve the in-house winmd.


### Design study — consolidating type remapping into one canon surface

Backlog items 2, 4 and 5 are the same problem seen from three angles: type remapping is
spread across **two crates** and, within `windows-rdl`, across **~10 helpers** dispatched by a
long implicit-precedence `if`/`else` chain. This study is the plan of record for making that
manageable. Nothing here is implemented yet.

#### Inventory — every place a faithful type is rewritten

**Layer A — `windows-rdl` (headers → winmd).** All in `clang/cx.rs`, in the `CXType_Typedef` arm of
`Type::to_type` (types/fields/returns) and the parameter path `param_metadata_type`. Precedence is
top-to-bottom:

| # | Rule | Helper (`cx.rs`) | Example | Sites |
|---|------|------------------|---------|-------|
| 1 | Win32 error domain | `error_code_typedef` | `LSTATUS` → `WIN32_ERROR` | all |
| 2 | Fixed-width scalar collapse | `fundamental_scalar` / `collapse_scalar_typedef` | `DWORD` → `u32` | all |
| 3 | Floating collapse | `floating_typedef` | `FLOAT`/`DATE` → `f32`/`f64` | all |
| 4 | Pointer-sized collapse | `pointer_sized_abi` | `ULONG_PTR` → `usize` | all |
| 5 | GUID synonym collapse | `guid_alias` | `IID`/`CLSID` → `GUID` | all |
| 6 | Void-pointer collapse | `void_pointer_alias` | `PVOID`/`LPVOID` → `*mut/*const c_void` | all |
| 7 | String-wrapper normalise | `alias_policy` / `normalize_string_alias` | `LPCWSTR` → `PCWSTR` | all |
| 8 | Pointer-alias collapse | `collapse_pointer_alias_param` | `LPDWORD` → `*mut DWORD` | param |
| 9 | SAL const flip | `apply_sal_constness` | `_In_ LPWSTR` → `PCWSTR` | param |
| 10 | Namespace requalify | `requalify_string_alias` | canonical string in namespaced scrapes | param |

Plus `clang/const.rs` (`makeintresource_macro`; string-alias normalise in `parse_named_cast`/
`parse_nested_cast`) and `clang/typedef.rs` (suppress the redundant alias *definitions* that
rules 6/7 fold away). Definition suppression must always stay paired with the corresponding
reference-site collapse, or a use-site dangles.

**Layer B — `windows-bindgen` (winmd → Rust).** In `types/mod.rs`:

- `Type::remap(namespace, name)` (name table): WinRT/.NET projections (`System.Guid` → `GUID`,
  `Windows.Foundation.HResult` → `HRESULT`, `EventRegistrationToken` → `i64`); Win32 core spellings
  (`GUID`/`HRESULT`/`PSTR`/`PWSTR`/`PCSTR`/`PCWSTR`/`BSTR`/`HSTRING`/`IInspectable`/`IUnknown`/`CHAR`/
  `BOOLEAN`/`BOOL`); and the **D2D → `windows-numerics`** swap (`D2D_MATRIX_3X2_F` → `Matrix3x2`,
  `D2D_POINT_2F`/`D2D_VECTOR_2F` → `Vector2`, `D2D_VECTOR_4F` → `Vector4`, `D3DMATRIX`/
  `D2D_MATRIX_4X4_F` → `Matrix4x4`).
- `Type::to_const_type()` / `to_const_ptr()` (applied in `tables/method_def.rs` and `tables/field.rs`
  from `ConstAttribute` / `ParamAttributes::Out`): re-derives string const-ness (`PSTR` → `PCSTR`,
  `PWSTR` → `PCWSTR`) and mut→const pointer flips — a **second copy** of what RDL rule 9 already did
  for the in-house winmd.

#### Classification — what moves, what stays

Split each rule by *who owns the truth*, not by which layer it currently lives in:

- **Faithfulness / canonicalisation (belongs in RDL, the winmd is the truth).** Rules 1–10 above,
  and bindgen's `to_const_type`/`to_const_ptr`. For the in-house winmd these are already fully
  decided at scrape time; bindgen's copies exist only because the *reference* winmd still needs them.
  They become dead once `tool_package` cuts over (item 7) and the reference winmd is retired.
- **Genuine gen-time projection (stays in bindgen, the winmd deliberately keeps the real type).** The
  `remap` name table: `D2D → numerics`, `HSTRING → String`, `IInspectable → Object`, the WinRT
  system-type projections. The winmd faithfully keeps the C struct / ABI type; the swap to the
  ergonomic Rust type is a projection choice, correct against *both* winmds, and must stay in bindgen.
  (Item 3 — numerics not firing for canvas — is a bug *within* this layer, a namespace-key miss, not
  a candidate to move.)

So the target is not "delete Layer B". It is: **Layer A owns every faithfulness rule as one ordered,
declared pipeline; Layer B keeps only the ergonomic name projections.** The `to_const_*` duplication
is deleted only in lockstep with item 7 (reference-winmd retirement), never before.

#### Structure — one `canon` module in `windows-rdl` *(implemented)*

Rules 1–10 were folded out of the `to_type` `if`/`else` chain into a single `clang/canon.rs` with
**one declared precedence order** and small name-keyed tables (the existing `*_alias`/`*_typedef`
helpers are now private entries of that module). Two entry points, mirroring the two call sites but
with the ordering made explicit and total:

- `resolve_typedef(cursor, parser)` — the universal rules (string normalise, error-code, scalar /
  floating / pointer-sized collapse, `GUID` synonym, generic `void*`) plus the structural-resolution
  fallback, applied at every site. Called from the `CXType_Typedef` arm of `Type::to_type`.
- `param_metadata_type(cursor_ty, annotation, parser)` — the param-only overlay (pointer-alias
  collapse → SAL const-ness → `_z_` promotion → namespace re-qualify), applied after the base type is
  resolved. Called from `parse_params` (`annotation.rs`).

Manageability payoff: a new special case is *one entry at a declared precedence rank* in one file,
with the definition-suppression counterpart (`typedef.rs`) called out by the same rank — instead of
"pick one of ten helpers and splice it into the chain at the right spot, then remember to suppress the
def." The ordering that was load-bearing-but-implicit is now the module's documented contract, and the
ledger rows map 1:1 onto precedence ranks.

#### Item 5 landed here as ledger rule #10 (the one new faithfulness rule)

Rule 7/9 normalises only **named** string aliases (`LPCWSTR` → `PCWSTR`). A **raw** `_In_z_
WCHAR const*` with no alias (e.g. `IDWriteFactory::CreateTextFormat(fontFamilyName …, localeName …)`,
`dwrite.rdl:461`) stayed `*const u16`; the reference winmd promoted it to `PCWSTR` from the `_z_`
(null-terminated) SAL bit, which used to be **parsed but discarded**. Implemented (ledger #10):

1. `null_terminated: bool` on `ParamAnnotation`, set by the five pure `_z_` SAL variants in
   `apply_sal_string` (and the COM bare-token scan).
2. `promote_null_terminated_string` in `param_metadata_type` (after the SAL const flip): when
   `null_terminated` is set **and** the base is a single-level raw char pointer, promote by pointee
   width and direction — `*_ u16` → `PWSTR`/`PCWSTR`, `* i8`/`u8` → `PSTR`/`PCSTR`.

**Non-negotiable gate:** promote only on the `_z_` bit, never on pointee width alone.
`CreateTextLayout(string: *const u16, …)` (`dwrite.rdl:464`) is a **counted** buffer
(`NativeArrayInfo(CountParamIndex=1)`, non-`z`) and stays `*const u16` — the
`crates/tests/libs/clang/input/string_null_terminated.h` fixture pins this contrast. Parameters only
(fields/returns have no SAL direction); a raw `WCHAR const*` struct field stays `*const u16`.

#### Sequencing and risk *(done)*

Item 5 landed first as a self-contained addition, then the fold of rules 1–10 into `canon.rs`. Both
were verified with the round-trip guards — `test_win32_metadata` golden, all 62 `test_clang` fixtures,
and a full `tool_win32` re-scrape byte-compare (the refactor produced a **byte-identical** winmd). The
bindgen `to_const_*` deletion remains **gated on item 7** (reference-winmd retirement) and must not
precede it.
