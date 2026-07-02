use super::*;

/// The calling convention as written in the C/C++ source.
///
/// Win32 headers state the convention explicitly via the `__stdcall` / `__cdecl`
/// / `__fastcall` keywords or a macro that expands to one (`WINAPI`, `CALLBACK`,
/// `STDMETHODCALLTYPE`, ...). On a 64-bit target clang erases the convention from
/// both the function type and its spelling — there is a single x64 convention —
/// so it is recovered from the *source tokens* of the declaration instead, which
/// keeps it faithful and architecture-independent (the winmd is arch-neutral; a
/// `__stdcall` function is `CallConvPlatformapi`, correct on every architecture).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallingConvention {
    /// `__cdecl` → RDL `extern "C"` (`CallConvCdecl`).
    Cdecl,
    /// `__stdcall` / `WINAPI` → RDL `extern "system"` (`CallConvPlatformapi`,
    /// the Win32 default convention).
    Stdcall,
    /// `__fastcall` → RDL `extern "fastcall"` (`CallConvFastcall`).
    Fastcall,
}

#[derive(Debug)]
pub struct Fn {
    pub name: String,
    pub library: String,
    pub params: Vec<Param>,
    pub return_type: metadata::Type,
    pub extern_c: bool,
    pub is_variadic: bool,
    /// True when the function is `__declspec(noreturn)` / `_Analysis_noreturn_`.
    pub does_not_return: bool,
    /// The source-expressed calling convention, when stated explicitly.
    pub calling_convention: Option<CallingConvention>,
}

/// Map a compiler calling-convention keyword to its [`CallingConvention`].
///
/// `__thiscall` / `__vectorcall` have no winmd representation and are reported as
/// `None`, so they are faithfully omitted rather than approximated.
fn convention_keyword(spelling: &str) -> Option<CallingConvention> {
    match spelling {
        "__stdcall" | "_stdcall" => Some(CallingConvention::Stdcall),
        "__cdecl" | "_cdecl" => Some(CallingConvention::Cdecl),
        "__fastcall" | "_fastcall" => Some(CallingConvention::Fastcall),
        _ => None,
    }
}

/// Resolve a single source token to a calling convention, expanding macros
/// (`WINAPI` → `__stdcall`, `APIENTRY` → `WINAPI` → `__stdcall`, ...) transitively
/// via the translation unit's macro-definition map. A visited set guards against
/// self-referential macros.
fn resolve_convention<'a>(
    spelling: &'a str,
    macro_defs: &'a HashMap<String, Vec<String>>,
    visited: &mut HashSet<&'a str>,
) -> Option<CallingConvention> {
    if let Some(convention) = convention_keyword(spelling) {
        return Some(convention);
    }

    if !visited.insert(spelling) {
        return None;
    }

    let body = macro_defs.get(spelling)?;
    body.iter()
        .find_map(|token| resolve_convention(token, macro_defs, visited))
}

