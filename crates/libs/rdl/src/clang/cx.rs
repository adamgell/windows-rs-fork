use super::*;
pub use clang_sys::*;
use std::ffi::{CStr, CString};

pub struct Library;

impl Library {
    pub fn new() -> Result<Self, Error> {
        load().map_err(|e| Error::new(&format!("failed to load libclang: {e}"), "", 0, 0))?;
        Ok(Self)
    }

    /// Returns the libclang version string (e.g. `"clang version 18.1.0 ..."`).
    pub fn version(&self) -> String {
        to_string(unsafe { clang_getClangVersion() })
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        _ = unload();
    }
}

pub struct Index(CXIndex);

impl Index {
    pub fn new() -> Result<Self, Error> {
        let index = unsafe { clang_createIndex(0, 0) };

        if index.is_null() {
            return Err(Error::new("failed to create libclang index", "", 0, 0));
        }

        Ok(Self(index))
    }

    pub fn parse(&self, input: &str, args: &[&str]) -> Result<TranslationUnit, Error> {
        let cinput = CString::new(input).map_err(|_| Error::new("invalid input", input, 0, 0))?;
        let mut cargs = vec![];

        for arg in args {
            cargs.push(
                CString::new(*arg)
                    .map_err(|_| Error::new(&format!("invalid argument: {arg}"), "", 0, 0))?,
            );
        }

        let cargs: Vec<_> = cargs.iter().map(|arg| arg.as_ptr()).collect();

        let tu = unsafe {
            clang_parseTranslationUnit(
                self.0,
                cinput.as_ptr(),
                cargs.as_ptr(),
                cargs.len().try_into().unwrap(),
                std::ptr::null_mut(),
                0,
                CXTranslationUnit_DetailedPreprocessingRecord,
            )
        };

        if tu.is_null() {
            return Err(Error::new("failed to parse", input, 0, 0));
        }

        Ok(TranslationUnit(tu))
    }

    /// Parse a synthetic in-memory source file without requiring it to exist on
    /// disk.
    ///
    /// The file's content is provided via the `content` string, which is
    /// mapped to `filename` using a `CXUnsavedFile`.  This is the standard
    /// libclang mechanism for injecting synthetic source; the file name is used
    /// only as the virtual path from which relative `#include` directives
    /// resolve.
    ///
    /// The `flags` parameter is forwarded directly to
    /// `clang_parseTranslationUnit` as the `options` argument.  Callers should
    /// combine the `CXTranslationUnit_*` constants appropriate for their use
    /// case (e.g. `CXTranslationUnit_KeepGoing` for evaluation passes,
    /// `CXTranslationUnit_DetailedPreprocessingRecord` to expose macros).
    pub fn parse_unsaved(
        &self,
        filename: &str,
        content: &str,
        args: &[&str],
        flags: i32,
    ) -> Result<TranslationUnit, Error> {
        let c_filename =
            CString::new(filename).map_err(|_| Error::new("invalid filename", filename, 0, 0))?;
        let c_content =
            CString::new(content).map_err(|_| Error::new("invalid content", filename, 0, 0))?;

        let mut cargs = vec![];
        for arg in args {
            cargs.push(
                CString::new(*arg)
                    .map_err(|_| Error::new(&format!("invalid argument: {arg}"), "", 0, 0))?,
            );
        }
        let cargs: Vec<_> = cargs.iter().map(|a| a.as_ptr()).collect();

        let mut unsaved = CXUnsavedFile {
            Filename: c_filename.as_ptr(),
            Contents: c_content.as_ptr(),
            Length: content.len() as _,
        };

        let tu = unsafe {
            clang_parseTranslationUnit(
                self.0,
                c_filename.as_ptr(),
                cargs.as_ptr(),
                cargs.len().try_into().unwrap(),
                &mut unsaved,
                1,
                flags,
            )
        };

        if tu.is_null() {
            return Err(Error::new("failed to parse", filename, 0, 0));
        }

        Ok(TranslationUnit(tu))
    }
}

impl Drop for Index {
    fn drop(&mut self) {
        unsafe { clang_disposeIndex(self.0) }
    }
}

pub struct TranslationUnit(CXTranslationUnit);

impl TranslationUnit {
    pub fn diagnostics(&self) -> Vec<Diagnostic> {
        let mut diagnostics = vec![];

        unsafe {
            let num_diags = clang_getNumDiagnostics(self.0);

            for i in 0..num_diags {
                let diag = clang_getDiagnostic(self.0, i);

                if diag.is_null() {
                    continue;
                }

                let severity = clang_getDiagnosticSeverity(diag);
                let message = to_string(clang_getDiagnosticSpelling(diag));

                let loc = clang_getDiagnosticLocation(diag);
                let mut file = std::ptr::null_mut();
                let mut line: u32 = 0;
                let mut column: u32 = 0;
                let mut offset: u32 = 0;

                clang_getSpellingLocation(loc, &mut file, &mut line, &mut column, &mut offset);

                let file_name = if file.is_null() {
                    String::new()
                } else {
                    let fname = clang_getFileName(file);
                    to_string(fname)
                };

                diagnostics.push(Diagnostic {
                    severity,
                    message,
                    file_name,
                    line,
                    column,
                });

                clang_disposeDiagnostic(diag);
            }
        }

        diagnostics
    }

    pub fn cursor(&self) -> Cursor {
        Cursor(unsafe { clang_getTranslationUnitCursor(self.0) })
    }

    /// Convert a source range to one whose start and end are the **expansion**
    /// locations of the originals.
    ///
    /// When a cursor originates from a macro expansion, `clang_getCursorExtent`
    /// returns a range whose start location is in the macro body (the spelling
    /// location) and whose end location is the end of the expansion in the
    /// source file.  Passing this mixed range to `clang_tokenize` produces
    /// tokens from the macro body all the way to the expansion end, which can
    /// span multiple unrelated macro invocations.
    ///
    /// By converting both endpoints to their expansion locations we obtain a
    /// range that lives entirely in the source file at the specific call site,
    /// so `clang_tokenize` returns only the tokens for that invocation.
    pub fn to_expansion_range(&self, range: CXSourceRange) -> CXSourceRange {
        unsafe {
            let start = clang_getRangeStart(range);
            let end = clang_getRangeEnd(range);

            let mut start_file: CXFile = std::ptr::null_mut();
            let mut start_line: u32 = 0;
            let mut start_col: u32 = 0;
            let mut start_offset: u32 = 0;
            clang_getExpansionLocation(
                start,
                &mut start_file,
                &mut start_line,
                &mut start_col,
                &mut start_offset,
            );

            let mut end_file: CXFile = std::ptr::null_mut();
            let mut end_line: u32 = 0;
            let mut end_col: u32 = 0;
            let mut end_offset: u32 = 0;
            clang_getExpansionLocation(
                end,
                &mut end_file,
                &mut end_line,
                &mut end_col,
                &mut end_offset,
            );

            let new_start = clang_getLocation(self.0, start_file, start_line, start_col);
            let new_end = clang_getLocation(self.0, end_file, end_line, end_col);
            clang_getRange(new_start, new_end)
        }
    }

    /// Tokenize the given source range and return the spellings of all tokens.
    pub fn tokenize(&self, range: CXSourceRange) -> Vec<(CXTokenKind, String)> {
        unsafe {
            let mut tokens: *mut CXToken = std::ptr::null_mut();
            let mut n_tokens: u32 = 0;
            clang_tokenize(self.0, range, &mut tokens, &mut n_tokens);

            if n_tokens == 0 {
                return vec![];
            }

            let result = (0..n_tokens as usize)
                .map(|i| {
                    let token = *tokens.add(i);
                    let kind = clang_getTokenKind(token);
                    let spelling = to_string(clang_getTokenSpelling(self.0, token));
                    (kind, spelling)
                })
                .collect();

            clang_disposeTokens(self.0, tokens, n_tokens);
            result
        }
    }

    /// Returns `true` when a `CXCursor_MacroDefinition` is function-like by source
    /// adjacency — its name is immediately followed by `(` with no intervening
    /// whitespace (`#define FOO(x) ...`). This is a robust backstop for
    /// `clang_Cursor_isMacroFunctionLike`, which can misreport some macros (e.g.
    /// `#define ASSERT(exp) ((VOID)0)` in `mswsockdef.h`) as object-like, causing
    /// the parameter name to leak into the constant scraper as a bogus type.
    pub fn macro_is_function_like_by_source(&self, range: CXSourceRange) -> bool {
        unsafe {
            let mut tokens: *mut CXToken = std::ptr::null_mut();
            let mut n_tokens: u32 = 0;
            clang_tokenize(self.0, range, &mut tokens, &mut n_tokens);
            if n_tokens < 2 {
                if !tokens.is_null() {
                    clang_disposeTokens(self.0, tokens, n_tokens);
                }
                return false;
            }

            let offset = |token: CXToken, end: bool| -> u32 {
                let ext = clang_getTokenExtent(self.0, token);
                let loc = if end {
                    clang_getRangeEnd(ext)
                } else {
                    clang_getRangeStart(ext)
                };
                let mut file: CXFile = std::ptr::null_mut();
                let mut line: u32 = 0;
                let mut col: u32 = 0;
                let mut off: u32 = 0;
                clang_getSpellingLocation(loc, &mut file, &mut line, &mut col, &mut off);
                off
            };

            let name_end = offset(*tokens.add(0), true);
            let second = *tokens.add(1);
            let second_spelling = to_string(clang_getTokenSpelling(self.0, second));
            let second_start = offset(second, false);
            let function_like = second_spelling == "(" && second_start == name_end;

            clang_disposeTokens(self.0, tokens, n_tokens);
            function_like
        }
    }
}

