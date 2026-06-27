use serde::Deserialize;
use windows_rdl::*;

/// Where intermediate RDL/winmd artifacts and the final `Windows.Win32.winmd` are written.
const OUT_DIR: &str = "target/win32";

/// Clang arguments shared by every namespace: parse as C++ so the SDK headers'
/// `extern "C"` blocks, `__declspec`, and SAL annotations are all understood. The
/// target triple is set separately via `.target`; the SDK include directories are
/// added from the `INCLUDE` environment as `-isystem` arguments.
const CLANG_ARGS: [&str; 2] = ["-x", "c++"];
const CLANG_TARGET: &str = "x86_64-pc-windows-msvc";

/// Prelude included ahead of every namespace's headers. Most SDK headers assume the
/// fundamental types (`HANDLE`, `DWORD`, `HWND`, …) are already in scope via
/// `windows.h`; parsing each namespace as a single translation unit with this prelude
/// satisfies those prerequisites. Only the namespace's own headers are emitted — the
/// prelude's declarations are excluded by the header filter.
const PRELUDE: &str = "#include <windows.h>";

/// The orchestration manifest: a small, mechanical description of which SDK headers
/// make up each Win32 namespace. See `win32.toml` for the documented format.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    /// Existing metadata used to resolve cross-namespace type names. Each namespace
    /// excludes itself, so this provides only the *other* namespaces' types.
    reference: String,
    /// The hand-authored Foundation fundamentals seed (`.rdl`), compiled first and
    /// used as the primary reference ahead of `reference`.
    seed: String,
    #[serde(rename = "namespace")]
    namespaces: Vec<Namespace>,
}

/// One Win32 namespace built from its SDK headers.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct Namespace {
    /// Full metadata namespace, e.g. `Windows.Win32.UI.HiDpi`.
    name: String,
    /// SDK header file names (resolved against the `INCLUDE` environment), e.g.
    /// `shellscalingapi.h`. Only declarations from these headers are emitted.
    headers: Vec<String>,
    /// Fallback DLL recorded for imported functions not found in any import library.
    #[serde(default)]
    library: Option<String>,
    /// Import libraries (resolved against the `LIB` environment) read to recover the
    /// faithful function → DLL mapping the headers do not carry.
    #[serde(default)]
    import_libs: Vec<String>,
    /// Extra clang arguments for this namespace (e.g. additional `-D` defines).
    #[serde(default)]
    args: Vec<String>,
    /// Header path suffixes whose declarations should also be emitted (beyond the
    /// main header), for headers that pull their API surface in via `#include`.
    #[serde(default)]
    filters: Vec<String>,
}

