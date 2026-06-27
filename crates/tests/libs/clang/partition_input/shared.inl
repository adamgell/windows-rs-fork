// Shared system-header declarations (the `windef.h` analogue): an opaque handle
// via DECLARE_HANDLE plus a pointer-typedef alias. Both partitions `#include`
// this, so each independently *sees* both names.
struct HFOO__ { int unused; };
typedef struct HFOO__ *HFOO;

typedef void *PSHARED;

// A scalar typedef (canonical `long`). In the legacy path this collapses to `i32`;
// in per-header mode it must stay a faithful named `type LRESULT = i32` in its
// defining header and resolve by name.
typedef long LRESULT;
