use super::*;

/// A Win32-style `#define` constant that has been parsed into a typed value.
#[derive(Debug)]
pub struct Const {
    pub name: String,
    pub value: metadata::Value,
}

impl Const {
    /// Try to parse a `CXCursor_MacroDefinition` cursor as a typed constant.
    ///
    /// Returns `Ok(Some(Const))` when the macro is a simple object-like macro
    /// whose body matches a recognised Win32 constant pattern, `Ok(None)` when
    /// the macro should be silently skipped (built-in, function-like, or too
    /// complex to represent as a constant).
    pub fn parse(cursor: Cursor, parser: &mut Parser<'_>) -> Result<Option<Self>, Error> {
        // Skip built-in macros (e.g. `__LINE__`, `__FILE__`).
        if cursor.is_macro_builtin() {
            return Ok(None);
        }
        // Skip function-like macros (e.g. `#define FOO(x) ...`). `is_macro_function_like`
        // is the primary check, with a source-adjacency backstop for macros it
        // misreports (e.g. `#define ASSERT(exp) ((VOID)0)`), which would otherwise leak
        // the parameter name into the constant as a bogus type.
        if cursor.is_macro_function_like()
            || parser.tu.macro_is_function_like_by_source(cursor.extent())
        {
            return Ok(None);
        }

        let name = cursor.name();
        if name.is_empty() || name.starts_with('_') {
            return Ok(None);
        }

        // Tokenize the macro definition extent.  The first token is always the
        // macro name itself; the remaining tokens are the replacement list.
        let tokens = parser.tu.tokenize(cursor.extent());
        // Body tokens = everything after the name token.
        let body: Vec<_> = tokens.into_iter().skip(1).collect();

        let Some(value) = parse_body(&body, parser.namespace, parser.ref_map, parser.header_names)
        else {
            return Ok(None);
        };

        Ok(Some(Self { name, value }))
    }