impl Drop for TranslationUnit {
    fn drop(&mut self) {
        unsafe { clang_disposeTranslationUnit(self.0) };
    }
}

#[derive(Copy, Clone)]
pub struct Cursor(CXCursor);

impl Cursor {
    pub fn children(&self) -> Vec<Self> {
        extern "C" fn callback(
            cursor: CXCursor,
            _parent: CXCursor,
            data: CXClientData,
        ) -> CXChildVisitResult {
            let children = unsafe { &mut *(data as *mut Vec<Cursor>) };
            children.push(Cursor(cursor));
            CXChildVisit_Continue
        }

        let mut children = vec![];

        unsafe {
            clang_visitChildren(self.0, callback, &mut children as *mut _ as CXClientData);
        }

        children
    }

    pub fn kind(&self) -> CXCursorKind {
        unsafe { clang_getCursorKind(self.0) }
    }

    pub fn is_definition(&self) -> bool {
        unsafe { clang_isCursorDefinition(self.0) != 0 }
    }

    /// The semantic parent of this cursor — for a record defined inside another
    /// record, the enclosing record. Used to detect the "named instance" idiom
    /// (`struct { … } field;`) so it can be emitted as an inline nested type.
    pub fn semantic_parent(&self) -> Self {
        Self(unsafe { clang_getCursorSemanticParent(self.0) })
    }

    pub fn is_from_main_file(&self) -> bool {
        unsafe {
            let loc = clang_getCursorLocation(self.0);
            clang_Location_isFromMainFile(loc) != 0
        }
    }

