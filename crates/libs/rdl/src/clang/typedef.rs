use super::*;

#[derive(Debug)]
pub struct Typedef {
    pub name: String,
    pub ty: metadata::Type,
}

impl Typedef {
    pub fn parse(cursor: Cursor, parser: &mut Parser<'_>) -> Result<Option<Self>, Error> {
        let name = cursor.name();
        let underlying = cursor.typedef_underlying_type();

        // Skip idiomatic C `typedef struct Foo Foo;` aliases. They share a name with
        // the underlying record and would produce a nonsensical `type Foo = Foo;`.
        match underlying.kind() {
            CXType_Record | CXType_Enum => return Ok(None),
            CXType_Elaborated => {
                let inner_kind = underlying.underlying_type().kind();
                if inner_kind == CXType_Record || inner_kind == CXType_Enum {
                    return Ok(None);
                }
            }
            _ => {}
        }

        // Skip function-pointer typedefs — those are collected as callbacks.
        if underlying.is_function_pointer() {
            return Ok(None);
        }

        // DECLARE_HANDLE idiom (`typedef struct X__ *X`): emit an opaque handle
        // (`*mut void`) rather than a pointer to a one-off empty tag struct. The
        // resulting `NativeTypedef` matches the hand-authored `Foundation::HANDLE`.
        if underlying.is_handle_tag(&name) {
            let ty = metadata::Type::PtrMut(Box::new(metadata::Type::Void), 1);
            return Ok(Some(Self { name, ty }));
        }

        let ty = underlying.to_type(parser);
        Ok(Some(Self { name, ty }))
    }

    pub fn write(&self, namespace: &str) -> Result<TokenStream, Error> {
        let name = write_ident(&self.name);
        let ty = write_type(namespace, &self.ty);

        Ok(quote! {
            type #name = #ty;
        })
    }
}