/// Recover the explicitly-written calling convention from a function declaration.
///
/// The convention token, when present, sits immediately before the function name
/// (`<ret> WINAPI Name(...)`); a calling convention on a function-pointer
/// *parameter* appears later, inside the parameter list, so anchoring on the name
/// token avoids mistaking a callback parameter's convention for the function's.
fn detect_calling_convention(
    tokens: &[(CXTokenKind, String)],
    name: &str,
    macro_defs: &HashMap<String, Vec<String>>,
) -> Option<CallingConvention> {
    // The function name is the token directly preceding the parameter list `(`.
    let name_idx = tokens
        .iter()
        .position(|(_, s)| s == name)
        .filter(|&i| tokens.get(i + 1).is_some_and(|(_, s)| s == "("))?;

    let candidate = &tokens.get(name_idx.checked_sub(1)?)?.1;

    // A function-like convention macro (`STDAPI_(type) Name(...)`,
    // `STDMETHODIMP_(type) Name(...)`) leaves its closing `)` immediately before the
    // name. Walk back to the matching `(` and resolve the macro name preceding it.
    if candidate == ")" {
        let mut depth = 0usize;
        let mut i = name_idx - 1;
        loop {
            match tokens[i].1.as_str() {
                ")" => depth += 1,
                "(" => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            i = i.checked_sub(1)?;
        }
        let macro_name = &tokens.get(i.checked_sub(1)?)?.1;
        return resolve_convention(macro_name, macro_defs, &mut HashSet::new());
    }

    resolve_convention(candidate, macro_defs, &mut HashSet::new())
}

impl Fn {
    pub fn parse(cursor: Cursor, parser: &mut Parser<'_>, extern_c: bool) -> Result<Self, Error> {
        let name = cursor.name();
        let return_type = cursor.result_type().to_type(parser);

        let is_variadic = cursor.ty().is_variadic();
        let does_not_return = detect_does_not_return(&cursor);

        // Tokenise the function extent once for MIDL comment scanning.
        // SAL annotations (via cursor children) take priority; the MIDL scan is
        // used as a fallback when no SAL annotation is found on a parameter.
        let fn_tokens = parser
            .tu
            .tokenize(parser.tu.to_expansion_range(cursor.extent()));
        let midl_annotations = scan_method_param_annotations(&fn_tokens, &name);
        let calling_convention = detect_calling_convention(&fn_tokens, &name, &parser.macro_defs);

        let mut params = vec![];
        let mut param_idx = 0usize;

        for child in cursor.children() {
            if child.kind() != CXCursor_ParmDecl {
                continue;
            }

            let mut name = child.name();
            if name.is_empty() {
                name = format!("param{param_idx}");
            }
            let sal_annotation = extract_param_annotation(&child, parser.tu);
            let annotation = if sal_annotation.is_annotated() {
                sal_annotation
            } else {
                midl_annotations.get(param_idx).cloned().unwrap_or_default()
            };
            // Pointer const-ness follows the SAL direction (`_In_`/`_Reserved_` →
            // `*const`, `_Out_`/`_Inout_` → `*mut`), overriding the C typedef's own
            // mutability; named read-only pointer aliases are unwrapped to the raw
            // `*const` they spell. See ledger #4 in `docs/crates/windows-rdl.md`.
            let ty = param_metadata_type(&child.ty(), &annotation, parser);
            param_idx += 1;
            params.push(Param {
                name,
                ty,
                annotation,
            });
        }

        resolve_param_array_info(&mut params);

        // Prefer the DLL recovered from the import libraries for this exact
        // symbol; fall back to the run-wide library when the function is not
        // present in any supplied import library.
        let library = parser
            .libraries
            .get(&name)
            .cloned()
            .unwrap_or_else(|| parser.library.to_string());

        Ok(Self {
            name,
            library,
            params,
            return_type,
            extern_c,
            is_variadic,
            does_not_return,
            calling_convention,
        })
    }

    pub fn write(&self, namespace: &str) -> Result<TokenStream, Error> {
        let name = write_ident(&self.name);
        let library = &self.library;

        let mut params: Vec<TokenStream> = self
            .params
            .iter()
            .map(|param| {
                let name = write_ident(&param.name);
                let ty = write_type(namespace, &param.ty);
                let attrs = param_attrs_for_annotation(&param.annotation, &param.ty);
                quote! { #(#attrs)* #name: #ty }
            })
            .collect();

        if self.is_variadic {
            params.push(quote! { ... });
        }

        let return_type = match &self.return_type {
            metadata::Type::Void => quote! {},
            ty => {
                let ty = write_type(namespace, ty);
                quote! { -> #ty }
            }
        };

        let abi = match self.calling_convention {
            // An explicitly-stated convention is authoritative.
            Some(CallingConvention::Stdcall) => quote! { "system" },
            Some(CallingConvention::Cdecl) => quote! { "C" },
            Some(CallingConvention::Fastcall) => quote! { "fastcall" },
            // No explicit convention: fall back to linkage. An `extern "C"`
            // function with no stated convention defaults to `__cdecl` under
            // MSVC, so emitting `extern "C"` here remains faithful.
            None if self.extern_c => quote! { "C" },
            None => quote! {},
        };

        let does_not_return = if self.does_not_return {
            does_not_return_attr()
        } else {
            quote! {}
        };

        Ok(quote! {
            #does_not_return
            #[library(#library)]
            extern #abi fn #name(#(#params),*) #return_type;
        })
    }
}