fn main() {
    let time = std::time::Instant::now();

    let manifest_path = "crates/tools/win32/src/win32.toml";
    let manifest: Manifest = toml::from_str(
        &std::fs::read_to_string(manifest_path)
            .unwrap_or_else(|e| panic!("failed to read `{manifest_path}`: {e}")),
    )
    .unwrap_or_else(|e| panic!("failed to parse `{manifest_path}`: {e}"));

    let include_dirs = search_dirs("INCLUDE");
    let lib_dirs = search_dirs("LIB");

    // SDK include directories, passed to clang as `-isystem` so `#include <…>` in the
    // prelude and the namespace headers resolve.
    let include_args: Vec<String> = include_dirs
        .iter()
        .flat_map(|dir| ["-isystem".to_string(), dir.clone()])
        .collect();

    std::fs::create_dir_all(OUT_DIR)
        .unwrap_or_else(|e| panic!("failed to create `{OUT_DIR}`: {e}"));

    // The Foundation fundamentals seed is the primary reference: compiled to a winmd
    // and fed ahead of the upstream metadata so BOOL/HRESULT/… resolve to our authored
    // Foundation types. This is the half of bootstrap that scalar-collapse can't scrape.
    let seed_winmd = format!("{OUT_DIR}/Foundation.winmd");
    reader()
        .input(&manifest.seed)
        .output(&seed_winmd)
        .write()
        .unwrap_or_else(|e| panic!("failed to compile seed `{}`: {e}", manifest.seed));

    // Build a single translation unit shared by every namespace: the prelude
    // (windows.h) followed by every namespace's headers. The SDK headers are parsed
    // ONCE; each namespace then selects its own declarations by header filter. This
    // avoids re-parsing the large shared header set per namespace, which dominates the
    // cost of building the full SDK.
    let mut source = String::from(PRELUDE);
    let mut seen_headers = std::collections::HashSet::new();
    for ns in &manifest.namespaces {
        for header in &ns.headers {
            if seen_headers.insert(header.clone()) {
                source.push_str(&format!("\n#include <{header}>"));
            }
        }
    }

    let mut clang = clang();
    clang
        .target(CLANG_TARGET)
        .args(CLANG_ARGS)
        .args(&include_args)
        .input_str(&source);

    // Per-namespace clang args become global in the shared-parse model; collect them.
    for ns in &manifest.namespaces {
        clang.args(&ns.args);
    }

    // Cross-namespace type names resolve against our seed first, then the upstream
    // metadata. Each namespace excludes itself, so it is re-emitted from source.
    clang.input(&seed_winmd);
    clang.input(&manifest.reference);

    // One partition per namespace: its header filters select its declarations, and the
    // import libraries supply the faithful function → DLL mapping.
    let mut partitions = vec![];
    for ns in &manifest.namespaces {
        let leaf = ns.name.rsplit('.').next().unwrap_or(&ns.name);
        println!("  {} -> {OUT_DIR}/{leaf}.rdl", ns.name);

        let mut partition = Partition {
            namespace: ns.name.clone(),
            headers: ns.headers.iter().chain(&ns.filters).cloned().collect(),
            library: ns.library.clone().unwrap_or_default(),
            ..Default::default()
        };

        // Faithful function → DLL mapping: prefer the per-DLL import libraries (so a
        // symbol resolves to its real DLL rather than an `api-ms-win-*` apiset name),
        // falling back to the manifest's `library` for anything not found.
        for lib in &ns.import_libs {
            partition
                .import_library(&resolve(lib, &lib_dirs, "import library", "LIB"))
                .unwrap_or_else(|e| panic!("failed to read import library `{lib}`: {e}"));
        }

        partitions.push(partition);
    }

    // Parse once, emit every namespace's RDL.
    clang
        .write_partition(&partitions, OUT_DIR)
        .unwrap_or_else(|e| panic!("failed to generate partitions: {e}"));

    let rdl_paths: Vec<String> = manifest
        .namespaces
        .iter()
        .map(|ns| {
            let leaf = ns.name.rsplit('.').next().unwrap_or(&ns.name);
            format!("{OUT_DIR}/{leaf}.rdl")
        })
        .collect();

    // Merge every generated namespace with the reference metadata into one winmd.
    let winmd = format!("{OUT_DIR}/Windows.Win32.winmd");
    reader()
        .inputs(&rdl_paths)
        .input(&manifest.reference)
        .output(&winmd)
        .write()
        .unwrap_or_else(|e| panic!("failed to merge into `{winmd}`: {e}"));

    println!("Wrote {winmd} ({} namespace(s))", manifest.namespaces.len());
    println!("Finished in {:.2}s", time.elapsed().as_secs_f32());
}

/// Splits a search-path environment variable (`INCLUDE`/`LIB`) into directories.
fn search_dirs(var: &str) -> Vec<String> {
    std::env::var(var)
        .unwrap_or_else(|_| panic!("`{var}` is not set; run from a Visual Studio developer prompt"))
        .split(';')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Resolves a bare file name against a set of search directories, returning the first
/// match with forward slashes (libclang/RDL paths are normalized to `/`).
fn resolve(name: &str, dirs: &[String], kind: &str, var: &str) -> String {
    for dir in dirs {
        let candidate = std::path::Path::new(dir).join(name);
        if candidate.is_file() {
            return candidate.to_string_lossy().replace('\\', "/");
        }
    }
    panic!("{kind} `{name}` not found in any `{var}` directory");
}