    /// Returns the source file name for this cursor's spelling location, or an
    /// empty string if no file information is available (e.g. for built-in
    /// declarations).
    ///
    /// This is the physical file in which the declaration is written, and is
    /// used to match against the caller-supplied filter suffixes when deciding
    /// whether to include a declaration from a transitively included header.
    pub fn file_name(&self) -> String {
        unsafe {
            let loc = clang_getCursorLocation(self.0);
            let mut source_file: CXFile = std::ptr::null_mut();
            clang_getSpellingLocation(
                loc,
                &mut source_file,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if source_file.is_null() {
                String::new()
            } else {
                to_string(clang_getFileName(source_file))
            }
        }
    }

    /// Returns `true` when the **expansion** location of this cursor is in the
    /// main input file.
    ///
    /// This differs from [`is_from_main_file()`] (which checks the spelling
    /// location) when the cursor originates from a macro whose definition is in
    /// an included header.  For example, if `extern "C"` is spelled inside
    /// `#define EXTERN_C extern "C"` in an included file but the macro is
    /// invoked in the main file, the spelling location is in the included
    /// header while the expansion location is in the main file.
    pub fn is_expansion_from_main_file(&self, tu: &TranslationUnit) -> bool {
        unsafe {
            let loc = clang_getCursorLocation(self.0);
            let mut file: CXFile = std::ptr::null_mut();
            let mut line: u32 = 0;
            let mut col: u32 = 0;
            clang_getExpansionLocation(loc, &mut file, &mut line, &mut col, std::ptr::null_mut());
            if file.is_null() {
                return false;
            }
            let expansion_loc = clang_getLocation(tu.0, file, line, col);
            clang_Location_isFromMainFile(expansion_loc) != 0
        }
    }

    /// Returns the source file name for this cursor's **expansion** location, or
    /// an empty string if none is available.
    ///
    /// Unlike [`file_name()`](Self::file_name) (the spelling location), this is
    /// where a macro is *invoked* rather than where its tokens are spelled. For a
    /// macro-wrapped declaration such as `STDAPI Foo(...)` (i.e.
    /// `extern "C" HRESULT Foo(...)`), the wrapping `CXCursor_LinkageSpec` is
    /// spelled at the `EXTERN_C` macro definition but expanded at the call site
    /// (the API header), so the expansion file is the one that determines which
    /// namespace partition owns the declaration.
    pub fn expansion_file_name(&self) -> String {
        unsafe {
            let loc = clang_getCursorLocation(self.0);
            let mut file: CXFile = std::ptr::null_mut();
            clang_getExpansionLocation(
                loc,
                &mut file,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if file.is_null() {
                String::new()
            } else {
                to_string(clang_getFileName(file))
            }
        }
    }

    pub fn is_macro_builtin(&self) -> bool {
        unsafe { clang_Cursor_isMacroBuiltin(self.0) != 0 }
    }

    pub fn is_macro_function_like(&self) -> bool {
        unsafe { clang_Cursor_isMacroFunctionLike(self.0) != 0 }
    }

    pub fn is_pure_virtual(&self) -> bool {
        unsafe { clang_CXXMethod_isPureVirtual(self.0) != 0 }
    }

    /// Returns `true` if a definition for this cursor's class/struct exists in the
    /// translation unit.
    ///
    /// For a forward-declaration cursor (e.g. `class DiaSource;`) this is `true` when the
    /// class body appears elsewhere in the same TU, and `false` when the class is never
    /// defined (only declared).
    pub fn has_definition(&self) -> bool {
        let defn = unsafe { clang_getCursorDefinition(self.0) };
        unsafe { clang_Cursor_isNull(defn) == 0 }
    }

    /// Returns the *canonical* (first) declaration cursor for a redeclarable entity.
    ///
    /// A typedef such as `ULONG` or `PROPVARIANT` may be declared identically in
    /// several headers (e.g. `winnt.h` and `winsmcrd.h` both `typedef`-declare
    /// `ULONG`). `clang_getTypeDeclaration` returns whichever redeclaration clang
    /// happens to resolve at a given reference site, so per-header routing must
    /// canonicalize to the first declaration in translation order — a stable,
    /// most-upstream choice — to attribute every reference to the same defining
    /// header.
    pub fn canonical(&self) -> Self {
        Self(unsafe { clang_getCanonicalCursor(self.0) })
    }

    /// Returns clang's Unified Symbol Resolution string for this cursor: a stable
    /// identity that is identical across every redeclaration of the same entity
    /// (same name + linkage) regardless of which header it is written in. Used to
    /// canonically deduplicate declarations that the SDK repeats across headers.
    /// May be empty for entities clang does not assign a USR (e.g. anonymous types).
    pub fn usr(&self) -> String {
        to_string(unsafe { clang_getCursorUSR(self.0) })
    }

    /// Returns the cursor's defining declaration, following a forward declaration to
    /// its definition when one exists in the translation unit.
    ///
    /// A header may forward-declare a struct (e.g. `excpt.h`'s `struct _EXCEPTION_RECORD;`)
    /// and reference it before the real definition is seen (in `winnt.h`). Per-header
    /// routing must attribute such a reference to the *definition's* header, not the
    /// forward declaration's, so the cross-header reference resolves to where the type is
    /// actually emitted.
    pub fn definition(&self) -> Self {
        let defn = unsafe { clang_getCursorDefinition(self.0) };
        if unsafe { clang_Cursor_isNull(defn) } == 0 {
            Self(defn)
        } else {
            Self(self.0)
        }
    }

    /// Returns the cursor referenced by this cursor (e.g. the declaration a
    /// `CXCursor_TypeRef` points at), or a null cursor when there is none.
    pub fn referenced(&self) -> Self {
        Self(unsafe { clang_getCursorReferenced(self.0) })
    }

    /// Returns true if this struct/class cursor has at least one pure-virtual method, indicating
    /// that it is a COM-style abstract interface rather than a plain data struct.
    ///
    /// When the cursor is a forward declaration (e.g. produced by `typedef struct IC IC;`
    /// before the definition has been seen), `clang_getCursorDefinition` is used to follow
    /// to the actual definition cursor whose children include the method declarations.
    pub fn has_pure_virtual_methods(&self) -> bool {
        // clang_getCursorDefinition returns the definition cursor if one exists, or a
        // null cursor if no definition is available.  For a forward declaration that was
        // created before the struct body was parsed, the definition is a *different*
        // cursor node and only that node has CXCursor_CXXMethod children.
        let defn = unsafe { clang_getCursorDefinition(self.0) };
        let cursor = if unsafe { clang_Cursor_isNull(defn) } == 0 {
            Self(defn)
        } else {
            Self(self.0)
        };
        cursor
            .children()
            .iter()
            .any(|c| c.kind() == CXCursor_CXXMethod && c.is_pure_virtual())
    }

    /// Whether this record derives from a base that is itself a COM interface.
    ///
    /// A *marker* interface such as `ID2D1Image` (`interface ID2D1Image :
    /// ID2D1Resource {}`) declares no methods of its own, so
    /// [`has_pure_virtual_methods`](Self::has_pure_virtual_methods) alone
    /// misclassifies it as a plain record — and its `IFoo*` parameters then fail
    /// to collapse to the bare interface. Walking the single-inheritance base
    /// chain fixes this; it terminates at `IUnknown`, whose
    /// `QueryInterface`/`AddRef`/`Release` are pure virtual.
    pub fn has_interface_base(&self) -> bool {
        let defn = unsafe { clang_getCursorDefinition(self.0) };
        let cursor = if unsafe { clang_Cursor_isNull(defn) } == 0 {
            Self(defn)
        } else {
            Self(self.0)
        };
        cursor
            .children()
            .iter()
            .any(|c| c.kind() == CXCursor_CXXBaseSpecifier && c.ty().is_interface())
    }

    /// Searches the cursor's attribute children for a UUID string.
    ///
    /// Handles `CXCursor_UnexposedAttr`, produced by `__declspec(uuid("..."))` when compiled with
    /// `-fms-extensions`.  The UUID is extracted by tokenizing the attribute extent and finding a
    /// string-literal token that matches the UUID format.
    ///
    /// Returns the first UUID found (without quotes), or `None`.
    pub fn extract_uuid(&self, tu: &TranslationUnit) -> Option<String> {
        for child in self.children() {
            // __declspec(uuid("...")) with -fms-extensions.
            //
            // When the attribute originates from a macro body (e.g. `MIDL_INTERFACE(x)`),
            // `child.extent()` spans from the macro body's spelling location all the way
            // to the end of the expansion, which would cover earlier macro invocations
            // too. Converting both endpoints to expansion locations restricts the range
            // to the specific call site.
            if child.kind() == CXCursor_UnexposedAttr {
                let expansion_range = tu.to_expansion_range(child.extent());
                for (kind, spelling) in tu.tokenize(expansion_range) {
                    if kind == CXToken_Literal && spelling.starts_with('"') {
                        let inner = spelling.trim_matches('"');
                        if is_uuid_format(inner) {
                            return Some(inner.to_string());
                        }
                    }
                }
            }
        }
        None
    }

    pub fn extent(&self) -> CXSourceRange {
        unsafe { clang_getCursorExtent(self.0) }
    }

    pub fn enum_repr(&self) -> Type {
        Type(unsafe { clang_getEnumDeclIntegerType(self.0) })
    }

    /// True for a C++ scoped enumeration (`enum class` / `enum struct`).
    pub fn is_scoped_enum(&self) -> bool {
        unsafe { clang_EnumDecl_isScoped(self.0) != 0 }
    }

    pub fn name(&self) -> String {
        to_string(unsafe { clang_getCursorSpelling(self.0) })
    }

    pub fn enum_value(&self) -> i64 {
        unsafe { clang_getEnumConstantDeclValue(self.0) }
    }

    /// Evaluate this cursor as a compile-time constant expression and return
    /// the unsigned integer result, or `None` if evaluation fails or the result
    /// is not an integer.
    pub fn evaluate_unsigned(&self) -> Option<u64> {
        unsafe {
            let result = clang_Cursor_Evaluate(self.0);
            if result.is_null() {
                return None;
            }
            let kind = clang_EvalResult_getKind(result);
            let value = if kind == CXEval_Int {
                Some(clang_EvalResult_getAsUnsigned(result))
            } else {
                None
            };
            clang_EvalResult_dispose(result);
            value
        }
    }

    pub fn ty(&self) -> Type {
        Type(unsafe { clang_getCursorType(self.0) })
    }

    /// True when this field declaration is a bit-field (e.g. `int x : 4`).
    pub fn is_bit_field(&self) -> bool {
        unsafe { clang_Cursor_isBitField(self.0) != 0 }
    }

    /// True when this struct/union declaration is an *anonymous record member*:
    /// an aggregate declared inside another aggregate with no member declarator,
    /// whose fields are promoted into the parent (the C11 / MSVC anonymous
    /// struct/union idiom, e.g. the nested `union { ... };` inside `PROPVARIANT`).
    /// Such members produce no `FieldDecl`, so they must be reconstructed
    /// explicitly when rebuilding the parent's field list. This holds even when
    /// the aggregate carries a tag name but no instance name (e.g.
    /// `struct tag_inner_PROPVARIANT { ... };` used as a union arm).
    pub fn is_anonymous_record(&self) -> bool {
        unsafe { clang_Cursor_isAnonymousRecordDecl(self.0) != 0 }
    }

    /// The declared width in bits of a bit-field field declaration, or `-1`
    /// when the cursor is not a bit-field.  A zero-width bit-field (`int : 0`)
    /// reports `0` and is used purely to force the next field onto a fresh
    /// storage unit.
    pub fn bit_field_width(&self) -> i32 {
        unsafe { clang_getFieldDeclBitWidth(self.0) }
    }

    pub fn typedef_underlying_type(&self) -> Type {
        Type(unsafe { clang_getTypedefDeclUnderlyingType(self.0) })
    }

    pub fn result_type(&self) -> Type {
        Type(unsafe { clang_getCursorResultType(self.0) })
    }

    pub fn language(&self) -> CXLanguageKind {
        unsafe { clang_getCursorLanguage(self.0) }
    }

    /// Returns a stable string key `"filename:line:col"` that uniquely
    /// identifies this cursor's source location within a translation unit.
    ///
    /// This is used to key anonymous struct/union declarations in the
    /// `tag_rename` map because `clang_getCursorSpelling` returns an empty
    /// string for every anonymous type, making the spelling unsuitable as a
    /// unique identifier.
    pub fn location_id(&self) -> String {
        unsafe {
            let loc = clang_getCursorLocation(self.0);
            let mut source_file: CXFile = std::ptr::null_mut();
            let mut line: u32 = 0;
            let mut col: u32 = 0;
            clang_getExpansionLocation(
                loc,
                &mut source_file,
                &mut line,
                &mut col,
                std::ptr::null_mut(),
            );
            let filename = if source_file.is_null() {
                String::new()
            } else {
                to_string(clang_getFileName(source_file))
            };
            format!("{filename}:{line}:{col}")
        }
    }
}

pub struct Type(CXType);

impl Type {
    pub fn kind(&self) -> CXTypeKind {
        self.0.kind
    }

    /// The type's spelling, e.g. `void (int) __attribute__((noreturn))` for a
    /// `__declspec(noreturn)` function type.
    pub fn spelling(&self) -> String {
        to_string(unsafe { clang_getTypeSpelling(self.0) })
    }

    pub fn ty(&self) -> Cursor {
        Cursor(unsafe { clang_getTypeDeclaration(self.0) })
    }

    pub fn pointee_type(&self) -> Self {
        Self(unsafe { clang_getPointeeType(self.0) })
    }

    pub fn is_const(&self) -> bool {
        unsafe { clang_isConstQualifiedType(self.0) != 0 }
    }

    pub fn underlying_type(&self) -> Self {
        Self(unsafe { clang_Type_getNamedType(self.0) })
    }

    /// The fully-resolved canonical type (all typedefs and elaborations stripped).
    pub fn canonical_type(&self) -> Self {
        Self(unsafe { clang_getCanonicalType(self.0) })
    }

    pub fn is_function_pointer(&self) -> bool {
        self.function_pointee().is_some()
    }

    pub fn function_pointee(&self) -> Option<Self> {
        match self.kind() {
            // A bare function-type typedef (`typedef RET NAME(ARGS)`) carries the same
            // signature as the pointer form and is emitted as the same callback.
            CXType_FunctionProto | CXType_FunctionNoProto => Some(Self(self.0)),
            CXType_Pointer => {
                let pointee = self.pointee_type();
                if pointee.kind() == CXType_FunctionProto
                    || pointee.kind() == CXType_FunctionNoProto
                {
                    return Some(pointee);
                }
                None
            }
            _ => None,
        }
    }

    pub fn num_arg_types(&self) -> i32 {
        unsafe { clang_getNumArgTypes(self.0) }
    }

    pub fn arg_type(&self, index: u32) -> Self {
        Self(unsafe { clang_getArgType(self.0, index) })
    }

    pub fn fn_result_type(&self) -> Self {
        Self(unsafe { clang_getResultType(self.0) })
    }

    pub fn array_element_type(&self) -> Self {
        Self(unsafe { clang_getArrayElementType(self.0) })
    }

    pub fn array_size(&self) -> usize {
        unsafe { clang_getArraySize(self.0) as usize }
    }

    /// Returns the alignment of this type in **bytes**, as reported by
    /// `clang_Type_getAlignOf`.  Returns a negative value (one of the
    /// `CXTypeLayoutError_*` constants) when the alignment cannot be
    /// determined (e.g. the type is incomplete or invalid).
    pub fn align_of(&self) -> i64 {
        unsafe { clang_Type_getAlignOf(self.0) }
    }

    /// Returns the size of this type in **bytes**, as reported by
    /// `clang_Type_getSizeOf`.  Returns a negative value (one of the
    /// `CXTypeLayoutError_*` constants) when the size cannot be determined.
    pub fn size_of(&self) -> i64 {
        unsafe { clang_Type_getSizeOf(self.0) }
    }

    /// Returns `true` if this is a variadic function type (has a trailing `...`
    /// parameter).  For a `CXCursor_FunctionDecl` cursor call `cursor.ty().is_variadic()`.
    pub fn is_variadic(&self) -> bool {
        unsafe { clang_isFunctionTypeVariadic(self.0) != 0 }
    }

    /// Returns `true` if this type is a COM-style abstract interface (a record
    /// type whose declaration has at least one pure-virtual method).
    ///
    /// `CXType_Elaborated` is unwrapped transparently because clang frequently
    /// wraps record types in an elaborated-type node in C++ mode.
    ///
    /// `CXType_Typedef` is also unwrapped so that forward-declared interfaces
    /// (`typedef struct IC IC;`) are detected correctly when the pointee type
    /// is represented as the typedef rather than the underlying record.
    ///
    /// `has_pure_virtual_methods()` additionally follows `clang_getCursorDefinition`
    /// so that a forward-declaration cursor (which has no children) never
    /// falsely suppresses interface detection.
    pub fn is_interface(&self) -> bool {
        match self.kind() {
            CXType_Record => {
                let decl = self.ty();
                decl.has_pure_virtual_methods() || decl.has_interface_base()
            }
            CXType_Elaborated => self.underlying_type().is_interface(),
            CXType_Typedef => self.ty().typedef_underlying_type().is_interface(),
            _ => false,
        }
    }

    /// Detects the `DECLARE_HANDLE(X)` idiom: a typedef whose underlying type
    /// is `struct X__ *` (a pointer to a record tagged `<name>__`).
    ///
    /// `DECLARE_HANDLE(HWND)` expands to `typedef struct HWND__ *HWND`, so the
    /// only structural signal is the conventional `<typedef>__` tag name. Such
    /// typedefs carry no payload beyond identity and are emitted as opaque
    /// `*mut void` handles (matching the hand-authored `Foundation::HANDLE`),
    /// rather than as a pointer to a one-off empty tag struct.
    ///
    /// The underlying type is canonicalised first so a SAL-annotated handle
    /// (`typedef __RPC_unique_pointer struct HSTRING__ *HSTRING`, where the SAL
    /// macro expands to an `__attribute__((annotate(…)))` wrapper) is recognised
    /// the same as the bare `DECLARE_HANDLE` form; canonicalisation also strips
    /// the elaboration/typedef sugar on the pointee tag.
    pub fn is_handle_tag(&self, name: &str) -> bool {
        let canonical = self.canonical_type();
        if canonical.kind() != CXType_Pointer {
            return false;
        }
        let pointee = canonical.pointee_type();
        if pointee.kind() != CXType_Record {
            return false;
        }
        pointee.ty().name() == format!("{name}__")
    }

    /// Convert this clang type to a metadata `Type`.
    ///
    /// `parser` carries the shared parse context: the current namespace,
    /// reference map, tag-rename map, and the `pending_typedefs` accumulator
    /// for typedef declarations from included headers.
    pub fn to_type(&self, parser: &mut Parser<'_>) -> metadata::Type {
        match self.kind() {
            CXType_Void => metadata::Type::Void,
            CXType_Bool => metadata::Type::Bool,
            CXType_Char_U | CXType_UChar => metadata::Type::U8,
            CXType_UShort => metadata::Type::U16,
            CXType_UInt => metadata::Type::U32,
            CXType_ULong => metadata::Type::U32,
            CXType_ULongLong => metadata::Type::U64,
            CXType_Char_S | CXType_SChar => metadata::Type::I8,
            CXType_Short => metadata::Type::I16,
            CXType_Int => metadata::Type::I32,
            CXType_Long => metadata::Type::I32,
            CXType_LongLong => metadata::Type::I64,
            CXType_Float => metadata::Type::F32,
            CXType_Double => metadata::Type::F64,
            // MSVC `long double` is 64-bit (identical to `double`).
            CXType_LongDouble => metadata::Type::F64,
            CXType_WChar => metadata::Type::U16,
            CXType_Char16 => metadata::Type::U16,
            CXType_Char32 => metadata::Type::U32,
            CXType_Enum | CXType_Record => {
                let decl = self.ty();
                let tag_name = decl.name();
                // For anonymous types (empty or "(anonymous …)") the cursor
                // spelling is not a usable key; fall back to the source
                // location which is unique per declaration site.
                let name = if is_anonymous_name(&tag_name) {
                    parser
                        .tag_rename
                        .get(&decl.location_id())
                        .cloned()
                        .unwrap_or(tag_name)
                } else {
                    // Apply the tag→typedef rename so that the internal tag (e.g. `_TEST`)
                    // is always replaced by its public typedef alias (e.g. `TEST`).
                    parser
                        .tag_rename
                        .get(&tag_name)
                        .cloned()
                        .unwrap_or(tag_name)
                };
                // An inline anonymous enum used directly as a field/parameter type
                // (e.g. `enum { ElementType, TextType } Type;` inside `_WSDXML_NODE`)
                // has no name to reference — only a typedef or MIDL tag would have
                // supplied one via the rename map above. Its constants are emitted
                // separately as free constants, so the value itself is faithfully the
                // enum's underlying integer type.
                if self.kind() == CXType_Enum && is_anonymous_name(&name) {
                    return decl.enum_repr().to_type(parser);
                }
                let ns = if parser.header_root.is_some() {
                    // Flat namespace: every in-closure record resolves to the single
                    // root namespace; the defining header only selects the output file.
                    parser.namespace.to_string()
                } else {
                    parser
                        .ref_map
                        .get(&name)
                        .map_or(parser.namespace, |s| s.as_str())
                        .to_string()
                };
                // An incomplete record that is *never* defined anywhere in the
                // translation unit and is only referenced through a pointer (e.g.
                // the CRT's `struct __crt_locale_data`, mentioned solely as
                // `struct __crt_locale_data *locinfo;` with no top-level forward
                // declaration) would otherwise leave a dangling reference. Schedule
                // an opaque struct in the forward declaration's defining-header file
                // so it resolves.
                if parser.header_root.is_some()
                    && !is_anonymous_name(&name)
                    && !name.ends_with("__")
                    && !decl.has_definition()
                    && let Some(stem) = header_stem_of(&decl.definition())
                {
                    parser.pending_opaque.push((stem, name.clone()));
                }
                metadata::Type::value_named(&ns, &name)
            }
            CXType_Elaborated => self.underlying_type().to_type(parser),
            CXType_Typedef => {
                let decl = self.ty();
                let name = decl.name();
                // A string-pointer alias (`LPCWSTR`, `LPWSTR`, `LPOLESTR`, the `P*`/`PC*`
                // spellings) normalises to its canonical `PWSTR`/`PCWSTR`/`PSTR`/`PCSTR`
                // at *every* site — field, return, or parameter — so bindgen's core string
                // projection applies uniformly (an `LPCWSTR` field would otherwise become a
                // raw `*const u16`, unlike an `LPCWSTR` parameter). SAL later re-selects the
                // const variant for parameters. Universal like `guid_alias`/`void_pointer_alias`
                // below, so it is resolved once here ahead of the mode split. See ledger #5.
                //
                // Gated to the flat per-header scrape: there the four canonical wrappers are
                // defined locally (`winnt.rdl`) in the single root namespace and resolve by
                // name. A *namespaced* scrape (WebView2) instead references an external
                // reference winmd whose const variants (`PCWSTR`/`PCSTR`) are not distinct
                // types (win32metadata models them as `const PWSTR`); there the existing
                // mode-split resolution — `ref_map` for the mutable base, `pending_typedefs`
                // for the local const wrapper, plus the parameter-level `apply_sal_constness`
                // — already yields the canonical spellings, so forcing it here would drop the
                // local definition and leave the reference dangling ("type not found").
                if parser.header_root.is_some()
                    && let Some(normalized) = normalize_string_alias(parser.namespace, &name)
                {
                    return normalized;
                }
                if parser.header_root.is_some() {
                    // Flat namespace, fully faithful: a named typedef is *not*
                    // collapsed to its primitive but resolves to the single root
                    // namespace by its own name, where it is emitted in its
                    // defining-header file (`type HRESULT = i32`, `struct PROPVARIANT`,
                    // `type CRM_PROTOCOL_ID = GUID`, …). Whether the typedef is a
                    // record's public name or a distinct alias, the reference is by
                    // the typedef's name, which resolves within the flat namespace.
                    // (`LSTATUS` is the sole remap — the Win32 error-code domain.)
                    if let Some(remapped) = error_code_typedef(&name) {
                        metadata::Type::value_named(parser.namespace, remapped)
                    } else if let Some(scalar) = fundamental_scalar(&name) {
                        // A pure fixed-width portability alias (`DWORD` -> u32) carries no
                        // semantics beyond its bits; collapse it out of the canon. Every
                        // other scalar typedef (`HFILE`, `ATOM`, `COLORREF`, `LRESULT`, …)
                        // is preserved by name; see [`fundamental_scalar`].
                        scalar
                    } else if let Some(scalar) = floating_typedef(self) {
                        // A floating-point typedef (`FLOAT`, `DOUBLE`, `DATE`, `D3DVALUE`,
                        // the OLE/GL/SQL float aliases, chained `UI_ANIMATION_SECONDS` -> …)
                        // collapses structurally to `f32`/`f64`. Unlike the *integer* side —
                        // where domain names (`HFILE`/`COLORREF`) are byte-identical to the
                        // portability spellings and so must be told apart by name (see
                        // [`fundamental_scalar`]) — the reference metadata drops *every*
                        // floating typedef (zero `NativeTypedef`s with an `f32`/`f64` value),
                        // so there is no domain-vs-noise split to preserve and the collapse is
                        // decided by canonical kind, not a curated list. See [`floating_typedef`].
                        scalar
                    } else if let Some(scalar) = pointer_sized_abi(&name) {
                        // A pointer-sized ABI alias (`ULONG_PTR`, `SIZE_T`, `LONG_PTR`, …)
                        // collapses to `usize`/`isize` just like the fixed-width aliases:
                        // it carries no semantics beyond being pointer-sized, and the
                        // reference metadata has no such `type` item. Collapsing here (vs.
                        // emitting a named alias whose canonical width resolves per-arch)
                        // also keeps it architecture-neutral — no spurious x86-vs-64-bit
                        // `#[arch]` split. See [`pointer_sized_abi`].
                        scalar
                    } else if guid_alias(&name) {
                        // `IID`/`CLSID`/`FMTID` are `typedef GUID X` synonyms — no distinct
                        // ABI, only a documentation name. Collapse them to `GUID` rather than
                        // emitting redundant `type IID = GUID` aliases, matching the reference
                        // metadata and enabling the ergonomic `QueryInterface<T>()`/
                        // `Resolve<T>()` COM projection. See [`guid_alias`]; mirrors the
                        // `fundamental_scalar` (`DWORD` -> u32) collapse.
                        metadata::Type::value_named(parser.namespace, "GUID")
                    } else if let Some(ptr) = void_pointer_alias(&name) {
                        // `PVOID`/`LPVOID`/`LPCVOID`/... are generic void-pointer portability
                        // spellings with no domain meaning; collapse them to the raw
                        // `*mut void` / `*const void` they spell at every site (matching the
                        // reference metadata's bare `*mut c_void`), rather than emitting a
                        // named alias. The pointer-world analog of the `DWORD` -> u32 collapse;
                        // a `void*` *handle* (`HANDLE`) is excluded and stays named. See
                        // [`void_pointer_alias`].
                        ptr
                    } else {
                        metadata::Type::value_named(parser.namespace, &name)
                    }
                } else if let Some(ns) = parser.ref_map.get(&name) {
                    // Type is known in the reference metadata — use the qualified name.
                    metadata::Type::value_named(ns, &name)
                } else if guid_alias(&name) {
                    // `IID`/`CLSID`/`FMTID` collapse to `GUID` in every mode (see the
                    // header_root branch above and [`guid_alias`]).
                    metadata::Type::value_named(parser.namespace, "GUID")
                } else if let Some(ptr) = void_pointer_alias(&name) {
                    // Generic void-pointer aliases collapse to `*mut`/`*const void` in every
                    // mode (see the header_root branch above and [`void_pointer_alias`]).
                    ptr
                } else if let Some(scalar) = collapse_scalar_typedef(&name, self) {
                    // A fundamental scalar typedef that the reference does not preserve
                    // as a distinct type (DWORD -> u32, UINT -> u32, ULONG_PTR -> usize,
                    // ...). Collapse to the primitive so it is not duplicated as a
                    // per-namespace `type` alias, matching the canonical Win32 metadata
                    // (which has no `DWORD`/`UINT`/`ULONG_PTR` types).
                    scalar
                } else if decl.is_from_main_file() {
                    // Local typedef — it will be emitted separately as a `type` item.
                    metadata::Type::value_named(parser.namespace, &name)
                } else {
                    // A non-scalar typedef from an included/system header that is not in
                    // the reference (e.g. a handle struct): preserve the name and
                    // schedule its definition for emission in a follow-up pass.
                    parser.pending_typedefs.push(decl);
                    metadata::Type::value_named(parser.namespace, &name)
                }
            }
            CXType_Pointer => {
                let pointee = self.pointee_type();
                // Function pointers map to opaque *mut u8; they are emitted
                // separately as callbacks via `Callback::parse`.
                if pointee.kind() == CXType_FunctionProto
                    || pointee.kind() == CXType_FunctionNoProto
                {
                    return metadata::Type::PtrMut(Box::new(metadata::Type::U8), 1);
                }
                // Interface types are implied pointers in Windows metadata and RDL:
                // `IA*` is written as `IA` and `IA**` is written as `*mut IA`.
                // Strip one level of pointer indirection when the pointee is an
                // interface so the generated RDL matches the Windows convention.
                if pointee.is_interface() {
                    return pointee.to_type(parser);
                }
                let inner = pointee.to_type(parser);
                if pointee.is_const() {
                    // Flatten consecutive const-pointer levels: PtrConst(PtrConst(T, n), 1) → PtrConst(T, n+1)
                    match inner {
                        metadata::Type::PtrConst(t, n) => metadata::Type::PtrConst(t, n + 1),
                        inner => metadata::Type::PtrConst(Box::new(inner), 1),
                    }
                } else {
                    // Flatten consecutive mut-pointer levels: PtrMut(PtrMut(T, n), 1) → PtrMut(T, n+1)
                    match inner {
                        metadata::Type::PtrMut(t, n) => metadata::Type::PtrMut(t, n + 1),
                        inner => metadata::Type::PtrMut(Box::new(inner), 1),
                    }
                }
            }
            CXType_LValueReference => {
                // A C++ reference (`T&` / `const T&`) has no ABI representation of
                // its own; it is passed exactly like a pointer. `RefConst`/`RefMut`
                // model WinRT logical metadata (`ELEMENT_TYPE_CMOD_REQD IsConst` /
                // `BYREF`), not the C/Rust ABI, so map references to pointers to
                // match the true calling convention (as win32metadata does).
                let pointee = self.pointee_type();
                // Interface types are implied pointers in Windows metadata: `IA&`
                // is written as `IA`, mirroring the `IA*` handling above.
                if pointee.is_interface() {
                    return pointee.to_type(parser);
                }
                let inner = pointee.to_type(parser);
                if pointee.is_const() {
                    match inner {
                        metadata::Type::PtrConst(t, n) => metadata::Type::PtrConst(t, n + 1),
                        inner => metadata::Type::PtrConst(Box::new(inner), 1),
                    }
                } else {
                    match inner {
                        metadata::Type::PtrMut(t, n) => metadata::Type::PtrMut(t, n + 1),
                        inner => metadata::Type::PtrMut(Box::new(inner), 1),
                    }
                }
            }
            CXType_ConstantArray => {
                let element = self.array_element_type().to_type(parser);
                let size = self.array_size();
                metadata::Type::ArrayFixed(Box::new(element), size)
            }
            CXType_IncompleteArray => {
                // A flexible array member (`Type field[];`) is an unsized
                // trailing array.  Represent it faithfully as a zero-length
                // fixed array rather than guessing a placeholder length.
                let element = self.array_element_type().to_type(parser);
                metadata::Type::ArrayFixed(Box::new(element), 0)
            }
            // A bare function type reaching a value position (e.g. a typedef alias of
            // another function-type typedef) decays to a function pointer; represent
            // it as an opaque pointer rather than panicking. Function-pointer typedefs
            // proper are handled earlier as callbacks.
            CXType_FunctionProto | CXType_FunctionNoProto => {
                metadata::Type::PtrMut(Box::new(metadata::Type::Void), 1)
            }
            rest => panic!(
                "unhandled type kind {rest:?}: spelling={:?} canonical={:?} decl_at={}",
                self.spelling(),
                self.canonical_type().spelling(),
                self.ty().location_id()
            ),
        }
    }
}

/// Collapse a fundamental scalar typedef to its primitive [`metadata::Type`].
///
/// Returns `Some` when `name`/`ty` is a C scalar typedef that the canonical Win32
/// metadata does not preserve as a distinct named type, so it should be emitted as
/// the underlying primitive rather than a per-namespace `type` alias.
///
/// Pointer-sized integer typedefs from `basetsd.h` (`ULONG_PTR`, `SIZE_T`, ...) and
/// the C runtime (`size_t`, `intptr_t`, `ptrdiff_t`, ...) are `usize`/`isize` in the
/// Windows ABI, but on a 64-bit parse their canonical type is an indistinguishable
/// 64-bit integer; they are recognised by name (a small, ABI-defined set) so they are
/// not mistaken for `u64`/`i64`. Every other typedef is
/// collapsed only when its fully-resolved canonical type is a builtin scalar, so
/// handle/pointer/record typedefs are left untouched.
///
/// Callers must check the reference metadata first: a scalar typedef the reference
/// *does* preserve (e.g. `HRESULT`, `BOOL`) must resolve to that type, not collapse.
fn collapse_scalar_typedef(name: &str, ty: &Type) -> Option<metadata::Type> {
    if let Some(scalar) = pointer_sized_abi(name) {
        return Some(scalar);
    }

    let canonical = ty.canonical_type();
    is_fundamental_scalar_kind(canonical.kind()).then(|| scalar_kind_to_type(canonical.kind()))
}

/// Collapse a typedef whose fully-resolved canonical type is a floating-point primitive
/// to the bare Rust primitive (`float`/`double`/`long double` -> `f32`/`f64`).
///
/// Where the *integer* portability aliases need a curated name list (see
/// [`fundamental_scalar`]) — because domain typedefs like `HFILE`/`COLORREF` are
/// byte-for-byte identical to `DWORD`/`WORD` and only their *name* marks them as worth
/// keeping — the floating side has no such distinction: the reference metadata drops
/// **every** floating typedef (there are zero `NativeTypedef`s with an `f32`/`f64` value —
/// `FLOAT`, `DOUBLE`, `DATE`, `REFTIME`, the OLE/GL/SQL float aliases, …). So the collapse
/// is structural, keyed on clang's canonical kind, which also transparently handles chained
/// aliases (`UI_ANIMATION_SECONDS` -> `DOUBLE` -> `double`). MSVC `long double` is 64-bit,
/// matching the direct-`double` mapping in [`Type::to_type`].
///
/// The same predicate backs the definition-emission skip in [`Typedef::parse`], so a
/// floating typedef is never emitted as a redundant `type FLOAT = f32` item.
pub(crate) fn floating_typedef(ty: &Type) -> Option<metadata::Type> {
    match ty.canonical_type().kind() {
        CXType_Float => Some(metadata::Type::F32),
        CXType_Double | CXType_LongDouble => Some(metadata::Type::F64),
        _ => None,
    }
}

/// The fundamental C builtin scalar kinds (`unsigned long`, `int`, `wchar_t`, `float`, …)
/// that map to a Rust primitive via [`scalar_kind_to_type`].
fn is_fundamental_scalar_kind(kind: CXTypeKind) -> bool {
    matches!(
        kind,
        CXType_Bool
            | CXType_Char_U
            | CXType_UChar
            | CXType_UShort
            | CXType_UInt
            | CXType_ULong
            | CXType_ULongLong
            | CXType_Char_S
            | CXType_SChar
            | CXType_Short
            | CXType_Int
            | CXType_Long
            | CXType_LongLong
            | CXType_Float
            | CXType_Double
            | CXType_WChar
            | CXType_Char16
            | CXType_Char32
    )
}

/// The pure fixed-width integer/char *portability* typedefs — the C and Win32 spellings
/// that name "an integer of N bits" and nothing more (`DWORD`, `WORD`, `LONG`, `UINT`,
/// the fixed-width `INTn`/`UINTn`, the C99 `intN_t`/`uintN_t`, `WCHAR`, `CHAR`, …). Each
/// maps to the Rust primitive of its width; `windows-bindgen` treats `DWORD` and `u32`
/// identically, so the alias is pure noise and collapses at every use site (emitting no
/// `type` item).
///
/// This is a **curated collapse-list**, and scalar typedefs are *preserved by default* —
/// only the names listed here collapse. The determination cannot be structural: `HFILE`
/// (`typedef int`), `ATOM` (`typedef WORD`), and `COLORREF` (`typedef DWORD`) are
/// byte-for-byte identical to `DWORD`/`WORD` at the type level, so only the *name*
/// distinguishes a meaningful domain type — kept as `type HFILE = i32`, `type ATOM = u16`,
/// `type COLORREF = u32` — from pure portability noise. Pointer-sized aliases
/// ([`pointer_sized_abi`]) and the error-code domain ([`error_code_typedef`]) are handled
/// separately; every remaining scalar typedef (`HRESULT`, `BOOL`, `BOOLEAN`, `NTSTATUS`,
/// the domain handles/ids, …) is preserved by name.
///
/// The same list backs the const-cast collapse in [`parse_named_cast`], so a typedef and
/// any constant typed by it never disagree (e.g. `const HFILE_ERROR: HFILE`,
/// `const INVALID_ATOM: ATOM` — both resolve because `HFILE`/`ATOM` stay named).
pub(crate) fn fundamental_scalar(name: &str) -> Option<metadata::Type> {
    Some(match name {
        "BYTE" | "UCHAR" | "UINT8" | "uint8_t" => metadata::Type::U8,
        "WORD" | "USHORT" | "WCHAR" | "UINT16" | "uint16_t" => metadata::Type::U16,
        "DWORD" | "UINT" | "ULONG" | "DWORD32" | "UINT32" | "ULONG32" | "uint32_t" => {
            metadata::Type::U32
        }
        "QWORD" | "ULONGLONG" | "DWORD64" | "UINT64" | "ULONG64" | "uint64_t" => {
            metadata::Type::U64
        }
        "CHAR" | "INT8" | "int8_t" => metadata::Type::I8,
        "SHORT" | "INT16" | "int16_t" => metadata::Type::I16,
        "INT" | "LONG" | "INT32" | "LONG32" | "int32_t" => metadata::Type::I32,
        "LONGLONG" | "INT64" | "LONG64" | "int64_t" => metadata::Type::I64,
        _ => return None,
    })
}

/// Recognises the `GUID` synonym typedefs (`IID`, `CLSID`, `FMTID`, `UUID`) — each a
/// `typedef GUID X` with no distinct ABI or semantics beyond a documentation-only name.
/// They collapse to the `GUID` struct itself (which the `windows` projection maps to the
/// `System.Guid` intrinsic), exactly as [`fundamental_scalar`] collapses `DWORD` -> `u32`:
/// the redundant `type IID = GUID` alias is dropped and every reference resolves straight
/// to `GUID`. This matches the reference metadata (which carries no `IID`/`CLSID`/`FMTID`/
/// `UUID` types) and lets bindgen apply the ergonomic `QueryInterface<T>()` / `Resolve<T>()`
/// COM projection, which keys off a `*const GUID` companion to the `ComOutPtr` out-param.
///
/// `REFIID`/`REFCLSID`/`REFGUID` are the `const *` forms; they collapse structurally to
/// `*const GUID` once their `IID`/`CLSID` pointee resolves through here.
pub(crate) fn guid_alias(name: &str) -> bool {
    matches!(name, "IID" | "CLSID" | "FMTID" | "UUID")
}

/// Recognises the generic `void*` portability aliases (`PVOID`, `LPVOID`, `LPCVOID`, …)
/// and returns the raw pointer they spell — `*mut void` for the writable spellings,
/// `*const void` for the `const void*` ones. These carry no domain meaning beyond
/// "a void pointer": they are the pointer-world analog of [`fundamental_scalar`]'s
/// `DWORD` -> `u32` (a pure spelling of `unsigned long`), so they collapse at **every**
/// use site — parameter, return, field, or nested pointer — and no `type LPVOID = …`
/// alias item is emitted, matching the reference metadata (which has a bare `*mut c_void`
/// everywhere and no such alias types).
///
/// The collapse is name-keyed rather than structural because a `void*` *handle*
/// (`HANDLE`) is structurally identical but **semantic** — it stays named. That is the
/// same `HFILE`-vs-`DWORD` judgement [`fundamental_scalar`] makes: only the generic-void
/// spellings are listed here; handles are excluded and kept named by the structural
/// handle rule.
pub(crate) fn void_pointer_alias(name: &str) -> Option<metadata::Type> {
    Some(match name {
        "PVOID" | "LPVOID" | "PVOID64" => metadata::Type::PtrMut(Box::new(metadata::Type::Void), 1),
        "LPCVOID" | "PCVOID" | "LPCTVOID" => {
            metadata::Type::PtrConst(Box::new(metadata::Type::Void), 1)
        }
        _ => return None,
    })
}

/// Recognises a pointer-sized integer typedef by its ABI-defined name and returns
/// `usize`/`isize`. Covers both the Windows aliases from `basetsd.h` (`ULONG_PTR`,
/// `UINT_PTR`, `LONG_PTR`, `SIZE_T`, ...) and the C-runtime equivalents (`size_t`,
/// `uintptr_t`, `intptr_t`, `ptrdiff_t`). On a single 64-bit parse their canonical
/// type is an indistinguishable 64-bit integer, so the name is the only signal that
/// they are pointer-sized — recognising it keeps them architecture-neutral (matching
/// the canonical Win32 metadata) instead of being frozen to `u64`/`i64`.
///
/// In flat/per-header mode these names **collapse** exactly like [`fundamental_scalar`]:
/// every reference resolves to `usize`/`isize` and no `type ULONG_PTR = …` item is
/// emitted (matching the reference metadata, which has no such types). Collapsing is
/// what makes them architecture-neutral in a multi-arch scrape — emitting a named alias
/// instead would freeze the width per-arch (`u32` on x86, `usize` on 64-bit) and
/// arch-merge would then split it under a spurious `#[arch]` gate.
pub(crate) fn pointer_sized_abi(name: &str) -> Option<metadata::Type> {
    match name {
        "UINT_PTR" | "ULONG_PTR" | "DWORD_PTR" | "SIZE_T" | "size_t" | "rsize_t" | "uintptr_t" => {
            Some(metadata::Type::USize)
        }
        "INT_PTR" | "LONG_PTR" | "SSIZE_T" | "intptr_t" | "ptrdiff_t" => {
            Some(metadata::Type::ISize)
        }
        _ => None,
    }
}

/// Remaps `LSTATUS` to the Win32 error-code domain type `WIN32_ERROR`.
///
/// `typedef LONG LSTATUS` is, at the C level, a signed 32-bit integer, but it is
/// *definitionally* a Win32 error code — the registry (`Reg*`) and `shlwapi` APIs
/// return `ERROR_*` values through it, exactly the unsigned domain the `WIN32_ERROR`
/// type (and the `ERROR_*` constants, now `u32`) models. Faithful `i32` would clash
/// with every consumer that treats the result as an unsigned error code. So the name
/// is remapped to `WIN32_ERROR` (a plain `type WIN32_ERROR = u32`) at both its
/// definition ([`Typedef::parse`]) and every reference (`to_type`), matching the
/// reference metadata's `WIN32_ERROR` without adopting win32metadata's giant synthetic
/// error *enum*. This is domain typing keyed on one canonical SDK typedef, not
/// per-symbol curation.
pub(crate) fn error_code_typedef(name: &str) -> Option<&'static str> {
    (name == "LSTATUS").then_some("WIN32_ERROR")
}

/// The single source of truth for the handful of parameter aliases whose treatment
/// **cannot be decided structurally** and so must be keyed on the alias's spelling.
///
/// Structure alone is ambiguous for these: a `void*` *handle* (`HANDLE`) and a `void*`
/// *data pointer* (`PVOID`) are the same C type; `BSTR` and `LPCWSTR` are both
/// `wchar_t*`. Everything **not** listed in [`alias_policy`] is decided purely
/// structurally by [`collapse_pointer_alias_param`] (interface / handle-tag /
/// function-pointer / raw-pointer collapse) and needs no name entry — that keeps the
/// name-based editorialising to this one small, auditable table rather than the scattered
/// per-type mappings that make external metadata unmaintainable.
#[derive(Clone, Copy)]
enum AliasPolicy {
    /// A canonical string-pointer wrapper, kept *named* so the `windows` projection can
    /// map it to an ergonomic string type (rather than a raw `*mut u16` / `*const i8`).
    /// `canonical` is the variant this exact spelling denotes; `mut_name`/`const_name` are
    /// the writable/read-only variants SAL selects between (`PWSTR`↔`PCWSTR`,
    /// `PSTR`↔`PCSTR`). See ledger #4/#5.
    String {
        canonical: &'static str,
        mut_name: &'static str,
        const_name: &'static str,
    },
    /// Kept named verbatim, never collapsed. `BSTR` is a length-prefixed,
    /// `SysAllocString`-owned COM string, not a bare `OLECHAR*`. See ledger #5.
    KeepNamed,
}

/// Look up the name-keyed [`AliasPolicy`] for a parameter alias, or `None` to fall through
/// to the structural rules. This is the one place the string wrappers and `BSTR` are
/// enumerated. (Generic `void*` aliases are handled earlier via [`void_pointer_alias`],
/// which collapses them at every site, not just parameters.)
fn alias_policy(name: &str) -> Option<AliasPolicy> {
    const WIDE: (&str, &str) = ("PWSTR", "PCWSTR");
    const NARROW: (&str, &str) = ("PSTR", "PCSTR");
    Some(match name {
        "LPWSTR" | "PWSTR" => AliasPolicy::String {
            canonical: WIDE.0,
            mut_name: WIDE.0,
            const_name: WIDE.1,
        },
        "LPCWSTR" | "PCWSTR" => AliasPolicy::String {
            canonical: WIDE.1,
            mut_name: WIDE.0,
            const_name: WIDE.1,
        },
        "LPSTR" | "PSTR" => AliasPolicy::String {
            canonical: NARROW.0,
            mut_name: NARROW.0,
            const_name: NARROW.1,
        },
        "LPCSTR" | "PCSTR" => AliasPolicy::String {
            canonical: NARROW.1,
            mut_name: NARROW.0,
            const_name: NARROW.1,
        },
        // The OLE string family (`OLECHAR` = `wchar_t`): same wide wrappers as `LP*WSTR`.
        "LPOLESTR" | "POLESTR" => AliasPolicy::String {
            canonical: WIDE.0,
            mut_name: WIDE.0,
            const_name: WIDE.1,
        },
        "LPCOLESTR" | "PCOLESTR" => AliasPolicy::String {
            canonical: WIDE.1,
            mut_name: WIDE.0,
            const_name: WIDE.1,
        },
        "BSTR" => AliasPolicy::KeepNamed,
        _ => return None,
    })
}

/// The canonical `PWSTR`/`PCWSTR`/`PSTR`/`PCSTR` spelling a string-pointer *alias*
/// normalises to, or `None` for anything that is not a collapsible string wrapper
/// (`BSTR`, being [`AliasPolicy::KeepNamed`], and every non-string alias return `None`).
///
/// Const-ness follows the alias's own spelling — `LPCWSTR`/`PCWSTR`/`LPCOLESTR`
/// denote the read-only `PCWSTR`; `LPWSTR`/`PWSTR`/`LPOLESTR` the writable `PWSTR`.
/// A name that already *is* its canonical spelling (`PCWSTR`) maps to itself; callers
/// use `canonical != name` to tell a redundant alias (`LPCWSTR`) apart from the four
/// canonical wrappers that must be preserved. See ledger #5.
pub(crate) fn string_alias_canonical(name: &str) -> Option<&'static str> {
    match alias_policy(name) {
        Some(AliasPolicy::String { canonical, .. }) => Some(canonical),
        _ => None,
    }
}

