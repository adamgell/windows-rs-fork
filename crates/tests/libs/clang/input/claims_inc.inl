// A shared system header (e.g. windef.h) declares an opaque handle via the
// DECLARE_HANDLE idiom. No function in *this* namespace's own header references
// it, so the filtered walk never pulls it in.
struct HSHARED__ { int unused; };
typedef struct HSHARED__ *HSHARED;
