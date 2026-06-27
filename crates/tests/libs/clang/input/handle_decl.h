//! namespace Test
//! library user32.dll

// DECLARE_HANDLE idiom: `typedef struct X__ *X` has no structural payload beyond
// identity, so each handle must collapse to an opaque `*mut void` (a NativeTypedef
// handle, matching the hand-authored Foundation::HANDLE) — never a pointer to the
// one-off `X__` tag struct, which is not emitted at all.
#include "handle_decl_inc.inl"

HWND CreateThing(HINSTANCE instance);