/// Normalise a string-pointer alias *reference* to its canonical `PWSTR`/`PCWSTR`/
/// `PSTR`/`PCSTR` value type, or `None` to leave the type unchanged.
///
/// Applied at **every** reference site — parameter, struct field, or return — from
/// [`Type::to_type`], so the whole corpus speaks the four canonical spellings that
/// bindgen's core string projection recognises (`LPCWSTR` fields would otherwise
/// degrade to a raw `*const u16`, unlike `LPCWSTR` parameters). SAL const-ness is
/// re-applied for parameters afterwards ([`apply_sal_constness`]); the redundant
/// alias *definitions* are suppressed in `typedef.rs` via [`string_alias_canonical`].
fn normalize_string_alias(namespace: &str, name: &str) -> Option<metadata::Type> {
    string_alias_canonical(name).map(|canonical| metadata::Type::value_named(namespace, canonical))
}

/// Collapse an `LP*`/`P*` *pointer* typedef parameter (`LPDWORD`, `PHKEY`,
/// `LPSECURITY_ATTRIBUTES`, …) to the raw pointer it spells (`*mut DWORD`, `*mut HKEY`,
/// `*const SECURITY_ATTRIBUTES`), so the pointer level — and hence its SAL-driven
/// const-ness — is expressed structurally in the ABI rather than hidden inside an opaque
/// alias that bindgen cannot const-qualify. The alias is inlined one level via
/// `to_type`, which preserves the *named* pointee (`DWORD`, `HKEY`, a record/enum) and
/// its C const-ness; only the redundant `LP*`/`P*` wrapper is dropped. See ledger #5.
///
/// Kept named (returned unchanged, or normalised): the string wrappers
/// ([`normalize_string_alias`]); non-pointer aliases (scalars like `DWORD`, records,
/// enums); and handles — a `void*` handle (`HANDLE`) or a `DECLARE_HANDLE` tag
/// (`HWND` = `struct HWND__ *`) — which are opaque values, never pointers-to-data.
fn collapse_pointer_alias_param(
    cursor_ty: &Type,
    base: metadata::Type,
    parser: &mut Parser<'_>,
) -> metadata::Type {
    let metadata::Type::ValueName(ref type_name) = base else {
        return base;
    };
    // Consult the single name-keyed policy table first; anything not listed falls through
    // to the structural rules below. (Generic `void*` aliases never reach here: `to_type`
    // has already collapsed them to raw `*mut`/`*const void` via [`void_pointer_alias`],
    // so `base` is a pointer, not a `ValueName`.)
    match alias_policy(&type_name.name) {
        // A canonical string wrapper: kept named as its `canonical` variant; SAL later
        // selects the const/non-const form.
        Some(AliasPolicy::String { canonical, .. }) => {
            return metadata::Type::value_named(&type_name.namespace, canonical);
        }
        // Kept named verbatim (`BSTR`).
        Some(AliasPolicy::KeepNamed) => return base,
        None => {}
    }
    // Resolve one typedef level; a pointer alias's underlying type is the pointer.
    let mut underlying = cursor_ty.ty().typedef_underlying_type();
    if underlying.kind() == CXType_Elaborated {
        underlying = underlying.underlying_type();
    }
    if underlying.kind() != CXType_Pointer {
        // A scalar / record / enum alias (`DWORD`, `GUID`, …) — keep it named.
        return base;
    }
    let pointee = underlying.pointee_type();
    // Canonicalise the pointee so an elaborated/typedef-sugared handle tag
    // (`struct HWND__` / `HKEY`) is classified by its underlying shape.
    let pointee_canon = pointee.canonical_type();
    match pointee_canon.kind() {
        // A `void*` handle (`HANDLE`) is an opaque value kept named; the generic-void data
        // pointers (`PVOID`, …) were already collapsed by `to_type`.
        CXType_Void => base,
        // A `DECLARE_HANDLE` tag (`struct X__ *`) is an opaque handle value.
        CXType_Record if pointee_canon.ty().name().ends_with("__") => base,
        // A function-pointer alias (`FARPROC`, …) is kept named — it is emitted as a
        // distinct callback type, not flattened to an opaque `*mut u8`.
        CXType_FunctionProto | CXType_FunctionNoProto => base,
        // Inline the alias to its raw pointer, reusing the `CXType_Pointer` conversion
        // (named pointee, const flattening, interface stripping).
        _ => underlying.to_type(parser),
    }
}

