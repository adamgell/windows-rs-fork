// Shared system-header declarations (the `windef.h` analogue): an opaque handle
// via DECLARE_HANDLE plus a pointer-typedef alias. Both partitions `#include`
// this, so each independently *sees* both names.
struct HFOO__ { int unused; };
typedef struct HFOO__ *HFOO;

typedef void *PSHARED;

// A scalar typedef (canonical `long`). In per-header mode it stays a faithful named
// `type LRESULT = i32` in its defining header and resolves by name.
typedef long LRESULT;

// Pointer-sized ABI typedefs. The base `ULONG_PTR` (canonical 64-bit integer on this
// target) is recognised by name and emitted as `usize` — architecture-neutral, not
// frozen to `u64`. The chained alias `SIZE_T` keeps its faithful `= ULONG_PTR` and
// inherits the size through it.
typedef unsigned __int64 ULONG_PTR;
typedef ULONG_PTR SIZE_T;
