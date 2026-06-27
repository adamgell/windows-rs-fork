#![allow(non_upper_case_globals)]

use super::*;
mod cx;
use cx::*;
use windows_metadata as metadata;
mod r#enum;
use r#enum::*;
mod item;
use item::*;
mod r#struct;
use r#struct::*;
mod collector;
use collector::*;
use field::*;
mod annotation;
mod field;
use annotation::*;
mod typedef;
use typedef::*;
mod callback;
use callback::*;
mod r#fn;
use r#fn::*;
mod r#const;
use r#const::*;
mod interface;
use interface::*;

/// Shared parse context that is threaded through all `parse` methods in the
/// clang module, eliminating the need to pass a fixed set of parameters
/// (`namespace`, `library`, `ref_map`, `tag_rename`, `tu`) individually to
/// every call.
///
/// `pending_typedefs` and `pending_macros` accumulate side-effects during the
/// main AST walk and are consumed by [`Clang::process_tu`] after the walk
/// completes.
pub struct Parser<'a> {
    pub namespace: &'a str,
    /// When `Some(root)`, the parser is in **per-header** mode: cross-type
    /// references resolve to the *defining header* of the referenced declaration
    /// (`<root>.<HeaderStem>`) instead of consulting [`ref_map`](Self::ref_map),
    /// and every declaration is emitted into its own header partition. This is the
    /// faithful, source-expressed partitioning that replaces editorial namespaces.
    pub header_root: Option<&'a str>,
    pub library: &'a str,
    /// Per-symbol DLL overrides recovered from the SDK import libraries; a
    /// function whose name is present here is stamped with that DLL instead of
    /// the fallback [`library`](Self::library).
    pub libraries: &'a HashMap<String, String>,
    pub ref_map: &'a HashMap<String, String>,
    /// Per-header mode only: a global map of every declaration's emitted name to
    /// its defining-header namespace, used to resolve *token-based* const casts
    /// (`#define INVALID_ATOM ((ATOM)0)`) whose type is only a spelled name with no
    /// clang cursor to route via [`header_root`](Self::header_root). `None` in
    /// legacy mode (const casts then resolve via [`ref_map`](Self::ref_map)).
    pub header_names: Option<&'a HashMap<String, String>>,
    pub tag_rename: HashMap<String, String>,
    pub tu: &'a TranslationUnit,
    pub pending_typedefs: Vec<Cursor>,
    pub pending_macros: Vec<String>,
    /// Per-header mode only: `(namespace, name)` pairs for incomplete record types
    /// that are referenced through a pointer but never defined anywhere in the
    /// translation unit (e.g. the CRT's `struct __crt_locale_data`). Drained after
    /// the pass to emit opaque empty structs so those references resolve.
    pub pending_opaque: Vec<(String, String)>,
    /// Enum names for which `DEFINE_ENUM_FLAG_OPERATORS(X)` was seen.
    pub flag_enums: HashSet<String>,
    /// IID variables: maps interface name → UUID string (e.g. `"IFoo"` → `"23170f69-40c1-278a-0000-000300010000"`).
    /// Populated from `extern "C" const GUID IID_XXX = { ... };` variable declarations.
    pub iid_vars: HashMap<String, String>,
    /// Object-like macro definitions, mapping each macro name to the spellings of
    /// its replacement-list tokens.  Used to resolve calling-convention macros
    /// (e.g. `WINAPI` → `__stdcall`) back to the underlying compiler keyword,
    /// transitively, regardless of which header defined them.
    pub macro_defs: HashMap<String, Vec<String>>,
}

/// Per-namespace parameters for a single emission pass over a parsed translation
/// unit. The same parsed TU can be walked once per namespace with a different spec,
/// so a large shared header set (`windows.h` + every API header) is parsed only once
/// and each namespace selects its own declarations via [`filter`](Self::filter).
struct NamespaceSpec<'a> {
    namespace: &'a str,
    library: &'a str,
    libraries: &'a HashMap<String, String>,
    filter: &'a [String],
    claims: &'a [String],
}

impl<'a> Parser<'a> {
    fn new(
        namespace: &'a str,
        library: &'a str,
        libraries: &'a HashMap<String, String>,
        ref_map: &'a HashMap<String, String>,
        tag_rename: HashMap<String, String>,
        tu: &'a TranslationUnit,
    ) -> Self {
        Self {
            namespace,
            header_root: None,
            library,
            libraries,
            ref_map,
            header_names: None,
            tag_rename,
            tu,
            pending_typedefs: vec![],
            pending_macros: vec![],
            pending_opaque: vec![],
            flag_enums: HashSet::new(),
            iid_vars: HashMap::new(),
            macro_defs: collect_macro_defs(tu),
        }
    }