/// Override a collapsed pointer parameter's const-ness from its SAL direction:
/// `_In_`/`_In_opt_`/`_Reserved_` (read-only) → `*const`; `_Out_`/`_Inout_` (writable)
/// → `*mut`. SAL is the author's read/write contract, so it wins over the C typedef's
/// own mutability (`_In_ LPWSTR` is a *read-only* buffer). Only a raw pointer's outermost
/// level is flipped; named aliases (string wrappers, handles) and non-pointers are
/// returned unchanged. See ledger #4.
fn apply_sal_constness(ty: metadata::Type, annotation: &ParamAnnotation) -> metadata::Type {
    if !annotation.is_annotated() {
        return ty;
    }
    // In / Reserved (read-only) → const; Out / Inout (writable) → mut; a bare
    // `_*_opt_`/array annotation with no direction leaves the C const-ness intact.
    let make_const = if annotation.out_param {
        false
    } else if annotation.in_param || annotation.reserved {
        true
    } else {
        return ty;
    };
    match ty {
        metadata::Type::PtrMut(inner, n) | metadata::Type::PtrConst(inner, n) => {
            if make_const {
                metadata::Type::PtrConst(inner, n)
            } else {
                metadata::Type::PtrMut(inner, n)
            }
        }
        // A canonical string wrapper flips between its const/non-const named variant
        // (`PWSTR` ↔ `PCWSTR`, `PSTR` ↔ `PCSTR`), per the same name-keyed policy.
        metadata::Type::ValueName(ref type_name) => {
            if let Some(AliasPolicy::String {
                mut_name,
                const_name,
                ..
            }) = alias_policy(&type_name.name)
            {
                let variant = if make_const { const_name } else { mut_name };
                metadata::Type::value_named(&type_name.namespace, variant)
            } else {
                ty
            }
        }
        other => other,
    }
}