    pub fn write(&self, namespace: &str) -> Result<TokenStream, Error> {
        let name = write_ident(&self.name);
        let ty = write_type(namespace, &self.value.ty());
        let value = write_value(namespace, &self.value);
        match &self.value {
            metadata::Value::Utf8(_) => {
                let attr = native_encoding_attr("ansi");
                Ok(quote! {
                    #attr
                    const #name: #ty = #value;
                })
            }
            metadata::Value::Utf16(_) => {
                let attr = native_encoding_attr("utf-16");
                Ok(quote! {
                    #attr
                    const #name: #ty = #value;
                })
            }
            _ => Ok(quote! { const #name: #ty = #value; }),
        }
    }
}

/// A GUID constant produced from a C++ class that is only forward-declared (no body) but
/// carries a `__declspec(uuid("..."))` attribute.
///
/// This handles the MIDL pattern for COM server activation CLSIDs, e.g.:
/// ```c
/// class __declspec(uuid("e6756135-1e65-4d17-8576-610761398c3c")) DiaSource;
/// ```
/// which is emitted as: `const DiaSource: GUID = 0xe6756135_1e65_4d17_8576_610761398c3c;`
#[derive(Debug)]
pub struct GuidConst {
    pub name: String,
    /// The UUID string without braces or quotes, e.g. `"e6756135-1e65-4d17-8576-610761398c3c"`.
    pub uuid: String,
}

impl GuidConst {
    pub fn write(&self) -> Result<TokenStream, Error> {
        let name = write_ident(&self.name);
        let lit_str = uuid_to_u128_literal(&self.uuid);
        let lit = syn::LitInt::new(&lit_str, Span::call_site());
        Ok(quote! { const #name: GUID = #lit; })
    }
}

impl Const {
    /// Evaluate a batch of macro names that could not be parsed by the simple
    /// token-based parser (e.g. arithmetic expressions, bitwise shifts, or
    /// references to other macros).
    ///
    /// The technique is the industry-standard approach used by tools such as
    /// `bindgen`: for each candidate macro name we inject a dedicated anonymous
    /// `enum` into a synthetic in-memory translation unit that `#include`s the
    /// original header.  The C/C++ compiler then evaluates the constant
    /// expression in full — handling operator precedence, integer promotions,
    /// cross-macro references, etc. — and records the result as an
    /// `EnumConstantDecl` in the AST.  We read the evaluated value via
    /// `clang_getEnumConstantDeclValue`.
    ///
    /// Using one `enum` per name means that a single bad macro (e.g. one whose
    /// replacement list is not a valid integer constant expression) does not
    /// prevent the other macros from being evaluated.  Combining
    /// `CXTranslationUnit_KeepGoing` ensures libclang continues past errors.
    ///
    /// # Type inference
    ///
    /// `clang_getEnumConstantDeclValue` returns a signed 64-bit integer. A
    /// non-negative result defaults to unsigned (`u32`, widening to `u64`),
    /// matching the Win32 metadata convention for flag and mask macros; a
    /// negative result stays signed (`i32`, widening to `i64`). Explicitly
    /// unsigned macros (e.g. `0xFFFFFFFFU`) are handled by the token-based
    /// parser and never reach this path.
    pub fn evaluate_macros(
        input: &str,
        names: &[String],
        index: &Index,
        args: &[&str],
    ) -> Result<Vec<Self>, Error> {
        if names.is_empty() {
            return Ok(vec![]);
        }

        // Build the synthetic source.  Use the basename of `input` in the
        // #include so that libclang resolves it relative to the synthetic
        // file's own directory (which shares the same parent directory as the
        // real header).
        let input_basename = std::path::Path::new(input)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(input);

        let mut source = format!("#include \"{input_basename}\"\n");
        // Track the physical line each candidate's evaluation enum lands on, so a
        // clang diagnostic at that line (the macro is not a valid integer constant
        // expression — empty include guards, string/keyword macros, etc.) can drop
        // the bogus error-recovered `0` value instead of emitting a junk constant.
        let mut line_of_name: HashMap<String, u32> = HashMap::new();
        for name in names {
            // Guard against macro names that are not valid C identifiers.  In
            // practice every name that reaches this point came from libclang's
            // own cursor spelling (a validated preprocessor token), but we
            // sanitise anyway before interpolating into generated C++ code.
            if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                continue;
            }
            let line = source.matches('\n').count() as u32 + 1;
            line_of_name.insert(name.clone(), line);
            source.push_str(&format!("enum {{ __rdl_eval_{name} = {name} }};\n"));
        }

        // Name the synthetic file in the same directory as the real header so
        // that relative #include paths inside the header continue to resolve.
        let synthetic = format!("{input}.__rdl_eval__.cpp");

        // Parse with KeepGoing so that macros that are not valid integer
        // constant expressions (e.g. string macros) don't abort the TU, and with
        // an unlimited error count (`-ferror-limit=0`) so that *every* bad macro is
        // reported as an error and dropped — clang's default limit (~19) would
        // silently stop reporting once a batch of candidates exceeds it, leaking the
        // error-recovered `0` values of the un-reported macros.
        let eval_args: Vec<&str> = args.iter().copied().chain(["-ferror-limit=0"]).collect();
        let tu =
            index.parse_unsaved(&synthetic, &source, &eval_args, CXTranslationUnit_KeepGoing)?;

        let mut results = collect_eval_results(&tu)?;
        let bad = errored_macro_names(&tu, &synthetic, &line_of_name);
        results.retain(|c| !bad.contains(&c.name));
        Ok(results)
    }

    /// Evaluate a batch of macro names from an in-memory source string.
    ///
    /// This is the `input_str` counterpart to [`evaluate_macros`].  Because
    /// the source does not exist on disk there is no file to `#include`; the
    /// original content is instead embedded directly at the top of the
    /// synthetic translation unit, followed by one anonymous `enum` per
    /// candidate macro name.
    ///
    /// See [`evaluate_macros`] for a detailed explanation of the technique.
    pub fn evaluate_macros_str(
        content: &str,
        names: &[String],
        index: &Index,
        args: &[&str],
    ) -> Result<Vec<Self>, Error> {
        if names.is_empty() {
            return Ok(vec![]);
        }

        // Embed the original content directly; relative #includes inside that
        // content will not resolve (there is no on-disk directory context) but
        // simple self-contained headers work fine.
        let mut source = format!("{content}\n");
        let mut line_of_name: HashMap<String, u32> = HashMap::new();
        for name in names {
            if !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                continue;
            }
            let line = source.matches('\n').count() as u32 + 1;
            line_of_name.insert(name.clone(), line);
            source.push_str(&format!("enum {{ __rdl_eval_{name} = {name} }};\n"));
        }

        const SYNTHETIC: &str = "__rdl_input_str_eval__.cpp";

        // `-ferror-limit=0` (unlimited) so every non-constant macro in the batch is
        // reported and dropped; clang's default limit would let macros past the cutoff
        // leak their error-recovered `0` value. See [`Const::evaluate_macros`].
        let eval_args: Vec<&str> = args.iter().copied().chain(["-ferror-limit=0"]).collect();
        let tu =
            index.parse_unsaved(SYNTHETIC, &source, &eval_args, CXTranslationUnit_KeepGoing)?;

        let mut results = collect_eval_results(&tu)?;
        let bad = errored_macro_names(&tu, SYNTHETIC, &line_of_name);
        results.retain(|c| !bad.contains(&c.name));
        Ok(results)
    }
}

/// Collect the values of all `__rdl_eval_*` enum constants from a synthetic
/// evaluation translation unit.
///
/// Both [`Const::evaluate_macros`] and [`Const::evaluate_macros_str`] produce
/// translation units that contain one anonymous `enum` per candidate macro,
/// where the enumerator is named `__rdl_eval_<original_name>`.  This helper
/// walks the TU cursor, strips the prefix, and converts the evaluated integer
/// value to the narrowest fitting [`metadata::Value`] variant.
fn collect_eval_results(tu: &TranslationUnit) -> Result<Vec<Const>, Error> {
    let mut results = vec![];
    for child in tu.cursor().children() {
        if !child.is_from_main_file() {
            continue;
        }
        if child.kind() != CXCursor_EnumDecl {
            continue;
        }
        for constant in child.children() {
            if constant.kind() != CXCursor_EnumConstantDecl {
                continue;
            }
            let const_name = constant.name();
            if let Some(original_name) = const_name.strip_prefix("__rdl_eval_") {
                let raw = constant.enum_value();
                // Non-negative results default to unsigned (matching the Win32
                // metadata convention for flag/mask macros); negative results
                // stay signed. Widen to 64-bit only on overflow of the 32-bit type.
                let value = if raw >= 0 {
                    if let Ok(v) = u32::try_from(raw) {
                        metadata::Value::U32(v)
                    } else {
                        metadata::Value::U64(raw as u64)
                    }
                } else if let Ok(v) = i32::try_from(raw) {
                    metadata::Value::I32(v)
                } else {
                    metadata::Value::I64(raw)
                };
                results.push(Const {
                    name: original_name.to_string(),
                    value,
                });
            }
        }
    }
    Ok(results)
}

/// Identify candidate macros whose evaluation enum produced a clang error.
///
/// When a macro is not a valid integer constant expression — an empty include
/// guard (`#define X`), a string macro, or one that expands (transitively) to
/// keyword tokens like `STDAPI` — the synthetic `enum { __rdl_eval_X = X }` fails
/// to compile. Under `KeepGoing` clang error-recovers the enumerator to `0`,
/// which would otherwise leak as a bogus `const X = 0`. Each candidate's enum
/// sits on a known physical line of the synthetic file, so an error diagnostic at
/// that line marks the macro as not a constant and it is dropped.
fn errored_macro_names(
    tu: &TranslationUnit,
    synthetic: &str,
    line_of_name: &HashMap<String, u32>,
) -> HashSet<String> {
    let synthetic = synthetic.replace('\\', "/");
    let error_lines: HashSet<u32> = tu
        .diagnostics()
        .iter()
        .filter(|d| d.is_err())
        .flat_map(|d| {
            // Match an error reported either directly at the evaluation enum line
            // or at the macro use site reached through an expansion (the spelling
            // location then points into the macro definition instead).
            let mut lines = vec![];
            if d.file_name.replace('\\', "/").ends_with(&synthetic) {
                lines.push(d.line);
            }
            if d.expansion_file_name
                .replace('\\', "/")
                .ends_with(&synthetic)
            {
                lines.push(d.expansion_line);
            }
            lines
        })
        .collect();

    line_of_name
        .iter()
        .filter(|(_, line)| error_lines.contains(line))
        .map(|(name, _)| name.clone())
        .collect()
}

/// Parse a Win32-style `#define` replacement-list token sequence.
///
/// Recognised patterns (body tokens after the macro name):
/// - `LITERAL`                       → numeric or string constant
/// - `- LITERAL`                     → negated integer constant
/// - `( LITERAL )`                   → parenthesized literal
/// - `( ( IDENT ) LITERAL )`         → typed integer cast (2 parens)
/// - `( IDENT ) LITERAL`             → typed integer cast (1 paren)
/// - `( ( IDENT ) - LITERAL )`       → typed negated cast (2 parens)
/// - `( IDENT ) - LITERAL`           → typed negated cast (1 paren)
///
/// Bodies that don't match a fixed pattern fall through to
/// [`parse_nested_cast`], which recognises the nested handle/pointer casts used
/// by macros such as `HKEY_LOCAL_MACHINE` and `INVALID_HANDLE_VALUE`. Anything
/// still unrecognised (macro calls, arithmetic, etc.) returns `None` and is
/// silently skipped.
fn parse_body(
    body: &[(CXTokenKind, String)],
    namespace: &str,
    ref_map: &HashMap<String, String>,
    header_names: Option<&HashMap<String, String>>,
) -> Option<metadata::Value> {
    match body {
        // Single literal token.
        [(CXToken_Literal, lit)] => parse_literal(lit, false),
        // Negated literal.
        [(CXToken_Punctuation, minus), (CXToken_Literal, lit)] if minus == "-" => {
            parse_literal(lit, true)
        }
        // (LITERAL) — parenthesized literal (e.g. `#define FOO ( "value" )`).
        [
            (CXToken_Punctuation, lp),
            (CXToken_Literal, lit),
            (CXToken_Punctuation, rp),
        ] if lp == "(" && rp == ")" => parse_literal(lit, false),
        // ((TYPE)VALUE) — double-paren typed cast.
        [
            (CXToken_Punctuation, lp1),
            (CXToken_Punctuation, lp2),
            (CXToken_Identifier, ty),
            (CXToken_Punctuation, rp1),
            (CXToken_Literal, lit),
            (CXToken_Punctuation, rp2),
        ] if lp1 == "(" && lp2 == "(" && rp1 == ")" && rp2 == ")" => {
            parse_named_cast(namespace, ref_map, header_names, ty, lit, false)
        }
        // ((TYPE)-VALUE) — double-paren typed negated cast.
        [
            (CXToken_Punctuation, lp1),
            (CXToken_Punctuation, lp2),
            (CXToken_Identifier, ty),
            (CXToken_Punctuation, rp1),
            (CXToken_Punctuation, minus),
            (CXToken_Literal, lit),
            (CXToken_Punctuation, rp2),
        ] if lp1 == "(" && lp2 == "(" && rp1 == ")" && minus == "-" && rp2 == ")" => {
            parse_named_cast(namespace, ref_map, header_names, ty, lit, true)
        }
        // (TYPE)VALUE — single-paren typed cast.
        [
            (CXToken_Punctuation, lp),
            (CXToken_Identifier, ty),
            (CXToken_Punctuation, rp),
            (CXToken_Literal, lit),
        ] if lp == "(" && rp == ")" => {
            parse_named_cast(namespace, ref_map, header_names, ty, lit, false)
        }
        // (TYPE)-VALUE — single-paren typed negated cast.
        [
            (CXToken_Punctuation, lp),
            (CXToken_Identifier, ty),
            (CXToken_Punctuation, rp),
            (CXToken_Punctuation, minus),
            (CXToken_Literal, lit),
        ] if lp == "(" && rp == ")" && minus == "-" => {
            parse_named_cast(namespace, ref_map, header_names, ty, lit, true)
        }
        // ((KEYWORD)VALUE) — double-paren builtin-keyword cast, e.g. `((int)5)`.
        [
            (CXToken_Punctuation, lp1),
            (CXToken_Punctuation, lp2),
            (CXToken_Keyword, kw),
            (CXToken_Punctuation, rp1),
            (CXToken_Literal, lit),
            (CXToken_Punctuation, rp2),
        ] if lp1 == "(" && lp2 == "(" && rp1 == ")" && rp2 == ")" => {
            parse_keyword_cast(kw, lit, false)
        }
        // ((KEYWORD)-VALUE) — double-paren builtin-keyword negated cast.
        [
            (CXToken_Punctuation, lp1),
            (CXToken_Punctuation, lp2),
            (CXToken_Keyword, kw),
            (CXToken_Punctuation, rp1),
            (CXToken_Punctuation, minus),
            (CXToken_Literal, lit),
            (CXToken_Punctuation, rp2),
        ] if lp1 == "(" && lp2 == "(" && rp1 == ")" && minus == "-" && rp2 == ")" => {
            parse_keyword_cast(kw, lit, true)
        }
        // (KEYWORD)VALUE — single-paren builtin-keyword cast.
        [
            (CXToken_Punctuation, lp),
            (CXToken_Keyword, kw),
            (CXToken_Punctuation, rp),
            (CXToken_Literal, lit),
        ] if lp == "(" && rp == ")" => parse_keyword_cast(kw, lit, false),
        // (KEYWORD)-VALUE — single-paren builtin-keyword negated cast.
        [
            (CXToken_Punctuation, lp),
            (CXToken_Keyword, kw),
            (CXToken_Punctuation, rp),
            (CXToken_Punctuation, minus),
            (CXToken_Literal, lit),
        ] if lp == "(" && rp == ")" && minus == "-" => parse_keyword_cast(kw, lit, true),
        // WRAPPER(VALUE) — SDK error-code typedef wrapper macro, e.g.
        // `_HRESULT_TYPEDEF_(0x80004005L)` (expands to `((HRESULT)0x80004005L)`).
        [
            (CXToken_Identifier, w),
            (CXToken_Punctuation, lp),
            (CXToken_Literal, lit),
            (CXToken_Punctuation, rp),
        ] if lp == "(" && rp == ")" && cast_wrapper_macro(w).is_some() => parse_named_cast(
            namespace,
            ref_map,
            header_names,
            cast_wrapper_macro(w)?,
            lit,
            false,
        ),
        // WRAPPER(-VALUE) — SDK error-code typedef wrapper macro, negated value.
        [
            (CXToken_Identifier, w),
            (CXToken_Punctuation, lp),
            (CXToken_Punctuation, minus),
            (CXToken_Literal, lit),
            (CXToken_Punctuation, rp),
        ] if lp == "(" && rp == ")" && minus == "-" && cast_wrapper_macro(w).is_some() => {
            parse_named_cast(
                namespace,
                ref_map,
                header_names,
                cast_wrapper_macro(w)?,
                lit,
                true,
            )
        }
        _ => parse_nested_cast(body, namespace, ref_map, header_names),
    }
}

/// Build the `#[Windows::Win32::Foundation::Metadata::NativeEncoding("...")]`
/// attribute token stream used to annotate narrow (`"ansi"`) and wide
/// (`"utf-16"`) string constants in the generated RDL.
fn native_encoding_attr(encoding: &str) -> TokenStream {
    let path = metadata_attr_path();
    let attr_name = write_ident("NativeEncoding");
    quote! { #[#path #attr_name(#encoding)] }
}

/// Parse a C integer or string literal spelling into a [`metadata::Value`].
///
/// Integer literals may carry type suffixes (`L`, `U`, `LL`, `ULL`) and use
/// hexadecimal (`0x…`) or decimal notation.  Non-negative integer constants
/// default to unsigned (`u32`, widening to `u64`); see [`integer_value`].
fn parse_literal(lit: &str, negate: bool) -> Option<metadata::Value> {
    // Wide string literal (L"...").
    if lit.starts_with("L\"") {
        if negate {
            return None;
        }
        // Strip the L prefix and surrounding quotes.
        let inner = lit.strip_prefix("L\"")?.strip_suffix('"')?;
        return Some(metadata::Value::Utf16(inner.to_string()));
    }

    // Narrow string literal ("...").
    if lit.starts_with('"') {
        if negate {
            return None;
        }
        // Strip surrounding quotes.  Win32 string constants use simple ASCII
        // so no additional escape-sequence translation is performed; the raw
        // C spelling is passed through as-is (Rust and C share the same
        // common escape sequences such as `\n`, `\t`, and `\\`).
        let inner = lit.strip_prefix('"')?.strip_suffix('"')?;
        return Some(metadata::Value::Utf8(inner.to_string()));
    }

    // Integer literal — strip suffix to isolate the digits.
    let (digits, suffix) = split_int_suffix(lit);
    let raw: u64 = parse_int_digits(digits)?;

    integer_value(raw, suffix, negate)
}

/// Choose the [`metadata::Value`] for a C integer literal.
///
/// Win32 `#define` constants overwhelmingly denote unsigned domains — `DWORD`
/// flags, bit masks, and error codes — so a non-negative constant defaults to
/// the narrowest unsigned type that holds it (`u32`, widening to `u64`). This
/// mirrors the Windows metadata convention and, crucially, does not let a C
/// literal's incidental signedness dictate the semantic type: the `L` in
/// `#define ERROR_NO_UNICODE_TRANSLATION 1113L` marks width, not signedness, so
/// the constant is still emitted as `u32`. A negated constant (`-1`) is signed
/// (`i32`, widening to `i64`); an explicit `ll`/`LL` suffix forces 64-bit width.
fn integer_value(raw: u64, suffix: &str, negate: bool) -> Option<metadata::Value> {
    let suffix = suffix.to_ascii_uppercase();
    let has_u = suffix.contains('U');
    let force_wide = suffix.contains("LL");

    if negate {
        // A `u`-suffixed magnitude is unsigned and cannot be negated.
        if has_u {
            return None;
        }
        // A negated constant is signed; pick the narrowest signed type whose
        // magnitude holds `raw`.
        if !force_wide && raw <= i32::MAX as u64 {
            return Some(metadata::Value::I32((raw as i32).wrapping_neg()));
        }
        if raw <= i64::MAX as u64 {
            return Some(metadata::Value::I64((raw as i64).wrapping_neg()));
        }
        return None;
    }

    // Non-negative constants default to unsigned, widened to `u64` only when
    // they overflow `u32` or carry an explicit `ll`/`LL` width suffix.
    if !force_wide && raw <= u32::MAX as u64 {
        return Some(metadata::Value::U32(raw as u32));
    }
    Some(metadata::Value::U64(raw))
}

/// Parse a C literal spelling and produce a [`metadata::Value::EnumValue`] with
/// the given type name, interpreting the integer bits as `i64`.
///
/// The value is stored as a raw 64-bit signed integer (the bit pattern
/// of the literal reinterpreted as `i64`).  It will be emitted as a
/// decimal literal in the RDL and reinterpreted according to the actual
/// underlying type of `type_name` during the reader/writer roundtrip.
/// Parse a builtin-keyword integer cast (`(int)5`, `((long)0x80000000)`) into a
/// primitive [`metadata::Value`], honouring the cast type's width and signedness.
///
/// Unlike the general unsigned default applied to bare integer constants, an
/// explicit `(int)`/`(long)` cast is a deliberate signedness signal from the
/// header author (e.g. `CW_USEDEFAULT = (int)0x80000000` is `INT_MIN`), so the
/// cast type is preserved. Keywords with no single-token scalar mapping (e.g.
/// `unsigned`, `long long`) return `None` and defer to the evaluation path.
fn parse_keyword_cast(kw: &str, lit: &str, negate: bool) -> Option<metadata::Value> {
    let ty = keyword_scalar(kw)?;
    let (digits, _suffix) = split_int_suffix(lit);
    let raw: u64 = parse_int_digits(digits)?;
    scalar_value(&ty, raw, negate)
}

/// Maps an SDK error-code *typedef wrapper macro* to the cast type it applies.
///
/// The Windows SDK wraps its error-code constants in single-argument
/// function-like macros that expand to a fixed cast, e.g.
/// `#define _HRESULT_TYPEDEF_(_sc) ((HRESULT)_sc)` and
/// `#define _NDIS_ERROR_TYPEDEF_(_sc) (DWORD)(_sc)`. A constant such as
/// `#define E_FAIL _HRESULT_TYPEDEF_(0x80004005L)` therefore carries the same
/// deliberate type as an explicit `(HRESULT)` cast; recognising the wrapper by
/// name lets the token parser preserve that type (`HRESULT`) instead of letting
/// the constant flatten to a bare integer on the evaluation path. The returned
/// name is resolved through [`parse_named_cast`] like any other typed cast.
fn cast_wrapper_macro(name: &str) -> Option<&'static str> {
    Some(match name {
        "_HRESULT_TYPEDEF_" | "_ASF_HRESULT_TYPEDEF_" => "HRESULT",
        "_NDIS_ERROR_TYPEDEF_" => "DWORD",
        _ => return None,
    })
}

/// Maps a single C builtin integer *keyword* to its primitive [`metadata::Type`]
/// under LLP64 (`long` = 32-bit). Multi-token spellings (`unsigned int`,
/// `long long`) are not handled here and fall through to the evaluation path.
fn keyword_scalar(name: &str) -> Option<metadata::Type> {
    Some(match name {
        "char" => metadata::Type::I8,
        "short" => metadata::Type::I16,
        "int" | "long" => metadata::Type::I32,
        "unsigned" => metadata::Type::U32,
        _ => return None,
    })
}

fn parse_named_cast(
    namespace: &str,
    ref_map: &HashMap<String, String>,
    header_names: Option<&HashMap<String, String>>,
    type_name: &str,
    lit: &str,
    negate: bool,
) -> Option<metadata::Value> {
    let (digits, _suffix) = split_int_suffix(lit);
    let raw: u64 = parse_int_digits(digits)?;

    // A cast to a *fundamental scalar* typedef (e.g. `(DWORD)0x42`) is just a typed
    // integer of the underlying primitive — the same fundamentals that collapse
    // elsewhere — so emit it as that primitive rather than a dangling named-type
    // reference. A cast to a type the reference *preserves* (a real enum, or a seed
    // scalar like `BOOL`/`HRESULT`) keeps the named type.
    if !ref_map.contains_key(type_name) {
        if let Some(ty) = fundamental_scalar(type_name) {
            return scalar_value(&ty, raw, negate);
        }
    }

    // Resolve the named type's namespace. In per-header mode the type carries no
    // clang cursor (the cast is token-based), so the global name → defining-header
    // map locates its partition (e.g. `ATOM` → `…Minwindef`); legacy mode uses the
    // `ref_map`. Either way an unknown name falls back to the const's own namespace.
    let ns = header_names
        .and_then(|m| m.get(type_name))
        .or_else(|| ref_map.get(type_name))
        .map_or(namespace, |s| s.as_str());
    let v = if negate {
        (raw as i64).wrapping_neg()
    } else {
        raw as i64
    };
    Some(metadata::Value::EnumValue(
        metadata::TypeName::named(ns, type_name),
        Box::new(metadata::Value::I64(v)),
    ))
}

/// Parse a *nested* C cast whose outermost cast targets a pointer/handle type,
/// the form used by Win32 handle constants:
///
/// - `((HKEY)(ULONG_PTR)((LONG)0x80000002))`  → `HKEY_LOCAL_MACHINE`
/// - `((HANDLE)(LONG_PTR)-1)`                  → `INVALID_HANDLE_VALUE`
///
/// The simple fixed patterns in [`parse_body`] only match a single cast, so
/// these multi-cast bodies fall through to here. The value's faithful bit
/// pattern is determined by the *innermost* scalar cast (the SDK spells the
/// reinterpreted integer there): `(LONG)0x80000002` is the signed `i32`
/// `-2147483646`, which the reader/writer later sign-extends through the pointer
/// type's `as _`. Emitting the outer (unsigned `ULONG_PTR`) reading instead
/// would zero-extend and produce the wrong pointer.
///
/// The body is treated as a chain of casts wrapping one optionally-negated
/// integer literal; parentheses are ignored and any other token (operators,
/// extra identifiers) bails out as `None`. The outermost cast must be a real
/// named (non-fundamental) type — a nested cast whose outer target is itself a
/// fundamental scalar does not occur in SDK `#define`s and is left unhandled.
fn parse_nested_cast(
    body: &[(CXTokenKind, String)],
    namespace: &str,
    ref_map: &HashMap<String, String>,
    header_names: Option<&HashMap<String, String>>,
) -> Option<metadata::Value> {
    let mut casts: Vec<&str> = Vec::new();
    let mut negate = false;
    let mut literal: Option<&str> = None;

    for (kind, tok) in body {
        match *kind {
            CXToken_Punctuation => match tok.as_str() {
                "(" | ")" => {}
                "-" if literal.is_none() && !negate => negate = true,
                _ => return None,
            },
            CXToken_Identifier => {
                // An identifier after the literal is not part of a cast chain.
                if literal.is_some() {
                    return None;
                }
                casts.push(tok);
            }
            CXToken_Literal => {
                if literal.is_some() {
                    return None;
                }
                literal = Some(tok);
            }
            _ => return None,
        }
    }

    let lit = literal?;
    // A nested cast needs an outer (pointer/handle) cast plus at least one inner
    // scalar cast; single casts are already handled by the fixed patterns.
    if casts.len() < 2 {
        return None;
    }
    let outer = casts[0];
    let inner = casts[casts.len() - 1];
    // Scoped to genuine handle/pointer constants.
    if fundamental_scalar(outer).is_some() {
        return None;
    }

    let (digits, _suffix) = split_int_suffix(lit);
    let raw: u64 = parse_int_digits(digits)?;
    let inner_value = inner_scalar_value(inner, raw, negate);

    let ns = header_names
        .and_then(|m| m.get(outer))
        .or_else(|| ref_map.get(outer))
        .map_or(namespace, |s| s.as_str());
    Some(metadata::Value::EnumValue(
        metadata::TypeName::named(ns, outer),
        Box::new(inner_value),
    ))
}

/// Reads the innermost scalar cast of a nested handle constant into a faithful
/// fixed-width [`metadata::Value`]. A fundamental scalar (`LONG`, `INT`, …)
/// honours that type's width and signedness; a pointer-sized cast
/// (`LONG_PTR`/`ULONG_PTR`/…) or any other integer cast is read as a 64-bit
/// signed value (the widest faithful reinterpretation).
fn inner_scalar_value(inner: &str, raw: u64, negate: bool) -> metadata::Value {
    if let Some(ty) = fundamental_scalar(inner) {
        if let Some(value) = scalar_value(&ty, raw, negate) {
            return value;
        }
    }
    let v = if negate {
        (raw as i64).wrapping_neg()
    } else {
        raw as i64
    };
    metadata::Value::I64(v)
}

/// Maps a fundamental Win32 integer scalar *typedef name* to its primitive
/// [`metadata::Type`] under LLP64.
///
/// Used for typed integer casts in object-like macros (`(DWORD)0x42`), where only
/// the spelled type name is available — there is no clang `Type`, so the structural
/// `collapse_scalar_typedef` cannot be used. These are the same fundamentals that
/// collapse to primitives elsewhere; pointer-sized typedefs are omitted because
/// there is no `usize`/`isize` constant `Value` variant (and such casts do not
/// appear in SDK `#define`s).
fn fundamental_scalar(name: &str) -> Option<metadata::Type> {
    Some(match name {
        "BYTE" | "UCHAR" | "UINT8" => metadata::Type::U8,
        "WORD" | "USHORT" | "WCHAR" | "UINT16" => metadata::Type::U16,
        "DWORD" | "UINT" | "ULONG" | "DWORD32" | "UINT32" | "ULONG32" => metadata::Type::U32,
        "QWORD" | "ULONGLONG" | "DWORD64" | "UINT64" | "ULONG64" => metadata::Type::U64,
        "CHAR" | "INT8" => metadata::Type::I8,
        "SHORT" | "INT16" => metadata::Type::I16,
        "INT" | "LONG" | "INT32" | "LONG32" => metadata::Type::I32,
        "LONGLONG" | "INT64" | "LONG64" => metadata::Type::I64,
        _ => return None,
    })
}

/// Builds a primitive integer [`metadata::Value`] of the given fixed-width scalar
/// `ty` from a raw magnitude, applying `negate` as wrapping two's-complement (so an
/// explicit cast such as `(UINT)-1` yields `0xFFFF_FFFF`, which is well-defined).
fn scalar_value(ty: &metadata::Type, raw: u64, negate: bool) -> Option<metadata::Value> {
    let signed = if negate {
        (raw as i64).wrapping_neg()
    } else {
        raw as i64
    };
    Some(match ty {
        metadata::Type::U8 => metadata::Value::U8(signed as u8),
        metadata::Type::U16 => metadata::Value::U16(signed as u16),
        metadata::Type::U32 => metadata::Value::U32(signed as u32),
        metadata::Type::U64 => metadata::Value::U64(signed as u64),
        metadata::Type::I8 => metadata::Value::I8(signed as i8),
        metadata::Type::I16 => metadata::Value::I16(signed as i16),
        metadata::Type::I32 => metadata::Value::I32(signed as i32),
        metadata::Type::I64 => metadata::Value::I64(signed),
        _ => return None,
    })
}

/// Split a C integer literal into its digit string and suffix string.
///
/// Examples: `"0x1"` → `("0x1", "")`, `"42L"` → `("42", "L")`,
/// `"0xC0EA0002L"` → `("0xC0EA0002", "L")`.
///
/// The `rfind` searches for the last character that is a valid hex digit or
/// `x`/`X` (the hex prefix marker).  Suffix characters (`L`, `U`, `LL`,
/// `ULL`, etc.) are never hex digits (`'L'` and `'U'` are not in `[0-9a-fA-F]`),
/// so the boundary is always found at the correct position.
fn split_int_suffix(lit: &str) -> (&str, &str) {
    let suffix_start = lit
        .rfind(|c: char| c.is_ascii_hexdigit() || c == 'x' || c == 'X')
        .map_or(lit.len(), |i| i + 1);
    (&lit[..suffix_start], &lit[suffix_start..])
}

/// Parse hex or decimal digit string into a `u64`.
fn parse_int_digits(digits: &str) -> Option<u64> {
    if let Some(hex) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).ok()
    } else {
        digits.parse::<u64>().ok()
    }
}