    /// Process a single cursor: insert the corresponding [`Item`] into
    /// `collector` or record the name in `pending_macros` for the second-pass
    /// evaluator.  `extern_c` is `true` when the cursor was found inside an
    /// `extern "C" { }` block (relevant only for function declarations).
    fn process_cursor(
        &mut self,
        child: Cursor,
        collector: &mut Collector,
        extern_c: bool,
    ) -> Result<(), Error> {
        match child.kind() {
            CXCursor_StructDecl if child.is_definition() => {
                // Recursively lift any named or anonymous nested struct/union
                // declarations to the collector before processing the outer struct
                // so that field type references to those nested types are already
                // registered.
                self.process_nested_types(child, collector, extern_c)?;
                let tag_name = child.name();
                // Resolve the effective public name via the tag→typedef rename map.
                // For anonymous types the spelling is empty; use location_id instead.
                let name = if is_anonymous_name(&tag_name) {
                    self.tag_rename
                        .get(&child.location_id())
                        .cloned()
                        .unwrap_or(tag_name)
                } else {
                    self.tag_rename.get(&tag_name).cloned().unwrap_or(tag_name)
                };
                // Skip anonymous types that were not given a synthetic name (e.g.
                // an anonymous struct that is not nested inside any named type).
                if is_anonymous_name(&name) {
                    // nothing to emit
                } else if child.has_pure_virtual_methods() || child.extract_uuid(self.tu).is_some()
                {
                    if !self.ref_map.contains_key(&name) {
                        collector.insert(Item::Interface(Interface::parse(child, self)?));
                    }
                } else if !self.ref_map.contains_key(&name) {
                    collector.insert(Item::Struct(Struct::parse(child, self, false)?));
                }
            }
            // A struct/union that is only ever forward-declared, with no definition
            // anywhere in the translation unit, is a genuinely opaque type referenced
            // through a pointer (e.g. `struct NDR_ALLOC_ALL_NODES_CONTEXT;`). Emit it as
            // an empty struct so those pointer references resolve. Handle tags (`<name>__`)
            // are excluded — they back the DECLARE_HANDLE idiom and emit as `*mut void`.
            CXCursor_StructDecl | CXCursor_UnionDecl
                if !child.is_definition() && !child.has_definition() =>
            {
                let tag_name = child.name();
                if !is_anonymous_name(&tag_name) && !tag_name.ends_with("__") {
                    let name = self.tag_rename.get(&tag_name).cloned().unwrap_or(tag_name);
                    // Only fill a genuine gap: never clobber a real definition that another
                    // tag may alias to the same public name (e.g. propidlbase.h's two
                    // `#ifdef`'d `PROPVARIANT` typedefs, one of which is never defined).
                    if !self.ref_map.contains_key(&name) && !collector.contains_key(&name) {
                        collector.insert(Item::Struct(Struct::opaque(&name)));
                    }
                }
            }
            CXCursor_UnionDecl if child.is_definition() => {
                // Recursively lift any named or anonymous nested struct/union
                // declarations to the collector before processing the outer union.
                self.process_nested_types(child, collector, extern_c)?;
                let tag_name = child.name();
                let name = if is_anonymous_name(&tag_name) {
                    self.tag_rename
                        .get(&child.location_id())
                        .cloned()
                        .unwrap_or(tag_name)
                } else {
                    self.tag_rename.get(&tag_name).cloned().unwrap_or(tag_name)
                };
                if !is_anonymous_name(&name) && !self.ref_map.contains_key(&name) {
                    collector.insert(Item::Struct(Struct::parse(child, self, true)?));
                }
            }
            CXCursor_ClassDecl
                if child.is_definition()
                    && (child.has_pure_virtual_methods()
                        || child.extract_uuid(self.tu).is_some()) =>
            {
                let tag_name = child.name();
                let name = self.tag_rename.get(&tag_name).cloned().unwrap_or(tag_name);
                if !self.ref_map.contains_key(&name) {
                    collector.insert(Item::Interface(Interface::parse(child, self)?));
                }
            }
            // A C++ class that is only forward-declared (no body `{}`) but carries a
            // `__declspec(uuid("..."))` attribute should be emitted as a GUID constant.
            // This handles the MIDL pattern for COM server activation CLSIDs, e.g.:
            //   class DECLSPEC_UUID("e6756135-...") DiaSource;
            // Only emit when no definition for the class exists anywhere in the TU,
            // to avoid adding a GUID constant for a class that is separately defined.
            CXCursor_ClassDecl if !child.is_definition() && !child.has_definition() => {
                if let Some(uuid) = child.extract_uuid(self.tu) {
                    let tag_name = child.name();
                    let name = self.tag_rename.get(&tag_name).cloned().unwrap_or(tag_name);
                    if !name.is_empty() && !self.ref_map.contains_key(&name) {
                        collector.insert(Item::GuidConst(GuidConst { name, uuid }));
                    }
                }
            }
            CXCursor_EnumDecl if child.is_definition() => {
                let mut e = Enum::parse(child)?;
                // Use the public typedef alias if one exists (e.g. `_EXCEPTION_DISPOSITION`
                // → `EXCEPTION_DISPOSITION`), matching how references and structs resolve
                // the name. Without this the enum definition would keep its internal tag
                // while every reference uses the alias, leaving a dangling type.
                if !is_anonymous_name(&e.name) {
                    if let Some(alias) = self.tag_rename.get(&e.name) {
                        e.name.clone_from(alias);
                    }
                }
                if is_anonymous_name(&e.name) || is_midl_anonymous_enum_name(&e.name) {
                    // Unnamed enums (libclang spelling like "(unnamed enum at file.h:6:1)")
                    // and MIDL-synthesised names like `__MIDL___MIDL_itf_<...>` are emitted
                    // as top-level RDL constants rather than a named enum type.
                    for (name, value) in e.variants {
                        let const_value = enum_variant_value(e.repr, value);
                        collector.insert(Item::Const(Const {
                            name,
                            value: const_value,
                        }));
                    }
                } else if !self.ref_map.contains_key(&e.name) {
                    // If DEFINE_ENUM_FLAG_OPERATORS was seen before the enum
                    // definition (unusual but possible), mark it now.
                    if self.flag_enums.contains(&e.name) {
                        e.flags = true;
                    }
                    collector.insert(Item::Enum(e));
                }
            }
            CXCursor_TypedefDecl if child.is_definition() => {
                let name = child.name();
                if !self.ref_map.contains_key(&name) {
                    if let Some(cb) = Callback::parse(child, self)? {
                        collector.insert(Item::Callback(cb));
                    } else if let Some(td) = Typedef::parse(child, self)? {
                        collector.insert(Item::Typedef(td));
                    }
                }
            }
            CXCursor_FunctionDecl if !child.is_definition() => {
                collector.insert(Item::Fn(Fn::parse(child, self, extern_c)?));
            }
            // An `extern "C"` / `extern "C++"` block. MIDL-generated headers wrap all
            // declarations this way, and these blocks may be nested. Items from
            // transitively included headers are filtered out by the ref_map check.
            CXCursor_LinkageSpec => {
                for inner in child.children() {
                    let inner_extern_c = inner.language() == CXLanguage_C;
                    self.process_cursor(inner, collector, inner_extern_c)?;
                }
            }
            CXCursor_MacroDefinition => {
                if let Some(c) = Const::parse(child, self)? {
                    collector.insert(Item::Const(c));
                } else if !child.is_macro_builtin()
                    && !child.is_macro_function_like()
                    && !child.name().is_empty()
                    && !child.name().starts_with('_')
                {
                    // Skip macros whose body contains keyword or string-literal tokens.
                    // Such macros (e.g. `#define EXTERN_C extern "C"`) are not integer
                    // constant expressions and the evaluator would emit bogus zero
                    // constants for them.
                    let tokens = self.tu.tokenize(child.extent());
                    let body_has_keyword = tokens
                        .iter()
                        .skip(1) // first token is the macro name
                        .any(|(kind, _)| *kind == CXToken_Keyword);
                    let body_has_string_literal = tokens.iter().skip(1).any(|(kind, spelling)| {
                        *kind == CXToken_Literal
                            && (spelling.starts_with('"') || spelling.starts_with("L\""))
                    });
                    if !body_has_keyword && !body_has_string_literal {
                        // The token parser returned None for a candidate
                        // object-like macro.  Defer to the batch evaluator.
                        self.pending_macros.push(child.name());
                    }
                }
            }
            // Detect DEFINE_ENUM_FLAG_OPERATORS(EnumName) macro invocations.
            // These mark an enum as a bitfield flags type, which causes `#[flags]`
            // to be emitted in the RDL output for that enum.
            CXCursor_MacroExpansion if child.name() == "DEFINE_ENUM_FLAG_OPERATORS" => {
                // Tokenize the invocation to extract the enum name argument.
                // Expected token sequence:
                //   [0] DEFINE_ENUM_FLAG_OPERATORS  (identifier, the macro name)
                //   [1] (                            (punctuation)
                //   [2] EnumName                    (identifier, the argument)
                //   [3] )                            (punctuation)
                let tokens = self.tu.tokenize(child.extent());
                if let [
                    _,
                    (CXToken_Punctuation, lp),
                    (CXToken_Identifier, enum_name),
                    ..,
                ] = tokens.as_slice()
                {
                    if lp == "(" {
                        let enum_name = enum_name.clone();
                        // Mark the enum in the collector if already inserted.
                        collector.mark_flags(&enum_name);
                        // Also record for the case where the enum definition
                        // comes after the macro invocation.
                        self.flag_enums.insert(enum_name);
                    }
                }
            }
            // Detect `extern "C" const GUID IID_XXX = { ... };` variable declarations.
            // These associate a GUID with an interface whose C++ declaration does not
            // carry `__declspec(uuid("..."))` (e.g. the 7zip SDK pattern).
            CXCursor_VarDecl => {
                let name = child.name();
                if let Some(iface_name) = name.strip_prefix("IID_") {
                    if is_guid_type(&child.ty()) {
                        if let Some(uuid) = parse_guid_initializer_ast(&child) {
                            self.iid_vars.insert(iface_name.to_string(), uuid);
                        } else {
                            // Fallback to token-based parsing for simple cases
                            // where the AST shape doesn't match (e.g. no init-list children).
                            let tokens =
                                self.tu.tokenize(self.tu.to_expansion_range(child.extent()));
                            if let Some(uuid) = parse_guid_initializer_tokens(&tokens) {
                                self.iid_vars.insert(iface_name.to_string(), uuid);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Iterate the direct children of `parent` and call [`process_cursor`] for
    /// every `CXCursor_StructDecl` or `CXCursor_UnionDecl` definition found
    /// there, whether named or anonymous.
    ///
    /// This lifts nested struct/union type declarations — i.e. structs or
    /// unions declared *inside* another struct or union body — into the
    /// top-level collector before the outer type is processed.  Without this
    /// step the outer struct's field types would reference names that have
    /// never been added to the collector, producing dangling type references.
    ///
    /// The recursion naturally handles arbitrary nesting depth: processing
    /// a nested struct will in turn call this function for *its* children,
    /// so `struct A { struct B { struct C { ... } c; } b; };` is handled
    /// correctly by emitting `C`, then `B`, then `A` into the collector.
    fn process_nested_types(
        &mut self,
        parent: Cursor,
        collector: &mut Collector,
        extern_c: bool,
    ) -> Result<(), Error> {
        for nested in parent.children() {
            if (nested.kind() == CXCursor_StructDecl || nested.kind() == CXCursor_UnionDecl)
                && nested.is_definition()
            {
                self.process_cursor(nested, collector, extern_c)?;
            }
        }
        Ok(())
    }
}

#[derive(Default)]
/// Builder that generates RDL from C/C++ headers using libclang.
pub struct Clang {
    input: Vec<String>,
    input_str: Vec<String>,
    output: String,
    namespace: String,
    args: Vec<String>,
    library: String,
    /// Per-symbol DLL overrides recovered from the SDK import libraries: maps an
    /// exported function name to the DLL that exports it. A function found here
    /// is stamped with that DLL; any other function falls back to [`library`].
    libraries: HashMap<String, String>,
    filter: Vec<String>,
    /// Type names this namespace *claims* — declarations that live in a shared
    /// prelude header (e.g. `HMONITOR` in `windef.h`) which no namespace header
    /// references, but which the manifest assigns to this namespace. They are
    /// emitted into the namespace even though the header filter would not select
    /// them, giving shared-header types a faithful in-house owner.
    claims: Vec<String>,
    target: Option<String>,
}

impl Clang {
    /// Creates a new builder with default options.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an input header (`.h`) or `.winmd` file or directory.
    pub fn input(&mut self, input: &str) -> &mut Self {
        self.input.push(input.to_string());
        self
    }

    /// Adds multiple input headers or `.winmd` files.
    pub fn inputs<I, S>(&mut self, inputs: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for input in inputs {
            self.input.push(input.as_ref().to_string());
        }
        self
    }

    /// Adds inline source text to compile instead of a file on disk.
    pub fn input_str(&mut self, input: &str) -> &mut Self {
        self.input_str.push(input.to_string());
        self
    }

    /// Sets the output `.rdl` file path.
    pub fn output(&mut self, output: &str) -> &mut Self {
        self.output = output.to_string();
        self
    }

    /// Sets the namespace for the generated types.
    pub fn namespace(&mut self, namespace: &str) -> &mut Self {
        self.namespace = namespace.to_string();
        self
    }

    /// Sets the library name recorded for imported functions.
    pub fn library(&mut self, library: &str) -> &mut Self {
        self.library = library.to_string();
        self
    }

    /// Adds a symbol → DLL mapping that overrides the fallback [`library`] for
    /// matching functions.
    ///
    /// This is the faithful function → DLL truth headers do not carry; build the
    /// map from the SDK import libraries with [`import_library`] (or feed one
    /// directly), preferring the per-DLL libraries (`kernel32.lib`) over the
    /// umbrella/apiset libraries so symbols resolve to their real DLL rather
    /// than an `api-ms-win-*` apiset name.
    ///
    /// [`library`]: Self::library
    /// [`import_library`]: Self::import_library
    pub fn libraries<I, K, V>(&mut self, libraries: I) -> &mut Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        self.libraries
            .extend(libraries.into_iter().map(|(k, v)| (k.into(), v.into())));
        self
    }

    /// Reads a COFF import library (`.lib`) and adds every symbol → DLL mapping
    /// it declares, so functions are stamped with the DLL that actually exports
    /// them. Existing mappings win, so earlier (more specific) libraries take
    /// precedence over later ones.
    pub fn import_library(&mut self, path: &str) -> Result<&mut Self, Error> {
        extend_libraries(&mut self.libraries, path)?;
        Ok(self)
    }

    /// Adds a header path suffix to the inclusion filter.
    ///
    /// When one or more filters are set, only declarations from headers whose
    /// path ends with a registered suffix are emitted into the output RDL
    /// (in addition to declarations from the main input file, which are always
    /// included).  This is useful when [`input_str`][Self::input_str] is used
    /// with `#include` directives that pull in both dependency headers (whose
    /// types should not appear in the output) and API headers (whose types
    /// should).
    ///
    /// Matching is done by path suffix after normalizing directory separators
    /// to `/`, so `.filter("api1.h")` matches any file whose path ends with
    /// `api1.h` and `.filter("vendor/foo/helpers.h")` can be used to
    /// disambiguate when multiple files share the same base name.
    pub fn filter(&mut self, filter: &str) -> &mut Self {
        self.filter.push(filter.to_string());
        self
    }

    /// Adds multiple header path suffixes to the inclusion filter.
    pub fn filters<I, S>(&mut self, filters: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for filter in filters {
            self.filter.push(filter.as_ref().to_string());
        }
        self
    }

    /// Adds a type name to this run's *claim* list — a shared-header declaration
    /// (e.g. `HMONITOR`) the namespace owns even though no namespace header
    /// references it and the filter would not select it. See [`claims`](Clang::claims).
    pub fn claim(&mut self, claim: &str) -> &mut Self {
        self.claims.push(claim.to_string());
        self
    }

    /// Adds multiple claimed type names. See [`claim`](Clang::claim).
    pub fn claims<I, S>(&mut self, claims: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for claim in claims {
            self.claims.push(claim.as_ref().to_string());
        }
        self
    }

    /// Add a single compiler argument to pass to libclang.
    pub fn arg<S: AsRef<str>>(&mut self, arg: S) -> &mut Self {
        self.args.push(arg.as_ref().to_string());
        self
    }

    /// Adds multiple compiler arguments to pass to libclang.
    pub fn args<I>(&mut self, args: I) -> &mut Self
    where
        I: IntoIterator,
        I::Item: AsRef<str>,
    {
        for arg in args {
            self.args.push(arg.as_ref().to_string());
        }
        self
    }

    /// Sets the target triple used for all clang invocations, e.g.
    /// `"x86_64-pc-windows-msvc"`, `"i686-pc-windows-msvc"`, or
    /// `"aarch64-pc-windows-msvc"`.
    ///
    /// This is equivalent to passing `--target=<triple>` as the first argument
    /// via [`arg`][Self::arg], but is cleaner for per-arch builds.
    pub fn target(&mut self, target: &str) -> &mut Self {
        self.target = Some(target.to_string());
        self
    }

    /// Returns the version string reported by the loaded libclang, e.g.
    /// `"clang version 18.1.0 (...)"`.  Loads libclang on first call.
    pub fn version() -> Result<String, Error> {
        let lib = Library::new()?;
        Ok(lib.version())
    }

    /// Generates the RDL and writes it to the configured output.
    pub fn write(&self) -> Result<(), Error> {
        let reference = self.load_reference()?;
        let spec = NamespaceSpec {
            namespace: &self.namespace,
            library: &self.library,
            libraries: &self.libraries,
            filter: &self.filter,
            claims: &self.claims,
        };
        let rdl = self.parse_and_emit(&reference, std::slice::from_ref(&spec))?;
        write_to_file(&self.output, formatter::format(&rdl[0]))?;
        Ok(())
    }

    /// Generates RDL for several namespaces from a single shared parse, writing one
    /// `<leaf>.rdl` per partition into `output_dir`.
    ///
    /// The headers are parsed **once** (the `Clang` builder's `input`/`input_str` is the
    /// shared translation unit — typically a `windows.h` prelude plus every API header),
    /// then each [`Partition`] selects its own declarations by header filter and is
    /// emitted into its namespace. This avoids re-parsing the large shared header set
    /// per namespace, which dominates the cost of building the full SDK.
    pub fn write_partition(&self, partitions: &[Partition], output_dir: &str) -> Result<(), Error> {
        let reference = self.load_reference()?;
        let specs: Vec<NamespaceSpec<'_>> = partitions
            .iter()
            .map(|p| NamespaceSpec {
                namespace: &p.namespace,
                library: &p.library,
                libraries: &p.libraries,
                filter: &p.headers,
                claims: &p.claims,
            })
            .collect();

        let rdls = self.parse_and_emit(&reference, &specs)?;

        for (partition, rdl) in partitions.iter().zip(rdls) {
            let leaf = partition
                .namespace
                .rsplit('.')
                .next()
                .unwrap_or(&partition.namespace);
            write_to_file(&format!("{output_dir}/{leaf}.rdl"), formatter::format(&rdl))?;
        }

        Ok(())
    }

    /// Generates RDL partitioned by each declaration's **defining header**, writing one
    /// `<HeaderStem>.rdl` per emitted header into `output_dir`.
    ///
    /// `partitions` is an allowlist of partition leaf names (header stems, e.g.
    /// `["Wingdi", "Tlhelp32"]`); only those headers are *emitted*, while cross-header
    /// references still resolve globally to any header's partition. An empty allowlist
    /// emits every defining header in the parse — faithful but only viable for small,
    /// self-contained inputs, since the full `windows.h` closure spans the whole SDK
    /// (and surfaces declarations the type converter does not yet handle).
    ///
    /// This is the faithful, source-expressed partitioning that replaces editorial
    /// namespaces: the headers are parsed once, every emitted declaration is routed to
    /// the partition of the header that defines it (`<root>.<HeaderStem>`), and
    /// cross-header type references resolve to the referenced declaration's own
    /// defining header. No reference winmd, claims, or two-pass ownership table is
    /// involved — ownership and resolution both come from the clang cursor location.
    pub fn write_by_header(
        &self,
        root: &str,
        partitions: &[&str],
        output_dir: &str,
    ) -> Result<(), Error> {
        let allow: HashSet<&str> = partitions.iter().copied().collect();
        let outputs = self.parse_and_emit_by_header(root, &allow)?;
        for (namespace, rdl) in outputs {
            // The partition module keeps the capitalized header stem (e.g. `Windef`),
            // but the file on disk is lowercased to match the source header name
            // (`windef.rdl`).
            let leaf = namespace
                .rsplit('.')
                .next()
                .unwrap_or(&namespace)
                .to_lowercase();
            write_to_file(&format!("{output_dir}/{leaf}.rdl"), formatter::format(&rdl))?;
        }
        Ok(())
    }

    /// Parses the configured headers once and emits one RDL string per emitted
    /// defining header, keyed by the partition namespace (`<root>.<HeaderStem>`).
    fn parse_and_emit_by_header(
        &self,
        root: &str,
        allow: &HashSet<&str>,
    ) -> Result<BTreeMap<String, String>, Error> {
        let (h_paths, _) = expand_input_paths(&self.input, "h", "winmd")?;

        let _library = Library::new()?;
        let index = Index::new()?;

        let target_arg: Option<String> = self.target.as_ref().map(|t| format!("--target={t}"));
        let args: Vec<&str> = target_arg
            .iter()
            .map(String::as_str)
            .chain(self.args.iter().map(String::as_str))
            .collect();

        let mut h_tus = vec![];
        for input in &h_paths {
            h_tus.push((input.as_str(), index.parse(input, &args)?));
        }
        let mut str_tus = vec![];
        for content in &self.input_str {
            str_tus.push((
                content.as_str(),
                index.parse_unsaved(
                    ".h",
                    content,
                    &args,
                    CXTranslationUnit_DetailedPreprocessingRecord,
                )?,
            ));
        }

        let mut collectors: BTreeMap<String, Collector> = BTreeMap::new();

        for (input, tu) in &h_tus {
            self.process_tu_by_header(
                tu,
                root,
                allow,
                &mut collectors,
                MacroEval {
                    source: MacroSource::File(input),
                    index: &index,
                    args: &args,
                },
            )?;
        }
        for (content, tu) in &str_tus {
            self.process_tu_by_header(
                tu,
                root,
                allow,
                &mut collectors,
                MacroEval {
                    source: MacroSource::Str(content),
                    index: &index,
                    args: &args,
                },
            )?;
        }

        let mut outputs = BTreeMap::new();
        for (namespace, collector) in &collectors {
            outputs.insert(namespace.clone(), emit_module(namespace, collector)?);
        }
        Ok(outputs)
    }

    /// Walk a parsed translation unit once, routing every top-level declaration to
    /// the collector of its defining-header partition. Unlike [`process_tu`], there
    /// is no header filter (every declaration is emitted, in its own partition) and
    /// no `ref_map` suppression — resolution is by defining header, threaded through
    /// [`Parser::header_root`].
    fn process_tu_by_header(
        &self,
        tu: &TranslationUnit,
        root: &str,
        allow: &HashSet<&str>,
        collectors: &mut BTreeMap<String, Collector>,
        eval: MacroEval<'_>,
    ) -> Result<(), Error> {
        for diag in tu.diagnostics() {
            if diag.is_err() {
                return Err(Error::new(
                    &diag.message,
                    &diag.file_name,
                    diag.line.try_into().unwrap(),
                    (diag.column - 1).try_into().unwrap(),
                ));
            }
        }

        let mut tag_rename = build_tag_rename_map(tu);
        assign_nested_names(tu, &mut tag_rename);

        // Group the top-level cursors by their defining-header partition. `extern "C"`
        // linkage blocks are flattened: a single `extern "C" { … }` opened in one header
        // can wrap declarations pulled in (via `#include`) from many other headers, so
        // each enclosed declaration is routed by *its own* defining header rather than the
        // block's. Handle-tag structs (`<name>__`, the DECLARE_HANDLE idiom) are dropped:
        // they carry no payload and the handle typedef itself emits an opaque `*mut void`.
        // When an allowlist is given, only those partitions are emitted (and only their
        // declarations are converted) — references to other headers still resolve.
        let mut decls = Vec::new();
        flatten_decls(tu.cursor(), false, &mut decls);

        let mut buckets: BTreeMap<String, Vec<(Cursor, bool)>> = BTreeMap::new();
        // Global name → defining-header namespace map for resolving token-based const
        // casts (`((ATOM)0)`). Built across *all* declarations (not just the allowed
        // partitions) so a const in one header can name a type defined in another.
        let mut header_names: HashMap<String, String> = HashMap::new();
        for (child, extern_c) in decls {
            if is_handle_tag_struct(&child) {
                continue;
            }
            if let Some(namespace) = header_namespace_of(&child, root) {
                let name = child.name();
                if !name.is_empty() {
                    header_names
                        .entry(name)
                        .or_insert_with(|| namespace.clone());
                }
                if !allow.is_empty() {
                    let leaf = namespace.rsplit('.').next().unwrap_or(&namespace);
                    if !allow.contains(leaf) {
                        continue;
                    }
                }
                buckets
                    .entry(namespace)
                    .or_default()
                    .push((child, extern_c));
            }
        }

        let empty_ref: HashMap<String, String> = HashMap::new();
        let mut all_opaque: Vec<(String, String)> = vec![];

        for (namespace, cursors) in buckets {
            let collector = collectors.entry(namespace.clone()).or_default();
            let mut parser = Parser::new(
                &namespace,
                &self.library,
                &self.libraries,
                &empty_ref,
                tag_rename.clone(),
                tu,
            );
            parser.header_root = Some(root);
            parser.header_names = Some(&header_names);

            for (child, extern_c) in cursors {
                parser.process_cursor(child, collector, extern_c)?;
            }

            let pending = std::mem::take(&mut parser.pending_macros);
            if !pending.is_empty() {
                let consts = match eval.source {
                    MacroSource::File(input) => {
                        Const::evaluate_macros(input, &pending, eval.index, eval.args)?
                    }
                    MacroSource::Str(content) => {
                        Const::evaluate_macros_str(content, &pending, eval.index, eval.args)?
                    }
                };
                for c in consts {
                    collector.insert(Item::Const(c));
                }
            }

            collector.apply_iid_vars(&parser.iid_vars);
            for entry in std::mem::take(&mut parser.pending_opaque) {
                all_opaque.push(entry);
            }
        }

        // Emit opaque empty structs for incomplete record types that were referenced
        // through a pointer but never defined anywhere in the translation unit. They
        // are added after all partitions are populated so a real definition (in any
        // partition) always wins over the opaque placeholder.
        for (namespace, name) in all_opaque {
            let collector = collectors.entry(namespace).or_default();
            if !collector.contains_key(&name) {
                collector.insert(Item::Struct(Struct::opaque(&name)));
            }
        }

        Ok(())
    }

    /// Loads the `.winmd` reference inputs into an index used to resolve
    /// cross-namespace type names.
    fn load_reference(&self) -> Result<metadata::reader::Index, Error> {
        let (_, winmd_paths) = expand_input_paths(&self.input, "h", "winmd")?;

        let mut winmd_files = vec![];
        for file_name in &winmd_paths {
            winmd_files.push(
                metadata::reader::File::read(file_name)
                    .ok_or_else(|| Error::new("invalid input", file_name, 0, 0))?,
            );
        }

        Ok(metadata::reader::Index::new(winmd_files))
    }

    /// Parses the configured headers once and emits one RDL string per spec.
    ///
    /// The translation units are parsed a single time and reused across every spec; each
    /// spec walks the cached TUs with its own header filter and reference map, so the
    /// shared `windows.h` prelude is never re-parsed.
    fn parse_and_emit(
        &self,
        reference: &metadata::reader::Index,
        specs: &[NamespaceSpec<'_>],
    ) -> Result<Vec<String>, Error> {
        let (h_paths, _) = expand_input_paths(&self.input, "h", "winmd")?;

        let _library = Library::new()?;
        let index = Index::new()?;

        // Build the effective args list: optional --target= first, then user args.
        let target_arg: Option<String> = self.target.as_ref().map(|t| format!("--target={t}"));
        let args: Vec<&str> = target_arg
            .iter()
            .map(String::as_str)
            .chain(self.args.iter().map(String::as_str))
            .collect();

        // Parse every input once; the resulting translation units are reused for all specs.
        let mut h_tus = vec![];
        for input in &h_paths {
            h_tus.push((input.as_str(), index.parse(input, &args)?));
        }
        let mut str_tus = vec![];
        for content in &self.input_str {
            str_tus.push((
                content.as_str(),
                index.parse_unsaved(
                    ".h",
                    content,
                    &args,
                    CXTranslationUnit_DetailedPreprocessingRecord,
                )?,
            ));
        }

        // Pass 1 — discover ownership. Walk the cached TUs once per spec with the
        // upstream-only reference to learn which *type* names each namespace emits,
        // building a global in-house `name → namespace` table. The expensive macro
        // re-evaluation is skipped here: it only yields `const`s, which are never the
        // target of a cross-namespace *type* reference, so it is not needed to know
        // ownership.
        //
        // A name emitted by more than one namespace is a namespace-local typedef
        // artifact (e.g. the pointer aliases `LPVOID`/`LPWORD` that every namespace
        // re-emits), not an authoritative cross-namespace owner — those must keep
        // resolving locally, so a conflicting name is dropped from the table (`None`).
        let mut owners: HashMap<String, Option<String>> = HashMap::new();
        for spec in specs {
            let ref_map = build_ref_map(reference, spec.namespace);
            let mut collector = Collector::new();
            for (_, tu) in &h_tus {
                self.process_tu(tu, &mut collector, &ref_map, spec)?;
            }
            for (_, tu) in &str_tus {
                self.process_tu(tu, &mut collector, &ref_map, spec)?;
            }
            for name in collector.keys() {
                owners
                    .entry(name.clone())
                    .and_modify(|owner| {
                        if owner.as_deref() != Some(spec.namespace) {
                            *owner = None;
                        }
                    })
                    .or_insert_with(|| Some(spec.namespace.to_string()));
            }
        }
        let in_house: HashMap<String, String> = owners
            .into_iter()
            .filter_map(|(name, owner)| owner.map(|ns| (name, ns)))
            .collect();

        // Pass 2 — emit. Resolve cross-namespace references against the in-house table
        // first (upstream as fallback for names not yet built in-house) and run the full
        // macro evaluation. Where upstream and in-house agree the output is unchanged;
        // the table is what lets resolution survive once the upstream reference is dropped.
        let mut outputs = Vec::with_capacity(specs.len());

        for spec in specs {
            let ref_map = build_resolution_map(reference, &in_house, spec.namespace);
            let mut collector = Collector::new();

            for (input, tu) in &h_tus {
                let pending = self.process_tu(tu, &mut collector, &ref_map, spec)?;
                for c in Const::evaluate_macros(input, &pending, &index, &args)? {
                    collector.insert(Item::Const(c));
                }
            }

            for (content, tu) in &str_tus {
                let pending = self.process_tu(tu, &mut collector, &ref_map, spec)?;
                for c in Const::evaluate_macros_str(content, &pending, &index, &args)? {
                    collector.insert(Item::Const(c));
                }
            }

            outputs.push(emit_module(spec.namespace, &collector)?);
        }

        Ok(outputs)
    }

    /// Process a parsed translation unit: check for fatal diagnostics, walk
    /// the cursor tree to populate `collector` with top-level items, and
    /// return the names of any object-like macros whose bodies are too complex
    /// for the token-based parser (to be evaluated in a second pass).
    fn process_tu(
        &self,
        tu: &TranslationUnit,
        collector: &mut Collector,
        ref_map: &HashMap<String, String>,
        spec: &NamespaceSpec<'_>,
    ) -> Result<Vec<String>, Error> {
        for diag in tu.diagnostics() {
            if diag.is_err() {
                return Err(Error::new(
                    &diag.message,
                    &diag.file_name,
                    diag.line.try_into().unwrap(),
                    (diag.column - 1).try_into().unwrap(),
                ));
            }
        }

        // Build a map from struct/enum tag names to their preferred public typedef
        // aliases.  This handles the C idiom `typedef struct _TAG {} TAG, *PTAG;`
        // where `_TAG` is the internal tag and `TAG` is the intended public name.
        let mut tag_rename = build_tag_rename_map(tu);

        // Extend tag_rename with synthetic names for all nested struct/union
        // types, using the source location as the key for anonymous types (since
        // anonymous type cursors all return an empty spelling) and the tag name
        // as the key for named types.  Synthetic names follow the writer's scheme:
        // `{OuterName}_{index}` where index is the 0-based position of the nested
        // definition among all struct/union definitions in the parent.  All nested
        // types use synthetic names regardless of their C name to avoid collisions.
        assign_nested_names(tu, &mut tag_rename);

        let mut parser = Parser::new(
            spec.namespace,
            spec.library,
            spec.libraries,
            ref_map,
            tag_rename,
            tu,
        );

        for child in tu.cursor().children() {
            // Only process cursors from the main input file or from headers matching the
            // spec's path-suffix filters.
            if !child.is_from_main_file() {
                let passes_filter = !spec.filter.is_empty() && {
                    let file = child.file_name();
                    spec.filter.iter().any(|f| matches_filter(&file, f))
                };
                if !passes_filter {
                    // A CXCursor_LinkageSpec produced by a linkage macro such as
                    // `#define EXTERN_C extern "C"` (e.g. `STDAPI`/`WINAPI` functions)
                    // reports its *spelling* location at the macro definition, which is
                    // typically an unfiltered header (winnt.h, combaseapi.h). Fall back
                    // to its *expansion* location — where the macro is invoked — which
                    // is the API header, so accept it when that matches the main file or
                    // the spec's filter.
                    let passes_expansion = child.kind() == CXCursor_LinkageSpec && {
                        child.is_expansion_from_main_file(tu) || {
                            let file = child.expansion_file_name();
                            spec.filter.iter().any(|f| matches_filter(&file, f))
                        }
                    };
                    if !passes_expansion {
                        continue;
                    }
                }
            }

            parser.process_cursor(child, collector, false)?;
        }

        // Seed the namespace's *claimed* types: shared-prelude-header declarations
        // (e.g. `HMONITOR` from `windef.h`) that the manifest assigns to this
        // namespace even though no namespace header references them and the filter
        // would not select them. Processing the declaration cursor directly emits it
        // into this namespace (and pulls any of its own dependencies via the loop
        // below), giving shared-header types a faithful in-house owner.
        for claim in spec.claims {
            if let Some(cursor) = find_claimed_cursor(tu, claim) {
                parser.process_cursor(cursor, collector, false)?;
            }
        }

        // Emit typedef/callback items for types referenced by main-file items but defined
        // only in included headers. The vec may grow during this loop as transitive
        // dependencies are discovered.
        let mut seen: HashSet<String> = HashSet::new();
        let mut i = 0;
        while i < parser.pending_typedefs.len() {
            let cursor = parser.pending_typedefs[i];
            i += 1;
            let name = cursor.name();
            // Skip if already processed, already collected, or in the reference.
            if !seen.insert(name.clone())
                || collector.contains_key(&name)
                || parser.ref_map.contains_key(&name)
            {
                continue;
            }
            if let Some(cb) = Callback::parse(cursor, &mut parser)? {
                collector.insert(Item::Callback(cb));
            } else if let Some(td) = Typedef::parse(cursor, &mut parser)? {
                collector.insert(Item::Typedef(td));
            }
        }

        // Apply IID variable declarations (e.g. `const GUID IID_IFoo = { ... }`)
        // to interfaces that don't already have a UUID from __declspec(uuid(...)).
        collector.apply_iid_vars(&parser.iid_vars);

        Ok(parser.pending_macros)
    }
}

/// A namespace to emit from a shared [`Clang::write_partition`] parse: the namespace
/// name, the header path-suffix filters selecting its declarations, the fallback DLL
/// for its imported functions, and the per-symbol DLL map recovered from import
/// libraries (see [`Partition::import_library`]).
#[derive(Default)]
pub struct Partition {
    /// Full metadata namespace, e.g. `Windows.Win32.UI.HiDpi`.
    pub namespace: String,
    /// Header path-suffix filters; only declarations from matching headers are emitted.
    pub headers: Vec<String>,
    /// Fallback DLL recorded for imported functions not present in [`libraries`](Self::libraries).
    pub library: String,
    /// Per-symbol DLL overrides recovered from the SDK import libraries.
    pub libraries: HashMap<String, String>,
    /// Type names this namespace *claims* — shared-prelude-header declarations
    /// (e.g. `HMONITOR` in `windef.h`) the namespace owns even though no namespace
    /// header references them. See [`Clang::claims`].
    pub claims: Vec<String>,
}

impl Partition {
    /// Reads a COFF import library (`.lib`) and adds every symbol → DLL mapping it
    /// declares. Existing mappings win, so earlier (more specific) libraries take
    /// precedence over later ones.
    pub fn import_library(&mut self, path: &str) -> Result<&mut Self, Error> {
        extend_libraries(&mut self.libraries, path)?;
        Ok(self)
    }
}

/// Reads an import library and extends `map` with its symbol → DLL entries without
/// overwriting existing mappings.
fn extend_libraries(map: &mut HashMap<String, String>, path: &str) -> Result<(), Error> {
    let bytes = std::fs::read(path).map_err(|_| Error::new("invalid input", path, 0, 0))?;
    for import in implib::read(&bytes)? {
        map.entry(import.symbol).or_insert(import.dll);
    }
    Ok(())
}

/// Builds the name → namespace resolution map from the reference metadata, excluding
/// the namespace under construction so its own types are re-emitted from source rather
/// than resolving to the (possibly stale or upstream) reference copy. Types from other
/// namespaces stay in the map so cross-namespace dependencies (`Foundation::HRESULT`,
/// `Gdi::HMONITOR`, …) resolve as qualified references.
fn build_ref_map(reference: &metadata::reader::Index, exclude: &str) -> HashMap<String, String> {
    let mut ref_map = HashMap::new();
    for (namespace, name, _) in reference.iter() {
        if namespace == exclude {
            continue;
        }
        ref_map.insert(name.to_string(), namespace.to_string());
    }
    ref_map
}

/// Overlays the in-house `name → namespace` table (built from what each partition
/// emits) onto the upstream reference map so cross-namespace references resolve
/// against types we build ourselves, falling back to the upstream `reference` only
/// for names not yet built in-house. In-house entries win, and the namespace under
/// construction is excluded from both so its own types re-emit from source. This is
/// the resolution half of becoming self-sustaining: as in-house coverage grows the
/// upstream fallback shrinks toward zero, the prerequisite for dropping `--reference`.
fn build_resolution_map(
    reference: &metadata::reader::Index,
    in_house: &HashMap<String, String>,
    exclude: &str,
) -> HashMap<String, String> {
    let mut map = build_ref_map(reference, exclude);
    for (name, namespace) in in_house {
        if namespace == exclude {
            continue;
        }
        map.insert(name.clone(), namespace.clone());
    }
    map
}

/// Maps a clang declaration cursor to the namespace of its **defining header**,
/// e.g. a typedef declared in `wingdi.h` with `root = "Windows.Win32"` becomes
/// `Windows.Win32.Wingdi`. This is the per-header partition key: intrinsic to the
/// source (clang's cursor location), total over all declarations, and stable across
/// SDK versions — unlike the editorial namespaces of `win32metadata`.
///
/// `CXCursor_LinkageSpec` cursors produced by linkage macros (`STDAPI`/`WINAPI`)
/// report their spelling location at the macro definition site (an unfiltered
/// header such as `winnt.h`); the *expansion* location — where the macro was
/// invoked — is the real API header, so it is preferred when present.
///
/// Returns `None` for cursors with no associated file (builtins, the predefined
/// translation-unit buffer).
fn header_namespace_of(cursor: &Cursor, root: &str) -> Option<String> {
    let file = cursor.file_name();
    let file = if file.is_empty() {
        cursor.expansion_file_name()
    } else {
        file
    };
    if file.is_empty() {
        return None;
    }
    let stem = header_stem_to_namespace(&file);
    if stem.is_empty() {
        // The synthetic top-level translation-unit buffer is parsed as `.h` (an empty
        // stem); anything clang attributes to it (predefined/builtin artifacts) is not
        // a real header declaration and must not create an empty `Windows.Win32.`
        // partition.
        return None;
    }
    Some(format!("{root}.{stem}"))
}

/// Reduces a header path to its partition leaf name: the file stem (basename minus
/// the final extension) with its first character upper-cased, e.g.
/// `C:\sdk\um\wingdi.h` → `Wingdi`, `shared.inl` → `Shared`.
fn header_stem_to_namespace(file: &str) -> String {
    let base = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let stem = base.rsplit_once('.').map_or(base, |(s, _)| s);
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// Flatten the direct children of `parent` into a list of `(declaration, extern_c)`
/// pairs, descending through `extern "C"`/`extern "C++"` linkage blocks at any depth.
///
/// A single linkage block opened in one header can wrap declarations pulled in via
/// `#include` from many other headers, so per-header routing must look through the
/// block and bucket each enclosed declaration by its own defining header rather than
/// the block's. `extern_c` tracks whether the declaration sits inside a C linkage
/// block (matching the per-child language test [`process_cursor`] applies when it
/// recurses into a `CXCursor_LinkageSpec`).
fn flatten_decls(parent: Cursor, in_linkage: bool, out: &mut Vec<(Cursor, bool)>) {
    for child in parent.children() {
        if child.kind() == CXCursor_LinkageSpec {
            flatten_decls(child, true, out);
        } else {
            let extern_c = in_linkage && child.language() == CXLanguage_C;
            out.push((child, extern_c));
        }
    }
}

/// True for a `DECLARE_HANDLE` tag struct: a struct/union definition whose name ends
/// in `__` (e.g. `HWND__`). These one-off empty tags exist only as the pointee of an
/// opaque handle typedef and are never emitted as types of their own.
fn is_handle_tag_struct(child: &Cursor) -> bool {
    matches!(child.kind(), CXCursor_StructDecl | CXCursor_UnionDecl)
        && child.is_definition()
        && child.name().ends_with("__")
}

/// Source of a translation unit for the macro second-pass evaluator: either a header
/// file path or an in-memory header string.
#[derive(Clone, Copy)]
enum MacroSource<'a> {
    File(&'a str),
    Str(&'a str),
}

/// The context the per-header walk needs to run the macro second-pass evaluator: the
/// translation-unit source plus the shared libclang index and argument list.
#[derive(Clone, Copy)]
struct MacroEval<'a> {
    source: MacroSource<'a>,
    index: &'a Index,
    args: &'a [&'a str],
}

/// Find the top-level declaration cursor named `name` — a struct/union/enum/typedef/
/// class *definition* — descending into `extern "C"`/`extern "C++"` linkage-spec
/// blocks. Used to emit a namespace's [claimed](Clang::claims) types: shared-prelude
/// declarations (e.g. `HMONITOR` from `windef.h`) that the header filter does not
/// select because no namespace header references them.
fn find_claimed_cursor(tu: &TranslationUnit, name: &str) -> Option<Cursor> {
    fn search(cursor: Cursor, name: &str) -> Option<Cursor> {
        for child in cursor.children() {
            if child.kind() == CXCursor_LinkageSpec {
                if let Some(found) = search(child, name) {
                    return Some(found);
                }
                continue;
            }
            let is_type_decl = matches!(
                child.kind(),
                CXCursor_StructDecl
                    | CXCursor_UnionDecl
                    | CXCursor_EnumDecl
                    | CXCursor_TypedefDecl
                    | CXCursor_ClassDecl
            );
            if is_type_decl && child.is_definition() && child.name() == name {
                return Some(child);
            }
        }
        None
    }
    search(tu.cursor(), name)
}

/// Wraps a collector's items in the nested `mod` path for `namespace`, producing the
/// RDL source for a single namespace (e.g. `#[win32] mod Windows { mod Win32 { … } }`).
fn emit_module(namespace: &str, collector: &Collector) -> Result<String, Error> {
    let parts: Vec<&str> = namespace.split('.').collect();
    let mut output = format!("#[win32] mod {} {{", parts[0]);

    for part in &parts[1..] {
        output.push_str(&format!("mod {part} {{"));
    }

    for item in collector.values() {
        output.push_str(&item.write(namespace)?.to_string());
    }

    for _ in 0..parts.len() {
        output.push('}');
    }

    Ok(output)
}

/// Convert an enum variant's `i64` value to the [`metadata::Value`] variant
/// that matches the enum's underlying integer representation.
fn enum_variant_value(repr: &str, value: i64) -> metadata::Value {
    match repr {
        "u8" => metadata::Value::U8(value as u8),
        "i8" => metadata::Value::I8(value as i8),
        "u16" => metadata::Value::U16(value as u16),
        "i16" => metadata::Value::I16(value as i16),
        "u32" => metadata::Value::U32(value as u32),
        "u64" => metadata::Value::U64(value as u64),
        "i64" => metadata::Value::I64(value),
        _ => metadata::Value::I32(value as i32),
    }
}

/// Build a map from C struct/enum tag names to their public typedef aliases.
///
/// Scans all top-level `CXCursor_TypedefDecl` cursors in the translation unit
/// (including those inside `extern "C"` / `extern "C++"` linkage-spec blocks)
/// and records the first typedef that directly aliases each tagged struct or
/// enum as `tag_name → typedef_name`.
///
/// This handles the common C idiom:
/// ```c
/// typedef struct _TEST { int value; } TEST, *PTEST;
/// ```
/// Here `_TEST` is the internal struct tag and `TEST` is the intended public
/// name.  The map entry `"_TEST" → "TEST"` is used by the code generator to
/// replace every occurrence of `_TEST` with `TEST` in the emitted RDL.
fn build_tag_rename_map(tu: &TranslationUnit) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for child in tu.cursor().children() {
        collect_typedef_renames(child, &mut map);
    }
    map
}

/// Inspect a single cursor for tag→typedef rename candidates and recurse
/// into `CXCursor_LinkageSpec` blocks.
fn collect_typedef_renames(cursor: Cursor, map: &mut HashMap<String, String>) {
    if cursor.kind() == CXCursor_LinkageSpec {
        for inner in cursor.children() {
            collect_typedef_renames(inner, map);
        }
        return;
    }
    if cursor.kind() != CXCursor_TypedefDecl {
        return;
    }
    let underlying = cursor.typedef_underlying_type();
    // Unwrap a single elaborated wrapper if present.
    let inner = if underlying.kind() == CXType_Elaborated {
        underlying.underlying_type()
    } else {
        underlying
    };
    if inner.kind() == CXType_Record || inner.kind() == CXType_Enum {
        let tag_name = inner.ty().name();
        let typedef_name = cursor.name();
        if !tag_name.is_empty() && typedef_name != tag_name {
            // First typedef wins (for `typedef struct _T {} T, *PT;`, `T` is
            // registered because it appears before the pointer typedef `PT`).
            map.entry(tag_name).or_insert(typedef_name);
        }
    }
}

/// Walk the translation unit and insert `key → synthetic_name` entries into
/// `tag_rename` for every nested struct/union type — whether named or anonymous.
///
/// For named types the tag name is used as the key (since `to_type()` resolves
/// `CXType_Record` by the declaration's spelling).  For anonymous types the
/// source location (`"file:line:col"`) is used as the key because their spelling
/// is always empty.
///
/// All nested types receive a synthetic name regardless of their C name to
/// avoid collisions (two different structs could each have an inner struct
/// called `Inner`).  Names follow the same scheme as the windows-rdl writer:
/// `{OuterName}_{index}` where `index` is the 0-based position of the nested
/// definition among **all** struct/union definitions in the parent body.
///
/// Recursion handles arbitrary nesting depth.
fn assign_nested_names(tu: &TranslationUnit, tag_rename: &mut HashMap<String, String>) {
    fn walk(cursor: Cursor, tag_rename: &mut HashMap<String, String>) {
        for child in cursor.children() {
            if child.kind() == CXCursor_LinkageSpec {
                walk(child, tag_rename);
            } else {
                visit_for_nested_names(child, tag_rename);
            }
        }
    }
    walk(tu.cursor(), tag_rename);
}

/// Visit a single top-level cursor; if it is a named struct/union definition,
/// assign synthetic names to all its nested type children.
fn visit_for_nested_names(cursor: Cursor, tag_rename: &mut HashMap<String, String>) {
    let kind = cursor.kind();
    if (kind == CXCursor_StructDecl || kind == CXCursor_UnionDecl) && cursor.is_definition() {
        let tag_name = cursor.name();
        // Skip anonymous top-level types – they have no outer name to derive from.
        if is_anonymous_name(&tag_name) {
            return;
        }
        let outer_name = tag_rename.get(&tag_name).cloned().unwrap_or(tag_name);
        assign_nested_child_names(&outer_name, cursor, tag_rename);
    }
}

/// For each struct/union definition that is a direct child of `parent`,
/// assign it a synthetic flat name `{outer_name}_{index}` and recurse to
/// handle deeper nesting.
///
/// `index` counts **all** nested struct/union definitions in order, matching
/// the writer's convention so that a type round-tripped through
/// clang → RDL → winmd → RDL produces names consistent with what the
/// writer would have generated.
fn assign_nested_child_names(
    outer_name: &str,
    parent: Cursor,
    tag_rename: &mut HashMap<String, String>,
) {
    let mut index = 0usize;
    for child in parent.children() {
        let kind = child.kind();
        if (kind == CXCursor_StructDecl || kind == CXCursor_UnionDecl) && child.is_definition() {
            let synthetic = format!("{outer_name}_{index}");
            let child_name = child.name();
            if is_anonymous_name(&child_name) {
                // Anonymous type: key by source location (unique per declaration site).
                tag_rename.insert(child.location_id(), synthetic.clone());
            } else {
                // Named type: key by the tag name so that to_type() can look it up,
                // overriding any pre-existing typedef alias with the synthetic name.
                tag_rename.insert(child_name, synthetic.clone());
            }
            // Recurse so that nested-nested types are also handled.
            assign_nested_child_names(&synthetic, child, tag_rename);
            index += 1;
        }
    }
}

/// Returns `true` if `file` ends with `filter` and the match falls on a
/// clean path-segment boundary.
///
/// Both paths are normalized to forward slashes before comparison, so this
/// works on both Windows and POSIX.  `filter("api1.h")` matches
/// `/path/to/api1.h` but not `/path/to/myapi1.h`.
/// Collect every object-like macro definition in the translation unit, mapping
/// each macro name to the spellings of its replacement-list tokens.
///
/// Used to resolve calling-convention macros (`WINAPI`, `CALLBACK`,
/// `STDMETHODCALLTYPE`, ...) back to the underlying `__stdcall` / `__cdecl` /
/// `__fastcall` keyword, transitively and regardless of which (possibly system)
/// header defined them. Only short replacement lists are retained, since
/// convention macros expand to a single token; this keeps the map small.
fn collect_macro_defs(tu: &TranslationUnit) -> HashMap<String, Vec<String>> {
    let mut defs = HashMap::new();

    for child in tu.cursor().children() {
        if child.kind() != CXCursor_MacroDefinition || child.is_macro_builtin() {
            continue;
        }

        let name = child.name();
        if name.is_empty() {
            continue;
        }

        let tokens = tu.tokenize(child.extent());
        // The first token is the macro name; the rest is the replacement list.
        let mut body: Vec<String> = tokens.into_iter().skip(1).map(|(_, s)| s).collect();

        // A function-like macro (`STDAPI_(type) ...`) carries its parameter list
        // between the name and the replacement list; strip `( ... )` so the body
        // holds only replacement tokens (e.g. `EXTERN_C type STDAPICALLTYPE`).
        if child.is_macro_function_like() && body.first().map(String::as_str) == Some("(") {
            let mut depth = 0usize;
            let mut end = None;
            for (idx, token) in body.iter().enumerate() {
                match token.as_str() {
                    "(" => depth += 1,
                    ")" => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(idx);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(end) = end {
                body.drain(0..=end);
            }
        }

        if !body.is_empty() && body.len() <= 4 {
            defs.insert(name, body);
        }
    }

    defs
}

fn matches_filter(file: &str, filter: &str) -> bool {
    if filter.is_empty() {
        return false;
    }
    let file = file.replace('\\', "/");
    let filter = filter.replace('\\', "/");
    file.ends_with(filter.as_str())
        && (file.len() == filter.len() || file.as_bytes()[file.len() - filter.len() - 1] == b'/')
}

/// Returns `true` if the clang `Type` refers to a GUID struct.
///
/// Handles `const GUID`, `const IID`, `const struct _GUID`, elaborated types,
/// and typedef aliases for `GUID`/`IID`.
fn is_guid_type(ty: &Type) -> bool {
    // Peel off any top-level const qualifier by looking at the canonical type.
    let name = match ty.kind() {
        CXType_Elaborated => ty.underlying_type().ty().name(),
        CXType_Record => ty.ty().name(),
        CXType_Typedef => ty.ty().name(),
        _ => return false,
    };
    matches!(name.as_str(), "GUID" | "_GUID" | "IID")
}

/// Parse a GUID struct initializer from the AST using `clang_Cursor_Evaluate`.
///
/// This handles cases where macro constants or expressions are used in the
/// GUID initializer (e.g. 7zip's `Z7_DEFINE_GUID` pattern) — the compiler
/// evaluates the expressions after macro expansion so the values are always
/// available regardless of how the initializer was spelled in source.
///
/// The VarDecl cursor for a GUID variable has the shape:
/// - `CXCursor_InitListExpr` (top-level, containing 4 children):
///   - `CXCursor_IntegerLiteral` × 3 (data1, data2, data3)
///   - `CXCursor_InitListExpr` (data4, containing 8 children):
///     - `CXCursor_IntegerLiteral` × 8
fn parse_guid_initializer_ast(cursor: &Cursor) -> Option<String> {
    // Find the top-level InitListExpr child of the VarDecl.
    let init_list = cursor
        .children()
        .into_iter()
        .find(|c| c.kind() == CXCursor_InitListExpr)?;

    let children = init_list.children();
    if children.len() != 4 {
        return None;
    }

    // Evaluate data1, data2, data3.
    let data1 = children[0].evaluate_unsigned()?;
    let data2 = children[1].evaluate_unsigned()?;
    let data3 = children[2].evaluate_unsigned()?;

    // Range-check: data1 ≤ u32, data2/data3 ≤ u16.
    if data1 > u32::MAX as u64 || data2 > u16::MAX as u64 || data3 > u16::MAX as u64 {
        return None;
    }

    // The 4th child should be an InitListExpr for data4[8].
    let data4_cursor = &children[3];
    if data4_cursor.kind() != CXCursor_InitListExpr {
        return None;
    }

    let data4_children = data4_cursor.children();
    if data4_children.len() != 8 {
        return None;
    }

    let mut data4 = [0u8; 8];
    for (i, child) in data4_children.iter().enumerate() {
        let v = child.evaluate_unsigned()?;
        if v > u8::MAX as u64 {
            return None;
        }
        data4[i] = v as u8;
    }

    Some(format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        data1,
        data2,
        data3,
        data4[0],
        data4[1],
        data4[2],
        data4[3],
        data4[4],
        data4[5],
        data4[6],
        data4[7],
    ))
}

/// Parse a GUID struct initializer from a token stream.
///
/// Expects the token stream for a variable declaration like:
/// ```c
/// const GUID IID_IFoo = { 0x23170F69, 0x40C1, 0x278A, { 0, 0, 0, 3, 0, 1, 0, 0 } };
/// ```
///
/// Scans past the `=` token, then collects exactly 11 integer literals from
/// the balanced `{ ... { ... } }` initializer: `data1` (u32), `data2` (u16),
/// `data3` (u16), and `data4[0..8]` (8 × u8).
///
/// Returns the UUID in standard `"xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"` format,
/// or `None` if the token sequence does not match the expected shape.
fn parse_guid_initializer_tokens(tokens: &[(CXTokenKind, String)]) -> Option<String> {
    // Find the `=` that starts the initializer.
    let eq_pos = tokens
        .iter()
        .position(|(k, s)| *k == CXToken_Punctuation && s == "=")?;

    // Collect all integer literals after the `=`.
    let mut values = Vec::with_capacity(11);
    for (kind, spelling) in &tokens[eq_pos + 1..] {
        if *kind == CXToken_Literal {
            let v = parse_c_int_literal(spelling)?;
            values.push(v);
        }
    }

    // Must have exactly 11 values: data1, data2, data3, data4[0..8].
    if values.len() != 11 {
        return None;
    }

    let data1 = values[0];
    let data2 = values[1];
    let data3 = values[2];

    // Range-check: data1 ≤ u32, data2/data3 ≤ u16, data4 bytes ≤ u8.
    if data1 > u32::MAX as u64 || data2 > u16::MAX as u64 || data3 > u16::MAX as u64 {
        return None;
    }
    for &b in &values[3..11] {
        if b > u8::MAX as u64 {
            return None;
        }
    }

    // Format as standard UUID: "data1-data2-data3-d4[0]d4[1]-d4[2]..d4[7]"
    Some(format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        data1,
        data2,
        data3,
        values[3],
        values[4],
        values[5],
        values[6],
        values[7],
        values[8],
        values[9],
        values[10],
    ))
}

/// Parse a C integer literal into a `u64`, stripping any type suffix
/// (`U`, `L`, `UL`, `LL`, `ULL`, etc.) and handling hex (`0x`) and decimal.
fn parse_c_int_literal(lit: &str) -> Option<u64> {
    // Strip trailing suffixes (L, U, LL, ULL, etc.).
    let digits = lit.trim_end_matches(['u', 'U', 'l', 'L']);
    if let Some(hex) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).ok()
    } else {
        digits.parse::<u64>().ok()
    }
}