/// Resolve a parameter's metadata type: collapse `LP*`/`P*` pointer aliases to raw
/// pointers ([`collapse_pointer_alias_param`], ledger #5) then apply SAL-driven pointer
/// const-ness ([`apply_sal_constness`], ledger #4). Fields, returns and constants keep
/// their named aliases; only parameters are collapsed.
pub(crate) fn param_metadata_type(
    cursor_ty: &Type,
    annotation: &ParamAnnotation,
    parser: &mut Parser<'_>,
) -> metadata::Type {
    let base = cursor_ty.to_type(parser);
    let base = collapse_pointer_alias_param(cursor_ty, base, parser);
    let ty = apply_sal_constness(base, annotation);
    let ty = promote_null_terminated_string(ty, annotation, parser);
    requalify_string_alias(ty, parser)
}

/// Promote a raw null-terminated string *parameter* to its canonical `PWSTR`/`PCWSTR`/
/// `PSTR`/`PCSTR` wrapper, so bindgen's ergonomic string projection applies to a bare
/// `_In_z_ WCHAR const*` (no named `LP*` alias, e.g. `IDWriteFactory::CreateTextFormat`)
/// exactly as it does to the *named* aliases ([`normalize_string_alias`], ledger #9).
///
/// The `_z_` SAL bit is the null-terminated-string contract; without it a `WCHAR const*`
/// is an opaque `*const u16` buffer, so the promotion is gated on
/// [`ParamAnnotation::null_terminated`] — never on pointee width alone. A *counted* buffer
/// (`CreateTextLayout(string: *const u16, …)`, carrying a `NativeArrayInfo`) never sets the
/// bit and stays a raw pointer; the `size`/`array` guard is belt-and-suspenders for the
/// `_*_reads_z_` shapes.
///
/// The variant follows the pointer const-ness [`apply_sal_constness`] already resolved
/// from SAL direction — `*const _` → read-only (`PCWSTR`/`PCSTR`), `*mut _` → writable
/// (`PWSTR`/`PSTR`); wide (`u16`) vs narrow (`i8`/`u8`) picks the character width. Only a
/// single-level raw char pointer qualifies. Flat scrape only, like
/// [`normalize_string_alias`]: the namespaced (WebView2) scrape references a reference
/// winmd whose const wrappers are not distinct types, so a promoted `PCWSTR` would dangle.
fn promote_null_terminated_string(
    ty: metadata::Type,
    annotation: &ParamAnnotation,
    parser: &Parser<'_>,
) -> metadata::Type {
    if !annotation.null_terminated
        || parser.header_root.is_none()
        || annotation.size.is_some()
        || annotation.array.is_some()
    {
        return ty;
    }
    let (pointee, is_const) = match &ty {
        metadata::Type::PtrConst(inner, 1) => (inner.as_ref(), true),
        metadata::Type::PtrMut(inner, 1) => (inner.as_ref(), false),
        _ => return ty,
    };
    let canonical = match (pointee, is_const) {
        (metadata::Type::U16, true) => "PCWSTR",
        (metadata::Type::U16, false) => "PWSTR",
        (metadata::Type::I8 | metadata::Type::U8, true) => "PCSTR",
        (metadata::Type::I8 | metadata::Type::U8, false) => "PSTR",
        _ => return ty,
    };
    metadata::Type::value_named(parser.namespace, canonical)
}

