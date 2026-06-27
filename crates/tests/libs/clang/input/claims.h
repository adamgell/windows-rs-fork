//! namespace Test
//! library user32.dll
//! claims HSHARED

// `HSHARED` is a DECLARE_HANDLE in a shared header that none of this namespace's
// own functions reference, so the filtered walk would never emit it. Win32 owns
// such shared-header handles by editorial assignment, not by any source signal,
// so the manifest *claims* the type into this namespace: the claim forces the
// opaque `type HSHARED = *mut void` to be emitted here even with no referencing
// declaration. (Compare `handle_decl`, where the handle is pulled in naturally
// because a main-file function references it.)
#include "claims_inc.inl"

void Unrelated(int value);