/// Re-qualify a canonical string alias (`PWSTR`/`PCWSTR`/`PSTR`/`PCSTR`) to the
/// namespace the reference metadata defines it in.
///
/// A *namespaced* scrape (e.g. WebView2) resolves a local `LPCWSTR` typedef to its
/// own namespace, and [`apply_sal_constness`] flips it to the canonical `PCWSTR`
/// keeping that (local) namespace — but the canonical wrapper is not defined locally.
/// When the reference winmd defines it (the in-house `Windows.Win32.{PWSTR,PCWSTR,
/// PSTR,PCSTR}`), point at that definition so it resolves instead of dangling as an
/// undefined local type. In the flat scrape the canonical is absent from `ref_map`
/// (it lives in the single root namespace and already resolves by name), so this is a
/// no-op there.
fn requalify_string_alias(ty: metadata::Type, parser: &Parser<'_>) -> metadata::Type {
    if let metadata::Type::ValueName(ref type_name) = ty
        && string_alias_canonical(&type_name.name).is_some()
        && let Some(ns) = parser.ref_map.get(&type_name.name)
    {
        return metadata::Type::value_named(ns, &type_name.name);
    }
    ty
}

/// Map a builtin scalar [`CXTypeKind`] to its [`metadata::Type`] (LLP64 widths).
fn scalar_kind_to_type(kind: CXTypeKind) -> metadata::Type {
    match kind {
        CXType_Bool => metadata::Type::Bool,
        CXType_Char_U | CXType_UChar => metadata::Type::U8,
        CXType_UShort | CXType_WChar | CXType_Char16 => metadata::Type::U16,
        CXType_UInt | CXType_ULong | CXType_Char32 => metadata::Type::U32,
        CXType_ULongLong => metadata::Type::U64,
        CXType_Char_S | CXType_SChar => metadata::Type::I8,
        CXType_Short => metadata::Type::I16,
        CXType_Int | CXType_Long => metadata::Type::I32,
        CXType_LongLong => metadata::Type::I64,
        CXType_Float => metadata::Type::F32,
        CXType_Double => metadata::Type::F64,
        _ => metadata::Type::I32,
    }
}

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: CXDiagnosticSeverity,
    pub message: String,
    pub file_name: String,
    pub line: u32,
    pub column: u32,
}

impl Diagnostic {
    pub fn is_err(&self) -> bool {
        self.severity >= CXDiagnostic_Error
    }
}

/// Returns `true` if `s` matches the standard UUID format `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`
/// (8-4-4-4-12 lowercase or uppercase hex digits separated by hyphens).
pub fn is_uuid_format(s: &str) -> bool {
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 5 {
        return false;
    }
    let lengths = [8usize, 4, 4, 4, 12];
    parts
        .iter()
        .zip(lengths.iter())
        .all(|(p, &l)| p.len() == l && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Returns `true` if `name` is the spelling of an anonymous struct/union/enum.
///
/// `clang_getCursorSpelling` returns `""` for anonymous types on most libclang
/// versions; some versions return a synthesised string beginning with `"("`
/// (e.g. `"(unnamed struct at f.h:1:1)"`), and others prefix the tag keyword
/// (e.g. `"struct (unnamed at f.h:1:1)"`, as produced for anonymous structs
/// defined inside a macro expansion such as `TYPE_ALIGNMENT`). All such forms
/// are treated as anonymous.
pub fn is_anonymous_name(name: &str) -> bool {
    name.is_empty()
        || name.starts_with('(')
        || name.contains("(unnamed ")
        || name.contains("(anonymous ")
}

/// Returns `true` if `name` is a MIDL-synthesised name for an originally
/// anonymous enumeration.
///
/// When MIDL compiles IDL that contains an anonymous `enum { ... }`, it
/// generates a synthetic tag name of the form `__MIDL___MIDL_itf_<...>`.
/// Such enumerations carry no semantic identity of their own; their variants
/// should be unwrapped and emitted as top-level constants, just as truly
/// unnamed enums (detected by [`is_anonymous_name`]) are.
pub fn is_midl_anonymous_enum_name(name: &str) -> bool {
    name.starts_with("__MIDL_")
}

fn to_string(cxstr: CXString) -> String {
    unsafe {
        let cstr_ptr = clang_getCString(cxstr);

        let result = if cstr_ptr.is_null() {
            String::new()
        } else {
            CStr::from_ptr(cstr_ptr).to_string_lossy().into_owned()
        };

        clang_disposeString(cxstr);
        result
    }
}
